use std::path::PathBuf;

use reviu_core::app::palette::{Command, PaletteGroup, PaletteIcon, PaletteMsg, items};
use reviu_core::app::state::{
    AppState, DiffLayout, DiffStats, FileKind, Load, Msg, Settings, Tab, ThemeChoice,
    WorkspaceEntry, update,
};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::review::WorkspaceReview;
use reviu_core::domain::workspace::{ChangeId, CommitId, DiffRange, Repo, Revision, Workspace};

fn added_patch(path: &str) -> String {
    format!(
        "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+x\n"
    )
}

fn diff_of(paths: &[&str], head: &str) -> Diff {
    let patch: String = paths.iter().map(|path| added_patch(path)).collect();
    Diff {
        range: DiffRange {
            base: CommitId::new("base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    }
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn ws(name: &str, head: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(format!("/repo/{name}")),
        head: Revision {
            commit: CommitId::new(head),
            change: ChangeId::new(format!("change-{name}")),
            description: format!("{name} description"),
        },
        is_default: name == "default",
        kind: Default::default(),
        active_at: None,
    }
}

fn entry(name: &str) -> WorkspaceEntry {
    WorkspaceEntry {
        workspace: ws(name, &format!("{name}-head")),
        review: WorkspaceReview::default(),
        review_error: None,
        threads: Vec::new(),
        stats: Load::Idle,
    }
}

fn state_with_entries(entries: Vec<WorkspaceEntry>) -> AppState {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::RepoLoaded(Ok((repo(), entries))));
    state
}

fn state_with_workspaces(names: &[&str]) -> AppState {
    state_with_entries(names.iter().map(|name| entry(name)).collect())
}

fn open_diff(state: &mut AppState, name: &str, diff: Diff) {
    update(state, Msg::OpenWorkspace(name.to_string()));
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff),
        },
    );
}

fn workspace_state() -> AppState {
    let mut state = state_with_workspaces(&["a", "b"]);
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/a.rs", "lib/b.rs"], "a-head"),
    );
    state
}

fn titles(list: &[reviu_core::app::palette::PaletteItem]) -> Vec<&str> {
    list.iter().map(|item| item.title.as_str()).collect()
}

