use super::*;
use crate::app::state::{DiffStats, Load, Msg, OpenWorkspace, WorkspaceEntry, update};
use crate::domain::diff::{Diff, parse_git_patch};
use crate::domain::workspace::{ChangeId, Repo, Revision};

fn reviewing() -> AppState {
    let mut state = AppState::new();
    state.repo = Load::Ready(Repo {
        root: "/repo".into(),
        name: "repo".into(),
    });
    state.workspaces = ["a", "b"]
        .into_iter()
        .map(|name| WorkspaceEntry {
            workspace: Workspace {
                name: name.into(),
                path: format!("/repo/{name}").into(),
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
            stats: Load::Ready(DiffStats::default()),
        })
        .collect();
    state.route = Route::Workspace {
        name: "a".into(),
        tab: Tab::Code,
    };
    let mut open = OpenWorkspace::new("a".into(), 1);
    open.comparison = Comparison::Range {
        base: CommitId::new("other-base"),
        head: Some(CommitId::new("other-head")),
    };
    let files = parse_git_patch(
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-foo();\n+bar();\n",
    )
    .expect("diff");
    open.diff = Load::Ready(Arc::new(Diff {
        range: DiffRange {
            base: CommitId::new("other-base"),
            head: CommitId::new("other-head"),
        },
        files,
    }));
    state.open = Some(open);
    state
}

fn send(state: &mut AppState, message: Message) -> Vec<Effect> {
    update(state, Msg::Names(Box::new(message)))
}

fn ask(state: &mut AppState, ask: NameAsk) -> Vec<Effect> {
    let range = state.name_range().expect("displayed range").clone();
    send(
        state,
        Message::Ask {
            range,
            query: NameQuery {
                name: "bar".into(),
                ask,
                side: Side::New,
                path: RepoPath::new("a.rs"),
                line: 1,
                column: 0,
            },
        },
    )
}

fn end(
    state: &mut AppState,
    request: u64,
    events: Vec<NameEvent>,
    result: Result<NameEnd, String>,
) -> Vec<Effect> {
    send(
        state,
        Message::Answer {
            request,
            events,
            end: Some(result),
        },
    )
}

fn request(state: &AppState) -> u64 {
    state.name_reading().expect("question").request
}

fn site(line: u32) -> NameSite {
    NameSite {
        path: RepoPath::new("a.rs"),
        line,
        text: Arc::from("fn bar() {}"),
        name: 3..6,
        defines: true,
    }
}

#[test]
fn a_single_definition_opens_in_the_range_it_was_searched_in() {
    let mut state = reviewing();
    let effects = ask(&mut state, NameAsk::Definition);
    let id = request(&state);
    assert!(
        matches!(effects.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Search {
        workspace, range, changed, ..
    } if workspace.head.commit.as_str() == "head" && range.base.as_str() == "other-base" && range.head.as_str() == "other-head" && changed == &[RepoPath::new("a.rs")]))
    );
    let Load::Ready(diff) = &mut state.open.as_mut().expect("diff").diff else {
        panic!("shown diff")
    };
    Arc::make_mut(diff).range.head = CommitId::new("refreshed-head");
    let effects = end(
        &mut state,
        id,
        vec![
            NameEvent::Heading(NameHeading {
                ask: NameAsk::Definition,
                side: Side::New,
                certainty: Certainty::ByName,
            }),
            NameEvent::Sites(vec![site(9)]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(
        matches!(effects.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Open { range, side: Side::New, site, .. }
        if range.head.as_str() == "other-head" && site.line == 9))
    );
    let reading = state.name_reading().expect("opened definition");
    assert!(!reading.panel);
    assert_eq!(
        match_warning(reading.heading.expect("heading")),
        Some("Coincide solo el nombre")
    );
    send(&mut state, Message::Escape);
    assert!(state.name_reading().is_none());
}

#[test]
fn candidates_and_streamed_uses_keep_selection_and_return_to_the_panel() {
    for ask_kind in [NameAsk::Definition, NameAsk::Uses] {
        let mut state = reviewing();
        ask(&mut state, ask_kind);
        let id = request(&state);
        send(
            &mut state,
            Message::Answer {
                request: id,
                events: vec![
                    NameEvent::Heading(NameHeading {
                        ask: ask_kind,
                        side: Side::Old,
                        certainty: Certainty::ByName,
                    }),
                    NameEvent::Sites(vec![site(9), site(11)]),
                ],
                end: None,
            },
        );
        send(&mut state, Message::Move(1));
        assert!(
            end(
                &mut state,
                id,
                vec![NameEvent::Sites(vec![site(12)])],
                Ok(NameEnd::Capped)
            )
            .is_empty()
        );
        let reading = state.name_reading().expect("panel");
        assert!(reading.panel && reading.capped);
        assert_eq!(reading.selected, 1);
        let opened = send(&mut state, Message::Open(1));
        assert!(
            matches!(opened.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Open { range, side: Side::Old, site, .. }
            if range.base.as_str() == "other-base" && site.line == 11))
        );
        send(&mut state, Message::Escape);
        assert!(
            state
                .name_reading()
                .is_some_and(|reading| reading.panel && reading.file.is_none())
        );
        send(&mut state, Message::Escape);
        assert!(state.name_reading().is_none());
    }
}

#[test]
fn replacing_or_leaving_cancels_the_search_and_ignores_old_replies() {
    let mut state = reviewing();
    ask(&mut state, NameAsk::Definition);
    let first = request(&state);
    let replace = ask(&mut state, NameAsk::Uses);
    assert!(
        matches!(replace.as_slice(), [Effect::Names(stop), Effect::Names(search)]
        if matches!(stop.as_ref(), Work::Stop(id) if *id == first) && matches!(search.as_ref(), Work::Search { .. }))
    );
    let second = request(&state);
    assert!(
        end(
            &mut state,
            first,
            vec![NameEvent::Sites(vec![site(1)])],
            Ok(NameEnd::Complete)
        )
        .is_empty()
    );
    let active = state.name_reading().expect("second question");
    assert!(active.searching && active.sites.is_empty());
    let switched = update(&mut state, Msg::OpenWorkspace("b".into()));
    assert!(switched.iter().any(|effect| matches!(effect, Effect::Names(work) if matches!(work.as_ref(), Work::Stop(id) if *id == second))));
    assert!(
        end(
            &mut state,
            second,
            vec![NameEvent::Sites(vec![site(1)])],
            Ok(NameEnd::Complete)
        )
        .is_empty()
    );
    assert!(state.name_reading().is_none());
}

#[test]
fn empty_and_failed_results_leave_a_notice_not_a_file() {
    let mut state = reviewing();
    for (result, expected) in [
        (Ok(NameEnd::Complete), "No se encontró la definición"),
        (Err("failed".into()), "No se pudo buscar el nombre"),
    ] {
        ask(&mut state, NameAsk::Definition);
        let id = request(&state);
        assert!(end(&mut state, id, Vec::new(), result).is_empty());
        let reading = state.name_reading().expect("notice");
        assert_eq!(reading.notice, Some(expected));
        assert!(reading.file.is_none() && !reading.panel && !reading.searching);
    }
}

#[test]
fn names_keep_source_bytes_when_tabs_and_indent_change_the_display() {
    let line = CodeLine {
        path: &RepoPath::new("a.rs"),
        side: Side::Old,
        number: 3,
        source: "\t\tlet e\u{301} = \"ignore\"; target();",
        display: "let e\u{301} = \"ignore\"; target();".into(),
        stripped: 4,
    };
    let names = line.names(&[0..7, 14..22]);
    let seen: Vec<_> = names
        .iter()
        .map(|name| {
            (
                name.query.name.as_str(),
                name.query.column,
                name.painted.clone(),
            )
        })
        .collect();
    assert_eq!(seen, [("e\u{301}", 6, 4..7), ("target", 22, 20..26)]);
}

#[test]
fn a_site_needs_its_line_as_it_was_found() {
    assert!(has_site("fn bar() {}", &site(9)));
    assert!(!has_site("bar();", &site(9)));
}
