use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reviu_core::app::state::{AppState, Msg, Route};
use reviu_core::app::view::{self, DiffTarget};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{CommitId, RepoPath};
use zgx_script::Value;

use super::Desktop;
use crate::model;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

pub(super) fn new_id() -> String {
    let counter = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos() as u64);
    let mut bytes = [0u8; 24];
    bytes[..8].copy_from_slice(&nanos.to_le_bytes());
    bytes[8..16].copy_from_slice(&u64::from(std::process::id()).to_le_bytes());
    bytes[16..24].copy_from_slice(&counter.to_le_bytes());
    format!("draft-{:016x}", reviu_core::domain::diff::fnv1a_64(&bytes))
}

pub(super) fn target(desktop: &Desktop, arg: Value) -> Value {
    let Some((row, side)) = parse_target_arg(&arg) else {
        return Value::Nil;
    };
    let state = desktop.state.borrow();
    let workspace_key = model::workspace_key(&state);
    if workspace_key.is_empty() {
        return Value::Nil;
    }
    let target = match arg.field("origin") {
        Some(origin) => as_index(origin)
            .and_then(|index| index.checked_sub(1))
            .and_then(|index| view::range_target(&state, index, row, side)),
        None => view::diff_target(&state, row, side),
    };
    target.map_or(Value::Nil, |target| target_value(target, &workspace_key))
}

fn parse_target_arg(arg: &Value) -> Option<(usize, Side)> {
    let row = as_index(arg.field("row")?)?;
    let row = row.checked_sub(1)?;
    let side = parse_side(as_text(arg.field("side")?)?)?;
    Some((row, side))
}

fn target_value(target: DiffTarget, workspace_key: &str) -> Value {
    Value::record([
        ("workspace_key", Value::from(workspace_key)),
        ("workspace", Value::from(target.workspace.as_str())),
        ("base", Value::from(target.base.as_str())),
        ("head", Value::from(target.head.as_str())),
        ("path", Value::from(target.path.as_str())),
        ("side", Value::from(side_name(target.side))),
        ("line", Value::Num(f64::from(target.line))),
    ])
}

fn matches_active_workspace(state: &AppState, workspace: &str, workspace_key: &str) -> bool {
    workspace_key == model::workspace_key(state)
        && matches!(&state.route, Route::Workspace { name, .. } if name == workspace)
}

struct AddDraftPayload {
    workspace: String,
    base: CommitId,
    head: CommitId,
    path: RepoPath,
    body: String,
}

fn parse_add_payload(state: &AppState, value: &Value) -> Option<AddDraftPayload> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(AddDraftPayload {
        workspace,
        base: CommitId::new(field_text(value, "base")?),
        head: CommitId::new(field_text(value, "head")?),
        path: RepoPath::new(field_text(value, "path")?),
        body: field_text(value, "body")?.to_string(),
    })
}

pub(super) fn parse_add_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let payload = parse_add_payload(state, value)?;
    let side = parse_side(field_text(value, "side")?)?;
    let start = as_u32(value.field("start")?)?;
    let end = as_u32(value.field("end")?)?;
    Some(Msg::AddDraft {
        id: new_id(),
        workspace: payload.workspace,
        base: payload.base,
        head: payload.head,
        path: payload.path,
        side,
        start,
        end,
        body: payload.body,
    })
}

pub(super) fn parse_add_file_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let payload = parse_add_payload(state, value)?;
    Some(Msg::AddFileDraft {
        id: new_id(),
        workspace: payload.workspace,
        base: payload.base,
        head: payload.head,
        path: payload.path,
        body: payload.body,
    })
}

pub(super) fn parse_edit_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(Msg::EditDraft {
        workspace,
        id: field_text(value, "id")?.to_string(),
        body: field_text(value, "body")?.to_string(),
    })
}

pub(super) fn parse_set_review_note(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(Msg::SetReviewNote {
        workspace,
        note: field_text(value, "note")?.to_string(),
    })
}