#[test]
fn home_candidates_list_visible_workspaces_then_actions_without_files() {
    let hidden = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let state = state_with_entries(vec![
        WorkspaceEntry {
            workspace: ws("a", "a-head"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("b", "b-head"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("h", "h-head"),
            review: hidden,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
    ]);
    let list = items(&state, "");
    assert_eq!(
        list.iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![
            Command::OpenWorkspace("a".to_string()),
            Command::OpenWorkspace("b".to_string()),
            Command::GoHome,
            Command::Reload,
            Command::SetLayout(DiffLayout::Split),
            Command::SetWrapCode(false),
            Command::SetTheme(ThemeChoice::Dark),
            Command::SetTheme(ThemeChoice::Light),
            Command::ShowHidden(true),
        ]
    );
    assert_eq!(
        titles(&list),
        vec![
            "a",
            "b",
            "Ir a Inicio",
            "Recargar",
            "Vista: Dividido",
            "No ajustar las líneas largas",
            "Cambiar tema: Oscuro",
            "Cambiar tema: Claro",
            "Mostrar workspaces ocultos",
        ]
    );
    assert_eq!(list[0].group, PaletteGroup::Workspaces);
    assert_eq!(list[0].detail, "Sin revisar");
    assert_eq!(list[2].group, PaletteGroup::Actions);

    let mut showing = state.clone();
    update(&mut showing, Msg::ShowHidden(true));
    let list = items(&showing, "");
    assert!(list.iter().any(|item| {
        item.command == Command::OpenWorkspace("h".to_string()) && item.detail == "Sin revisar"
    }));
    assert!(
        list.iter()
            .any(|item| item.command == Command::ShowHidden(false)
                && item.title == "Dejar de mostrar los workspaces ocultos")
    );

    let mut dark = state.clone();
    update(&mut dark, Msg::SetTheme(ThemeChoice::Dark));
    let list = items(&dark, ">");
    let theme_commands: Vec<Command> = list
        .iter()
        .filter(|item| matches!(item.command, Command::SetTheme(_)))
        .map(|item| item.command.clone())
        .collect();
    assert_eq!(
        theme_commands,
        vec![
            Command::SetTheme(ThemeChoice::System),
            Command::SetTheme(ThemeChoice::Light),
        ]
    );
}

#[test]
fn workspace_details_use_spanish_status_names() {
    let reviewed = WorkspaceReview {
        reviewed_at: Some(CommitId::new("a-head")),
        ..WorkspaceReview::default()
    };
    let sent = WorkspaceReview {
        feedback_sent_at: Some(CommitId::new("b-head")),
        ..WorkspaceReview::default()
    };
    let changed = WorkspaceReview {
        reviewed_at: Some(CommitId::new("old-head")),
        ..WorkspaceReview::default()
    };
    let state = state_with_entries(vec![
        WorkspaceEntry {
            workspace: ws("a", "a-head"),
            review: reviewed,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("b", "b-head"),
            review: sent,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("c", "c-head"),
            review: changed,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
        WorkspaceEntry {
            workspace: ws("d", "d-head"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
    ]);
    let list = items(&state, "");
    let details: Vec<&str> = list
        .iter()
        .filter(|item| item.group == PaletteGroup::Workspaces)
        .map(|item| item.detail.as_str())
        .collect();
    assert_eq!(
        details,
        vec![
            "Revisada",
            "Feedback enviado",
            "Nuevos cambios",
            "Sin revisar"
        ]
    );
}

#[test]
fn files_and_workspaces_respect_visibility_settings() {
    let mut state = state_with_workspaces(&["a"]);
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: false,
        },
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    open_diff(
        &mut state,
        "a",
        diff_of(&["src/main.rs", "Cargo.lock", "dist/app.js"], "a-head"),
    );
    let all_files = items(&state, "@");
    assert_eq!(
        all_files
            .iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![
            Command::JumpToFile(0),
            Command::JumpToFile(1),
            Command::JumpToFile(2)
        ]
    );

    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Generated,
            hidden: true,
        },
    );
    update(
        &mut state,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    let visible_files = items(&state, "@");
    assert_eq!(
        visible_files
            .iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![Command::JumpToFile(0)]
    );
    assert_eq!(titles(&visible_files), vec!["main.rs"]);

    let entries = vec![
        WorkspaceEntry {
            stats: Load::Ready(DiffStats {
                files: 0,
                additions: 0,
                deletions: 0,
            }),
            ..entry("empty")
        },
        WorkspaceEntry {
            stats: Load::Ready(DiffStats {
                files: 1,
                additions: 1,
                deletions: 0,
            }),
            ..entry("full")
        },
        WorkspaceEntry {
            stats: Load::Loading,
            ..entry("loading")
        },
        WorkspaceEntry {
            stats: Load::Failed("nope".to_string()),
            ..entry("failed")
        },
    ];
    let mut empty_state = state_with_entries(entries);
    update(&mut empty_state, Msg::SetHideEmpty(true));
    let workspace_names = |state: &AppState| {
        items(state, "")
            .into_iter()
            .filter(|item| item.group == PaletteGroup::Workspaces)
            .map(|item| item.title)
            .collect::<Vec<_>>()
    };
    assert_eq!(workspace_names(&empty_state), vec!["full", "failed"]);
    update(&mut empty_state, Msg::OpenWorkspace("empty".to_string()));
    assert_eq!(
        workspace_names(&empty_state),
        vec!["empty", "full", "failed"]
    );
}

#[test]
fn stats_arrival_refreshes_an_open_palette_for_hide_empty() {
    let mut state = AppState::new();
    update(&mut state, Msg::SettingsLoaded(Ok(Settings::default())));
    update(&mut state, Msg::SetHideEmpty(true));
    let effects = update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b"), entry("c")]))),
    );
    let answer = |state: &mut AppState, name: &str, paths: &[&str]| {
        let request = effects
            .iter()
            .find_map(|effect| match effect {
                reviu_core::app::state::Effect::LoadStats {
                    workspace, request, ..
                } if workspace.name == name => Some(*request),
                _ => None,
            })
            .expect("a stats request");
        update(
            state,
            Msg::StatsLoaded {
                workspace: name.to_string(),
                request,
                result: Ok(diff_of(paths, &format!("{name}-head"))),
            },
        );
    };
    answer(&mut state, "b", &["b.rs"]);
    answer(&mut state, "c", &["c.rs"]);
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Move(1)));
    assert_eq!(
        state.palette.as_ref().expect("palette").items[1].command,
        Command::OpenWorkspace("c".to_string()),
        "a has no stats yet, so it is not listed"
    );

    answer(&mut state, "a", &["a.rs"]);

    let palette = state.palette.as_ref().expect("palette stays open on c");
    assert_eq!(
        palette.items[palette.selected].command,
        Command::OpenWorkspace("c".to_string())
    );
    assert_eq!(
        palette.items[0].command,
        Command::OpenWorkspace("a".to_string())
    );
}

#[test]
fn palette_icons_describe_the_command_target() {
    let mut state = workspace_state();
    let icon_for = |state: &AppState, command| {
        items(state, ">")
            .into_iter()
            .find(|item| item.command == command)
            .expect("command in palette")
            .icon
    };
    assert_eq!(
        icon_for(&state, Command::SetLayout(DiffLayout::Split)),
        PaletteIcon::Split
    );
    assert_eq!(
        icon_for(&state, Command::SetTab(Tab::Guide)),
        PaletteIcon::Guide
    );
    assert_eq!(
        icon_for(&state, Command::SetTab(Tab::Files)),
        PaletteIcon::Code
    );
    assert_eq!(
        icon_for(&state, Command::SetTheme(ThemeChoice::Light)),
        PaletteIcon::Sun
    );
    assert_eq!(
        icon_for(&state, Command::SetTheme(ThemeChoice::Dark)),
        PaletteIcon::Moon
    );
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    assert_eq!(
        icon_for(&state, Command::SetLayout(DiffLayout::Unified)),
        PaletteIcon::Unified
    );
}

#[test]
fn palette_exposes_only_shortcuts_that_can_run_in_the_active_tab() {
    use reviu_core::app::shortcuts::Surface;

    let shown = |state: &AppState, surface, action| {
        items(state, ">")
            .iter()
            .find(|item| item.command == Command::Shortcut { surface, action })
            .and_then(|item| item.key)
    };
    let mut loading = state_with_workspaces(&["a"]);
    update(&mut loading, Msg::OpenWorkspace("a".into()));
    assert_eq!(shown(&loading, Surface::Code, "next_file"), None);
    assert_eq!(shown(&loading, Surface::Code, "comment_line"), None);

    let mut state = workspace_state();
    assert_eq!(shown(&state, Surface::Code, "next_file"), Some("j"));
    assert_eq!(shown(&state, Surface::Code, "comment_line"), Some("c"));
    assert_eq!(shown(&state, Surface::Code, "grow_comment"), None);
    assert_eq!(shown(&state, Surface::Code, "shrink_comment"), None);
    for tab in [Tab::Code, Tab::Guide, Tab::Files] {
        update(&mut state, Msg::SetTab(tab));
        let list = items(&state, ">");
        if tab == Tab::Guide {
            assert_eq!(shown(&state, Surface::Guide, "next_stop"), None);
        }
        if tab == Tab::Files {
            let filter = list
                .iter()
                .find(|item| {
                    item.command
                        == Command::Shortcut {
                            surface: Surface::FileTree,
                            action: "focus_file_search",
                        }
                })
                .expect("file filter shortcut");
            assert_eq!(filter.title, "Filtrar archivos");
            assert_eq!(shown(&state, Surface::FileViewer, "next_line"), None);
            assert!(!list.iter().any(|item| matches!(
                item.command,
                Command::Shortcut {
                    action: "blame_line",
                    ..
                }
            )));
        }
        for (target, key) in [(Tab::Code, "1"), (Tab::Guide, "2"), (Tab::Files, "3")] {
            assert_eq!(
                list.iter()
                    .find(|item| item.command == Command::SetTab(target))
                    .and_then(|item| item.key),
                (target != tab).then_some(key)
            );
        }
        assert!(list.iter().all(|item| !matches!(item.command, Command::Shortcut { surface, .. } if !surface.applies(tab))));
        assert!(
            list.iter()
                .any(|item| item.command == Command::SendFeedback && item.key.is_none())
        );
    }
}

#[test]
fn a_deferred_diff_shortcut_cannot_run_in_another_file_or_checkout() {
    let mut state = workspace_state();
    let open = &state.open.as_ref().unwrap();
    let first = open.rows.row_of_file(0).unwrap();
    let second = open.rows.row_of_file(1).unwrap();
    let diff = (**open.diff.ready().unwrap()).clone();
    state.palette_diff_row = first;
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query(">Comentar la línea actual".into())),
    );
    update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    let request = state.palette_shortcut.clone().unwrap();
    assert!(request.applies(&state, first));
    assert!(!request.applies(&state, second));

    let mut replacement = entry("a");
    replacement.workspace.path = "/another/checkout/a".into();
    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![replacement]))));
    open_diff(&mut state, "a", diff);
    assert!(!request.applies(&state, first));
}

