use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use reviu_core::app::diff_rows::ComposerLines;
use reviu_core::app::state::{AppState, CodeKey, DiffBufferPlace, Msg, Route, park_diff_buffer};
use reviu_core::app::view::{self, DiffTarget};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{CommitId, DiffRange, RepoPath};
use zgx_script::Value;

use super::Desktop;
use crate::model;

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static NEXT_SESSION: AtomicU64 = AtomicU64::new(1);

pub(super) fn new_session() -> u64 {
    NEXT_SESSION.fetch_add(1, Ordering::Relaxed)
}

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

fn composer_anchor(arg: &Value) -> Option<view::ComposerAnchor<'_>> {
    Some(view::ComposerAnchor {
        workspace: field_text(arg, "workspace")?,
        base: field_text(arg, "base"),
        head: field_text(arg, "head"),
        path: field_text(arg, "path")?,
        side: field_text(arg, "side").and_then(parse_side)?,
        line: arg.field("line").and_then(as_u32)?,
        outdated: matches!(arg.field("outdated"), Some(Value::Bool(true))),
        draft_id: field_text(arg, "draft_id"),
    })
}

pub(super) fn composer_row(desktop: &Desktop, arg: Value) -> Value {
    composer_anchor(&arg)
        .and_then(|anchor| view::composer_row(&desktop.state.borrow(), anchor))
        .map_or(Value::Nil, |row| Value::Num((row + 1) as f64))
}

pub(super) fn comment_end(desktop: &Desktop, arg: Value) -> Value {
    let Some(anchor) = composer_anchor(&arg) else {
        return Value::Nil;
    };
    let Some(end) = arg.field("end").and_then(as_u32) else {
        return Value::Nil;
    };
    let grow = matches!(arg.field("grow"), Some(Value::Bool(true)));
    view::resize_comment_range(&desktop.state.borrow(), anchor, end, grow)
        .map_or(Value::Nil, |line| Value::Num(f64::from(line)))
}

pub(super) fn composer_reveal_delta(arg: Value) -> Value {
    let Some(anchor_bottom) = number_field(&arg, "anchor_bottom") else {
        return Value::Nil;
    };
    let Some(composer_height) = number_field(&arg, "composer_height") else {
        return Value::Nil;
    };
    let Some(viewport_top) = number_field(&arg, "viewport_top") else {
        return Value::Nil;
    };
    let Some(viewport_bottom) = number_field(&arg, "viewport_bottom") else {
        return Value::Nil;
    };
    view::composer_reveal_delta(
        anchor_bottom,
        composer_height,
        viewport_top,
        viewport_bottom,
    )
    .map_or(Value::Nil, Value::Num)
}

pub(super) fn composer_layout(arg: Value) -> Value {
    let has_anchor = matches!(arg.field("has_anchor"), Some(Value::Bool(true)));
    let panel_open = matches!(arg.field("panel_open"), Some(Value::Bool(true)));
    let list_width = match arg.field("list_width") {
        Some(Value::Num(width)) => Some(*width),
        _ => None,
    };
    let body_width = match arg.field("body_width") {
        Some(Value::Num(width)) => Some(*width),
        _ => None,
    };
    let Some(indent) = number_field(&arg, "indent") else {
        return Value::Nil;
    };
    let Some(panel_width) = number_field(&arg, "panel_width") else {
        return Value::Nil;
    };
    let padding = number_field(&arg, "padding").unwrap_or(0.0);
    let (mode, width, align) = match view::composer_layout(
        has_anchor,
        panel_open,
        list_width,
        indent,
        panel_width,
        body_width,
        padding,
    ) {
        view::ComposerLayout::Inline { width } => ("inline", width, "start"),
        view::ComposerLayout::DockedLeft { width } => ("docked", width, "start"),
        view::ComposerLayout::DockedCenter { width } => ("docked", width, "center"),
    };
    Value::record([
        ("mode", Value::from(mode)),
        ("width", Value::Num(width)),
        ("align", Value::from(align)),
    ])
}

