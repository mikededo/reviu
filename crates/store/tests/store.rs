use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::PathBuf;

use reviu_core::domain::fnv1a_64;
use reviu_core::domain::guide::GuideResponse;
use reviu_core::domain::review::{Anchor, Comment, FeedbackThread, Side, Target, WorkspaceReview};
use reviu_core::domain::settings::{DiffLayout, Settings, ThemeChoice};
use reviu_core::domain::theme::{Appearance, CustomTheme, ThemeId};
use reviu_core::domain::workspace::{CommitId, Repo, RepoPath};
use reviu_core::ports::{GuideStore, PortError, ReviewStore, SettingsStore};
use reviu_store::FsStore;
use tempfile::tempdir;

fn repo(name: &str, root: &str) -> Repo {
    Repo {
        root: PathBuf::from(root),
        name: name.to_string(),
    }
}

fn head(hex: &str) -> CommitId {
    CommitId::new(hex)
}

fn save_review(store: &FsStore, repo: &Repo, ws: &str, review: &WorkspaceReview) {
    ReviewStore::save(store, repo, ws, review).unwrap();
}

fn load_review(store: &FsStore, repo: &Repo, ws: &str) -> WorkspaceReview {
    ReviewStore::load(store, repo, ws).unwrap()
}

fn save_settings(store: &FsStore, settings: &Settings) {
    SettingsStore::save(store, settings).unwrap();
}

fn load_settings(store: &FsStore) -> Settings {
    SettingsStore::load(store).unwrap()
}

fn guide_json(workspace: &str, base: &str, head: &str, generated_at: &str) -> String {
    format!(
        r#"{{
  "schema": 1,
  "workspace": "{workspace}",
  "source": {{ "base": "{base}", "head": "{head}", "thread_id": null, "generated_at": "{generated_at}" }},
  "kind": "cleanup",
  "intent": "Remove the bridge.",
  "approach": "Deleted it.",
  "sections": [
    {{
      "kind": "notes",
      "title": "Notes",
      "body": null,
      "items": [
        {{
          "id": "note-1",
          "title": "A note",
          "body": "Body text.",
          "anchors": [],
          "detail": {{ "type": "note" }}
        }}
      ]
    }}
  ]
}}"#
    )
}

#[test]
fn review_round_trip() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");

    let mut review = WorkspaceReview {
        reviewed_at: Some(head("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa")),
        feedback_sent_at: Some(head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb")),
        feedback_thread: Some(FeedbackThread {
            id: "thread-1".into(),
            title: "Task".into(),
            url: "https://example.test/threads/1".into(),
            workspace_path: "/tmp/checkouts/task".into(),
        }),
        hidden: true,
        seen: BTreeMap::from([
            (RepoPath::new("src/a.rs"), 11),
            (RepoPath::new("src/b.rs"), 22),
        ]),
        drafts: vec![Comment {
            id: "c1".to_string(),
            target: Target::Lines(Anchor {
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 3,
                end: 4,
                excerpt: "let x = 1;".to_string(),
            }),
            body: "Consider this.".to_string(),
            made_at: head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        }],
        note: String::new(),
        guide_responses: BTreeMap::from([
            ("note-1".to_string(), GuideResponse::Ok),
            (
                "note-2".to_string(),
                GuideResponse::Comment("yes".to_string()),
            ),
            (
                "note-3".to_string(),
                GuideResponse::Question("why?".to_string()),
            ),
        ]),
    };
    review.seen.insert(RepoPath::new("src/c.rs"), 33);

    save_review(&store, &repo, "ws", &review);
    let loaded = load_review(&store, &repo, "ws");
    assert_eq!(loaded, review);
}