#[test]
fn confirming_a_shortcut_that_can_no_longer_run_leaves_the_palette_open() {
    let mut state = workspace_state();
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query(">Archivo siguiente".into())),
    );
    assert_eq!(state.palette.as_ref().unwrap().items.len(), 1);
    let rows = &state.open.as_ref().unwrap().rows;
    state.palette_diff_row = rows
        .row_of_file(0)
        .unwrap()
        .max(rows.row_of_file(1).unwrap());
    assert!(update(&mut state, Msg::Palette(PaletteMsg::Confirm)).is_empty());
    assert!(state.palette_shortcut.is_none());
    assert!(state.palette.as_ref().unwrap().items.is_empty());
}

#[test]
fn workspace_context_adds_files_and_only_currently_meaningful_actions() {
    let mut state = workspace_state();
    let list: Vec<_> = items(&state, "")
        .into_iter()
        .filter(|item| !matches!(item.command, Command::Shortcut { .. }))
        .collect();
    assert_eq!(
        list.iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![
            Command::OpenWorkspace("a".to_string()),
            Command::OpenWorkspace("b".to_string()),
            Command::GoHome,
            Command::Reload,
            Command::SetTab(reviu_core::app::state::Tab::Guide),
            Command::SetTab(reviu_core::app::state::Tab::Files),
            Command::SendFeedback,
            Command::SetLayout(DiffLayout::Split),
            Command::SetWrapCode(false),
            Command::SetTheme(ThemeChoice::Dark),
            Command::SetTheme(ThemeChoice::Light),
            Command::ToggleReviewed,
        ]
    );
    assert_eq!(titles(&list)[4], "Ir a Guía");
    assert_eq!(titles(&list)[5], "Ir a Código");
    assert_eq!(titles(&list)[6], "Enviar feedback");
    assert_eq!(titles(&list)[11], "Marcar la tarea como revisada");

    let files = items(&state, "@");
    assert_eq!(
        files
            .iter()
            .map(|item| item.command.clone())
            .collect::<Vec<_>>(),
        vec![Command::JumpToFile(0), Command::JumpToFile(1)]
    );
    assert_eq!(titles(&files), vec!["a.rs", "b.rs"]);
    assert_eq!(files[0].detail, "src");
    assert_eq!(files[1].detail, "lib");
    assert!(files.iter().all(|item| item.group == PaletteGroup::Files));

    update(&mut state, Msg::SetTab(reviu_core::app::state::Tab::Guide));
    update(&mut state, Msg::SetLayout(DiffLayout::Split));
    let list = items(&state, ">");
    assert!(list.iter().any(|item| {
        item.command == Command::SetTab(reviu_core::app::state::Tab::Code)
            && item.title == "Ir a Cambios"
    }));
    assert!(list.iter().any(
        |item| item.command == Command::SetLayout(DiffLayout::Unified)
            && item.title == "Vista: Unificado"
    ));

    update(
        &mut state,
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    let list = items(&state, ">");
    assert!(list.iter().any(|item| {
        item.command == Command::MarkSelectedSeen
            && item.title == "Marcar seleccionados como vistos"
    }));

    update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    let list = items(&state, ">");
    assert!(list.iter().any(|item| {
        item.command == Command::ToggleReviewed && item.title == "Quitar la marca de revisada"
    }));
}

#[test]
fn query_prefixes_limit_groups_and_filter_the_rest() {
    let mut state = workspace_state();
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    let empty = items(&state, "");
    assert!(empty.iter().all(|item| item.group != PaletteGroup::Files));
    assert!(
        empty
            .iter()
            .any(|item| item.group == PaletteGroup::Workspaces)
    );
    assert!(empty.iter().any(|item| item.group == PaletteGroup::Actions));

    let actions = items(&state, ">");
    assert!(!actions.is_empty());
    assert!(
        actions
            .iter()
            .all(|item| item.group == PaletteGroup::Actions)
    );
    let filtered_actions = items(&state, ">rec");
    assert!(
        filtered_actions
            .iter()
            .all(|item| item.group == PaletteGroup::Actions)
    );
    assert!(
        filtered_actions
            .iter()
            .any(|item| item.command == Command::Reload)
    );
    assert!(items(&state, ">zzzz").is_empty());

    let files = items(&state, "@");
    assert_eq!(files.len(), 2);
    assert!(files.iter().all(|item| item.group == PaletteGroup::Files));
    let one_file = items(&state, "@b");
    assert_eq!(titles(&one_file), vec!["b.rs"]);
    assert!(items(&state, "@zzzz").is_empty());

    let all = items(&state, "b");
    assert!(
        all.iter()
            .any(|item| { item.group == PaletteGroup::Workspaces && item.title == "b" })
    );
    assert!(
        all.iter()
            .any(|item| { item.group == PaletteGroup::Files && item.title == "b.rs" })
    );
    assert!(all.iter().any(|item| item.group == PaletteGroup::Actions));

    let bare_file = items(&state, "b.rs");
    assert_eq!(bare_file.len(), 1);
    assert_eq!(bare_file[0].group, PaletteGroup::Files);
    assert_eq!(bare_file[0].title, "b.rs");

    let home = state_with_workspaces(&["a"]);
    assert!(items(&home, "@").is_empty());
}

#[test]
fn matching_orders_by_span_then_start_then_group_and_candidate_order() {
    let state = state_with_workspaces(&["abx", "xab", "axb"]);
    let list = items(&state, "ab");
    let list_titles = titles(&list);
    let workspace_titles: Vec<&str> = list
        .iter()
        .filter(|item| item.group == PaletteGroup::Workspaces)
        .map(|item| item.title.as_str())
        .collect();
    assert_eq!(workspace_titles, vec!["abx", "xab", "axb"]);
    assert_eq!(&list_titles[..3], ["abx", "xab", "axb"]);

    let mut ties = state_with_workspaces(&["a0", "a1"]);
    open_diff(&mut ties, "a0", diff_of(&["a.rs", "a2.rs"], "a0-head"));
    let list: Vec<_> = items(&ties, "a")
        .into_iter()
        .filter(|item| item.group != PaletteGroup::Actions)
        .collect();
    assert_eq!(titles(&list), ["a0", "a1", "a.rs", "a2.rs"]);

    assert!(items(&state, "zzzz").is_empty());
}

#[test]
fn items_are_capped_at_fifty() {
    let names: Vec<String> = (0..60).map(|index| format!("w{index:02}")).collect();
    let entries: Vec<WorkspaceEntry> = names.iter().map(|name| entry(name)).collect();
    let state = state_with_entries(entries);
    let list = items(&state, "");
    assert_eq!(list.len(), 50);
    assert_eq!(list[0].title, "w00");
    assert_eq!(list[49].title, "w49");
}

#[test]
fn open_query_move_close_update_palette_state() {
    let state = workspace_state();
    assert!(state.palette.is_none());
    let mut with_palette = state.clone();
    let effects = update(&mut with_palette, Msg::Palette(PaletteMsg::Open));
    assert!(effects.is_empty());
    let palette = with_palette.palette.as_ref().expect("palette");
    assert_eq!(palette.query, "");
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.items, items(&state, ""));

    update(&mut with_palette, Msg::Palette(PaletteMsg::Move(2)));
    assert_eq!(with_palette.palette.as_ref().expect("palette").selected, 2);
    update(
        &mut with_palette,
        Msg::Palette(PaletteMsg::Query("rec".to_string())),
    );
    let palette = with_palette.palette.as_ref().expect("palette");
    assert_eq!(palette.query, "rec");
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.items, items(&state, "rec"));

    let count = with_palette.palette.as_ref().expect("palette").items.len();
    assert!(count > 0);
    update(&mut with_palette, Msg::Palette(PaletteMsg::Move(-1)));
    assert_eq!(
        with_palette.palette.as_ref().expect("palette").selected,
        count - 1
    );
    update(&mut with_palette, Msg::Palette(PaletteMsg::Move(1)));
    assert_eq!(with_palette.palette.as_ref().expect("palette").selected, 0);

    update(
        &mut with_palette,
        Msg::Palette(PaletteMsg::Query("zzzz".to_string())),
    );
    let before = with_palette.palette.clone();
    let effects = update(&mut with_palette, Msg::Palette(PaletteMsg::Move(3)));
    assert!(effects.is_empty());
    assert_eq!(with_palette.palette, before);

    let effects = update(
        &mut with_palette,
        Msg::Palette(PaletteMsg::Query("rec".to_string())),
    );
    assert!(effects.is_empty());
    let effects = update(&mut with_palette, Msg::Palette(PaletteMsg::Close));
    assert!(effects.is_empty());
    assert!(with_palette.palette.is_none());
}

