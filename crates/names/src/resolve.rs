use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::Ordering::Relaxed;

use reviu_core::domain::names::{Language, MAX_NAME_SITES, NameAsk, NameQuery, NameSite};
use reviu_core::domain::workspace::RepoPath;
use reviu_core::ports::{PortError, SourceTree};

use crate::search::{Located, Needle, ReadFor, Search, Worker, file_index};
use crate::syntax::{Binding, Export, Hit, Import, Matches, Qualifier, Role, ScopeKind, Space};

const MAX_MODULE_HOPS: usize = 6;
const MODULE_EXTENSIONS: &[&str] = &[
    "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "svelte",
];

pub(crate) struct File {
    index: usize,
    matches: Arc<Matches>,
}

impl File {
    pub fn inspect(
        search: &Search<'_>,
        tree: &dyn SourceTree,
        path: &RepoPath,
        needle: &Needle<'_>,
    ) -> Result<Option<Self>, PortError> {
        let Some(index) = file_index(tree, path.as_str()) else {
            return Ok(None);
        };
        Ok(search
            .inspect(tree, index, needle, ReadFor::Uses)?
            .map(|matches| Self { index, matches }))
    }

    pub fn origin(&self, query: &NameQuery) -> Option<Origin<'_>> {
        let hit = self
            .matches
            .hits
            .iter()
            .find(|hit| hit.line == query.line && hit.column == query.column)?;
        Some(Origin { file: self, hit })
    }

    fn locate(&self, path: &RepoPath, hit: &Hit) -> Located {
        Located::new(self.index, path, hit)
    }
}

pub(crate) struct Origin<'a> {
    file: &'a File,
    hit: &'a Hit,
}

