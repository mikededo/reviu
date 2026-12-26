use tree_sitter::Node;

use super::{
    Binding, Export, Import, Module, Qualifier, Role, ScopeKind, Space, defined, in_field, local,
    local_scope, text, used,
};

pub(super) fn classify(node: Node<'_>, source: &[u8], has_namespace_import: bool) -> (Role, Space) {
    let Some(parent) = node.parent() else {
        return used(false, Space::Value);
    };
    if let Some(import) = imported(node, parent, source) {
        return (Role::Import(Box::new(import)), Space::Both);
    }
    let space = if node.kind() == "type_identifier" {
        Space::Type
    } else {
        Space::Value
    };
    if let Some((binding, space)) = binding(node, space, source) {
        return defined(binding, space);
    }
    let qualified = matches!(
        node.kind(),
        "property_identifier" | "private_property_identifier" | "statement_identifier"
    ) || matches!(
        parent.kind(),
        "nested_type_identifier" | "nested_identifier"
    ) && (in_field(parent, "name", node)
        || in_field(parent, "property", node))
        || matches!(
            parent.kind(),
            "jsx_opening_element" | "jsx_closing_element" | "jsx_self_closing_element"
        ) && text(node, source)
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_lowercase);
    if (!qualified || has_namespace_import) && unproven_scope(node) {
        return (Role::Uncertain, space);
    }
    if qualified
        && has_namespace_import
        && let Some(base) = namespace_base(node, parent)
    {
        return (
            Role::Namespace(Box::new(Qualifier {
                name: text(base, source).into(),
                offset: base.start_byte() as u32,
            })),
            space,
        );
    }
    used(qualified, space)
}

fn unproven_scope(node: Node<'_>) -> bool {
    let mut child = node;
    while let Some(parent) = child.parent() {
        match parent.kind() {
            "with_statement" if in_field(parent, "body", child) => return true,
            "conditional_type" if node.kind() == "type_identifier" => return true,
            "enum_body" | "internal_module" | "module" => return true,
            _ => child = parent,
        }
    }
    false
}

fn namespace_base<'a>(node: Node<'a>, parent: Node<'a>) -> Option<Node<'a>> {
    match parent.kind() {
        "member_expression" | "nested_identifier" if in_field(parent, "property", node) => {
            parent.child_by_field_name("object")
        }
        "nested_type_identifier" if in_field(parent, "name", node) => {
            parent.child_by_field_name("module")
        }
        _ => None,
    }
    .filter(|base| base.kind() == "identifier")
}

fn binding(node: Node<'_>, space: Space, source: &[u8]) -> Option<(Binding, Space)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let kind = parent.kind();
        let named = || in_field(parent, "name", child);
        let binding = match kind {
            "array_pattern" | "object_pattern" | "rest_pattern" => {
                child = parent;
                continue;
            }
            "assignment_pattern" | "object_assignment_pattern"
                if in_field(parent, "left", child) =>
            {
                child = parent;
                continue;
            }
            "pair_pattern" if in_field(parent, "value", child) => {
                child = parent;
                continue;
            }
            "variable_declarator" if named() => {
                let declaration = parent.parent()?;
                let function_scoped = declaration.kind() == "variable_declaration";
                (owner(declaration, function_scoped), space)
            }
            "required_parameter" | "optional_parameter"
                if named() || in_field(parent, "pattern", child) =>
            {
                (parameter_scope(parent)?, space)
            }
            "formal_parameters" => (parameter_scope(parent)?, space),
            "arrow_function" | "catch_clause" if in_field(parent, "parameter", child) => (
                local_scope(parent, child.start_byte(), ScopeKind::Parameter),
                space,
            ),
            "for_in_statement"
                if in_field(parent, "left", child)
                    && parent.child_by_field_name("kind").is_some() =>
            {
                let scope = if parent
                    .child_by_field_name("kind")
                    .is_some_and(|kind| text(kind, source) == "var")
                {
                    owner(parent, true)
                } else {
                    local(parent, parent.start_byte())
                };
                (scope, space)
            }
            "function_declaration" | "generator_function_declaration" | "function_signature"
                if named() =>
            {
                (owner(parent, false), Space::Value)
            }
            "function_expression" | "generator_function" if named() => {
                (local(parent, parent.start_byte()), Space::Value)
            }
            "class_declaration"
            | "abstract_class_declaration"
            | "enum_declaration"
            | "internal_module"
            | "module"
                if named() =>
            {
                (owner(parent, false), Space::Both)
            }
            "class" if named() => (local(parent, parent.start_byte()), Space::Both),
            "interface_declaration" | "type_alias_declaration" if named() => {
                (owner(parent, false), Space::Type)
            }
            "type_parameter" if named() => {
                let scope = parent.parent()?.parent()?;
                (local(scope, scope.start_byte()), Space::Type)
            }
            "index_signature" | "mapped_type_clause" if named() => {
                let scope = if kind == "mapped_type_clause" {
                    parent.parent()?
                } else {
                    parent
                };
                (local(scope, scope.start_byte()), space)
            }
            "method_definition"
            | "method_signature"
            | "abstract_method_signature"
            | "public_field_definition"
            | "property_signature"
            | "enum_assignment"
            | "enum_body"
                if named() =>
            {
                (Binding::Member, Space::Both)
            }
            "field_definition" if in_field(parent, "property", child) => {
                (Binding::Member, Space::Both)
            }
            "pair" if in_field(parent, "key", child) && declares_member(parent, source) => {
                (Binding::Member, Space::Value)
            }
            "export_specifier" if in_field(parent, "alias", child) => {
                (Binding::Member, Space::Both)
            }
            "export_specifier" if named() => {
                let statement = parent.parent()?.parent()?;
                if statement.child_by_field_name("source").is_some()
                    && parent.child_by_field_name("alias").is_none()
                {
                    (Binding::Member, Space::Both)
                } else {
                    return None;
                }
            }
            "namespace_export" => (Binding::Member, Space::Both),
            _ => return None,
        };
        return Some(binding);
    }
    None
}