#[test]
fn palette_messages_while_closed_do_nothing() {
    let base = workspace_state();
    for msg in [
        PaletteMsg::Close,
        PaletteMsg::Query("rec".to_string()),
        PaletteMsg::Move(1),
        PaletteMsg::Confirm,
    ] {
        let mut state = base.clone();
        let effects = update(&mut state, Msg::Palette(msg));
        assert!(effects.is_empty());
        assert_eq!(state, base);
    }
}

fn assert_confirm_matches(base: &AppState, query: &str, target: &Command, direct: Msg) {
    let mut via = base.clone();
    update(&mut via, Msg::Palette(PaletteMsg::Open));
    update(&mut via, Msg::Palette(PaletteMsg::Query(query.to_string())));
    let index = via
        .palette
        .as_ref()
        .expect("palette")
        .items
        .iter()
        .position(|item| &item.command == target)
        .expect("target item");
    update(&mut via, Msg::Palette(PaletteMsg::Move(index as i32)));
    assert_eq!(via.palette.as_ref().expect("palette").selected, index);
    let palette_effects = update(&mut via, Msg::Palette(PaletteMsg::Confirm));
    assert!(via.palette.is_none());

    let mut direct_state = base.clone();
    let direct_effects = update(&mut direct_state, direct);
    assert_eq!(palette_effects, direct_effects);
    assert_eq!(via, direct_state);
}