fn number_field(value: &Value, key: &str) -> Option<f64> {
    match value.field(key)? {
        Value::Num(number) => Some(*number),
        _ => None,
    }
}

pub(super) fn target(desktop: &Desktop, arg: Value) -> Value {
    let state = desktop.state.borrow();
    let workspace_key = model::workspace_key(&state);
    if workspace_key.is_empty() {
        return Value::Nil;
    }
    let target = if let Some(cursor) = arg.field("cursor") {
        as_index(cursor)
            .and_then(|row| row.checked_sub(1))
            .and_then(|row| view::comment_target_at_cursor(&state, row))
    } else {
        let Some((row, side)) = parse_target_arg(&arg) else {
            return Value::Nil;
        };
        match arg.field("origin") {
            Some(origin @ Value::Num(_)) => as_index(origin)
                .and_then(|index| index.checked_sub(1))
                .and_then(|index| view::range_target(&state, index, row, side)),
            Some(origin) => composer_anchor(origin)
                .filter(|anchor| anchor.side == side)
                .and_then(|anchor| view::composer_row(&state, anchor))
                .and_then(|index| view::range_target(&state, index, row, side)),
            None => view::diff_target(&state, row, side),
        }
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

pub(super) fn parse_line_composer_session(state: &AppState, value: &Value) -> Option<Msg> {
    let target = value.field("target")?;
    if !matches_active_workspace(
        state,
        field_text(target, "workspace")?,
        field_text(target, "workspace_key")?,
    ) {
        return None;
    }
    let session = super::as_u64(value.field("session")?)?;
    let start = as_u32(target.field("start")?)?;
    let end = as_u32(target.field("end")?)?;
    if session == 0 || start == 0 || start > end {
        return None;
    }
    Some(Msg::SetLineComposerSession {
        session,
        lines: ComposerLines {
            range: DiffRange {
                base: CommitId::new(field_text(target, "base")?),
                head: CommitId::new(field_text(target, "head")?),
            },
            path: RepoPath::new(field_text(target, "path")?),
            side: parse_side(field_text(target, "side")?)?,
            lines: start..=end,
        },
    })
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

/// A comment on a text of the guide names its `point`; one on a line of its code
/// sends back the `key` the guide was published with.
pub(super) fn parse_add_guide_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    if !matches_active_workspace(state, &workspace, field_text(value, "workspace_key")?) {
        return None;
    }
    let body = field_text(value, "body")?.to_string();
    let id = field_text(value, "id")?.to_string();
    if let Some(key) = value.field("key") {
        return Some(Msg::AddGuideLineDraft {
            id,
            workspace,
            key: parse_code_key(key)?,
            path: RepoPath::new(field_text(value, "path")?),
            text: field_text(value, "text")?.to_string(),
            side: parse_side(field_text(value, "side")?)?,
            number: as_u32(value.field("number")?)?,
            body,
        });
    }
    Some(Msg::AddGuideDraft {
        id,
        workspace,
        point: field_text(value, "point")?.to_string(),
        title: field_text(value, "title")?.to_string(),
        body,
    })
}

fn parse_code_key(value: &Value) -> Option<CodeKey> {
    let stop = field_text(value, "stop")?.to_string();
    let index = as_index(value.field("index")?)?;
    match field_text(value, "list")? {
        "change" => Some(CodeKey::Change {
            stop,
            change: as_index(value.field("change")?)?,
            index,
        }),
        "tests" => Some(CodeKey::Tests { stop, index }),
        "more" => Some(CodeKey::More { stop, index }),
        _ => None,
    }
}

pub(super) fn parse_add_reply_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(Msg::AddReplyDraft {
        id: new_id(),
        workspace,
        sent_id: field_text(value, "sent_id")?.to_string(),
        body: field_text(value, "body")?.to_string(),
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
    // The field can save its last words after the reader has left the workspace.
    if state.workspace_scope(&workspace)? != workspace_key {
        return None;
    }
    Some(Msg::SetReviewNote {
        workspace,
        note: field_text(value, "note")?.to_string(),
    })
}

pub(super) fn parse_scroll_to_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let (workspace, id) = draft_navigation_target(state, value)?;
    Some(Msg::ScrollToDraft { workspace, id })
}

pub(super) fn parse_reveal_draft(state: &AppState, value: &Value) -> Option<Msg> {
    let (workspace, id) = draft_navigation_target(state, value)?;
    Some(Msg::RevealDraft { workspace, id })
}

pub(super) fn parse_resolve_sent_comment(state: &AppState, value: &Value) -> Option<Msg> {
    let (workspace, id) = draft_navigation_target(state, value)?;
    Some(Msg::ResolveSentComment { workspace, id })
}

pub(super) fn parse_park_reply(state: &AppState, value: &Value) -> Option<Msg> {
    let (workspace, sent_id) = draft_navigation_target(state, value)?;
    Some(Msg::ParkReply { workspace, sent_id })
}

pub(super) fn parse_reveal_sent(state: &AppState, value: &Value) -> Option<Msg> {
    let (workspace, id) = draft_navigation_target(state, value)?;
    Some(Msg::RevealSent { workspace, id })
}

pub(super) fn parse_resolve_all_sent(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    Some(Msg::ResolveAllSent { workspace })
}

fn draft_navigation_target(state: &AppState, value: &Value) -> Option<(String, String)> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    let id = field_text(value, "id")?;
    if id.is_empty() {
        return None;
    }
    Some((workspace, id.to_string()))
}

pub(super) fn parse_scroll_to_composer(state: &AppState, value: &Value) -> Option<Msg> {
    let workspace = field_text(value, "workspace")?.to_string();
    let workspace_key = field_text(value, "workspace_key")?;
    if !matches_active_workspace(state, &workspace, workspace_key) {
        return None;
    }
    let row = as_index(value.field("row")?)?;
    let session = as_index(value.field("session")?)? as u64;
    let delta = number_field(value, "delta")?;
    if row == 0 || row > view::row_count(state) || session == 0 || !delta.is_finite() {
        return None;
    }
    Some(Msg::ScrollToComposer {
        row: row - 1,
        session,
        delta,
    })
}

fn diff_buffer_place(value: &Value) -> Option<DiffBufferPlace> {
    let lines = if let Some(side) = field_text(value, "side") {
        Some((
            parse_side(side)?,
            as_u32(value.field("start")?)?,
            as_u32(value.field("end")?)?,
        ))
    } else {
        None
    };
    Some(DiffBufferPlace {
        range: DiffRange {
            base: CommitId::new(field_text(value, "base")?),
            head: CommitId::new(field_text(value, "head")?),
        },
        path: RepoPath::new(field_text(value, "path")?),
        lines,
    })
}

pub(super) fn buffer(desktop: &Desktop, value: Value) -> Value {
    let Some(workspace) = field_text(&value, "workspace") else {
        return Value::Nil;
    };
    let mut state = desktop.state.borrow_mut();
    let op = field_text(&value, "op");
    if let Some(place) = value.field("diff").and_then(diff_buffer_place) {
        return match op {
            Some("keep") => {
                if let Some(body) = field_text(&value, "body") {
                    park_diff_buffer(&mut state, workspace, place, body);
                }
                Value::Nil
            }
            Some("take") => state
                .comment_buffers
                .take_diff(workspace, &place)
                .as_deref()
                .map_or(Value::Nil, Value::from),
            Some("read") => state
                .comment_buffers
                .read_diff(workspace, &place)
                .map_or(Value::Nil, Value::from),
            _ => Value::Nil,
        };
    }
    let Some(place) = field_text(&value, "place") else {
        return Value::Nil;
    };
    let buffers = &mut state.comment_buffers;
    let text = match op {
        Some("keep") => {
            if let Some((body, original)) = value
                .field("body")
                .and_then(as_text)
                .zip(value.field("original").and_then(as_text))
            {
                buffers.keep(workspace, place, body, original);
            }
            None
        }
        Some("take") => buffers.take(workspace, place),
        Some("read") => buffers.read(workspace, place).map(str::to_owned),
        _ => None,
    };
    text.as_deref().map_or(Value::Nil, Value::from)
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
    use std::path::PathBuf;

    use reviu_core::app::state::{Load, OpenWorkspace, Tab, WorkspaceEntry};
    use reviu_core::domain::workspace::{ChangeId, Repo, Revision, Workspace};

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
        state.workspaces.push(WorkspaceEntry {
            workspace: Workspace {
                name: workspace.into(),
                path: format!("/repo/{workspace}").into(),
                head: Revision {
                    commit: CommitId::new("head"),
                    change: ChangeId::new("change"),
                    description: String::new(),
                },
                is_default: false,
                kind: Default::default(),
                active_at: None,
            },
            review: Default::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        });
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
        let key = model::workspace_key(&state);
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
    fn composer_layout_returns_inline_or_docked_widths() {
        let layout = |has_anchor: bool,
                      panel_open: bool,
                      list_width: Option<f64>,
                      body_width: Option<f64>| {
            let mut fields = vec![
                ("has_anchor", Value::Bool(has_anchor)),
                ("panel_open", Value::Bool(panel_open)),
                ("indent", Value::Num(94.0)),
                ("panel_width", Value::Num(448.0)),
                ("padding", Value::Num(16.0)),
            ];
            if let Some(width) = list_width {
                fields.push(("list_width", Value::Num(width)));
            }
            if let Some(width) = body_width {
                fields.push(("body_width", Value::Num(width)));
            }
            composer_layout(Value::record(fields))
        };
        let inline = layout(true, true, Some(1600.0), Some(1302.0));
        assert_eq!(inline.field("mode").and_then(as_text), Some("inline"));
        assert_eq!(inline.field("width"), Some(&Value::Num(720.0)));
        let minimum = layout(true, true, Some(862.0), Some(1302.0));
        assert_eq!(minimum.field("mode").and_then(as_text), Some("inline"));
        assert_eq!(minimum.field("width"), Some(&Value::Num(320.0)));
        let narrow = layout(true, true, Some(482.0), Some(802.0));
        assert_eq!(narrow.field("mode").and_then(as_text), Some("docked"));
        assert_eq!(narrow.field("width"), Some(&Value::Num(338.0)));
        assert_eq!(narrow.field("align").and_then(as_text), Some("start"));
        let minimum_window = layout(true, true, Some(341.0), Some(518.0));
        assert_eq!(
            minimum_window.field("mode").and_then(as_text),
            Some("docked")
        );
        assert_eq!(minimum_window.field("width"), Some(&Value::Num(486.0)));
        assert_eq!(
            minimum_window.field("align").and_then(as_text),
            Some("center")
        );
        let zero = layout(true, true, Some(0.0), Some(518.0));
        assert_eq!(zero.field("mode").and_then(as_text), Some("docked"));
        assert_eq!(zero.field("width"), Some(&Value::Num(486.0)));
        let closed = layout(true, false, Some(0.0), Some(518.0));
        assert_eq!(closed.field("mode").and_then(as_text), Some("inline"));
        assert_eq!(closed.field("width"), Some(&Value::Num(720.0)));
        let file_comment = layout(false, true, Some(1600.0), Some(1302.0));
        assert_eq!(file_comment.field("mode").and_then(as_text), Some("docked"));
        assert_eq!(file_comment.field("width"), Some(&Value::Num(720.0)));
    }

    #[test]
    fn parses_scroll_to_composer_only_for_current_rows_and_workspace() {
        let mut state = state_for("/repo", "a");
        let key = model::workspace_key(&state);
        let diff = reviu_core::domain::diff::Diff {
            range: reviu_core::domain::workspace::DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: reviu_core::domain::diff::parse_git_patch(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1 +1 @@\n-old\n+new\n",
            )
            .expect("fixture patch"),
        };
        let open = state.open.as_mut().expect("open");
        open.diff = Load::Ready(std::sync::Arc::new(diff));
        open.rows = std::sync::Arc::new(reviu_core::app::diff_rows::DiffRows::build(
            open.diff.ready().expect("diff"),
            reviu_core::domain::settings::DiffLayout::Unified,
            &std::collections::BTreeSet::new(),
        ));
        let valid = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("row", Value::Num(3.0)),
            ("session", Value::Num(7.0)),
            ("delta", Value::Num(24.0)),
        ]);
        assert_eq!(
            parse_scroll_to_composer(&state, &valid),
            Some(Msg::ScrollToComposer {
                row: 2,
                session: 7,
                delta: 24.0,
            })
        );
        let oob = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("row", Value::Num(999.0)),
            ("session", Value::Num(7.0)),
            ("delta", Value::Num(24.0)),
        ]);
        assert_eq!(parse_scroll_to_composer(&state, &oob), None);
        let zero = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("row", Value::Num(0.0)),
            ("session", Value::Num(7.0)),
            ("delta", Value::Num(24.0)),
        ]);
        assert_eq!(parse_scroll_to_composer(&state, &zero), None);
        let wrong_key = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from("other")),
            ("row", Value::Num(3.0)),
            ("session", Value::Num(7.0)),
            ("delta", Value::Num(24.0)),
        ]);
        assert_eq!(parse_scroll_to_composer(&state, &wrong_key), None);
        let zero_session = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("row", Value::Num(3.0)),
            ("session", Value::Num(0.0)),
            ("delta", Value::Num(24.0)),
        ]);
        assert_eq!(parse_scroll_to_composer(&state, &zero_session), None);
        let infinite_delta = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("row", Value::Num(3.0)),
            ("session", Value::Num(7.0)),
            ("delta", Value::Num(f64::INFINITY)),
        ]);
        assert_eq!(parse_scroll_to_composer(&state, &infinite_delta), None);
    }

    #[test]
    fn composer_reveal_delta_returns_the_at_rest_scroll_needed() {
        let arg = |anchor_bottom: f64, height: f64, top: f64, bottom: f64| {
            composer_reveal_delta(Value::record([
                ("anchor_bottom", Value::Num(anchor_bottom)),
                ("composer_height", Value::Num(height)),
                ("viewport_top", Value::Num(top)),
                ("viewport_bottom", Value::Num(bottom)),
            ]))
        };
        assert_eq!(arg(100.0, 100.0, 50.0, 200.0), Value::Nil);
        assert_eq!(arg(100.0, 100.0, 50.0, 199.0), Value::Num(1.0));
        assert_eq!(arg(100.0, 200.0, 50.0, 150.0), Value::Num(150.0));
        assert_eq!(arg(100.0, 0.0, 50.0, 199.0), Value::Nil);
    }

    #[test]
    fn composer_sessions_are_positive_and_distinct() {
        let first = new_session();
        let second = new_session();
        assert!(first > 0);
        assert_ne!(first, second);
    }

    #[test]
    fn parses_scroll_to_draft_only_for_the_active_workspace() {
        let state = state_for("/repo", "a");
        let key = model::workspace_key(&state);
        let valid = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("id", Value::from("d1")),
        ]);
        assert_eq!(
            parse_scroll_to_draft(&state, &valid),
            Some(Msg::ScrollToDraft {
                workspace: "a".to_string(),
                id: "d1".to_string(),
            })
        );
        let wrong_key = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from("other")),
            ("id", Value::from("d1")),
        ]);
        assert_eq!(parse_scroll_to_draft(&state, &wrong_key), None);
        let empty_id = Value::record([
            ("workspace", Value::from("a")),
            ("workspace_key", Value::from(key.as_str())),
            ("id", Value::from("")),
        ]);
        assert_eq!(parse_scroll_to_draft(&state, &empty_id), None);
    }

    #[test]
    fn rejects_malformed_draft_payloads() {
        let state = state_for("/repo", "a");
        let key = model::workspace_key(&state);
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
        let active_key = model::workspace_key(&state);
        let clone_key = model::workspace_key(&state_for("/repo", "a"));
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
                Value::from(model::workspace_key(&state_for("/other", "b")).as_str()),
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