/// A key declares a member when it holds a function or belongs to an object a
/// module names; in any other literal it only fills one declared elsewhere.
fn declares_member(pair: Node<'_>, source: &[u8]) -> bool {
    let callable = || {
        pair.child_by_field_name("value").is_some_and(|value| {
            matches!(
                value.kind(),
                "arrow_function" | "function_expression" | "generator_function" | "class"
            )
        })
    };
    let mut node = pair;
    while let Some(parent) = node.parent() {
        match parent.kind() {
            "object"
            | "pair"
            | "as_expression"
            | "satisfies_expression"
            | "parenthesized_expression" => node = parent,
            "arguments"
                if let Some(call) = parent.parent()
                    && call.kind() == "call_expression"
                    && freezes_object(call, source) =>
            {
                node = call
            }
            "arguments" | "call_expression" => return false,
            "variable_declarator" => {
                return matches!(owner(parent, false), Binding::Top { .. }) || callable();
            }
            "export_statement" => return true,
            _ => return callable(),
        }
    }
    callable()
}

fn freezes_object(call: Node<'_>, source: &[u8]) -> bool {
    let Some(function) = call.child_by_field_name("function") else {
        return false;
    };
    function.kind() == "member_expression"
        && function
            .child_by_field_name("object")
            .is_some_and(|node| node.kind() == "identifier" && text(node, source) == "Object")
        && function
            .child_by_field_name("property")
            .is_some_and(|node| {
                node.kind() == "property_identifier" && text(node, source) == "freeze"
            })
}

fn parameter_scope(node: Node<'_>) -> Option<Binding> {
    let parent = node.parent()?;
    let (scope, parameters) = if parent.kind() == "formal_parameters" {
        (parent.parent()?, parent)
    } else {
        (parent, node)
    };
    Some(local_scope(
        scope,
        parameters.start_byte(),
        ScopeKind::Parameter,
    ))
}

fn owner(node: Node<'_>, function_scoped: bool) -> Binding {
    let mut parent = node.parent();
    let mut exported = false;
    while let Some(scope) = parent {
        match scope.kind() {
            "export_statement" => exported = true,
            "program" => return Binding::Top { exported },
            "for_statement" | "for_in_statement" | "switch_body" | "statement_block"
                if !function_scoped =>
            {
                return local(scope, scope.start_byte());
            }
            "function_declaration"
            | "function_expression"
            | "generator_function_declaration"
            | "generator_function"
            | "method_definition"
            | "arrow_function"
            | "class_static_block"
            | "internal_module"
            | "module" => {
                let from = scope
                    .child_by_field_name("body")
                    .map_or(scope.start_byte(), |body| body.start_byte());
                return local_scope(
                    scope,
                    from,
                    if function_scoped {
                        ScopeKind::BodyVar
                    } else {
                        ScopeKind::Lexical
                    },
                );
            }
            _ => {}
        }
        parent = scope.parent();
    }
    Binding::Member
}

