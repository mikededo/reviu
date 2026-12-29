use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use reviu_core::domain::fnv1a_64;
use reviu_core::domain::guide::{
    GUIDE_SCHEMA, Guide, GuideDraft, GuideImage, GuideSource, ImagesVisual, Stop, Visual,
};
use reviu_core::domain::review::{
    Anchor, Comment, FeedbackAnswer, FeedbackThread, SeenMark, Side, StopFingerprint, StopMark,
    Target, WorkspaceReview,
};
use reviu_core::domain::settings::{DiffLayout, FileRules, Settings, ThemeChoice};
use reviu_core::domain::theme::{Appearance, CustomTheme, ThemeId};
use reviu_core::domain::workspace::{CommitId, Repo, RepoPath};
use reviu_core::ports::{
    AnswerStore, ConfigStore, GuideStore, PortError, ReviewStore, SettingsStore, ThreadCandidates,
};
use reviu_store::{FileConfigStore, FsStore};
use tempfile::tempdir;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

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

fn workspace_dir(base: &Path, repo_name: &str, root: &str, workspace: &str) -> PathBuf {
    base.join("repos")
        .join(format!("{repo_name}-{:016x}", fnv1a_64(root.as_bytes())))
        .join(format!(
            "{workspace}-{:016x}",
            fnv1a_64(workspace.as_bytes())
        ))
}

fn guide_with_images(workspace: &str, files: &[&str]) -> Guide {
    Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: workspace.to_string(),
            base: head("1111111111111111111111111111111111111111"),
            head: head("aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
            thread_id: None,
            generated_at: "2026-12-15T20:00:00Z".to_string(),
        },
        guide: GuideDraft {
            title: "Título".to_string(),
            lead: "Entradilla".to_string(),
            stops: vec![Stop {
                id: "parada".to_string(),
                area: "Área".to_string(),
                title: "Título".to_string(),
                lead: "Entradilla".to_string(),
                visual: Some(Visual::Images(ImagesVisual {
                    items: files
                        .iter()
                        .map(|file| GuideImage {
                            label: "Captura".to_string(),
                            file: file.to_string(),
                        })
                        .collect(),
                })),
                ..Stop::default()
            }],
            set_aside: Vec::new(),
        },
    }
}

fn image_files(store: &FsStore, repo: &Repo, workspace: &str) -> Vec<String> {
    let dir = store.images_dir(repo, workspace);
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    names
}

fn clock_at(text: &str) -> Arc<Mutex<OffsetDateTime>> {
    Arc::new(Mutex::new(OffsetDateTime::parse(text, &Rfc3339).unwrap()))
}

fn store_with_clock(base: PathBuf, clock: Arc<Mutex<OffsetDateTime>>) -> FsStore {
    FsStore::with_clock(base, move || *clock.lock().expect("clock lock"))
}