#[test]
fn diff_refresh_inserting_file_before_selected_palette_jump_keeps_selected_path() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["b.rs"], "a-head"));
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query("@b.rs".to_string())),
    );
    assert_eq!(
        state.palette.as_ref().expect("palette").items[0].command,
        Command::JumpToFile(0)
    );

    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["a.rs", "b.rs"], "a-head")),
        },
    );
    let palette = state.palette.as_ref().expect("palette stays open");
    assert_eq!(palette.query, "@b.rs");
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.items[palette.selected].title, "b.rs");
    assert_eq!(
        palette.items[palette.selected].command,
        Command::JumpToFile(1)
    );

    update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    let workspace = state.open.as_ref().expect("open workspace");
    assert!(workspace.selected.contains(&1));
    assert!(!workspace.selected.contains(&0));
    let diff = workspace.diff.ready().expect("ready diff");
    assert_eq!(diff.files[1].path.as_str(), "b.rs");
    assert_eq!(
        workspace.scroll_to.map(|scroll| scroll.row),
        workspace.rows.row_of_file(1)
    );
    assert!(workspace.rows.row_of_file(1).is_some());
}

#[test]
fn diff_refresh_keeps_nonfirst_file_selection_by_path_not_index() {
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&["b.rs", "c.rs"], "a-head"));
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query("@".to_string())));
    update(&mut state, Msg::Palette(PaletteMsg::Move(1)));
    assert_eq!(
        state.palette.as_ref().expect("palette").items[1].title,
        "c.rs"
    );

    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&["a.rs", "b.rs", "c.rs"], "a-head")),
        },
    );
    let palette = state.palette.as_ref().expect("palette stays open");
    assert_eq!(palette.items[palette.selected].title, "c.rs");
    assert_eq!(
        palette.items[palette.selected].command,
        Command::JumpToFile(2)
    );
}