#[test]
fn a_replacement_inherits_the_disk_review_but_not_its_feedback_destination() {
    use reviu_core::app::state::feedback::{FeedbackEffect, FeedbackMsg, panel};
    use reviu_core::app::state::{AppState, Effect, Load, Msg, WorkspaceEntry, update};
    use reviu_core::domain::workspace::{ChangeId, Revision, Workspace};
    use reviu_core::ports::ThreadInfo;

    let dir = tempdir().unwrap();
    let repo = repo("demo", "/tmp/one/demo");
    let receipt = FeedbackThread {
        id: "old".into(),
        title: "Original thread".into(),
        url: "https://example.test/old".into(),
        workspace_path: "/checkouts/original".into(),
    };
    let sent_head = head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let review = WorkspaceReview {
        feedback_thread: Some(receipt.clone()),
        feedback_sent_at: Some(sent_head.clone()),
        note: "Recovered draft material".into(),
        ..WorkspaceReview::default()
    };
    save_review(&FsStore::new(dir.path().into()), &repo, "ws", &review);
    let loaded = load_review(&FsStore::new(dir.path().into()), &repo, "ws");
    assert_eq!(loaded, review);
    let mut state = AppState::new();
    update(
        &mut state,
        Msg::RepoLoaded(Ok((
            repo,
            vec![WorkspaceEntry {
                workspace: Workspace {
                    name: "ws".into(),
                    path: "/checkouts/replacement".into(),
                    is_default: false,
                    head: Revision {
                        commit: sent_head,
                        change: ChangeId::new("replacement"),
                        description: String::new(),
                    },
                },
                review: loaded,
                review_error: None,
                threads: Vec::new(),
                stats: Load::Idle,
            }],
        ))),
    );
    update(&mut state, Msg::OpenWorkspace("ws".into()));
    let effects = update(&mut state, Msg::Feedback(FeedbackMsg::Open));
    let [Effect::Feedback(FeedbackEffect::Candidates { request, .. })] = effects.as_slice() else {
        panic!("expected candidates load")
    };
    update(
        &mut state,
        Msg::Feedback(FeedbackMsg::CandidatesLoaded {
            request: *request,
            result: Ok(vec![ThreadInfo {
                id: receipt.id,
                title: receipt.title,
                url: receipt.url,
                working: false,
                awaiting_user: false,
                here: false,
                updated_at: String::new(),
            }]),
        }),
    );
    let shown = panel(&state).unwrap();
    assert!(shown.target.id.is_none());
    assert!(shown.sent.is_none());
    assert_eq!(
        state.workspaces[0].review, review,
        "the inherited review remains intact"
    );
}

#[test]
fn old_review_without_a_feedback_thread_keeps_its_note_and_sent_revision() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let guide_path = store.path_for(&repo, "ws", &commit).unwrap();
    let workspace_dir = guide_path.parent().unwrap().parent().unwrap();
    fs::create_dir_all(workspace_dir).unwrap();
    fs::write(
        workspace_dir.join("review.json"),
        r#"{"note":"A saved note","feedback_sent_at":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}"#,
    )
    .unwrap();
    let loaded = load_review(&store, &repo, "ws");
    assert_eq!(loaded.note, "A saved note");
    assert_eq!(loaded.feedback_sent_at, Some(commit));
    assert_eq!(loaded.feedback_thread, None);
}

#[test]
fn missing_review_gives_default() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    assert_eq!(load_review(&store, &repo, "ws"), WorkspaceReview::default());
}

#[test]
fn corrupt_review_is_invalid_and_left_unchanged() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let path = store
        .path_for(
            &repo,
            "ws",
            &head("1111111111111111111111111111111111111111"),
        )
        .unwrap();
    let file = path.parent().unwrap().parent().unwrap().join("review.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = "{ this is not json";
    fs::write(&file, original).unwrap();

    let error = ReviewStore::load(&store, &repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains(&file.display().to_string()));
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn settings_round_trip_and_default() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    assert_eq!(load_settings(&store), Settings::default());

    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        compact_headers: true,
        hide_generated: true,
        hide_lockfiles: true,
        hide_empty: true,
        ..Settings::default()
    };
    save_settings(&store, &settings);
    assert_eq!(load_settings(&store), settings);
}