#[test]
fn review_round_trip_and_default() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    assert_eq!(load_review(&store, &repo, "ws"), WorkspaceReview::default());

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
        seen: BTreeMap::from([(RepoPath::new("src/a.rs"), SeenMark::Legacy(11))]),
        drafts: vec![Comment {
            id: "c1".to_string(),
            target: Target::Lines(Anchor {
                path: RepoPath::new("src/a.rs"),
                side: Side::New,
                start: 3,
                end: 4,
                excerpt: "let x = 1;".to_string(),
                following_lines: vec!["let y = 2;".into()],
                context_base: Some(head("base")),
                old_path: None,
            }),
            body: "Consider this.".to_string(),
            reply_to: None,
            made_at: head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        }],
        note: "nota".to_string(),
        ..WorkspaceReview::default()
    };
    review.mark_stop_read(
        "parada",
        StopMark::Full(StopFingerprint {
            code: 9,
            content: 3,
        }),
    );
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
                    kind: Default::default(),
                    active_at: None,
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
    let effects = update(&mut state, Msg::OpenWorkspace("ws".into()));
    assert!(update(&mut state, Msg::Feedback(FeedbackMsg::Open)).is_empty());
    let [
        Effect::LoadDiff { .. },
        Effect::Feedback(FeedbackEffect::Candidates { request, .. }),
    ] = effects.as_slice()
    else {
        panic!("expected candidates load")
    };
    update(
        &mut state,
        Msg::Feedback(FeedbackMsg::CandidatesLoaded {
            request: *request,
            handoff: None,
            result: Ok(ThreadCandidates {
                available: vec![ThreadInfo {
                    id: receipt.id,
                    title: receipt.title,
                    url: receipt.url,
                    working: false,
                    awaiting_user: false,
                    here: false,
                    updated_at: String::new(),
                }],
                settled: Vec::new(),
            }),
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
fn a_handoff_replaces_only_the_same_repo_and_checkout_without_touching_reviews() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("primary");
    let nested = root.join("nested");
    let replacement = root.join("replacement");
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(&replacement).unwrap();
    let repo = repo("primary", root.to_str().unwrap());
    let store = FsStore::new(dir.path().join("data"));
    let review_path =
        workspace_dir(store.base(), &repo.name, root.to_str().unwrap(), "task").join("review.json");
    let old_review = r#"{ "note": "Still here" }"#;
    fs::create_dir_all(review_path.parent().unwrap()).unwrap();
    fs::write(&review_path, old_review).unwrap();

    let alias = root.join("alias");
    std::os::unix::fs::symlink(&nested, &alias).unwrap();
    assert_eq!(store.handoff_thread(&repo, &nested).unwrap(), None);
    store
        .save_handoff(&root, &nested, "first", Some(100))
        .unwrap();
    assert_eq!(
        store.handoff_thread(&repo, &alias).unwrap().as_deref(),
        Some("first")
    );
    store
        .save_handoff(&root, &nested, "newer", Some(200))
        .unwrap();
    assert_eq!(
        store.handoff_thread(&repo, &nested).unwrap().as_deref(),
        Some("newer")
    );

    assert_eq!(store.handoff_thread(&repo, &root).unwrap(), None);
    assert_eq!(store.handoff_thread(&repo, &replacement).unwrap(), None);
    let another_repo = Repo {
        root: root.join("other-repo"),
        name: "other-repo".into(),
    };
    assert_eq!(store.handoff_thread(&another_repo, &nested).unwrap(), None);
    assert_eq!(fs::read_to_string(review_path).unwrap(), old_review);
    assert_eq!(load_review(&store, &repo, "task").note, "Still here");
}

#[test]
fn a_timed_handoff_replaces_legacy_data_and_ties_go_to_the_later_write() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("primary");
    fs::create_dir(&root).unwrap();
    let repo = repo("primary", root.to_str().unwrap());
    let store = FsStore::new(dir.path().join("data"));
    let workspace = workspace_dir(store.base(), &repo.name, root.to_str().unwrap(), "task");
    let repo_dir = workspace.parent().unwrap();
    fs::create_dir_all(repo_dir).unwrap();
    let legacy = serde_json::json!({root.to_str().unwrap(): "legacy"});
    fs::write(repo_dir.join("handoffs.json"), legacy.to_string()).unwrap();

    assert_eq!(
        store.handoff_thread(&repo, &root).unwrap().as_deref(),
        Some("legacy")
    );
    assert!(store.save_handoff(&root, &root, "first", Some(0)).unwrap());

    let reopened = FsStore::new(store.base().to_path_buf());
    assert!(
        !reopened
            .save_handoff(&root, &root, "untimed", None)
            .unwrap()
    );
    assert_eq!(
        reopened.handoff_thread(&repo, &root).unwrap().as_deref(),
        Some("first")
    );
    assert!(reopened.save_handoff(&root, &root, "tie", Some(0)).unwrap());
    assert_eq!(
        reopened.handoff_thread(&repo, &root).unwrap().as_deref(),
        Some("tie")
    );
}

#[test]
fn a_handoff_recovers_a_corrupt_map_without_touching_the_review() {
    let dir = tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap().join("primary");
    fs::create_dir(&root).unwrap();
    let repo = repo("primary", root.to_str().unwrap());
    let clock = clock_at("2026-12-18T12:00:00Z");
    let store = store_with_clock(dir.path().join("data"), clock.clone());
    let workspace = workspace_dir(store.base(), &repo.name, root.to_str().unwrap(), "task");
    fs::create_dir_all(&workspace).unwrap();
    let review_path = workspace.join("review.json");
    let review = r#"{ "note": "Still here" }"#;
    fs::write(&review_path, review).unwrap();
    let repo_dir = workspace.parent().unwrap();
    let handoff_path = repo_dir.join("handoffs.json");
    let broken = b"{broken";
    fs::write(&handoff_path, broken).unwrap();

    let read = store.handoff_thread(&repo, &root);
    assert_eq!(fs::read(&handoff_path).unwrap(), broken);
    assert!(
        store
            .save_handoff(&root, &root, "recovered", Some(100))
            .unwrap()
    );
    assert_eq!(read.unwrap(), None);
    assert_eq!(
        store.handoff_thread(&repo, &root).unwrap().as_deref(),
        Some("recovered")
    );
    let timestamp = clock.lock().unwrap().unix_timestamp_nanos();
    assert_eq!(
        fs::read(repo_dir.join(format!("handoffs.json.corrupt-{timestamp}"))).unwrap(),
        broken
    );
    // A second corruption in the same instant keeps the first backup.
    fs::write(&handoff_path, b"{again").unwrap();
    assert!(
        store
            .save_handoff(&root, &root, "again", Some(200))
            .unwrap()
    );
    assert_eq!(
        fs::read(repo_dir.join(format!("handoffs.json.corrupt-{timestamp}"))).unwrap(),
        broken
    );
    assert_eq!(
        fs::read(repo_dir.join(format!("handoffs.json.corrupt-{timestamp}-1"))).unwrap(),
        b"{again"
    );
    assert_eq!(fs::read_to_string(review_path).unwrap(), review);
}

#[test]
fn old_review_keeps_its_line_draft_note_and_sent_revision() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let commit = head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb");
    let workspace_dir = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws");
    fs::create_dir_all(&workspace_dir).unwrap();
    fs::write(
        workspace_dir.join("review.json"),
        r#"{"note":"A saved note","feedback_sent_at":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
             "drafts":[{"id":"old","body":"Review these lines","made_at":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
             "target":{"lines":{"path":"src/a.rs","side":"new","start":3,"end":4,"excerpt":"let x = 1;"}}}]}"#,
    )
    .unwrap();
    let loaded = load_review(&store, &repo, "ws");
    assert_eq!(loaded.note, "A saved note");
    assert_eq!(loaded.feedback_sent_at, Some(commit));
    assert_eq!(loaded.feedback_thread, None);
    assert_eq!(
        loaded.drafts[0].target,
        Target::Lines(Anchor {
            path: RepoPath::new("src/a.rs"),
            side: Side::New,
            start: 3,
            end: 4,
            excerpt: "let x = 1;".into(),
            following_lines: Vec::new(),
            context_base: None,
            old_path: None,
        })
    );
}