impl Origin<'_> {
    pub fn ask(&self, ask: NameAsk) -> NameAsk {
        if self.hit.role.defines() {
            NameAsk::Uses
        } else {
            ask
        }
    }

    pub fn local(&self, path: &RepoPath, ask: NameAsk) -> Option<Vec<NameSite>> {
        if self.file.matches.truncated || self.file.matches.uncertain_bindings {
            return None;
        }
        let locals = locals(&self.file.matches);
        let declaration = match self.hit.role {
            Role::Definition(Binding::Local { .. }) => self.hit,
            Role::Use { qualified: false } => local_at(&locals, self.hit)?,
            _ => return None,
        };
        if locals
            .iter()
            .any(|other| local_conflicts(declaration, other))
            || ask == NameAsk::Uses
                && self.file.matches.hits.iter().any(|hit| {
                    matches!(hit.role, Role::Uncertain) && local_covers(declaration, hit)
                })
        {
            return None;
        }
        let mut sites = Vec::new();
        for hit in &self.file.matches.hits {
            if hit.start == declaration.start
                || ask == NameAsk::Uses
                    && matches!(hit.role, Role::Use { qualified: false })
                    && local_at(&locals, hit)
                        .is_some_and(|binding| binding.start == declaration.start)
            {
                sites.push(self.file.locate(path, hit).site);
                if sites.len() > MAX_NAME_SITES {
                    break;
                }
            }
        }
        Some(sites)
    }

    pub fn resolve(
        &self,
        search: &Search<'_>,
        tree: &dyn SourceTree,
        origin_tree: &dyn SourceTree,
        query: &NameQuery,
        target: Option<&File>,
    ) -> Result<Option<Exact>, PortError> {
        if self.file.matches.truncated || self.file.matches.uncertain_bindings {
            return Ok(None);
        }
        if let Role::Namespace(qualifier) = &self.hit.role {
            if self.hit.store_reference {
                return Ok(None);
            }
            let Some(source) = self.namespace_source(search, origin_tree, qualifier)? else {
                return Ok(None);
            };
            return self.imported(search, tree, &query.path, &source, &query.name);
        }
        if matches!(
            self.hit.role,
            Role::Use { qualified: true }
                | Role::Uncertain
                | Role::Definition(Binding::Member | Binding::Local { .. })
        ) {
            return Ok(None);
        }
        if let Some(import) = self.import() {
            return self.imported(search, tree, &query.path, &import.source, &import.remote);
        }
        if matches!(self.hit.role, Role::Import(_)) || !self.hit.may_bind_top {
            return Ok(None);
        }
        if matches!(self.hit.role, Role::Use { .. })
            && locals(&self.file.matches)
                .iter()
                .any(|local| local_covers(local, self.hit))
        {
            return Ok(None);
        }
        let Some(target) = target else {
            return Ok(None);
        };
        let Some(hit) = top(
            &target.matches,
            self.hit.space,
            false,
            self.hit.module_scope,
        ) else {
            return Ok(None);
        };
        let location = target.locate(&query.path, hit);
        let private = matches!(hit.role, Role::Definition(Binding::Top { exported: false }))
            && target.matches.module.is_esm
            && !target.matches.module.exported
            && !shared_with_instance(&query.path, hit)
            && !target.matches.hits.iter().any(|candidate| {
                candidate.module_scope == hit.module_scope
                    && hit.space.overlaps(candidate.space)
                    && matches!(candidate.role, Role::Uncertain)
            });
        if !private {
            return Ok(Some(Exact::Exported(location)));
        }
        let locals = locals(&target.matches);
        let uses = target
            .matches
            .hits
            .iter()
            .filter(|candidate| {
                candidate.start == hit.start
                    || (matches!(candidate.role, Role::Use { qualified: false })
                        && hit.module_scope == candidate.module_scope
                        && hit.space.overlaps(candidate.space)
                        && !locals.iter().any(|local| local_covers(local, candidate)))
            })
            .take(MAX_NAME_SITES + 1)
            .map(|hit| target.locate(&query.path, hit).site)
            .collect();
        Ok(Some(Exact::Private { location, uses }))
    }

    fn imported(
        &self,
        search: &Search<'_>,
        tree: &dyn SourceTree,
        path: &RepoPath,
        source: &str,
        name: &str,
    ) -> Result<Option<Exact>, PortError> {
        let Some(index) = relative(tree, path.as_str(), source) else {
            return Ok(None);
        };
        let halt = std::sync::atomic::AtomicBool::new(false);
        let mut reader = search.worker(tree, &halt);
        let mut modules = Modules {
            tree,
            seen: HashSet::new(),
        };
        Ok(modules
            .find(&mut reader, index, name, self.hit.space)?
            .map(Exact::Exported))
    }

    fn namespace_source(
        &self,
        search: &Search<'_>,
        tree: &dyn SourceTree,
        qualifier: &Qualifier,
    ) -> Result<Option<Box<str>>, PortError> {
        let Some(matches) = search.inspect(
            tree,
            self.file.index,
            &Needle::new(&qualifier.name),
            ReadFor::Uses,
        )?
        else {
            return Ok(None);
        };
        if matches.truncated
            || matches.hits.iter().any(|hit| {
                hit.module_scope == self.hit.module_scope
                    && (visible_at(hit, qualifier.offset, Space::Both)
                        || matches!(hit.role, Role::Definition(Binding::Top { .. })))
            })
            || !matches.hits.iter().any(|hit| {
                hit.start == qualifier.offset && matches!(hit.role, Role::Use { qualified: false })
            })
        {
            return Ok(None);
        }
        let mut imports = matches.hits.iter().filter_map(|hit| match &hit.role {
            Role::Import(import) if import.binds && hit.module_scope == self.hit.module_scope => {
                Some(import)
            }
            _ => None,
        });
        Ok(imports
            .next()
            .filter(|import| import.remote.as_ref() == "*" && imports.next().is_none())
            .map(|import| import.source.clone()))
    }

    fn import(&self) -> Option<&Import> {
        if self.hit.store_reference {
            return None;
        }
        if let Role::Import(import) = &self.hit.role {
            return (import.remote.as_ref() != "*").then_some(import);
        }
        if !matches!(self.hit.role, Role::Use { qualified: false })
            || locals(&self.file.matches)
                .iter()
                .any(|local| local_covers(local, self.hit))
        {
            return None;
        }
        let mut imports = self
            .file
            .matches
            .hits
            .iter()
            .filter_map(|hit| match &hit.role {
                Role::Import(import)
                    if import.binds && hit.module_scope == self.hit.module_scope =>
                {
                    Some(import.as_ref())
                }
                _ => None,
            });
        let import = imports.next()?;
        (imports.next().is_none()
            && import.remote.as_ref() != "*"
            && top(
                &self.file.matches,
                self.hit.space,
                false,
                self.hit.module_scope,
            )
            .is_none())
        .then_some(import)
    }
}

