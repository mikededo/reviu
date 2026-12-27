use super::*;
use crate::app::state::{
    DiffStats, Load, Msg, OpenWorkspace, WorkspaceEntry, rebuild_rows, update,
};
use crate::domain::diff::parse_git_patch;
use crate::domain::files::FileText;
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
    rebuild_rows(&mut state);
    state
}

fn send(state: &mut AppState, message: Message) -> Vec<Effect> {
    update(state, Msg::Names(Box::new(message)))
}

fn ask(state: &mut AppState, ask: NameAsk) -> Vec<Effect> {
    ask_at(state, ask, 1)
}

fn ask_at(state: &mut AppState, ask: NameAsk, line: u32) -> Vec<Effect> {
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
                line,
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

fn heading(ask: NameAsk, side: Side) -> NameEvent {
    NameEvent::Heading(NameHeading {
        ask,
        side,
        certainty: Certainty::ByName,
    })
}

fn read(state: &mut AppState, text: &str) {
    let request = state
        .name_reading()
        .and_then(|reading| reading.file.as_ref())
        .expect("file asked for")
        .request;
    send(
        state,
        Message::File {
            request,
            result: Ok(Arc::new(FileContent::Text(FileText::new(text.into())))),
        },
    );
}

fn refresh(state: &mut AppState, head: &str, patch: &str) -> Vec<Effect> {
    let diff = Arc::new(Diff {
        range: DiffRange {
            base: CommitId::new("other-base"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(patch).expect("diff"),
    });
    state.open.as_mut().expect("diff").diff = Load::Ready(diff);
    rebuild_rows(state);
    update(state, Msg::DismissNotice)
}

#[test]
fn an_answer_shows_its_first_site_from_the_range_it_was_searched_in() {
    let mut state = reviewing();
    let effects = ask(&mut state, NameAsk::Definition);
    let id = request(&state);
    assert!(
        matches!(effects.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Search {
        workspace, range, changed, ..
    } if workspace.head.commit.as_str() == "head" && range.base.as_str() == "other-base" && range.head.as_str() == "other-head" && changed == &[RepoPath::new("a.rs")]))
    );
    assert_eq!(state.name_row(), Some(3));
    refresh(
        &mut state,
        "refreshed-head",
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,2 @@\n-foo();\n+new();\n+bar();\n",
    );
    assert_eq!(state.name_row(), Some(4), "the answer follows its line");
    let effects = end(
        &mut state,
        id,
        vec![
            heading(NameAsk::Definition, Side::New),
            NameEvent::Sites(vec![site(9)]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(
        matches!(effects.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Open { range, side: Side::New, path, .. }
        if range.head.as_str() == "other-head" && path.as_str() == "a.rs"))
    );
    let reading = state.name_reading().expect("definition");
    assert!(!reading.expanded);
    assert_eq!(
        match_warning(reading.heading.expect("heading")),
        Some("Coincide solo el nombre")
    );
    send(&mut state, Message::Expand);
    refresh(
        &mut state,
        "without-the-line",
        "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,1 +1,1 @@\n-foo();\n+other();\n",
    );
    assert!(
        state.name_reading().is_some(),
        "a refresh does not take away the file being read"
    );
    send(&mut state, Message::Escape);
    assert!(state.name_reading().is_none(), "its line is gone");
}

#[test]
fn moving_through_streamed_sites_reads_each_file_once() {
    let mut state = reviewing();
    ask(&mut state, NameAsk::Uses);
    let id = request(&state);
    let first = send(
        &mut state,
        Message::Answer {
            request: id,
            events: vec![
                heading(NameAsk::Uses, Side::Old),
                NameEvent::Sites(vec![site(9), site(11)]),
            ],
            end: None,
        },
    );
    assert!(
        matches!(first.as_slice(), [Effect::Names(work)] if matches!(work.as_ref(), Work::Open { range, side: Side::Old, path, .. }
        if range.base.as_str() == "other-base" && path.as_str() == "a.rs"))
    );
    assert!(send(&mut state, Message::Move(1)).is_empty());
    assert!(send(&mut state, Message::Move(-1)).is_empty());
    read(&mut state, &"fn bar() {}\n".repeat(11));
    assert!(send(&mut state, Message::Move(1)).is_empty());
    let mut elsewhere = site(12);
    elsewhere.path = RepoPath::new("b.rs");
    assert!(
        end(
            &mut state,
            id,
            vec![NameEvent::Sites(vec![elsewhere])],
            Ok(NameEnd::Capped)
        )
        .is_empty()
    );
    let reading = state.name_reading().expect("uses");
    assert!(reading.capped);
    assert_eq!(reading.selected, 1);
    let file = reading.file.as_ref().expect("same file");
    assert!(file.site.line == 11 && file.content.is_some());
    assert_eq!(send(&mut state, Message::Move(5)).len(), 1);
    assert_eq!(state.name_reading().expect("uses").selected, 2);
    send(&mut state, Message::Expand);
    send(&mut state, Message::Escape);
    assert!(
        state
            .name_reading()
            .is_some_and(|reading| !reading.expanded && reading.selected == 2)
    );
    send(&mut state, Message::Escape);
    assert!(state.name_reading().is_none());
}

#[test]
fn each_site_is_checked_in_the_file_it_shares() {
    let mut state = reviewing();
    ask(&mut state, NameAsk::Uses);
    let id = request(&state);
    end(
        &mut state,
        id,
        vec![
            heading(NameAsk::Uses, Side::New),
            NameEvent::Sites(vec![site(1), site(2)]),
        ],
        Ok(NameEnd::Complete),
    );
    let holds = |state: &AppState| {
        let file = state
            .name_reading()
            .and_then(|reading| reading.file.as_ref());
        file.and_then(|file| file.content.as_ref())
            .map(Result::is_ok)
    };
    read(&mut state, "fn bar() {}\nchanged since\n");
    assert_eq!(holds(&state), Some(true));
    send(&mut state, Message::Move(1));
    assert_eq!(holds(&state), Some(false));
    assert_eq!(send(&mut state, Message::Move(-1)).len(), 1);
}

#[test]
fn an_answer_does_not_move_to_another_line_that_reads_the_same() {
    let twice = "@@ -1,1 +1,4 @@\n-foo();\n+top();\n+bar();\n+mid();\n+bar();\n";
    let shifted = "@@ -1,1 +1,5 @@\n-foo();\n+new();\n+top();\n+bar();\n+mid();\n+bar();\n";
    let once = "@@ -1,1 +1,2 @@\n-foo();\n+mid();\n+bar();\n";
    let file = "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n";
    let mut state = reviewing();
    refresh(&mut state, "twice", &format!("{file}{twice}"));
    ask_at(&mut state, NameAsk::Definition, 2);
    let row = state.name_row().expect("asked row");
    refresh(&mut state, "shifted", &format!("{file}{shifted}"));
    assert_eq!(state.name_row(), Some(row + 1));
    refresh(&mut state, "once", &format!("{file}{once}"));
    assert!(state.name_reading().is_none());

    let replaced = "@@ -1,1 +1,4 @@\n-foo();\n+mid();\n+bar();\n+new();\n+bar();\n";
    refresh(&mut state, "twice again", &format!("{file}{twice}"));
    ask_at(&mut state, NameAsk::Definition, 2);
    refresh(&mut state, "replaced", &format!("{file}{replaced}"));
    assert!(state.name_reading().is_none());
}

#[test]
fn changing_the_list_asks_again_in_the_same_place() {
    let mut state = reviewing();
    ask(&mut state, NameAsk::Definition);
    let first = request(&state);
    assert!(send(&mut state, Message::Show(NameAsk::Definition)).is_empty());
    let effects = send(&mut state, Message::Show(NameAsk::Uses));
    assert!(
        matches!(effects.as_slice(), [Effect::Names(stop), Effect::Names(search)]
        if matches!(stop.as_ref(), Work::Stop(id) if *id == first)
            && matches!(search.as_ref(), Work::Search { query, .. } if query.ask == NameAsk::Uses))
    );
    let reading = state.name_reading().expect("uses");
    assert!(reading.request != first && reading.opened == first && !reading.at_definition);

    ask(&mut state, NameAsk::Definition);
    let id = request(&state);
    end(
        &mut state,
        id,
        vec![heading(NameAsk::Uses, Side::New)],
        Ok(NameEnd::Complete),
    );
    assert!(state.name_reading().expect("uses").at_definition);

    ask(&mut state, NameAsk::Uses);
    let id = request(&state);
    end(
        &mut state,
        id,
        vec![
            heading(NameAsk::Uses, Side::New),
            NameEvent::Sites(vec![site(1), site(5)]),
        ],
        Ok(NameEnd::Complete),
    );
    let reading = state.name_reading().expect("uses of a declaration");
    assert!(!reading.at_definition && reading.definitions == 2);

    let mut own = site(1);
    own.text = Arc::from("bar();");
    own.name = 0..3;
    ask(&mut state, NameAsk::Uses);
    let id = request(&state);
    end(
        &mut state,
        id,
        vec![
            heading(NameAsk::Uses, Side::New),
            NameEvent::Sites(vec![own]),
        ],
        Ok(NameEnd::Complete),
    );
    assert!(state.name_reading().expect("own uses").at_definition);
    assert!(send(&mut state, Message::Show(NameAsk::Definition)).is_empty());
}

#[test]
fn a_site_in_the_diff_can_be_reached_there() {
    let mut state = reviewing();
    for (line, text, reachable) in [
        (1, "bar();", true),
        (1, "baz();", false),
        (9, "bar();", false),
    ] {
        ask(&mut state, NameAsk::Uses);
        let id = request(&state);
        let mut found = site(line);
        found.text = Arc::from(text);
        found.name = 0..3;
        end(
            &mut state,
            id,
            vec![
                heading(NameAsk::Uses, Side::New),
                NameEvent::Sites(vec![found]),
            ],
            Ok(NameEnd::Complete),
        );
        assert_eq!(state.name_site_in_change(), reachable, "{line} {text}");
        update(&mut state, Msg::GoToNameSite);
        assert_eq!(state.name_reading().is_none(), reachable);
    }
}

#[test]
fn an_answer_closes_when_its_line_is_folded_away() {
    let mut state = reviewing();
    ask(&mut state, NameAsk::Definition);
    let id = request(&state);
    let effects = update(&mut state, Msg::ToggleCollapsed(0));
    assert!(effects.iter().any(|effect| matches!(effect, Effect::Names(work) if matches!(work.as_ref(), Work::Stop(stopped) if *stopped == id))));
    assert!(state.name_reading().is_none());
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
        assert!(reading.file.is_none() && !reading.searching);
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
    let mut call = site(9);
    call.text = Arc::from("bar();");
    call.name = 0..3;
    assert!(has_site("let a = bar();", &call));
    assert!(!has_site("rebar();", &call));
}