#[test]
fn legacy_review_with_guide_responses_loads_and_is_not_written_again() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let path = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("review.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(
        &path,
        r#"{"hidden":true,"drafts":[],"guide_responses":{},"note":"old"}"#,
    )
    .unwrap();
    let review = load_review(&store, &repo, "ws");
    assert!(review.hidden);
    assert_eq!(review.note, "old");
    save_review(&store, &repo, "ws", &review);
    let written = fs::read_to_string(&path).unwrap();
    assert!(!written.contains("guide_responses"));
    assert!(!written.contains("read_stops"));
    assert!(!written.contains("guide_request"));
}

#[test]
fn corrupt_review_is_invalid_and_left_unchanged() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let file = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("review.json");
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let original = "{ this is not json";
    fs::write(&file, original).unwrap();

    let error = ReviewStore::load(&store, &repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains(&file.display().to_string()));
    assert!(ReviewStore::save(&store, &repo, "ws", &WorkspaceReview::default()).is_err());
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[test]
fn settings_round_trip_and_corrupt_settings_are_invalid() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    assert_eq!(load_settings(&store), Settings::default());

    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        compact_headers: true,
        hide_empty: true,
        files: FileRules {
            generated: false,
            lockfiles: false,
            ..FileRules::default()
        },
        guide_rules: "Español\nUna más".to_string(),
        wrap_code: false,
        set_apart: false,
        simplified_tests: false,
        guide_days: 30,
        ..Settings::default()
    };
    save_settings(&store, &settings);
    assert_eq!(load_settings(&store), settings);

    fs::write(dir.path().join("settings.json"), "not json").unwrap();
    let error = SettingsStore::load(&store).unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
}

#[test]
fn legacy_settings_load_and_are_written_in_the_new_shape() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    fs::write(
        dir.path().join("settings.json"),
        r#"{"theme":"light","hide_generated":true,"hide_lockfiles":true,"guide_days":900}"#,
    )
    .unwrap();
    let settings = load_settings(&store);
    assert_eq!(settings.theme, ThemeChoice::Light);
    assert!(settings.files.generated);
    assert!(settings.files.lockfiles);
    assert_eq!(settings.guide_days, 365);
    save_settings(&store, &settings);
    let written = fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(!written.contains("hide_generated"));
    assert!(!written.contains("hide_lockfiles"));
    assert!(!written.contains("\"files\""));
    assert_eq!(load_settings(&store), settings);
}

#[test]
fn guide_rules_are_per_repo_markdown_and_missing_is_empty() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let first = repo("demo", "/tmp/one/demo");
    let second = repo("demo", "/tmp/two/demo");
    assert_eq!(SettingsStore::guide_rules(&store, &first).unwrap(), "");
    SettingsStore::save_guide_rules(&store, &first, "Escribe en español").unwrap();
    assert_eq!(
        SettingsStore::guide_rules(&store, &first).unwrap(),
        "Escribe en español"
    );
    assert_eq!(SettingsStore::guide_rules(&store, &second).unwrap(), "");
    let path = dir
        .path()
        .join("repos")
        .join(format!("demo-{:016x}", fnv1a_64(b"/tmp/one/demo")))
        .join("rules.md");
    assert_eq!(fs::read_to_string(path).unwrap(), "Escribe en español");
}

#[test]
fn guide_save_load_replace_reuses_images_and_cleans_unreferenced() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    assert!(GuideStore::load(&store, &repo, "ws").unwrap().is_none());

    let sources = dir.path().join("sources");
    fs::create_dir_all(&sources).unwrap();
    let first_png = sources.join("one.PNG");
    let second_jpg = sources.join("two.JPG");
    let bytes_one = b"first image bytes";
    let bytes_two = b"second image bytes";
    fs::write(&first_png, bytes_one).unwrap();
    fs::write(&second_jpg, bytes_two).unwrap();
    let name_one = format!("{:016x}.png", fnv1a_64(bytes_one));
    let name_two = format!("{:016x}.jpg", fnv1a_64(bytes_two));

    let guide = guide_with_images(
        "ws",
        &[first_png.to_str().unwrap(), second_jpg.to_str().unwrap()],
    );
    GuideStore::save(&store, &repo, "ws", &guide).unwrap();
    let stored = GuideStore::load(&store, &repo, "ws").unwrap().unwrap();
    let items = match stored.guide.stops[0].visual.as_ref().unwrap() {
        Visual::Images(images) => &images.items,
        _ => panic!("images visual"),
    };
    assert_eq!(items[0].file, name_one);
    assert_eq!(items[1].file, name_two);
    assert_eq!(
        image_files(&store, &repo, "ws"),
        vec![name_one.clone(), name_two.clone()]
    );
    let guide_json = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws")
        .join("guide")
        .join("guide.json");
    assert!(guide_json.is_file());
    assert_eq!(
        store.images_dir(&repo, "ws"),
        workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws")
            .join("guide")
            .join("images")
    );

    let mut updated = stored.clone();
    updated.guide.title = "Actualizado".to_string();
    GuideStore::save(&store, &repo, "ws", &updated).unwrap();
    let loaded = GuideStore::load(&store, &repo, "ws").unwrap().unwrap();
    assert_eq!(loaded.guide.title, "Actualizado");
    assert_eq!(
        image_files(&store, &repo, "ws"),
        vec![name_one.clone(), name_two.clone()]
    );

    let only_one = guide_with_images("ws", &[name_one.as_str()]);
    GuideStore::save(&store, &repo, "ws", &only_one).unwrap();
    let loaded = GuideStore::load(&store, &repo, "ws").unwrap().unwrap();
    let items = match loaded.guide.stops[0].visual.as_ref().unwrap() {
        Visual::Images(images) => &images.items,
        _ => panic!("images visual"),
    };
    assert_eq!(items[0].file, name_one);
    assert_eq!(image_files(&store, &repo, "ws"), vec![name_one]);
}