#[test]
fn capped_file_palette_keeps_selected_path_as_last_item_across_diff_insertion() {
    let old_paths: Vec<String> = (0..50).map(|index| format!("f{index:02}.rs")).collect();
    let old_refs: Vec<&str> = old_paths.iter().map(String::as_str).collect();
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&old_refs, "a-head"));
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query("@".to_string())));
    update(&mut state, Msg::Palette(PaletteMsg::Move(49)));
    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.items.len(), 50);
    assert_eq!(palette.selected, 49);
    assert_eq!(palette.items[49].title, "f49.rs");
    assert_eq!(palette.items[49].command, Command::JumpToFile(49));

    let mut new_paths = vec!["inserted.rs".to_string()];
    new_paths.extend(old_paths);
    let new_refs: Vec<&str> = new_paths.iter().map(String::as_str).collect();
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&new_refs, "a-head")),
        },
    );
    let palette = state.palette.as_ref().expect("palette stays open");
    assert_eq!(palette.query, "@");
    assert_eq!(palette.items.len(), 50);
    assert_eq!(palette.selected, 49);
    assert_eq!(palette.items[49].title, "f49.rs");
    assert_eq!(palette.items[49].command, Command::JumpToFile(50));

    update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    let workspace = state.open.as_ref().expect("open workspace");
    assert!(workspace.selected.contains(&50));
}

#[test]
fn capped_file_palette_closes_when_selected_path_is_removed() {
    let old_paths: Vec<String> = (0..50).map(|index| format!("f{index:02}.rs")).collect();
    let old_refs: Vec<&str> = old_paths.iter().map(String::as_str).collect();
    let mut state = state_with_workspaces(&["a"]);
    open_diff(&mut state, "a", diff_of(&old_refs, "a-head"));
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query("@".to_string())));
    update(&mut state, Msg::Palette(PaletteMsg::Move(49)));

    let mut new_paths = vec!["inserted.rs".to_string()];
    new_paths.extend(old_paths[..49].iter().cloned());
    let new_refs: Vec<&str> = new_paths.iter().map(String::as_str).collect();
    let request = state.open.as_ref().expect("open workspace").request;
    update(
        &mut state,
        Msg::DiffLoaded {
            request,
            result: Ok(diff_of(&new_refs, "a-head")),
        },
    );
    assert!(state.palette.is_none());
}

#[test]
fn hidden_file_settings_refresh_palette_by_path_and_close_when_selected_disappears() {
    let mut visible = state_with_workspaces(&["a"]);
    update(
        &mut visible,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    open_diff(
        &mut visible,
        "a",
        diff_of(&["Cargo.lock", "src/b.rs"], "a-head"),
    );
    update(&mut visible, Msg::Palette(PaletteMsg::Open));
    update(
        &mut visible,
        Msg::Palette(PaletteMsg::Query("@".to_string())),
    );
    update(&mut visible, Msg::Palette(PaletteMsg::Move(1)));
    assert_eq!(
        visible.palette.as_ref().expect("palette").items[1].title,
        "b.rs"
    );

    update(
        &mut visible,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    let palette = visible.palette.as_ref().expect("palette stays open");
    assert_eq!(palette.items.len(), 1);
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.items[0].title, "b.rs");
    assert_eq!(palette.items[0].command, Command::JumpToFile(1));
    update(&mut visible, Msg::Palette(PaletteMsg::Confirm));
    let workspace = visible.open.as_ref().expect("open workspace");
    assert!(workspace.selected.contains(&1));
    assert_eq!(
        workspace.diff.ready().expect("ready diff").files[1]
            .path
            .as_str(),
        "src/b.rs"
    );

    let mut hidden = state_with_workspaces(&["a"]);
    update(
        &mut hidden,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: false,
        },
    );
    open_diff(
        &mut hidden,
        "a",
        diff_of(&["Cargo.lock", "src/b.rs"], "a-head"),
    );
    update(&mut hidden, Msg::Palette(PaletteMsg::Open));
    update(
        &mut hidden,
        Msg::Palette(PaletteMsg::Query("@".to_string())),
    );
    assert_eq!(
        hidden.palette.as_ref().expect("palette").items[0].title,
        "Cargo.lock"
    );
    update(
        &mut hidden,
        Msg::SetFileHidden {
            kind: FileKind::Lockfile,
            hidden: true,
        },
    );
    assert!(hidden.palette.is_none());
    let before = hidden.clone();
    assert!(update(&mut hidden, Msg::Palette(PaletteMsg::Confirm)).is_empty());
    assert_eq!(hidden, before);
}

