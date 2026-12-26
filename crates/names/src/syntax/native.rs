use reviu_core::domain::names::Language;
use tree_sitter::Node;

use super::{Binding, Role, ScopeKind, Space, defined, in_field, local, text, used};

pub(super) fn allows_top(language: Language, node: Node<'_>) -> bool {
    match language {
        Language::Rust => ancestor(node, "mod_item").is_none(),
        Language::Swift => !has_ancestor(node, &["class_body", "enum_class_body", "protocol_body"]),
        _ => true,
    }
}

pub(super) fn rust(
    node: Node<'_>,
    source: &[u8],
    pattern_is_name: &mut impl FnMut() -> bool,
) -> (Role, Space) {
    let space = if node.kind() == "type_identifier" {
        Space::Type
    } else {
        Space::Value
    };
    if let Some((binding, space)) = rust_binding(node, space, source, pattern_is_name) {
        return defined(binding, space);
    }
    let qualified = ancestor(node, "use_declaration").is_some()
        || node.parent().is_some_and(|parent| match parent.kind() {
            "scoped_identifier" | "scoped_type_identifier" => in_field(parent, "name", node),
            "field_expression" | "field_initializer" => in_field(parent, "field", node),
            "token_tree" | "token_tree_pattern" | "attribute" | "label" | "lifetime" => true,
            _ => false,
        });
    used(qualified, space)
}

fn rust_binding(
    node: Node<'_>,
    space: Space,
    source: &[u8],
    pattern_is_name: &mut impl FnMut() -> bool,
) -> Option<(Binding, Space)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let kind = parent.kind();
        let named = || in_field(parent, "name", child);
        let pattern = || in_field(parent, "pattern", child);
        let binding = match kind {
            "function_item"
            | "function_signature_item"
            | "const_item"
            | "static_item"
            | "macro_definition"
                if named() =>
            {
                (rust_item(parent), Space::Value)
            }
            "struct_item" | "enum_item" | "union_item" | "mod_item" if named() => {
                (rust_item(parent), Space::Both)
            }
            "trait_item" | "type_item" | "associated_type" if named() => {
                (rust_item(parent), Space::Type)
            }
            "enum_variant" | "field_declaration" if named() => (Binding::Member, Space::Both),
            "type_parameter" | "const_parameter" if named() => {
                let scope = parent.parent()?.parent()?;
                (local(scope, scope.start_byte()), space)
            }
            "let_declaration" if pattern() => {
                (local(parent.parent()?, parent.end_byte()), Space::Value)
            }
            "parameter" if pattern() => {
                let scope = parent.parent()?.parent()?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "closure_parameters" => {
                let scope = parent.parent()?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "for_expression" if pattern() => {
                let body = parent.child_by_field_name("body")?;
                (local(body, body.start_byte()), Space::Value)
            }
            "let_condition" if pattern() => {
                let mut condition = parent.parent()?;
                while matches!(
                    condition.kind(),
                    "let_chain" | "binary_expression" | "parenthesized_expression"
                ) {
                    condition = condition.parent()?;
                }
                let body = match condition.kind() {
                    "if_expression" => condition.child_by_field_name("consequence"),
                    "while_expression" => condition.child_by_field_name("body"),
                    _ => None,
                }?;
                (local(body, parent.end_byte()), Space::Value)
            }
            "match_arm" if pattern() => (local(parent, parent.start_byte()), Space::Value),
            "use_as_clause" if in_field(parent, "alias", child) => (Binding::Member, Space::Both),
            "field_pattern" if pattern() || child.kind() == "shorthand_field_identifier" => {
                child = parent;
                continue;
            }
            "tuple_struct_pattern" | "struct_pattern" if !in_field(parent, "type", child) => {
                child = parent;
                continue;
            }
            "match_pattern" if !in_field(parent, "condition", child) => {
                child = parent;
                continue;
            }
            "tuple_pattern" | "mut_pattern" | "ref_pattern" | "slice_pattern"
            | "reference_pattern" | "captured_pattern" | "or_pattern" => {
                child = parent;
                continue;
            }
            _ => return None,
        };
        if matches!(
            kind,
            "let_declaration"
                | "parameter"
                | "closure_parameters"
                | "for_expression"
                | "let_condition"
                | "match_arm"
        ) && node.kind() == "identifier"
            && !matches!(
                child.kind(),
                "mut_pattern" | "ref_pattern" | "captured_pattern"
            )
            && named_child(parent, "mutable_specifier").is_none()
            && (!text(node, source)
                .trim_start_matches("r#")
                .chars()
                .next()
                .is_some_and(char::is_lowercase)
                || pattern_is_name())
        {
            return None;
        }
        return Some(binding);
    }
    None
}