#[test]
fn post_commit_image_cleanup_cannot_make_save_fail() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let mut guide = guide_with_images("ws", &[]);
    GuideStore::save(&store, &repo, "ws", &guide).unwrap();
    fs::write(store.images_dir(&repo, "ws"), "not a directory").unwrap();

    guide.guide.title = "Updated".into();
    GuideStore::save(&store, &repo, "ws", &guide).unwrap();
    assert_eq!(GuideStore::load(&store, &repo, "ws").unwrap(), Some(guide));
}

#[test]
fn failed_guide_save_leaves_the_previous_guide_and_images_usable() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let source = dir.path().join("shot.png");
    fs::write(&source, b"good image").unwrap();
    let original = guide_with_images("ws", &[source.to_str().unwrap()]);
    GuideStore::save(&store, &repo, "ws", &original).unwrap();
    let before = GuideStore::load(&store, &repo, "ws").unwrap().unwrap();
    let images_before = image_files(&store, &repo, "ws");

    let missing = guide_with_images("ws", &["/does/not/exist/shot.png"]);
    let error = GuideStore::save(&store, &repo, "ws", &missing).unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert_eq!(
        GuideStore::load(&store, &repo, "ws").unwrap().unwrap(),
        before
    );
    assert_eq!(image_files(&store, &repo, "ws"), images_before);

    let directory = guide_with_images("ws", &[dir.path().to_str().unwrap()]);
    assert!(matches!(
        GuideStore::save(&store, &repo, "ws", &directory),
        Err(PortError::InvalidData(_))
    ));
    assert_eq!(
        GuideStore::load(&store, &repo, "ws").unwrap().unwrap(),
        before
    );
}

#[test]
fn a_due_expiry_holds_the_same_lock_as_save() {
    use std::sync::mpsc;
    use std::time::Duration;

    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-01T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    let current = head("head");
    let original = guide_with_images("ws", &[]);
    GuideStore::save(&store, &repo, "ws", &original).unwrap();
    store
        .settle(&repo, "ws", Some(&current), 1, &|_| panic!("not due"))
        .unwrap();
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-02T20:00:00Z", &Rfc3339).unwrap();
    let (due, held) = mpsc::channel();
    let (finish, release) = mpsc::channel();
    let (saved, finished) = mpsc::channel();
    let mut updated = original;
    updated.guide.title = "Replacement".into();

    std::thread::scope(|scope| {
        let (expiry_store, expiry_repo, expiry_head) = (&store, &repo, &current);
        let expiry = scope.spawn(move || {
            expiry_store.settle(expiry_repo, "ws", Some(expiry_head), 1, &|_| {
                due.send(()).unwrap();
                release.recv().unwrap();
                Ok(true)
            })
        });
        held.recv().unwrap();
        let writer = scope.spawn(|| {
            saved
                .send(GuideStore::save(&store, &repo, "ws", &updated))
                .unwrap();
        });
        let result = finished.recv_timeout(Duration::from_millis(50));
        finish.send(()).unwrap();
        assert!(matches!(result, Err(mpsc::RecvTimeoutError::Timeout)));
        assert!(expiry.join().unwrap().unwrap());
        writer.join().unwrap();
        finished.recv().unwrap().unwrap();
    });
    let persisted = GuideStore::load(&store, &repo, "ws").unwrap().unwrap();
    assert_eq!(persisted, updated);
}

#[test]
fn reviewed_expiry_consults_the_verifier_only_when_due_and_retries_read_errors() {
    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-01T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    let current = head("head");
    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&current), 1, &|_| panic!("not due"))
            .unwrap()
    );
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-02T20:00:00Z", &Rfc3339).unwrap();

    assert!(
        store
            .settle(&repo, "ws", Some(&current), 1, &|_| {
                Err(PortError::InvalidData("unreadable review".into()))
            })
            .is_err()
    );
    assert!(GuideStore::load(&store, &repo, "ws").unwrap().is_some());
    assert!(
        !store
            .settle(&repo, "ws", Some(&current), 1, &|_| Ok(false))
            .unwrap()
    );
    assert!(GuideStore::load(&store, &repo, "ws").unwrap().is_some());
    let next_head = head("other");
    assert!(
        !store
            .settle(&repo, "ws", Some(&next_head), 1, &|_| panic!(
                "new head not due"
            ))
            .unwrap()
    );
}