#[test]
fn confirming_file_jump_from_guide_switches_to_code_before_selecting() {
    let mut state = workspace_state();
    update(&mut state, Msg::SetTab(Tab::Guide));
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query("@".to_string())));
    let index = state
        .palette
        .as_ref()
        .expect("palette")
        .items
        .iter()
        .position(|item| item.command == Command::JumpToFile(1))
        .expect("file item");
    update(&mut state, Msg::Palette(PaletteMsg::Move(index as i32)));
    update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    assert!(state.palette.is_none());
    assert!(matches!(
        state.route,
        reviu_core::app::state::Route::Workspace { tab: Tab::Code, .. }
    ));
    let open = state.open.as_ref().expect("open workspace");
    assert!(open.selected.contains(&1));
    assert_eq!(open.scroll_to.map(|scroll| scroll.row), Some(0));
}

#[test]
fn confirming_a_command_does_what_its_message_does() {
    let plain = state_with_workspaces(&["a", "b"]);
    assert_confirm_matches(
        &plain,
        "",
        &Command::OpenWorkspace("b".to_string()),
        Msg::OpenWorkspace("b".to_string()),
    );
    assert_confirm_matches(
        &plain,
        "",
        &Command::SetTheme(ThemeChoice::Dark),
        Msg::SetTheme(ThemeChoice::Dark),
    );

    let workspace = workspace_state();
    assert_confirm_matches(
        &workspace,
        "@",
        &Command::JumpToFile(1),
        Msg::ClickFile {
            file: 1,
            shift: false,
            toggle: false,
        },
    );
    assert_confirm_matches(&workspace, "", &Command::GoHome, Msg::GoHome);
    assert_confirm_matches(&workspace, ">", &Command::Reload, Msg::Reload);
    assert_confirm_matches(
        &workspace,
        ">Enviar feedback",
        &Command::SendFeedback,
        Msg::Feedback(reviu_core::app::state::feedback::FeedbackMsg::Open),
    );
    assert_confirm_matches(
        &workspace,
        "",
        &Command::SetTab(reviu_core::app::state::Tab::Guide),
        Msg::SetTab(reviu_core::app::state::Tab::Guide),
    );
    assert_confirm_matches(
        &workspace,
        "",
        &Command::SetLayout(DiffLayout::Split),
        Msg::SetLayout(DiffLayout::Split),
    );
    assert_confirm_matches(
        &workspace,
        "",
        &Command::SetWrapCode(false),
        Msg::SetWrapCode(false),
    );
    assert_confirm_matches(
        &workspace,
        "",
        &Command::ToggleReviewed,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );

    let mut selected = workspace.clone();
    update(
        &mut selected,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    assert_confirm_matches(
        &selected,
        "",
        &Command::MarkSelectedSeen,
        Msg::MarkSelectedSeen,
    );

    let mut reviewed = workspace.clone();
    update(
        &mut reviewed,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    assert_confirm_matches(
        &reviewed,
        "",
        &Command::ToggleReviewed,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: false,
        },
    );

    let hidden_review = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let hidden = state_with_entries(vec![
        entry("a"),
        WorkspaceEntry {
            workspace: ws("h", "h-head"),
            review: hidden_review,
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        },
    ]);
    assert_confirm_matches(
        &hidden,
        "",
        &Command::ShowHidden(true),
        Msg::ShowHidden(true),
    );
    let mut showing = hidden.clone();
    update(&mut showing, Msg::ShowHidden(true));
    assert_confirm_matches(
        &showing,
        "",
        &Command::ShowHidden(false),
        Msg::ShowHidden(false),
    );
}

#[test]
fn palette_omits_review_commands_when_review_load_failed_and_keeps_mutation_guards() {
    let mut state = state_with_entries(vec![WorkspaceEntry {
        review_error: Some("review broken".to_string()),
        ..entry("a")
    }]);
    open_diff(&mut state, "a", diff_of(&["a.rs"], "a-head"));
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    for query in ["", ">"] {
        let list = items(&state, query);
        assert!(!list.iter().any(|item| {
            matches!(
                item.command,
                Command::ToggleReviewed | Command::MarkSelectedSeen
            )
        }));
    }

    let review = state.workspaces[0].review.clone();
    let collapsed = state.open.as_ref().expect("open").collapsed.clone();
    let effects = update(
        &mut state,
        Msg::SetReviewed {
            workspace: "a".to_string(),
            reviewed: true,
        },
    );
    assert!(effects.is_empty());
    let effects = update(&mut state, Msg::MarkSelectedSeen);
    assert!(effects.is_empty());
    assert_eq!(state.workspaces[0].review, review);
    assert_eq!(state.open.as_ref().expect("open").collapsed, collapsed);
}

#[test]
fn repo_loaded_refreshes_open_palette_and_drops_stale_review_actions() {
    let mut state = workspace_state();
    update(
        &mut state,
        Msg::ClickFile {
            file: 0,
            shift: false,
            toggle: false,
        },
    );
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query(">".to_string())));
    let before = &state.palette.as_ref().expect("palette").items;
    assert!(
        before
            .iter()
            .any(|item| item.command == Command::ToggleReviewed)
    );
    assert!(
        before
            .iter()
            .any(|item| item.command == Command::MarkSelectedSeen)
    );

    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![WorkspaceEntry {
                review_error: Some("review broken".to_string()),
                ..entry("a")
            }],
        ))),
    );

    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.query, ">");
    assert_eq!(palette.items, items(&state, ">"));
    assert!(!palette.items.iter().any(|item| matches!(
        item.command,
        Command::ToggleReviewed | Command::MarkSelectedSeen
    )));
}

