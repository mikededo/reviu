mod native;
mod web;

use std::ops::{ControlFlow, Range};
use std::sync::Arc;

use reviu_core::domain::names::{Language, MAX_NAME_SITES};
use reviu_core::ports::PortError;
use tree_sitter::{Node, ParseOptions, Parser};

use crate::svelte::{Directive, Mask};

const LINE_WINDOW: usize = 512;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    Value,
    Type,
    Both,
}

impl Space {
    pub fn overlaps(self, other: Self) -> bool {
        self == other || self == Self::Both || other == Self::Both
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ScopeKind {
    Lexical,
    Parameter,
    BodyVar,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Binding {
    Local {
        from: u32,
        to: u32,
        gap: (u32, u32),
        kind: ScopeKind,
    },
    Top {
        exported: bool,
    },
    Member,
}

pub(crate) struct Import {
    pub remote: Box<str>,
    pub source: Box<str>,
    pub binds: bool,
}

pub(crate) struct Qualifier {
    pub name: Box<str>,
    pub offset: u32,
}

pub(crate) enum Role {
    Definition(Binding),
    Import(Box<Import>),
    Namespace(Box<Qualifier>),
    Use { qualified: bool },
    Uncertain,
}

impl Role {
    pub fn defines(&self) -> bool {
        matches!(self, Self::Definition(_))
    }
}

pub(crate) struct Hit {
    pub start: u32,
    pub line: u32,
    pub column: u32,
    pub may_bind_top: bool,
    pub module_scope: bool,
    pub store_reference: bool,
    pub local_owner: u32,
    pub range: Range<u32>,
    pub text: Arc<str>,
    pub space: Space,
    pub role: Role,
}

#[derive(Default)]
pub(crate) struct Module {
    pub is_esm: bool,
    pub has_namespace_import: bool,
    pub exported: bool,
    pub default_only: bool,
    pub explicit: Option<Export>,
    pub stars: Vec<Box<str>>,
}

pub(crate) enum Export {
    Local(Box<str>),
    Relative { source: Box<str>, remote: Box<str> },
    Ambiguous,
}

#[derive(Default)]
pub(crate) struct Matches {
    pub hits: Vec<Hit>,
    pub module: Module,
    pub truncated: bool,
    pub bytes: usize,
    pub uncertain_bindings: bool,
}

impl Matches {
    fn measure(&self) -> usize {
        let links = self.module.stars.capacity() * size_of::<Box<str>>()
            + self.module.stars.iter().map(|s| s.len()).sum::<usize>()
            + match &self.module.explicit {
                Some(Export::Local(name)) => name.len(),
                Some(Export::Relative { source, remote }) => source.len() + remote.len(),
                _ => 0,
            };
        let mut line = None;
        size_of::<Self>()
            + links
            + self.hits.capacity() * size_of::<Hit>()
            + self
                .hits
                .iter()
                .map(|hit| {
                    let new_line = line != Some(hit.text.as_ptr());
                    line = Some(hit.text.as_ptr());
                    let text = if new_line {
                        2 * size_of::<usize>() + hit.text.len()
                    } else {
                        0
                    };
                    text + match &hit.role {
                        Role::Import(import) => {
                            size_of::<Import>() + import.source.len() + import.remote.len()
                        }
                        Role::Namespace(qualifier) => size_of::<Qualifier>() + qualifier.name.len(),
                        _ => 0,
                    }
                })
                .sum::<usize>()
    }
}

#[derive(Default)]
pub(crate) struct Parsers {
    by_language: [Option<Parser>; 6],
}

impl Parsers {
    pub fn classify(
        &mut self,
        job: Syntax<'_, impl Iterator<Item = Range<usize>>>,
        stop: &impl Fn() -> bool,
    ) -> Result<Option<Matches>, PortError> {
        let Syntax {
            language,
            source,
            name,
            offsets,
        } = job;
        let mask = (language == Language::Svelte).then(|| Mask::new(source));
        let input = mask.as_ref().map_or(source, |m| &m.source);
        let parser = self.for_language(language)?;
        let mut progress = |_: &tree_sitter::ParseState| {
            if stop() {
                ControlFlow::Break(())
            } else {
                ControlFlow::Continue(())
            }
        };
        let tree = parser.parse_with_options(
            &mut |at, _| input.get(at..).unwrap_or_default(),
            None,
            Some(ParseOptions::new().progress_callback(&mut progress)),
        );
        let Some(tree) = tree else {
            parser.reset();
            return Ok(None);
        };
        let root = tree.root_node();
        let module = if language.shares_names_with(Language::TypeScript) {
            let mut module = web::module(root, input, name, |offset| {
                mask.as_ref()
                    .is_none_or(|mask| mask.modules.iter().any(|script| script.contains(&offset)))
            });
            module.is_esm |= language == Language::Svelte;
            module
        } else {
            Module::default()
        };
        let mut hits = Vec::new();
        let mut lines = Lines::new(
            source,
            name.len() + usize::from(language == Language::Svelte),
        );
        let mut definitions = 0;
        let mut truncated = false;
        let rust_names =
            (language == Language::Rust).then(|| native::rust_names(root, source, name));
        let mut rust_pattern_is_name =
            || rust_names.is_some_and(|(declared, uncertain)| declared || uncertain);
        for span in offsets {
            if stop() {
                return Ok(None);
            }
            let start = span.start;
            if source[span.clone()] != input[span.clone()] {
                continue;
            }
            let Some(node) = root
                .descendant_for_byte_range(start, span.end)
                .filter(|node| identifier(*node, input, span.clone()))
            else {
                continue;
            };
            let (mut role, space) = match language {
                Language::TypeScript | Language::Tsx | Language::JavaScript | Language::Svelte => {
                    web::classify(node, input, module.has_namespace_import)
                }
                Language::Rust => native::rust(node, source, &mut rust_pattern_is_name),
                Language::Swift => native::swift(node),
                Language::Luau => native::luau(node, input),
            };
            let store_reference = language == Language::Svelte && span.len() > name.len();
            if store_reference
                && matches!(role, Role::Definition(_) | Role::Use { qualified: false })
            {
                role = Role::Use { qualified: false };
            }
            if let Some(mask) = &mask
                && !mask.scripts.iter().any(|script| script.contains(&start))
            {
                role = match mask.directive_at(start) {
                    Some(Directive::Binding) => Role::Definition(Binding::Member),
                    Some(Directive::Property) => Role::Use { qualified: true },
                    None if mask.scoped_markup && !role.defines() => Role::Uncertain,
                    None => role,
                };
            }
            let defines = role.defines();
            if hits.len() > MAX_NAME_SITES && (!defines || definitions > MAX_NAME_SITES) {
                truncated = true;
                if definitions > MAX_NAME_SITES {
                    break;
                }
                continue;
            }
            definitions += usize::from(defines);
            let mut hit = lines.hit(node.start_position().row, span, space, role);
            if matches!(hit.role, Role::Use { qualified: false }) {
                hit.may_bind_top = native::allows_top(language, node);
            }
            hit.module_scope = mask
                .as_ref()
                .is_none_or(|mask| mask.modules.iter().any(|script| script.contains(&start)));
            hit.store_reference = store_reference;
            if language == Language::Rust {
                hit.local_owner = native::rust_local_owner(node);
            }
            hits.push(hit);
        }
        let mut matches = Matches {
            hits,
            module,
            truncated,
            bytes: 0,
            uncertain_bindings: rust_names.is_some_and(|(_, uncertain)| uncertain),
        };
        matches.bytes = matches.measure();
        Ok(Some(matches))
    }

    fn for_language(&mut self, language: Language) -> Result<&mut Parser, PortError> {
        let slot = &mut self.by_language[match language {
            Language::TypeScript | Language::Svelte => 0,
            Language::Tsx => 1,
            Language::JavaScript => 2,
            Language::Rust => 3,
            Language::Swift => 4,
            Language::Luau => 5,
        }];
        match slot {
            Some(parser) => Ok(parser),
            None => {
                let mut parser = Parser::new();
                parser
                    .set_language(&grammar(language))
                    .map_err(|error| PortError::InvalidData(error.to_string()))?;
                Ok(slot.insert(parser))
            }
        }
    }
}

pub(crate) struct Syntax<'a, I> {
    pub language: Language,
    pub source: &'a [u8],
    pub name: &'a str,
    pub offsets: I,
}

fn grammar(language: Language) -> tree_sitter::Language {
    match language {
        Language::TypeScript | Language::Svelte => {
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into()
        }
        Language::Tsx => tree_sitter_typescript::LANGUAGE_TSX.into(),
        Language::JavaScript => tree_sitter_javascript::LANGUAGE.into(),
        Language::Rust => tree_sitter_rust::LANGUAGE.into(),
        Language::Swift => tree_sitter_swift::LANGUAGE.into(),
        Language::Luau => tree_sitter_luau::LANGUAGE.into(),
    }
}

fn identifier(node: Node<'_>, source: &[u8], hit: Range<usize>) -> bool {
    if !(matches!(
        node.kind(),
        "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "private_property_identifier"
            | "shorthand_property_identifier"
            | "shorthand_property_identifier_pattern"
            | "shorthand_field_identifier"
            | "simple_identifier"
            | "statement_identifier"
            | "metavariable"
            | "name"
            | "label_name"
    ) || node.kind() == "type" && node.child_count() == 0)
    {
        return false;
    }
    let prefix = &source[node.start_byte()..hit.start];
    let suffix = &source[hit.end..node.end_byte()];
    matches!(
        (prefix, suffix),
        (b"" | b"#" | b"r#" | b"$", b"") | (b"`", b"`")
    )
}

struct Lines<'a> {
    source: &'a [u8],
    bounds: Range<usize>,
    window: Range<usize>,
    text: Option<Arc<str>>,
    name_width: usize,
}

impl<'a> Lines<'a> {
    fn new(source: &'a [u8], name_width: usize) -> Self {
        Self {
            source,
            bounds: 0..0,
            window: 0..0,
            text: None,
            name_width,
        }
    }