#[test]
fn corrupt_settings_is_invalid() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    fs::write(dir.path().join("settings.json"), "not json").unwrap();
    let error = SettingsStore::load(&store).unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
}

#[test]
fn save_leaves_no_temporary_file() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    save_review(&store, &repo, "ws", &WorkspaceReview::default());
    save_settings(
        &store,
        &Settings {
            theme: ThemeChoice::Light,
            layout: DiffLayout::Unified,
            ..Settings::default()
        },
    );

    let review_file = dir
        .path()
        .join("repos")
        .join(format!("demo-{:016x}", fnv1a_64(b"/tmp/one/demo")))
        .join(format!("ws-{:016x}", fnv1a_64(b"ws")))
        .join("review.json");
    for path in [dir.path().join("settings.json"), review_file] {
        let parent = path.parent().unwrap();
        assert!(path.is_file());
        for entry in fs::read_dir(parent).unwrap() {
            let name = entry.unwrap().file_name();
            assert!(
                !name.to_string_lossy().starts_with(".tmp"),
                "temporary file left behind: {}",
                name.to_string_lossy()
            );
        }
    }
}

#[test]
fn same_name_different_roots_use_different_directories() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let first = repo("demo", "/tmp/one/demo");
    let second = repo("demo", "/tmp/two/demo");
    let commit = head("1111111111111111111111111111111111111111");

    save_review(&store, &first, "ws", &WorkspaceReview::default());
    save_review(&store, &second, "ws", &WorkspaceReview::default());

    assert_ne!(
        store.path_for(&first, "ws", &commit).unwrap(),
        store.path_for(&second, "ws", &commit).unwrap()
    );
    let repo_dirs: Vec<_> = fs::read_dir(dir.path().join("repos"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .collect();
    assert_eq!(repo_dirs.len(), 2);
}

#[test]
fn workspace_name_collisions_use_different_directories() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("1111111111111111111111111111111111111111");

    let first = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };
    let second = WorkspaceReview::default();

    save_review(&store, &repo, "a/b", &first);
    save_review(&store, &repo, "a_b", &second);

    assert_eq!(load_review(&store, &repo, "a/b"), first);
    assert_eq!(load_review(&store, &repo, "a_b"), second);
    assert_ne!(
        store.path_for(&repo, "a/b", &commit).unwrap(),
        store.path_for(&repo, "a_b", &commit).unwrap()
    );

    let sanitized = store.path_for(&repo, "a/b", &commit).unwrap();
    assert_eq!(
        sanitized,
        dir.path()
            .join("repos")
            .join(format!("demo-{:016x}", fnv1a_64(b"/tmp/one/demo")))
            .join(format!("a_b-{:016x}", fnv1a_64(b"a/b")))
            .join("guides")
            .join("1111111111111111111111111111111111111111.json")
    );
}

#[test]
fn workspace_keys_round_trip_case_and_sanitized_variants() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("1111111111111111111111111111111111111111");
    let old_collision = format!("a_b-{:08x}", fnv1a_64(b"a/b") as u32);
    let names = [
        "Feature",
        "feature",
        "a/b",
        "a_b",
        old_collision.as_str(),
        ".hidden",
        "..",
    ];

    let mut paths = BTreeSet::new();
    for (index, name) in names.into_iter().enumerate() {
        let review = WorkspaceReview {
            hidden: index % 2 == 0,
            seen: BTreeMap::from([(RepoPath::new(format!("src/{index}.rs")), index as u64)]),
            ..WorkspaceReview::default()
        };
        save_review(&store, &repo, name, &review);
        assert_eq!(load_review(&store, &repo, name), review);
        assert!(paths.insert(store.path_for(&repo, name, &commit).unwrap()));
    }
    assert_eq!(paths.len(), names.len());
}