pub(super) fn parse_clear_guide_response(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    let id = field_text(value, "id")?;
    if id.is_empty() {
        return None;
    }
    Some(Msg::ClearGuideResponse {
        workspace,
        id: id.to_string(),
    })
}

pub(super) fn parse_delete_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(Msg::DeleteDraft {
        workspace,
        id: field_text(value, "id")?.to_string(),
    })
}

fn field_text<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    as_text(value.field(key)?)
}

fn parse_side(value: &str) -> Option<Side> {
    match value {
        "old" => Some(Side::Old),
        "new" => Some(Side::New),
        _ => None,
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

fn as_text(value: &Value) -> Option<&str> {
    match value {
        Value::Str(text) => Some(text.as_ref()),
        _ => None,
    }
}

fn as_index(value: &Value) -> Option<usize> {
    match value {
        Value::Num(number)
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= 0.0
                && *number <= usize::MAX as f64 =>
        {
            Some(*number as usize)
        }
        _ => None,
    }
}

fn as_u32(value: &Value) -> Option<u32> {
    match value {
        Value::Num(number)
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= 0.0
                && *number <= f64::from(u32::MAX) =>
        {
            Some(*number as u32)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use reviu_core::app::state::{Load, OpenWorkspace, Tab};
    use reviu_core::domain::workspace::Repo;

    use super::*;

    fn state_for(root: &str, workspace: &str) -> AppState {
        let mut state = AppState::new();
        state.repo = Load::Ready(Repo {
            root: PathBuf::from(root),
            name: "reviu".to_string(),
        });
        state.route = Route::Workspace {
            name: workspace.to_string(),
            tab: Tab::Code,
        };
        state.open = Some(OpenWorkspace::new(workspace.to_string(), 0));
        state
    }

    fn target_arg(row: f64, side: &str) -> Value {
        Value::record([("row", Value::Num(row)), ("side", Value::from(side))])
    }

    #[test]
    fn generated_ids_are_non_empty_and_distinct() {
        let first = new_id();
        let second = new_id();
        assert!(first.starts_with("draft-"));
        assert!(!second.is_empty());
        assert_ne!(first, second);
    }

    #[test]
    fn parses_draft_dispatch_payloads() {
        let state = state_for("/repo", "a");
        let key = model::workspace_identity(Path::new("/repo"), "a");
        let add = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("base", Value::from("a-base")),
            ("head", Value::from("a-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("old")),
            ("start", Value::Num(2.0)),
            ("end", Value::Num(3.0)),
            ("body", Value::from(" note ")),
        ]);
        let Some(Msg::AddDraft {
            id,
            workspace,
            base,
            head,
            path,
            side,
            start,
            end,
            body,
        }) = parse_add_draft(&state, &add)
        else {
            panic!("add_draft payload parses");
        };
        assert!(id.starts_with("draft-"));
        assert_eq!(workspace, "a");
        assert_eq!(base, CommitId::new("a-base"));
        assert_eq!(head, CommitId::new("a-head"));
        assert_eq!(path, RepoPath::new("src/a.rs"));
        assert_eq!(side, Side::Old);
        assert_eq!((start, end), (2, 3));
        assert_eq!(body, " note ");

        let edit = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("id", Value::from("d1")),
            ("body", Value::from("edited")),
        ]);
        assert_eq!(
            parse_edit_draft(&state, &edit),
            Some(Msg::EditDraft {
                workspace: "a".to_string(),
                id: "d1".to_string(),
                body: "edited".to_string(),
            })
        );

        let delete = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("id", Value::from("d1")),
        ]);
        assert_eq!(
            parse_delete_draft(&state, &delete),
            Some(Msg::DeleteDraft {
                workspace: "a".to_string(),
                id: "d1".to_string(),
            })
        );
    }

    #[test]
    fn rejects_malformed_draft_payloads() {
        let state = state_for("/repo", "a");
        let key = model::workspace_identity(Path::new("/repo"), "a");
        let bad_side = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("base", Value::from("a-base")),
            ("head", Value::from("a-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("both")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &bad_side), None);

        let fractional_start = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("base", Value::from("a-base")),
            ("head", Value::from("a-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.5)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &fractional_start), None);
        let missing_base = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("head", Value::from("a-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &missing_base), None);
        let missing_key = Value::record([
            ("workspace", Value::from("a")),
            ("base", Value::from("a-base")),
            ("head", Value::from("a-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &missing_key), None);
        let empty = Value::record::<(&str, Value)>([]);
        assert_eq!(parse_edit_draft(&state, &empty), None);
        assert_eq!(parse_delete_draft(&state, &empty), None);
    }

    #[test]
    fn rejects_draft_payloads_from_another_workspace_or_repo() {
        let state = state_for("/repo", "b");
        let active_key = model::workspace_identity(Path::new("/repo"), "b");
        let clone_key = model::workspace_identity(Path::new("/repo"), "a");
        assert_ne!(active_key, clone_key);

        let add_from_clone = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(clone_key.as_str())),
            ("base", Value::from("shared-base")),
            ("head", Value::from("shared-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &add_from_clone), None);
        let edit_from_clone = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(clone_key.as_str())),
            ("id", Value::from("d1")),
            ("body", Value::from("edited")),
        ]);
        assert_eq!(parse_edit_draft(&state, &edit_from_clone), None);
        let delete_from_clone = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(clone_key.as_str())),
            ("id", Value::from("d1")),
        ]);
        assert_eq!(parse_delete_draft(&state, &delete_from_clone), None);

        let wrong_repo = Value::record([
            ("workspace", Value::from("b")),
            (
                "workspace_key",
                Value::from(model::workspace_identity(Path::new("/other"), "b").as_str()),
            ),
            ("base", Value::from("shared-base")),
            ("head", Value::from("shared-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&state, &wrong_repo), None);

        let mut home = state;
        home.route = Route::Home;
        let add_from_home = Value::record([
            ("workspace", Value::from("b")),
            ("workspace_key", Value::from(active_key.as_str())),
            ("base", Value::from("shared-base")),
            ("head", Value::from("shared-head")),
            ("path", Value::from("src/a.rs")),
            ("side", Value::from("new")),
            ("start", Value::Num(1.0)),
            ("end", Value::Num(1.0)),
            ("body", Value::from("note")),
        ]);
        assert_eq!(parse_add_draft(&home, &add_from_home), None);
    }

    #[test]
    fn parses_one_based_target_arguments_and_values() {
        assert_eq!(
            parse_target_arg(&target_arg(2.0, "old")),
            Some((1, Side::Old))
        );
        assert_eq!(
            parse_target_arg(&target_arg(1.0, "new")),
            Some((0, Side::New))
        );
        assert_eq!(parse_target_arg(&target_arg(0.0, "old")), None);
        assert_eq!(parse_target_arg(&target_arg(2.0, "both")), None);
        assert_eq!(parse_target_arg(&target_arg(2.5, "old")), None);

        let value = target_value(
            DiffTarget {
                workspace: "a".to_string(),
                base: CommitId::new("full-base"),
                head: CommitId::new("full-head"),
                path: "src/a.rs".to_string(),
                side: Side::New,
                line: 42,
            },
            "repo-key",
        );
        assert_eq!(
            as_text(value.field("workspace_key").expect("workspace_key")),
            Some("repo-key")
        );
        assert_eq!(
            as_text(value.field("workspace").expect("workspace")),
            Some("a")
        );
        assert_eq!(
            as_text(value.field("base").expect("base")),
            Some("full-base")
        );
        assert_eq!(
            as_text(value.field("head").expect("head")),
            Some("full-head")
        );
        assert_eq!(
            as_text(value.field("path").expect("path")),
            Some("src/a.rs")
        );
        assert_eq!(as_text(value.field("side").expect("side")), Some("new"));
        assert_eq!(value.field("line").and_then(as_u32), Some(42));
    }
}