    fn hit(&mut self, row: usize, hit: Range<usize>, space: Space, role: Role) -> Hit {
        if !self.bounds.contains(&hit.start) {
            let start = memchr::memrchr(b'\n', &self.source[..hit.start]).map_or(0, |i| i + 1);
            let end = memchr::memchr(b'\n', &self.source[hit.end..])
                .map_or(self.source.len(), |i| i + hit.end);
            self.bounds = start..end;
            self.text = None;
        }
        let window = if self.bounds.len() <= LINE_WINDOW {
            self.bounds.clone()
        } else {
            const BLOCK: usize = LINE_WINDOW / 2;
            let block = self.bounds.start + (hit.start - self.bounds.start) / BLOCK * BLOCK;
            let mut start = block.saturating_sub(BLOCK / 2).max(self.bounds.start);
            let mut end = (block + BLOCK + BLOCK / 2 + self.name_width.saturating_sub(1))
                .min(self.bounds.end);
            while start > self.bounds.start && continuation(self.source[start]) {
                start -= 1;
            }
            while end < self.bounds.end && continuation(self.source[end]) {
                end += 1;
            }
            start..end
        };
        if window != self.window {
            self.window = window.clone();
            self.text = None;
        }
        let text = Arc::clone(self.text.get_or_insert_with(|| {
            Arc::from(String::from_utf8_lossy(&self.source[window.clone()]).as_ref())
        }));
        let start = String::from_utf8_lossy(&self.source[window.start..hit.start]).len() as u32;
        Hit {
            start: hit.start as u32,
            line: row as u32 + 1,
            column: (hit.start - self.bounds.start) as u32,
            may_bind_top: true,
            module_scope: true,
            store_reference: false,
            local_owner: 0,
            range: start..start + hit.len() as u32,
            text,
            space,
            role,
        }
    }
}

fn continuation(byte: u8) -> bool {
    byte & 0xC0 == 0x80
}

fn in_field(parent: Node<'_>, field: &str, node: Node<'_>) -> bool {
    parent.child_by_field_name(field).is_some_and(|child| {
        child.start_byte() <= node.start_byte() && child.end_byte() >= node.end_byte()
    })
}

fn local(scope: Node<'_>, from: usize) -> Binding {
    local_scope(scope, from, ScopeKind::Lexical)
}

fn local_scope(scope: Node<'_>, from: usize, kind: ScopeKind) -> Binding {
    Binding::Local {
        from: from as u32,
        to: scope.end_byte() as u32,
        gap: (0, 0),
        kind,
    }
}

fn text<'a>(node: Node<'_>, source: &'a [u8]) -> &'a str {
    node.utf8_text(source).unwrap_or_default()
}

fn used(qualified: bool, space: Space) -> (Role, Space) {
    (Role::Use { qualified }, space)
}

fn defined(binding: Binding, space: Space) -> (Role, Space) {
    (Role::Definition(binding), space)
}