#[test]
fn long_keys_use_bounded_safe_prefixes() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let long_repo = "r".repeat(300);
    let repo = repo(&long_repo, "/tmp/one/demo");
    let long_workspace = "w".repeat(300);
    let commit = head("1111111111111111111111111111111111111111");
    let review = WorkspaceReview {
        hidden: true,
        ..WorkspaceReview::default()
    };

    save_review(&store, &repo, &long_workspace, &review);
    assert_eq!(load_review(&store, &repo, &long_workspace), review);

    let path = store.path_for(&repo, &long_workspace, &commit).unwrap();
    let workspace_dir = path.parent().unwrap().parent().unwrap();
    let repo_dir = workspace_dir.parent().unwrap();
    for name in [
        workspace_dir.file_name().unwrap(),
        repo_dir.file_name().unwrap(),
    ] {
        assert!(name.to_string_lossy().len() <= 81);
    }
}

#[test]
fn save_preserves_unrelated_files_in_the_same_directory() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let unrelated = dir.path().join(".tmp-other-writer");
    fs::write(&unrelated, "keep").unwrap();

    save_settings(&store, &Settings::default());

    assert_eq!(fs::read_to_string(&unrelated).unwrap(), "keep");
}

#[test]
fn path_for_matches_layout() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("0123456789abcdef0123456789abcdef01234567");

    let path = store.path_for(&repo, "feature-x", &commit).unwrap();
    let expected = dir
        .path()
        .join("repos")
        .join(format!("demo-{:016x}", fnv1a_64(b"/tmp/one/demo")))
        .join(format!("feature-x-{:016x}", fnv1a_64(b"feature-x")))
        .join("guides")
        .join("0123456789abcdef0123456789abcdef01234567.json");
    assert_eq!(path, expected);
    assert!(!path.exists());
}

#[test]
fn path_for_rejects_non_full_hex_commit_ids() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");

    for invalid in [
        "",
        "short",
        "lxyyknwzltxmykpwnktyyqxsxusoxwtp",
        "../../../etc/passwd",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa/",
        "gggggggggggggggggggggggggggggggggggggggg",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    ] {
        let error = store.path_for(&repo, "ws", &head(invalid)).unwrap_err();
        assert!(
            matches!(error, PortError::InvalidData(_)),
            "expected invalid data for {invalid:?}, got {error}"
        );
    }
}

#[test]
fn latest_skips_non_full_hex_file_identity_before_ranking() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let base = "1111111111111111111111111111111111111111";
    let valid_head = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let non_hex_head = "gggggggggggggggggggggggggggggggggggggggg";

    let valid_path = store.path_for(&repo, "ws", &head(valid_head)).unwrap();
    let guides = valid_path.parent().unwrap();
    fs::create_dir_all(guides).unwrap();
    fs::write(
        &valid_path,
        guide_json("ws", base, valid_head, "2026-12-15T20:00:00Z"),
    )
    .unwrap();
    fs::write(
        guides.join("short.json"),
        guide_json("ws", base, "short", "2026-12-15T21:00:00Z"),
    )
    .unwrap();
    fs::write(
        guides.join(format!("{non_hex_head}.json")),
        guide_json("ws", base, non_hex_head, "2026-12-15T21:05:00Z"),
    )
    .unwrap();
    fs::write(
        guides.join("..json"),
        guide_json("ws", base, "..", "2026-12-15T21:10:00Z"),
    )
    .unwrap();

    let guide = store.latest(&repo, "ws").unwrap().unwrap();
    assert_eq!(guide.source.head, head(valid_head));
    assert_eq!(guide.source.generated_at, "2026-12-15T20:00:00Z");
}

#[test]
fn latest_non_full_hex_identity_alone_is_invalid_data() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let base = "1111111111111111111111111111111111111111";
    let valid_path = store
        .path_for(
            &repo,
            "ws",
            &head("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
        )
        .unwrap();
    let guides = valid_path.parent().unwrap();
    fs::create_dir_all(guides).unwrap();
    let path = guides.join("short.json");
    fs::write(
        &path,
        guide_json("ws", base, "short", "2026-12-15T20:00:00Z"),
    )
    .unwrap();

    let error = store.latest(&repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains(&path.display().to_string()));
}