pub(super) fn rust_names(root: Node<'_>, source: &[u8], name: &str) -> (bool, bool) {
    let mut declared = false;
    let mut uncertain = false;
    let mut cursor = root.walk();
    loop {
        let node = cursor.node();
        if matches!(
            node.kind(),
            "const_item" | "static_item" | "struct_item" | "enum_variant" | "use_as_clause"
        ) {
            let field = if node.kind() == "use_as_clause" {
                "alias"
            } else {
                "name"
            };
            if node
                .child_by_field_name(field)
                .is_some_and(|node| text(node, source).trim_start_matches("r#") == name)
            {
                declared = true;
            }
        }
        uncertain |= match node.kind() {
            "use_wildcard" => true,
            "identifier" | "self" if text(node, source).trim_start_matches("r#") == name => {
                ancestor(node, "use_declaration").is_some()
            }
            "macro_invocation" => node.parent().is_some_and(|parent| {
                matches!(
                    parent.kind(),
                    "source_file" | "declaration_list" | "block" | "expression_statement"
                )
            }),
            _ => false,
        };
        if !matches!(
            node.kind(),
            "token_tree"
                | "token_tree_pattern"
                | "attribute"
                | "macro_definition"
                | "line_comment"
                | "block_comment"
        ) && cursor.goto_first_child()
        {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                // A lowercase constant or unit struct looks like a binding in a pattern.
                let ambiguous = declared && name.starts_with(char::is_lowercase);
                return (declared, uncertain || ambiguous);
            }
        }
    }
}

pub(super) fn rust_local_owner(node: Node<'_>) -> u32 {
    if node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "function_item"
                | "const_item"
                | "static_item"
                | "struct_item"
                | "enum_item"
                | "type_item"
        ) && in_field(parent, "name", node)
    }) {
        return 0;
    }
    ancestor(node, "function_item").map_or(0, |owner| owner.start_byte() as u32 + 1)
}

fn rust_item(node: Node<'_>) -> Binding {
    let Some(parent) = node.parent() else {
        return Binding::Member;
    };
    match parent.kind() {
        "source_file" => Binding::Top { exported: true },
        "block" => local(parent, parent.start_byte()),
        _ => Binding::Member,
    }
}

pub(super) fn swift(node: Node<'_>) -> (Role, Space) {
    let space = if node.kind() == "type_identifier" {
        Space::Type
    } else {
        Space::Value
    };
    if let Some((binding, space)) = swift_binding(node, space) {
        return defined(binding, space);
    }
    let qualified = node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "navigation_suffix" | "value_argument_label" | "import_declaration"
        ) || parent.kind() == "user_type" && parent.named_child(0) != Some(node)
    });
    if !qualified && swift_unproven_scope(node) {
        return (Role::Uncertain, space);
    }
    used(qualified, space)
}