#[test]
fn guide_load_reports_wrong_schema_workspace_and_path() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let path = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws")
        .join("guide")
        .join("guide.json");
    fs::create_dir_all(path.parent().unwrap()).unwrap();

    let mut guide = guide_with_images("ws", &[]);
    guide.schema = 2;
    fs::write(&path, serde_json::to_string(&guide).unwrap()).unwrap();
    let error = GuideStore::load(&store, &repo, "ws").unwrap_err();
    assert!(error.to_string().contains(&path.display().to_string()));
    assert!(error.to_string().contains("schema"));

    let mut guide = guide_with_images("other", &[]);
    guide.schema = GUIDE_SCHEMA;
    fs::write(&path, serde_json::to_string(&guide).unwrap()).unwrap();
    let error = GuideStore::load(&store, &repo, "ws").unwrap_err();
    assert!(error.to_string().contains(&path.display().to_string()));
    assert!(error.to_string().contains("workspace"));

    fs::write(&path, "{ broken").unwrap();
    let error = GuideStore::load(&store, &repo, "ws").unwrap_err();
    assert!(error.to_string().contains(&path.display().to_string()));
}

#[test]
fn settle_creates_marker_once_and_removes_it_when_not_finished() {
    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-15T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    let marker = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws")
        .join("guide")
        .join("finished-at");

    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    let first = fs::read_to_string(&marker).unwrap();
    assert!(first.starts_with("2026-12-15T20:00:00"));

    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-16T20:00:00Z", &Rfc3339).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert_eq!(fs::read_to_string(&marker).unwrap(), first);

    assert!(
        !store
            .settle(&repo, "ws", None, 7, &|_| panic!("not due"))
            .unwrap()
    );
    assert!(!marker.exists());
    let guide_json = marker.parent().unwrap().join("guide.json");
    assert!(guide_json.is_file());

    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-17T20:00:00Z", &Rfc3339).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(
        fs::read_to_string(&marker)
            .unwrap()
            .starts_with("2026-12-17T20:00:00")
    );
}

#[test]
fn settle_expires_only_after_the_days_and_never_for_zero_or_future_markers() {
    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-15T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    let guide_dir = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("guide");
    store
        .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
        .unwrap();

    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-22T19:59:59Z", &Rfc3339).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(guide_dir.is_dir());

    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-22T20:00:00Z", &Rfc3339).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 0, &|_| Ok(true))
            .unwrap()
    );
    assert!(guide_dir.is_dir());
    assert!(
        store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(!guide_dir.exists());

    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    fs::write(guide_dir.join("finished-at"), "2026-12-23T20:00:00Z\nhead").unwrap();
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-24T20:00:00Z", &Rfc3339).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(guide_dir.is_dir());
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-30T20:00:00Z", &Rfc3339).unwrap();
    assert!(
        store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(!guide_dir.exists());
}

#[test]
fn settle_gone_removes_expired_guides_but_keeps_live_workspaces_and_old_layouts() {
    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-15T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    for workspace in ["live", "gone"] {
        GuideStore::save(&store, &repo, workspace, &guide_with_images(workspace, &[])).unwrap();
        store
            .settle(&repo, workspace, Some(&head("head")), 1, &|_| Ok(true))
            .unwrap();
    }
    let gone_dir = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "gone");
    let live_dir = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "live");
    let old_layout = live_dir.join("guides");
    fs::create_dir_all(&old_layout).unwrap();
    fs::write(old_layout.join("old.json"), "{}").unwrap();

    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-23T20:00:00Z", &Rfc3339).unwrap();
    store
        .settle_gone(&repo, &["live".to_string()], 7, &|| Ok(vec![]))
        .unwrap();
    assert!(
        gone_dir.join("guide").exists(),
        "review time is not absence time"
    );
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-29T20:00:00Z", &Rfc3339).unwrap();
    store
        .settle_gone(&repo, &["live".to_string(), "gone".to_string()], 7, &|| {
            Ok(vec![])
        })
        .unwrap();
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-30T20:00:00Z", &Rfc3339).unwrap();
    store
        .settle_gone(&repo, &["live".to_string()], 7, &|| Ok(vec![]))
        .unwrap();
    assert!(
        gone_dir.join("guide").exists(),
        "returning resets the absence countdown"
    );
    *clock.lock().unwrap() = OffsetDateTime::parse("2027-01-06T20:00:00Z", &Rfc3339).unwrap();
    store
        .settle_gone(&repo, &["live".to_string()], 7, &|| Ok(vec![]))
        .unwrap();
    assert!(!gone_dir.join("guide").exists());
    assert!(gone_dir.is_dir());
    assert!(live_dir.join("guide").join("guide.json").is_file());
    assert!(live_dir.join("guide").join("finished-at").is_file());
    assert!(old_layout.join("old.json").is_file());
}