#[test]
fn review_and_settings_with_unknown_fields_are_invalid() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let guide_path = store
        .path_for(
            &repo,
            "ws",
            &head("1111111111111111111111111111111111111111"),
        )
        .unwrap();
    let workspace_dir = guide_path.parent().unwrap().parent().unwrap();
    fs::create_dir_all(workspace_dir).unwrap();
    fs::write(workspace_dir.join("review.json"), r#"{"draftz":[]}"#).unwrap();
    let error = ReviewStore::load(&store, &repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));

    fs::write(
        workspace_dir.join("review.json"),
        r#"{
  "drafts": [
    {
      "id": "c1",
      "target": { "file": "src/a.rs" },
      "body": "Consider this.",
      "made_at": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
      "extra": true
    }
  ]
}"#,
    )
    .unwrap();
    let error = ReviewStore::load(&store, &repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));

    fs::write(dir.path().join("settings.json"), r#"{"draftz":true}"#).unwrap();
    let error = SettingsStore::load(&store).unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
}

#[test]
fn latest_picks_newest_guide_and_skips_invalid() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let head_new = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let head_old = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let base_commit = "1111111111111111111111111111111111111111";

    let new_path = store.path_for(&repo, "ws", &head(head_new)).unwrap();
    let old_path = store.path_for(&repo, "ws", &head(head_old)).unwrap();
    fs::create_dir_all(new_path.parent().unwrap()).unwrap();
    fs::write(
        &old_path,
        guide_json("ws", base_commit, head_old, "2026-12-15T20:00:00Z"),
    )
    .unwrap();
    fs::write(
        &new_path,
        guide_json("ws", base_commit, head_new, "2026-12-15T20:10:00Z"),
    )
    .unwrap();
    fs::write(new_path.parent().unwrap().join("broken.json"), "{ nope").unwrap();

    let guide = store.latest(&repo, "ws").unwrap().unwrap();
    assert_eq!(guide.source.head, head(head_new));
    assert_eq!(guide.source.generated_at, "2026-12-15T20:10:00Z");
}

#[test]
fn latest_returns_none_without_files() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");

    assert!(store.latest(&repo, "ws").unwrap().is_none());

    let guides = store
        .path_for(
            &repo,
            "ws",
            &head("1111111111111111111111111111111111111111"),
        )
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf();
    fs::create_dir_all(&guides).unwrap();
    assert!(store.latest(&repo, "ws").unwrap().is_none());
}

#[test]
fn latest_all_invalid_is_invalid_data() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("1111111111111111111111111111111111111111");
    let path = store.path_for(&repo, "ws", &commit).unwrap();
    let guides = path.parent().unwrap();
    fs::create_dir_all(guides).unwrap();
    let first_bad = guides.join("aaa.json");
    fs::write(&first_bad, "{ nope").unwrap();
    fs::write(guides.join("bbb.json"), "[]").unwrap();

    let error = store.latest(&repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains(&first_bad.display().to_string()));
}