pub(crate) enum Exact {
    Exported(Located),
    Private {
        location: Located,
        uses: Vec<NameSite>,
    },
}

/// A component's instance script and markup see what its module script declares.
fn shared_with_instance(path: &RepoPath, hit: &Hit) -> bool {
    hit.module_scope && Language::of(path.as_str()) == Some(Language::Svelte)
}

fn top(matches: &Matches, space: Space, exported: bool, module_scope: bool) -> Option<&Hit> {
    if matches.truncated || matches.uncertain_bindings {
        return None;
    }
    let mut candidates = top_candidates(matches, space, exported, module_scope);
    let hit = candidates.next()?;
    candidates.next().is_none().then_some(hit)
}

fn top_candidates(
    matches: &Matches,
    space: Space,
    exported: bool,
    module_scope: bool,
) -> impl Iterator<Item = &Hit> {
    matches.hits.iter().filter(move |hit| {
        hit.module_scope == module_scope
            && hit.space.overlaps(space)
            && match hit.role {
                Role::Definition(Binding::Top { exported: public }) => {
                    !exported || public && !matches.module.default_only
                }
                _ => false,
            }
    })
}

fn locals(matches: &Matches) -> Vec<&Hit> {
    matches
        .hits
        .iter()
        .filter(|hit| matches!(hit.role, Role::Definition(Binding::Local { .. })))
        .collect()
}

fn local_covers(local: &Hit, at: &Hit) -> bool {
    local.module_scope == at.module_scope
        && (local.local_owner == 0 || local.local_owner == at.local_owner)
        && visible_at(local, at.start, at.space)
}

fn visible_at(local: &Hit, offset: u32, space: Space) -> bool {
    let Role::Definition(Binding::Local { from, to, gap, .. }) = local.role else {
        return false;
    };
    from <= offset
        && offset < to
        && !(gap.0..gap.1).contains(&offset)
        && local.space.overlaps(space)
}

fn local_at<'a>(locals: &[&'a Hit], at: &Hit) -> Option<&'a Hit> {
    let mut nearest = None;
    let mut rank = (u32::MAX, u32::MAX);
    for &candidate in locals
        .iter()
        .filter(|candidate| local_covers(candidate, at))
    {
        let Role::Definition(Binding::Local { from, to, .. }) = candidate.role else {
            continue;
        };
        let distance = (to - from, u32::MAX - from);
        if distance < rank {
            nearest = Some(candidate);
            rank = distance;
        } else if distance == rank {
            nearest = None;
        }
    }
    nearest.filter(|nearest| {
        !locals
            .iter()
            .any(|other| local_covers(other, at) && local_conflicts(nearest, other))
    })
}

fn local_conflicts(a: &Hit, b: &Hit) -> bool {
    if a.start == b.start || !a.space.overlaps(b.space) {
        return false;
    }
    let (
        Role::Definition(Binding::Local {
            from: a_from,
            to: a_to,
            gap: a_gap,
            kind: a_kind,
        }),
        Role::Definition(Binding::Local {
            from: b_from,
            to: b_to,
            gap: b_gap,
            kind: b_kind,
        }),
    ) = (&a.role, &b.role)
    else {
        return false;
    };
    if a_to != b_to || a.local_owner != b.local_owner {
        return false;
    }
    a_from == b_from && a_gap == b_gap
        || matches!(
            (a_kind, b_kind),
            (ScopeKind::Parameter, ScopeKind::BodyVar) | (ScopeKind::BodyVar, ScopeKind::Parameter)
        )
}