#[test]
fn save_leaves_no_temporary_file() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    save_review(&store, &repo, "ws", &WorkspaceReview::default());
    save_settings(&store, &Settings::default());
    let review_file = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("review.json");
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
fn path_layout_separates_repo_roots_and_workspace_names() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let first = repo("demo", "/tmp/one/demo");
    let second = repo("demo", "/tmp/two/demo");
    let commit = head("1111111111111111111111111111111111111111");

    save_review(
        &store,
        &first,
        "ws",
        &WorkspaceReview {
            hidden: true,
            ..WorkspaceReview::default()
        },
    );
    save_review(&store, &second, "ws", &WorkspaceReview::default());
    assert_ne!(
        store.images_dir(&first, "ws"),
        store.images_dir(&second, "ws")
    );
    assert_eq!(
        store.images_dir(&first, "a/b"),
        dir.path()
            .join("repos")
            .join(format!("demo-{:016x}", fnv1a_64(b"/tmp/one/demo")))
            .join(format!("a_b-{:016x}", fnv1a_64(b"a/b")))
            .join("guide")
            .join("images")
    );
    let _ = commit;
    assert!(load_review(&store, &first, "ws").hidden);
    assert_eq!(
        load_review(&store, &second, "ws"),
        WorkspaceReview::default()
    );

    let long_name = "w".repeat(300);
    save_review(&store, &first, &long_name, &WorkspaceReview::default());
    let workspace_dir_name = store.images_dir(&first, &long_name);
    let dir_name = workspace_dir_name
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .file_name()
        .unwrap()
        .to_string_lossy()
        .len();
    assert!(dir_name <= 81);
}

#[test]
fn a_new_guide_and_a_gone_workspace_both_get_the_whole_countdown() {
    let dir = tempdir().unwrap();
    let clock = clock_at("2026-12-01T20:00:00Z");
    let store = store_with_clock(dir.path().to_path_buf(), clock.clone());
    let repo = repo("demo", "/tmp/one/demo");
    let guide_dir = workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("guide");

    // Reviewed before any guide existed: nothing starts counting.
    store
        .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
        .unwrap();
    assert!(!guide_dir.exists());

    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    store
        .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
        .unwrap();

    // Written again once the first countdown is over.
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-20T20:00:00Z", &Rfc3339).unwrap();
    GuideStore::save(&store, &repo, "ws", &guide_with_images("ws", &[])).unwrap();
    assert!(
        !store
            .settle(&repo, "ws", Some(&head("head")), 7, &|_| Ok(true))
            .unwrap()
    );
    assert!(guide_dir.join("guide.json").is_file());

    // A workspace removed without being reviewed starts when it is first missed.
    store
        .settle(&repo, "ws", None, 7, &|_| panic!("not due"))
        .unwrap();
    store.settle_gone(&repo, &[], 7, &|| Ok(vec![])).unwrap();
    assert!(guide_dir.join("guide.json").is_file());
    *clock.lock().unwrap() = OffsetDateTime::parse("2026-12-27T20:00:00Z", &Rfc3339).unwrap();
    store.settle_gone(&repo, &[], 7, &|| Ok(vec![])).unwrap();
    assert!(!guide_dir.exists());
}