#[test]
fn repo_loaded_preserves_nonfirst_highlighted_command_across_reloads() {
    let mut state = state_with_workspaces(&["a", "b"]);
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Move(1)));
    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.selected, 1);
    assert_eq!(
        palette.items[palette.selected].command,
        Command::OpenWorkspace("b".to_string())
    );

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("a"), entry("b")]))),
    );
    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.query, "");
    assert_eq!(palette.selected, 1);
    assert_eq!(palette.items, items(&state, ""));
    assert_eq!(
        palette.items[palette.selected].command,
        Command::OpenWorkspace("b".to_string())
    );

    update(
        &mut state,
        Msg::RepoLoaded(Ok((repo(), vec![entry("c"), entry("a"), entry("b")]))),
    );
    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.selected, 2);
    assert_eq!(
        palette.items[palette.selected].command,
        Command::OpenWorkspace("b".to_string())
    );
}

#[test]
fn repo_loaded_closes_palette_when_highlighted_command_disappears() {
    let mut state = workspace_state();
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(&mut state, Msg::Palette(PaletteMsg::Query(">".to_string())));
    let index = state
        .palette
        .as_ref()
        .expect("palette")
        .items
        .iter()
        .position(|item| item.command == Command::ToggleReviewed)
        .expect("review action");
    update(&mut state, Msg::Palette(PaletteMsg::Move(index as i32)));
    assert_eq!(state.palette.as_ref().expect("palette").selected, index);

    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo(),
            vec![
                WorkspaceEntry {
                    review_error: Some("review broken".to_string()),
                    ..entry("a")
                },
                entry("b"),
            ],
        ))),
    );
    assert!(state.palette.is_none());
    let before = state.clone();
    let effects = update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    assert!(effects.is_empty());
    assert_eq!(state, before);
}

#[test]
fn repo_loaded_fills_empty_palette_and_keeps_query_open() {
    let mut state = state_with_workspaces(&["a"]);
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query("zz".to_string())),
    );
    assert!(state.palette.as_ref().expect("palette").items.is_empty());

    update(&mut state, Msg::RepoLoaded(Ok((repo(), vec![entry("zz")]))));
    let palette = state.palette.as_ref().expect("palette");
    assert_eq!(palette.query, "zz");
    assert_eq!(palette.selected, 0);
    assert_eq!(palette.items, items(&state, "zz"));
    assert_eq!(palette.items.len(), 1);
}

#[test]
fn confirm_with_empty_items_closes_without_effects() {
    let mut state = workspace_state();
    let settings = state.settings.clone();
    update(&mut state, Msg::Palette(PaletteMsg::Open));
    update(
        &mut state,
        Msg::Palette(PaletteMsg::Query("zzzz".to_string())),
    );
    let effects = update(&mut state, Msg::Palette(PaletteMsg::Confirm));
    assert!(effects.is_empty());
    assert!(state.palette.is_none());
    assert_eq!(state.settings, settings);
}