struct Modules<'a> {
    tree: &'a dyn SourceTree,
    seen: HashSet<(usize, String)>,
}

impl Modules<'_> {
    fn find(
        &mut self,
        reader: &mut Worker<'_>,
        index: usize,
        name: &str,
        space: Space,
    ) -> Result<Option<Located>, PortError> {
        if self.seen.len() >= MAX_MODULE_HOPS || !self.seen.insert((index, name.into())) {
            return Ok(None);
        }
        let path = &self.tree.files()[index].path;
        let Some(matches) = reader.read(index, &Needle::new(name), ReadFor::Module)? else {
            return Ok(None);
        };
        if matches.truncated {
            return Ok(None);
        }
        match &matches.module.explicit {
            Some(Export::Local(local)) => {
                let binding = if local.as_ref() == name {
                    Some(matches)
                } else {
                    reader.read(index, &Needle::new(local), ReadFor::Uses)?
                };
                if let Some(binding) = binding.filter(|binding| !binding.truncated) {
                    let mut declarations = top_candidates(&binding, space, false, true);
                    if let Some(hit) = declarations.next() {
                        return Ok(declarations
                            .next()
                            .is_none()
                            .then(|| Located::new(index, path, hit)));
                    }
                    let mut imports = binding.hits.iter().filter_map(|hit| match &hit.role {
                        Role::Import(import) if import.binds && hit.module_scope => {
                            Some(import.as_ref())
                        }
                        _ => None,
                    });
                    if let Some(import) = imports.next()
                        && imports.next().is_none()
                    {
                        return self.follow(reader, path, &import.source, &import.remote, space);
                    }
                }
                Ok(None)
            }
            Some(Export::Relative { source, remote }) => {
                self.follow(reader, path, source, remote, space)
            }
            Some(Export::Ambiguous) => Ok(None),
            None => {
                let mut declarations = top_candidates(&matches, space, true, true);
                if let Some(hit) = declarations.next() {
                    return Ok(declarations
                        .next()
                        .is_none()
                        .then(|| Located::new(index, path, hit)));
                }
                match matches.module.stars.as_slice() {
                    [source] if name != "default" => self.follow(reader, path, source, name, space),
                    _ => Ok(None),
                }
            }
        }
    }

    fn follow(
        &mut self,
        reader: &mut Worker<'_>,
        path: &RepoPath,
        source: &str,
        remote: &str,
        space: Space,
    ) -> Result<Option<Located>, PortError> {
        let Some(index) = relative(self.tree, path.as_str(), source) else {
            return Ok(None);
        };
        self.find(reader, index, remote, space)
    }
}

fn relative(tree: &dyn SourceTree, from: &str, specifier: &str) -> Option<usize> {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return None;
    }
    let mut parts = from
        .rsplit_once('/')
        .map_or("", |(directory, _)| directory)
        .split('/')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>();
    for part in specifier.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            _ => parts.push(part),
        }
    }
    let path = parts.join("/");
    let mut matches = Vec::new();
    let mut include = |candidate: &str| {
        if let Some(index) = file_index(tree, candidate) {
            matches.push(index);
        }
    };
    if let Some(language) = Language::of(&path) {
        if !language.shares_names_with(Language::TypeScript) {
            return None;
        }
        include(&path);
        if let Some((base, extension)) = path.rsplit_once('.') {
            for replacement in match extension {
                "js" | "jsx" => &["ts", "tsx"][..],
                "mjs" => &["mts"],
                "cjs" => &["cts"],
                _ => &[],
            } {
                include(&format!("{base}.{replacement}"));
            }
        }
    } else {
        for extension in MODULE_EXTENSIONS {
            include(&format!("{path}.{extension}"));
            include(&format!("{path}/index.{extension}"));
        }
    }
    match matches.as_slice() {
        [index] => Some(*index),
        _ => None,
    }
}

pub(crate) fn stopped(search: &Search<'_>) -> bool {
    search.stop.load(Relaxed)
}