#[test]
fn settings_round_trip_with_custom_themes_and_assignments() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let settings = Settings {
        theme: ThemeChoice::Dark,
        layout: DiffLayout::Split,
        compact_headers: true,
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
        ..Settings::default()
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
            files: FileRules {
                generated: false,
                ..FileRules::default()
            },
            hide_empty: false,
            ..Settings::default()
        }
    );
    assert!(loaded.themes.is_empty());
    assert_eq!(loaded.dark_theme, Some(Appearance::Dark.default_theme()));
    assert_eq!(loaded.light_theme, Some(Appearance::Light.default_theme()));
    assert_eq!(
        fs::read_to_string(dir.path().join("settings.json")).unwrap(),
        original
    );

    let base_file = r#"{"dark_theme":null,"light_theme":null}"#;
    fs::write(dir.path().join("settings.json"), base_file).unwrap();
    let base = load_settings(&store);
    assert_eq!(base.dark_theme, None);
    assert_eq!(base.light_theme, None);

    save_settings(&store, &base);
    let written = fs::read_to_string(dir.path().join("settings.json")).unwrap();
    assert!(written.contains(r#""dark_theme": null"#), "{written}");
    assert!(written.contains(r#""light_theme": null"#), "{written}");
    assert_eq!(load_settings(&store), base);
}

#[test]
fn preferences_migrate_once_without_moving_projects_or_losing_comments() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let json = dir.path().join("settings.json");
    let toml = dir.path().join("config.toml");
    let original = "# mine\r\nprojects = [ '/work' ] # keep\r\neditor = 'Zed'\r\n";
    fs::write(&toml, original).unwrap();
    fs::write(&json,r#"{"theme":"dark","layout":"split","files":{"tests":"apart","generated":"fold","lockfiles":"show"},"hide_empty":true,"guide_days":20,"guide_rail_open":true,"guide_rules":"One\nTwo"}"#).unwrap();
    let settings = load_settings(&store);
    assert_eq!(settings.theme, ThemeChoice::Dark);
    assert_eq!(settings.layout, DiffLayout::Split);
    assert!(settings.files.tests && !settings.files.generated && !settings.files.lockfiles);
    assert!(settings.hide_empty && settings.guide_rail_open);
    assert_eq!(settings.guide_days, 20);
    save_settings(&store, &settings);
    let text = fs::read_to_string(&toml).unwrap();
    assert!(text.starts_with(original));
    assert!(!text.replace("\r\n", "").contains('\n'));
    assert!(text.contains("One\r\nTwo"), "{text}");
    assert_eq!(
        fs::read_to_string(&json).unwrap(),
        "{\n  \"guide_rail_open\": true\n}"
    );
    assert_eq!(load_settings(&store), settings);
}

#[test]
fn a_partial_config_defaults_missing_keys_and_preserves_future_keys_and_comments() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    fs::write(
        dir.path().join("settings.json"),
        r#"{"theme":"dark","guide_rail_open":true}"#,
    )
    .unwrap();
    fs::write(
        &toml,
        "[code]\nwrap = false # long lines\nfuture = 1\n[guide]\nkeep_days = 500\n",
    )
    .unwrap();
    let mut settings = load_settings(&store);
    assert_eq!(settings.theme, ThemeChoice::System);
    assert!(settings.guide_rail_open && !settings.wrap_code);
    assert_eq!(settings.guide_days, 365);
    settings.wrap_code = true;
    save_settings(&store, &settings);
    let config = FileConfigStore::new(toml.clone());
    config.add_project(Path::new("/work")).unwrap();
    assert_eq!(
        config.load().unwrap().projects,
        vec![PathBuf::from("/work")]
    );
    let text = fs::read_to_string(toml).unwrap();
    assert!(text.contains("wrap = true # long lines\nfuture = 1"));
    assert_eq!(load_settings(&store), settings);
}

#[test]
fn the_large_diff_limit_lives_in_the_config_and_rejects_negatives() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    fs::write(&toml, "[visibility]\nlarge_diff_lines = 0\n").unwrap();
    let mut settings = load_settings(&store);
    assert_eq!(settings.large_diff_lines, 0);
    settings.large_diff_lines = 10_000;
    save_settings(&store, &settings);
    assert!(
        fs::read_to_string(&toml)
            .unwrap()
            .contains("large_diff_lines = 10000")
    );
    assert_eq!(load_settings(&store).large_diff_lines, 10_000);
    fs::write(&toml, "[visibility]\nlarge_diff_lines = -1\n").unwrap();
    assert!(SettingsStore::load(&store).is_err());
}

#[test]
fn test_body_round_trips_without_writing_the_default() {
    use reviu_core::domain::settings::TestBody;

    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    let mut settings = load_settings(&store);
    assert_eq!(settings.test_body, TestBody::Changes);
    settings.test_body = TestBody::Full;
    save_settings(&store, &settings);
    assert!(
        fs::read_to_string(&toml)
            .unwrap()
            .contains(r#"test_body = "full""#)
    );
    assert_eq!(load_settings(&store).test_body, TestBody::Full);

    settings.test_body = TestBody::Changes;
    save_settings(&store, &settings);
    assert!(!fs::read_to_string(toml).unwrap().contains("test_body"));
    assert_eq!(load_settings(&store).test_body, TestBody::Changes);
}

#[test]
fn markdown_view_round_trips_and_stays_out_of_the_config_at_default() {
    use reviu_core::domain::markdown::MarkdownView;

    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    let json = dir.path().join("settings.json");
    let mut settings = load_settings(&store);
    assert_eq!(settings.markdown_view, MarkdownView::Formatted);
    settings.markdown_view = MarkdownView::Text;
    save_settings(&store, &settings);
    assert!(
        fs::read_to_string(&toml)
            .unwrap()
            .contains(r#"markdown = "text""#)
    );
    let stored: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(&json).unwrap()).unwrap();
    assert!(stored.get("markdown_view").is_none(), "{stored}");
    assert_eq!(load_settings(&store).markdown_view, MarkdownView::Text);

    settings.markdown_view = MarkdownView::Formatted;
    save_settings(&store, &settings);
    assert!(!fs::read_to_string(toml).unwrap().contains("markdown ="));
    assert_eq!(load_settings(&store).markdown_view, MarkdownView::Formatted);
}

#[test]
fn strip_test_indent_round_trips_without_writing_the_default() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    let mut settings = load_settings(&store);
    assert!(!settings.strip_test_indent);
    settings.strip_test_indent = true;
    save_settings(&store, &settings);
    assert!(
        fs::read_to_string(&toml)
            .unwrap()
            .contains("strip_test_indent = true")
    );
    assert!(load_settings(&store).strip_test_indent);

    settings.strip_test_indent = false;
    save_settings(&store, &settings);
    assert!(
        !fs::read_to_string(toml)
            .unwrap()
            .contains("strip_test_indent")
    );
    assert!(!load_settings(&store).strip_test_indent);
}

#[test]
fn all_config_writers_reject_invalid_recognised_keys() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    let config = FileConfigStore::new(toml.clone());
    for input in [
        "projects=false",
        "roots=[1]",
        "editor=false",
        "terminal=1",
        "theme='sepia'",
    ] {
        fs::write(&toml, input).unwrap();
        assert!(SettingsStore::save(&store, &Settings::default()).is_err());
        assert!(config.add_project(Path::new("/work")).is_err());
        assert!(config.remove_project(Path::new("/work")).is_err());
        assert!(config.seed_projects(&[]).is_err());
        assert_eq!(fs::read_to_string(&toml).unwrap(), input);
    }
}