#[test]
fn latest_skips_wrong_workspace_head_identity_and_invalid_guides() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let base = "1111111111111111111111111111111111111111";
    let valid_head = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let wrong_workspace_head = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let wrong_head_head = "cccccccccccccccccccccccccccccccccccccccc";
    let bad_schema_head = "dddddddddddddddddddddddddddddddddddddddd";
    let bad_detail_head = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
    let bad_time_head = "ffffffffffffffffffffffffffffffffffffffff";

    let write_guide = |head_hex: &str, json: String| {
        let path = store.path_for(&repo, "ws", &head(head_hex)).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, json).unwrap();
    };

    write_guide(
        valid_head,
        guide_json("ws", base, valid_head, "2026-12-15T20:00:00Z"),
    );
    write_guide(
        wrong_workspace_head,
        guide_json("other", base, wrong_workspace_head, "2026-12-15T21:00:00Z"),
    );
    write_guide(
        wrong_head_head,
        guide_json("ws", base, valid_head, "2026-12-15T21:05:00Z"),
    );
    write_guide(
        bad_schema_head,
        guide_json("ws", base, bad_schema_head, "2026-12-15T21:10:00Z")
            .replace("\"schema\": 1", "\"schema\": 2"),
    );
    write_guide(
        bad_detail_head,
        guide_json("ws", base, bad_detail_head, "2026-12-15T21:20:00Z")
            .replace("\"kind\": \"notes\"", "\"kind\": \"decisions\""),
    );
    write_guide(
        bad_time_head,
        guide_json("ws", base, bad_time_head, "not-a-timestamp"),
    );

    let guide = store.latest(&repo, "ws").unwrap().unwrap();
    assert_eq!(guide.source.head, head(valid_head));
    assert_eq!(guide.source.generated_at, "2026-12-15T20:00:00Z");
}

#[test]
fn latest_wrong_identity_alone_is_invalid_data() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let base = "1111111111111111111111111111111111111111";
    let commit = head("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
    let path = store.path_for(&repo, "ws", &commit).unwrap();
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        guide_json("other", base, commit.as_str(), "2026-12-15T20:00:00Z"),
    )
    .unwrap();

    let error = store.latest(&repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains(&path.display().to_string()));
}

#[test]
fn latest_ranks_generated_at_as_instant_with_offsets_and_fractions() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let base = "1111111111111111111111111111111111111111";
    let offset_head = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let whole_seconds_head = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let fractional_head = "cccccccccccccccccccccccccccccccccccccccc";

    let entries = [
        (offset_head, "2026-12-15T20:10:00.5+02:00"),
        (whole_seconds_head, "2026-12-15T18:30:00Z"),
        (fractional_head, "2026-12-15T18:30:00.25Z"),
    ];
    for (head_hex, generated_at) in entries {
        let path = store.path_for(&repo, "ws", &head(head_hex)).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, guide_json("ws", base, head_hex, generated_at)).unwrap();
    }

    let guide = store.latest(&repo, "ws").unwrap().unwrap();
    assert_eq!(guide.source.head, head(fractional_head));
    assert_eq!(guide.source.generated_at, "2026-12-15T18:30:00.25Z");
}

#[test]
fn settings_round_trip_with_custom_themes_and_assignments() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        compact_headers: true,
        hide_generated: true,
        hide_lockfiles: false,
        hide_empty: true,
        themes: vec![CustomTheme {
            id: ThemeId::new("theme-1"),
            name: "Mine".to_string(),
            base: Appearance::Dark,
            tokens: BTreeMap::from([
                ("reviu.accent".to_string(), "#aabbcc".to_string()),
                ("reviu.font.line.doc".to_string(), "21.87".to_string()),
            ]),
        }],
        dark_theme: Some(ThemeId::new("theme-1")),
        light_theme: None,
    };
    save_settings(&store, &settings);
    assert_eq!(load_settings(&store), settings);
}

#[test]
fn old_settings_file_without_theme_fields_loads_with_defaults() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let original = r#"{"theme":"dark","layout":"split","compact_headers":true,"hide_generated":false,"hide_lockfiles":true,"hide_empty":false}"#;
    fs::write(dir.path().join("settings.json"), original).unwrap();
    let loaded = load_settings(&store);
    assert_eq!(
        loaded,
        Settings {
            theme: ThemeChoice::Dark,
            layout: DiffLayout::Split,
            compact_headers: true,
            hide_generated: false,
            hide_lockfiles: true,
            hide_empty: false,
            ..Settings::default()
        }
    );
    assert!(loaded.themes.is_empty());
    assert!(loaded.dark_theme.is_none());
    assert!(loaded.light_theme.is_none());
    assert_eq!(
        fs::read_to_string(dir.path().join("settings.json")).unwrap(),
        original
    );
}