fn imported(node: Node<'_>, parent: Node<'_>, source: &[u8]) -> Option<Import> {
    let (remote, binds) = match parent.kind() {
        "import_clause" => ("default", true),
        "namespace_import" => ("*", true),
        "import_specifier" => {
            let imported = parent.child_by_field_name("name")?;
            let local = parent.child_by_field_name("alias").unwrap_or(imported);
            (text(imported, source), local == node)
        }
        _ => return None,
    };
    let mut statement = parent;
    while statement.kind() != "import_statement" {
        statement = statement.parent()?;
    }
    Some(Import {
        remote: remote.into(),
        source: specifier(statement, source).unwrap_or_default().into(),
        binds,
    })
}

pub(super) fn module(
    root: Node<'_>,
    source: &[u8],
    name: &str,
    module_scope: impl Fn(usize) -> bool,
) -> Module {
    let mut module = Module::default();
    let mut cursor = root.walk();
    for statement in root.named_children(&mut cursor) {
        match statement.kind() {
            "import_statement" => {
                module.is_esm = true;
                module.has_namespace_import |= contains_namespace_import(statement);
            }
            "export_statement" => {
                module.is_esm = true;
                if module_scope(statement.start_byte()) {
                    exports(&mut module, statement, source, name);
                }
            }
            _ => {}
        }
    }
    module
}

fn contains_namespace_import(statement: Node<'_>) -> bool {
    let mut cursor = statement.walk();
    let Some(clause) = statement
        .named_children(&mut cursor)
        .find(|node| node.kind() == "import_clause")
    else {
        return false;
    };
    let mut cursor = clause.walk();
    clause
        .named_children(&mut cursor)
        .any(|node| node.kind() == "namespace_import")
}

fn exports(module: &mut Module, statement: Node<'_>, source: &[u8], name: &str) {
    module.is_esm = true;
    let mut cursor = statement.walk();
    let specifier = specifier(statement, source);
    let mut direct_default = false;
    for node in statement.children(&mut cursor) {
        match node.kind() {
            "default" => direct_default = true,
            "*" => {
                if let Some(source) = specifier {
                    module.stars.push(source.into());
                }
            }
            "export_clause" => {
                let mut entries = node.walk();
                for entry in node
                    .named_children(&mut entries)
                    .filter(|n| n.kind() == "export_specifier")
                {
                    let Some(local) = entry.child_by_field_name("name").map(|n| text(n, source))
                    else {
                        continue;
                    };
                    let remote = entry
                        .child_by_field_name("alias")
                        .map_or(local, |n| text(n, source));
                    module.exported |= specifier.is_none() && name == local;
                    if name == remote {
                        let export = specifier.map_or_else(
                            || Export::Local(local.into()),
                            |source| Export::Relative {
                                source: source.into(),
                                remote: local.into(),
                            },
                        );
                        set_export(module, export);
                    }
                }
            }
            _ => {}
        }
    }
    if direct_default {
        let target = statement
            .child_by_field_name("declaration")
            .and_then(|n| n.child_by_field_name("name"))
            .or_else(|| {
                statement
                    .child_by_field_name("value")
                    .filter(|n| n.kind() == "identifier")
            });
        if let Some(local) = target.map(|n| text(n, source)) {
            module.exported |= name == local;
            module.default_only |= name == local;
            if name == "default" {
                set_export(module, Export::Local(local.into()));
            }
        }
    }
}

fn set_export(module: &mut Module, export: Export) {
    module.explicit = Some(if module.explicit.is_none() {
        export
    } else {
        Export::Ambiguous
    });
}

fn specifier<'a>(statement: Node<'_>, source: &'a [u8]) -> Option<&'a str> {
    let raw = text(statement.child_by_field_name("source")?, source);
    let quote = raw.get(..1)?;
    let value = raw.strip_prefix(quote)?.strip_suffix(quote)?;
    (!value.contains('\\')).then_some(value)
}