#[test]
fn only_known_leaves_supersede_legacy_preferences() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let json = dir.path().join("settings.json");
    fs::write(
        dir.path().join("config.toml"),
        "[code]\nfuture=1\n[visibility.hide]\nfuture=true\n[guide]\nfuture=2",
    )
    .unwrap();
    fs::write(&json, r#"{"theme":"dark","wrap_code":false}"#).unwrap();
    let settings = load_settings(&store);
    assert_eq!(settings.theme, ThemeChoice::Dark);
    assert!(!settings.wrap_code);
    save_settings(&store, &settings);
    fs::write(
        &json,
        r#"{"theme":"sepia","files":false,"guide_rail_open":true}"#,
    )
    .unwrap();
    assert_eq!(
        load_settings(&store),
        Settings {
            guide_rail_open: true,
            ..settings
        }
    );
    fs::write(&json, r#"{"unknown_session_field":0}"#).unwrap();
    assert!(SettingsStore::load(&store).is_err());
}

#[test]
fn invalid_preferences_block_both_writes() {
    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_owned());
    let toml = dir.path().join("config.toml");
    let json = dir.path().join("settings.json");
    let legacy = r#"{"theme":"dark"}"#;
    fs::write(&json, legacy).unwrap();
    for (input, key) in [
        ("theme = 'sepia'", "theme"),
        ("[visibility]\nset_apart = 1", "visibility.set_apart"),
        ("code = false", "code"),
        ("[code]\nlayout = 'other'", "code.layout"),
        ("[visibility.hide]\ntests = 'yes'", "visibility.hide.tests"),
    ] {
        fs::write(&toml, input).unwrap();
        let error = SettingsStore::load(&store).unwrap_err();
        assert!(
            matches!(error,PortError::InvalidData(ref detail) if detail.contains(key)&&detail.contains("config.toml"))
        );
        assert!(SettingsStore::save(&store, &Settings::default()).is_err());
        assert_eq!(fs::read_to_string(&toml).unwrap(), input);
        assert_eq!(fs::read_to_string(&json).unwrap(), legacy);
    }
}

#[test]
fn answers_round_trip_prune_and_unreadable_answers_leave_the_review_alone() {
    use reviu_core::domain::review::{SentComment, Target};

    fn sent(id: &str) -> SentComment {
        SentComment {
            id: id.to_string(),
            comment: Comment {
                id: id.to_string(),
                target: Target::File(RepoPath::new("src/a.rs")),
                body: "Comentario".into(),
                reply_to: None,
                made_at: head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            },
            head: head("bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
            thread: "thread-1".into(),
        }
    }

    let dir = tempdir().unwrap();
    let store = FsStore::new(dir.path().to_path_buf());
    let repo = repo("demo", "/tmp/one/demo");
    let review = WorkspaceReview {
        note: "Sigue aquí".into(),
        sent_comments: vec![sent("one"), sent("two")],
        ..WorkspaceReview::default()
    };
    save_review(&store, &repo, "ws", &review);
    let first = FeedbackAnswer {
        body: "Primera".into(),
        written_at: "2026-12-26T00:00:00Z".into(),
    };
    let second = FeedbackAnswer {
        body: "Segunda".into(),
        written_at: "2026-12-26T00:01:00Z".into(),
    };
    AnswerStore::reply(&store, &repo, "ws", "one", &first).unwrap();
    assert_eq!(
        AnswerStore::load(&store, &repo, "ws").unwrap()["one"],
        first
    );
    let replaced = FeedbackAnswer {
        body: "Otra".into(),
        ..first.clone()
    };
    AnswerStore::reply(&store, &repo, "ws", "one", &replaced).unwrap();
    assert_eq!(
        AnswerStore::load(&store, &repo, "ws").unwrap()["one"],
        replaced
    );

    AnswerStore::reply(&store, &repo, "ws", "two", &second).unwrap();
    assert_eq!(AnswerStore::load(&store, &repo, "ws").unwrap().len(), 2);
    let one_left = WorkspaceReview {
        sent_comments: vec![sent("one")],
        ..review.clone()
    };
    save_review(&store, &repo, "ws", &one_left);
    let unknown = FeedbackAnswer {
        body: "Tarde".into(),
        written_at: "2026-12-26T00:02:00Z".into(),
    };
    let error = AnswerStore::reply(&store, &repo, "ws", "two", &unknown).unwrap_err();
    assert!(matches!(error, PortError::UnknownSentComment));
    assert!(
        AnswerStore::load(&store, &repo, "ws")
            .unwrap()
            .contains_key("two"),
        "a rejected answer writes nothing"
    );
    AnswerStore::reply(&store, &repo, "ws", "one", &replaced).unwrap();
    let stored = AnswerStore::load(&store, &repo, "ws").unwrap();
    assert!(!stored.contains_key("two"), "resolved answers are pruned");
    assert_eq!(stored["one"], replaced);

    let file =
        workspace_dir(dir.path(), "demo", "/tmp/one/demo", "ws").join("feedback-answers.json");
    fs::write(&file, "{broken").unwrap();
    let error = AnswerStore::load(&store, &repo, "ws").unwrap_err();
    assert!(matches!(error, PortError::InvalidData(_)));
    assert!(error.to_string().contains("feedback-answers.json"));
    assert_eq!(load_review(&store, &repo, "ws"), one_left);
    save_review(&store, &repo, "ws", &one_left);
}