fn swift_binding(node: Node<'_>, space: Space) -> Option<(Binding, Space)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let kind = parent.kind();
        let named = || in_field(parent, "name", child);
        let binding = match kind {
            "function_declaration" | "protocol_function_declaration" if named() => {
                (swift_item(parent, None), Space::Value)
            }
            "class_declaration"
                if named()
                    && parent
                        .child_by_field_name("declaration_kind")
                        .is_some_and(|kind| kind.kind() != "extension") =>
            {
                (swift_item(parent, None), Space::Both)
            }
            "protocol_declaration" | "typealias_declaration" | "associatedtype_declaration"
                if named() =>
            {
                (swift_item(parent, None), Space::Type)
            }
            "property_declaration" | "protocol_property_declaration" if named() => (
                swift_item(parent, Some(swift_property_end(child))),
                Space::Value,
            ),
            "parameter" if named() => {
                let scope = parent.parent()?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "lambda_parameter" if named() => {
                let scope = ancestor(parent, "lambda_literal")?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "for_statement" if in_field(parent, "item", child) => {
                let scope = named_child(parent, "statements")?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "if_statement" | "while_statement" | "guard_statement"
                if swift_condition_binds(parent, child, node) =>
            {
                (swift_condition_scope(parent, child)?, Space::Value)
            }
            "switch_entry" if child.kind() == "switch_pattern" && swift_case_binds(child, node) => {
                let binding = if swift_multi_case(parent) {
                    Binding::Member
                } else {
                    local(parent, child.end_byte())
                };
                (binding, Space::Value)
            }
            "enum_entry" if named() => (Binding::Member, Space::Both),
            "type_parameter" if named() || child.kind() == "type_identifier" => {
                let scope = parent.parent()?.parent()?;
                (local(scope, scope.start_byte()), space)
            }
            "pattern" | "user_type" | "switch_pattern" => {
                child = parent;
                continue;
            }
            _ => return None,
        };
        return Some(binding);
    }
    None
}

fn swift_condition_binds(parent: Node<'_>, child: Node<'_>, node: Node<'_>) -> bool {
    let mut cursor = parent.walk();
    if parent
        .children_by_field_name("bound_identifier", &mut cursor)
        .any(|binding| binding == child)
    {
        return true;
    }
    if child.kind() != "pattern" || !swift_bare_pattern(node) {
        return false;
    }
    let mut before = child.prev_sibling();
    while let Some(previous) = before {
        match previous.kind() {
            "value_binding_pattern" => return true,
            "=" | "&&" | "||" => return false,
            _ => before = previous.prev_sibling(),
        }
    }
    false
}

fn swift_bare_pattern(node: Node<'_>) -> bool {
    node.kind() == "simple_identifier"
        && node.parent().is_some_and(|pattern| {
            pattern.kind() == "pattern"
                && (pattern.child_by_field_name("bound_identifier") == Some(node)
                    || pattern.child_count() == 1 && pattern.named_child(0) == Some(node))
        })
}

fn swift_case_binds(pattern: Node<'_>, node: Node<'_>) -> bool {
    if !swift_bare_pattern(node) {
        return false;
    }
    let mut parent = node.parent();
    while let Some(node) = parent {
        if node == pattern {
            break;
        }
        if named_child(node, "value_binding_pattern").is_some() {
            return true;
        }
        parent = node.parent();
    }
    false
}

fn swift_condition_scope(statement: Node<'_>, binding: Node<'_>) -> Option<Binding> {
    let mut cursor = statement.walk();
    let mut depth = 0usize;
    let mut from = binding.end_byte();
    for child in statement.children(&mut cursor) {
        match child.kind() {
            "(" | "[" => depth += 1,
            ")" | "]" => depth = depth.saturating_sub(1),
            "," | "else" | "{" if depth == 0 && child.start_byte() >= binding.end_byte() => {
                from = child.start_byte();
                break;
            }
            _ if child.start_byte() >= binding.end_byte() => from = child.end_byte(),
            _ => {}
        }
    }
    if statement.kind() == "guard_statement" {
        let boundary = named_child(statement, "else")?.start_byte();
        let Binding::Local { from, to, .. } = local(statement.parent()?, from) else {
            return None;
        };
        return Some(Binding::Local {
            from,
            to,
            gap: (boundary as u32, statement.end_byte() as u32),
            kind: ScopeKind::Lexical,
        });
    }
    Some(local(named_child(statement, "statements")?, from))
}

fn swift_unproven_scope(node: Node<'_>) -> bool {
    let mut parent = node.parent();
    while let Some(scope) = parent {
        if scope.kind() == "lambda_literal" && scope.child_by_field_name("captures").is_some()
            || scope.kind() == "switch_entry" && swift_multi_case(scope)
            || matches!(
                scope.kind(),
                "class_body" | "enum_class_body" | "protocol_body"
            ) && ancestor(scope, "statements").is_some()
        {
            return true;
        }
        parent = scope.parent();
    }
    false
}

fn swift_multi_case(entry: Node<'_>) -> bool {
    let mut cursor = entry.walk();
    entry
        .named_children(&mut cursor)
        .filter(|child| child.kind() == "switch_pattern")
        .nth(1)
        .is_some()
}

fn swift_property_end(pattern: Node<'_>) -> usize {
    let mut next = pattern.next_sibling();
    while let Some(child) = next {
        if child.kind() == "," {
            return child.start_byte();
        }
        next = child.next_sibling();
    }
    pattern
        .parent()
        .map_or(pattern.end_byte(), |declaration| declaration.end_byte())
}

fn swift_item(node: Node<'_>, visible_from: Option<usize>) -> Binding {
    let Some(parent) = node.parent() else {
        return Binding::Member;
    };
    match parent.kind() {
        "source_file" => Binding::Top { exported: true },
        "statements" => local(parent, visible_from.unwrap_or_else(|| parent.start_byte())),
        _ => Binding::Member,
    }
}

pub(super) fn luau(node: Node<'_>, source: &[u8]) -> (Role, Space) {
    let space = if matches!(node.kind(), "type" | "type_identifier") {
        Space::Type
    } else {
        Space::Value
    };
    if let Some((binding, space)) = luau_binding(node, source, space) {
        return defined(binding, space);
    }
    let qualified = node.parent().is_some_and(|parent| {
        matches!(
            parent.kind(),
            "dot_index_expression" | "method_index_expression"
        ) && !in_field(parent, "table", node)
    });
    used(qualified, space)
}

fn luau_binding(node: Node<'_>, source: &[u8], space: Space) -> Option<(Binding, Space)> {
    let mut child = node;
    while let Some(parent) = child.parent() {
        let kind = parent.kind();
        let named = || in_field(parent, "name", child);
        let binding = match kind {
            "function_declaration" if named() => {
                if child != node {
                    (Binding::Member, Space::Value)
                } else if text(parent, source).starts_with("local") {
                    (
                        local(luau_scope(parent)?, parent.start_byte()),
                        Space::Value,
                    )
                } else if parent.parent()?.kind() == "chunk" {
                    (Binding::Top { exported: true }, Space::Value)
                } else {
                    (Binding::Member, Space::Value)
                }
            }
            "variable_list" if child == node => (luau_variable(parent)?, space),
            "variable_list" => {
                let assignment = parent.parent()?;
                if assignment.kind() != "assignment_statement"
                    || !assigned_function(parent, child, assignment)
                {
                    return None;
                }
                (Binding::Member, Space::Value)
            }
            "parameter" if child.kind() == "identifier" => {
                let scope = parent.parent()?.parent()?;
                (local(scope, scope.start_byte()), Space::Value)
            }
            "for_numeric_clause" if named() => (luau_loop(parent)?, Space::Value),
            "type_definition" if named() => {
                let exported = text(parent, source).starts_with("export");
                let scope = parent.parent()?;
                (
                    if scope.kind() == "chunk" {
                        Binding::Top { exported }
                    } else {
                        local(scope, scope.start_byte())
                    },
                    Space::Type,
                )
            }
            "field" if named() => (Binding::Member, Space::Value),
            "field_type" if parent.named_child(0) == Some(child) => (Binding::Member, Space::Type),
            "dot_index_expression" if in_field(parent, "field", child) => {
                child = parent;
                continue;
            }
            "method_index_expression" if in_field(parent, "method", child) => {
                child = parent;
                continue;
            }
            _ => return None,
        };
        return Some(binding);
    }
    None
}

fn luau_variable(list: Node<'_>) -> Option<Binding> {
    let parent = list.parent()?;
    let declaration = if parent.kind() == "assignment_statement" {
        parent.parent()?
    } else {
        parent
    };
    match declaration.kind() {
        "variable_declaration" => Some(local(luau_scope(declaration)?, declaration.end_byte())),
        "for_generic_clause" => luau_loop(declaration),
        _ => None,
    }
}

fn luau_scope(declaration: Node<'_>) -> Option<Node<'_>> {
    let scope = declaration.parent()?;
    if let Some(repeat) = scope
        .parent()
        .filter(|parent| parent.kind() == "repeat_statement")
    {
        return Some(repeat);
    }
    Some(scope)
}

fn luau_loop(clause: Node<'_>) -> Option<Binding> {
    let scope = clause.parent()?.child_by_field_name("body")?;
    Some(local(scope, scope.start_byte()))
}

fn assigned_function(list: Node<'_>, child: Node<'_>, assignment: Node<'_>) -> bool {
    let mut cursor = list.walk();
    list.named_children(&mut cursor)
        .position(|n| n == child)
        .is_some_and(|index| {
            named_child(assignment, "expression_list")
                .and_then(|expressions| expressions.named_child(index as u32))
                .is_some_and(|expression| expression.kind() == "function_definition")
        })
}

fn named_child<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).find(|n| n.kind() == kind)
}

fn has_ancestor(node: Node<'_>, kinds: &[&str]) -> bool {
    let mut parent = node.parent();
    while let Some(node) = parent {
        if kinds.contains(&node.kind()) {
            return true;
        }
        parent = node.parent();
    }
    false
}

fn ancestor<'a>(node: Node<'a>, kind: &str) -> Option<Node<'a>> {
    let mut parent = node.parent();
    while let Some(node) = parent {
        if node.kind() == kind {
            return Some(node);
        }
        parent = node.parent();
    }
    None
}
