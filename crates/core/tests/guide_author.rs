use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use reviu_core::app::guide_author::{
    BriefInput, ImageSource, PrepareContext, brief, guide_change, prepare, show_guide,
};
use reviu_core::domain::diff::{Diff, FileDiff, FileStatus};
use reviu_core::domain::guide::{
    Change, CodeRef, GUIDE_SCHEMA, Guide, GuideDraft, GuideImage, GuideSource, ImagesVisual,
    SetAside, Stop, Visual,
};
use reviu_core::domain::review::Side;
use reviu_core::domain::settings::Settings;
use reviu_core::domain::workspace::{
    ChangeId, CommitId, DiffRange, Repo, RepoPath, Revision, Workspace, WorkspaceLayout,
    WorkspaceParent,
};
use reviu_core::ports::{GuideStore, PortError, Snapshot, Vcs};

struct FakeVcs {
    diff: Diff,
    files: BTreeMap<(String, RepoPath), String>,
    reads: Mutex<Vec<(String, RepoPath)>>,
    snapshots: Mutex<Vec<Snapshot>>,
}

impl FakeVcs {
    fn new(diff: Diff, files: &[(&str, &str, &str)]) -> Self {
        let files = files
            .iter()
            .map(|(revision, path, content)| {
                (
                    (revision.to_string(), RepoPath::new(*path)),
                    (*content).to_string(),
                )
            })
            .collect();
        Self {
            diff,
            files,
            reads: Mutex::new(Vec::new()),
            snapshots: Mutex::new(Vec::new()),
        }
    }

    fn reads(&self) -> Vec<(String, RepoPath)> {
        self.reads.lock().expect("reads lock").clone()
    }

    fn snapshots(&self) -> Vec<Snapshot> {
        self.snapshots.lock().expect("snapshots lock").clone()
    }
}

impl Vcs for FakeVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, PortError> {
        Ok(repo())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(vec![workspace("default", "/ws")])
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.snapshots
            .lock()
            .expect("snapshots lock")
            .push(snapshot);
        Ok(self.diff.clone())
    }

    fn file_at(
        &self,
        _ws: &Workspace,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<String, PortError> {
        let key = (revision.as_str().to_string(), path.clone());
        self.reads.lock().expect("reads lock").push(key.clone());
        self.files
            .get(&key)
            .cloned()
            .ok_or_else(|| PortError::InvalidData(format!("missing {} at {}", path, revision)))
    }
}

struct FakeGuides {
    current: Mutex<Option<Guide>>,
    images_dir: PathBuf,
}

impl FakeGuides {
    fn with_current(current: Option<Guide>) -> Self {
        Self {
            current: Mutex::new(current),
            images_dir: PathBuf::from("/data/ws/guide/images"),
        }
    }
}

impl GuideStore for FakeGuides {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(self.current.lock().expect("guide lock").clone())
    }

    fn save(&self, _repo: &Repo, _workspace: &str, guide: &Guide) -> Result<(), PortError> {
        *self.current.lock().expect("guide lock") = Some(guide.clone());
        Ok(())
    }

    fn images_dir(&self, _repo: &Repo, _workspace: &str) -> PathBuf {
        self.images_dir.clone()
    }

    fn settle(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _reviewed_head: Option<&reviu_core::domain::workspace::CommitId>,
        _days: u32,
        _verify: &dyn Fn(&reviu_core::domain::workspace::CommitId) -> Result<bool, PortError>,
    ) -> Result<bool, PortError> {
        Ok(false)
    }

    fn settle_gone(
        &self,
        _repo: &Repo,
        _live: &[String],
        _days: u32,
        _verify: &dyn Fn() -> Result<Vec<String>, PortError>,
    ) -> Result<(), PortError> {
        Ok(())
    }
}

struct FakeImages {
    accepted: BTreeSet<PathBuf>,
    checked: Mutex<Vec<PathBuf>>,
}

impl FakeImages {
    fn accepting(accepted: &[&str]) -> Self {
        Self {
            accepted: accepted.iter().map(PathBuf::from).collect(),
            checked: Mutex::new(Vec::new()),
        }
    }

    fn checked(&self) -> Vec<PathBuf> {
        self.checked.lock().expect("images lock").clone()
    }
}

impl ImageSource for FakeImages {
    fn canonical_path(&self, path: &Path) -> Result<PathBuf, String> {
        Ok(path.to_path_buf())
    }

    fn validate_image(&self, path: &Path) -> Result<(), String> {
        self.checked
            .lock()
            .expect("images lock")
            .push(path.to_path_buf());
        if self.accepted.contains(path) {
            Ok(())
        } else {
            Err(format!("image {} is not readable", path.display()))
        }
    }
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "demo".to_string(),
    }
}

fn workspace(name: &str, path: &str) -> Workspace {
    Workspace {
        name: name.to_string(),
        path: PathBuf::from(path),
        head: Revision {
            commit: CommitId::new("head-commit"),
            change: ChangeId::new("head-commit"),
            description: "task".to_string(),
        },
        is_default: true,
        kind: Default::default(),
        active_at: None,
    }
}

fn file(path: &str, old_path: Option<&str>, additions: u32, deletions: u32) -> FileDiff {
    FileDiff {
        path: RepoPath::new(path),
        old_path: old_path.map(RepoPath::new),
        status: if old_path.is_some() {
            FileStatus::Renamed
        } else {
            FileStatus::Modified
        },
        binary: false,
        hunks: Vec::new(),
        additions,
        deletions,
        fingerprint: 0,
        content_fingerprint: 0,
        old_mode: None,
        new_mode: None,
    }
}

fn diff(base: &str, head: &str, files: Vec<FileDiff>) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new(base),
            head: CommitId::new(head),
        },
        files,
    }
}

fn code_ref(label: &str, path: &str, side: Side, start: u32, end: u32, excerpt: &str) -> CodeRef {
    CodeRef {
        label: label.to_string(),
        path: RepoPath::new(path),
        side,
        start,
        end,
        excerpt: excerpt.to_string(),
    }
}

fn draft_with_code(code: Vec<CodeRef>) -> GuideDraft {
    GuideDraft {
        title: "Un cambio pequeño".to_string(),
        lead: "Una frase que explica el cambio.".to_string(),
        stops: vec![Stop {
            id: "parada".to_string(),
            area: "Área".to_string(),
            title: "Un título".to_string(),
            lead: "Una explicación.".to_string(),
            changes: vec![Change {
                id: "cambio".to_string(),
                title: "Un cambio".to_string(),
                body: "Qué hace ahora y por qué.".to_string(),
                code,
            }],
            ..Stop::default()
        }],
        set_aside: Vec::new(),
    }
}

fn stored_guide(base: &str, head: &str, draft: GuideDraft) -> Guide {
    Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: "default".to_string(),
            base: CommitId::new(base),
            head: CommitId::new(head),
            thread_id: None,
            generated_at: "2026-12-15T20:00:00Z".to_string(),
        },
        guide: draft,
    }
}

#[test]
fn prepare_stores_exact_excerpts_uses_old_paths_and_reads_each_source_once() {
    let diff = diff(
        "base",
        "head",
        vec![file("src/new.rs", Some("src/old.rs"), 1, 1)],
    );
    let vcs = FakeVcs::new(
        diff,
        &[
            ("base", "src/old.rs", "    let value = 1;\nsecond\n"),
            ("head", "src/new.rs", "fn new() {\n    let value = 2;\n}\n"),
        ],
    );
    let guides = FakeGuides::with_current(None);
    let images = FakeImages::accepting(&[]);
    let mut draft = draft_with_code(vec![
        code_ref(
            "La versión anterior",
            "src/new.rs",
            Side::Old,
            1,
            1,
            "let value = 1;",
        ),
        code_ref(
            "La versión nueva",
            "src/new.rs",
            Side::New,
            2,
            2,
            "let value = 2;",
        ),
    ]);
    draft.stops[0].tests = vec![code_ref(
        "Otra en la nueva",
        "src/new.rs",
        Side::New,
        2,
        2,
        "let value = 2;",
    )];

    let result = prepare(
        &vcs,
        &guides,
        &repo(),
        &workspace("default", "/ws"),
        draft,
        PrepareContext {
            draft_dir: Path::new("/drafts"),
            thread_id: Some("thread-1".to_string()),
            generated_at: "2026-12-15T20:00:00Z".to_string(),
            images: &images,
        },
    )
    .expect("valid guide");

    assert_eq!(result.schema, GUIDE_SCHEMA);
    assert_eq!(result.source.workspace, "default");
    assert_eq!(result.source.base, CommitId::new("base"));
    assert_eq!(result.source.head, CommitId::new("head"));
    assert_eq!(result.source.thread_id.as_deref(), Some("thread-1"));
    assert_eq!(result.source.generated_at, "2026-12-15T20:00:00Z");
    let change = &result.guide.stops[0].changes[0];
    assert_eq!(change.code[0].excerpt, "    let value = 1;");
    assert_eq!(change.code[1].excerpt, "    let value = 2;");
    assert_eq!(result.guide.stops[0].tests[0].excerpt, "    let value = 2;");
    assert_eq!(
        vcs.reads(),
        vec![
            ("base".to_string(), RepoPath::new("src/old.rs")),
            ("head".to_string(), RepoPath::new("src/new.rs")),
        ]
    );
    assert_eq!(vcs.snapshots(), vec![Snapshot::Refresh]);
}

#[test]
fn prepare_reports_every_problem_with_pure_problems_first() {
    let diff = diff("base", "head", vec![file("src/a.txt", None, 1, 0)]);
    let vcs = FakeVcs::new(diff, &[("head", "src/a.txt", "actual\nnext\n")]);
    let guides = FakeGuides::with_current(None);
    let images = FakeImages::accepting(&[]);
    let mut draft = draft_with_code(vec![
        code_ref("Mal", "src/a.txt", Side::New, 1, 1, "expected"),
        code_ref("Lejos", "src/a.txt", Side::New, 1, 4, "actual"),
        code_ref("Larga", "src/a.txt", Side::New, 1, 41, "actual"),
    ]);
    draft.stops[0].title.clear();
    draft.stops[0].changes[0].body.clear();
    draft.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: vec![GuideImage {
            label: "Captura".to_string(),
            file: "missing.png".to_string(),
        }],
    }));
    draft.set_aside = vec![SetAside {
        path: RepoPath::new("src/other.txt"),
        note: "No hace falta leerlo.".to_string(),
    }];

    let problems = prepare(
        &vcs,
        &guides,
        &repo(),
        &workspace("default", "/ws"),
        draft,
        PrepareContext {
            draft_dir: Path::new("/drafts"),
            thread_id: None,
            generated_at: "2026-12-15T20:00:00Z".to_string(),
            images: &images,
        },
    )
    .expect_err("invalid draft");

    assert_eq!(problems[0].place, "stops[0] \"parada\".title");
    assert_eq!(problems[0].message, "title cannot be blank");
    assert!(problems.iter().any(|problem| {
        problem.place == "set_aside[0].path" && problem.message.contains("not a changed file")
    }));
    assert!(problems.iter().any(|problem| {
        problem.place == "stops[0] \"parada\" · changes[0].code[0].start"
            && problem.message.contains("actual")
            && problem.message.contains("expected")
    }));
    assert!(problems.iter().any(|problem| {
        problem.place == "stops[0] \"parada\" · changes[0].code[1].end"
            && problem.message.contains("4")
            && problem.message.contains("2 lines")
    }));
    assert!(problems.iter().any(|problem| {
        problem.place == "stops[0] \"parada\" · changes[0].body"
            && problem.message.contains("no explanation")
    }));
    assert!(problems.iter().any(|problem| {
        problem.place == "stops[0] \"parada\" · changes[0].code[2]"
            && problem.message.contains("41 lines, the limit is 40")
    }));
    assert!(problems.iter().any(|problem| {
        problem.place == "stops[0] \"parada\" · visual.items[0].file"
            && problem.message.contains("/drafts/missing.png")
    }));
    assert!(!vcs.reads().is_empty());
}

#[test]
fn prepare_keeps_stored_image_names_and_resolves_relative_sources() {
    let diff = diff("base", "head", vec![file("src/a.txt", None, 1, 0)]);
    let vcs = FakeVcs::new(diff, &[("head", "src/a.txt", "line\n")]);
    let current = stored_guide(
        "base",
        "head",
        GuideDraft {
            title: "Viejo".to_string(),
            lead: "Viejo.".to_string(),
            stops: vec![Stop {
                id: "vieja".to_string(),
                area: "Área".to_string(),
                title: "Título".to_string(),
                lead: "Lead.".to_string(),
                visual: Some(Visual::Images(ImagesVisual {
                    items: vec![GuideImage {
                        label: "Vieja".to_string(),
                        file: "0123456789abcdef.png".to_string(),
                    }],
                })),
                ..Stop::default()
            }],
            set_aside: Vec::new(),
        },
    );
    let guides = FakeGuides::with_current(Some(current));
    let images = FakeImages::accepting(&[
        "/data/ws/guide/images/0123456789abcdef.png",
        "/drafts/shot.png",
    ]);
    let mut draft = draft_with_code(vec![code_ref(
        "La línea",
        "src/a.txt",
        Side::New,
        1,
        1,
        "line",
    )]);
    draft.stops[0].visual = Some(Visual::Images(ImagesVisual {
        items: vec![
            GuideImage {
                label: "Guardada".to_string(),
                file: "0123456789abcdef.png".to_string(),
            },
            GuideImage {
                label: "Nueva".to_string(),
                file: "shot.png".to_string(),
            },
        ],
    }));

    let guide = prepare(
        &vcs,
        &guides,
        &repo(),
        &workspace("default", "/ws"),
        draft,
        PrepareContext {
            draft_dir: Path::new("/drafts"),
            thread_id: None,
            generated_at: "2026-12-15T20:00:00Z".to_string(),
            images: &images,
        },
    )
    .expect("valid guide");
    let Visual::Images(visual) = guide.guide.stops[0].visual.as_ref().expect("visual") else {
        panic!("images visual");
    };
    assert_eq!(visual.items[0].file, "0123456789abcdef.png");
    assert_eq!(visual.items[1].file, "/drafts/shot.png");
    assert_eq!(
        images.checked(),
        vec![
            PathBuf::from("/data/ws/guide/images/0123456789abcdef.png"),
            PathBuf::from("/drafts/shot.png"),
        ]
    );

    let shown = show_guide(&guide).expect("shown json");
    assert!(shown.contains("0123456789abcdef.png"));
    assert!(shown.contains("/drafts/shot.png"));
}

fn brief_diff(files: Vec<FileDiff>) -> Diff {
    diff("base-1", "head-1", files)
}

#[test]
fn brief_has_rules_files_and_the_stale_or_current_guide() {
    let diff = brief_diff(vec![
        file("src/a.ts", None, 3, 1),
        file("src/a.test.ts", None, 5, 0),
        file("package-lock.json", None, 2, 2),
    ]);
    let settings = Settings::default();
    let ws = workspace("default", "/ws");
    let guide = stored_guide(
        "old-base",
        "old-head",
        draft_with_code(vec![code_ref(
            "La línea",
            "src/a.ts",
            Side::New,
            1,
            1,
            "line",
        )]),
    );
    let output = brief(&BriefInput {
        command: "reviu guide",
        workspace: &ws,
        diff: &diff,
        stacked_on: None,
        settings: &settings,
        general_rules: "Regla general.",
        repository_rules: "Regla del repositorio.",
        guide: Ok(Some(&guide)),
    });
    assert!(output.contains("reviu guide save <file> --workspace /ws"));
    assert!(output.contains("## The reviewer's rules"));
    assert!(output.contains("Regla general."));
    assert!(output.contains("Regla del repositorio."));
    assert!(output.contains("win when they conflict"));
    assert!(output.contains("## This change"));
    assert!(output.contains("Workspace: /ws"));
    assert!(output.contains("Base: base-1"));
    assert!(output.contains("Head: head-1"));
    assert!(output.contains("- src/a.ts +3 −1\n"));
    assert!(output.contains("- src/a.test.ts +5 −0\n"));
    assert!(output.contains("- package-lock.json +2 −2 (lockfile, set apart)"));
    assert!(output.contains("## The current guide"));
    assert!(output.contains(
        "The current guide is stale for this change (it was written for base old-base and head old-head)."
    ));
    assert!(output.contains("- parada: Un título"));
    assert!(output.contains("reviu guide show --workspace /ws"));

    let current = brief(&BriefInput {
        command: "reviu guide",
        workspace: &ws,
        diff: &diff,
        stacked_on: None,
        settings: &settings,
        general_rules: "",
        repository_rules: "",
        guide: Ok(Some(&stored_guide(
            "base-1",
            "head-1",
            draft_with_code(vec![code_ref(
                "La línea",
                "src/a.ts",
                Side::New,
                1,
                1,
                "line",
            )]),
        ))),
    });
    assert!(!current.contains("## The reviewer's rules"));
    assert!(current.contains("The current guide is up to date (not stale)."));
}

#[test]
fn brief_omits_the_current_guide_when_none_exists_and_limits_the_file_list() {
    let mut files = vec![file("first.ts", None, 1, 0)];
    for index in 0..205 {
        files.push(file(&format!("src/file-{index}.ts"), None, 1, 0));
    }
    let diff = brief_diff(files);
    let settings = Settings::default();
    let ws = workspace("default", "/ws");
    let output = brief(&BriefInput {
        command: "reviu guide",
        workspace: &ws,
        diff: &diff,
        stacked_on: None,
        settings: &settings,
        general_rules: "",
        repository_rules: "",
        guide: Ok(None),
    });
    assert!(!output.contains("## The current guide"));
    assert!(!output.contains("## The reviewer's rules"));
    let change = output
        .split("## This change")
        .nth(1)
        .expect("change section");
    assert_eq!(
        change.lines().filter(|line| line.starts_with("- ")).count(),
        200
    );
    assert!(output.contains("6 more changed files not listed."));
    assert!(!output.contains("file-204.ts"));
}

#[test]
fn brief_survives_a_guide_it_cannot_read() {
    let output = brief(&BriefInput {
        command: "reviu guide",
        workspace: &workspace("default", "/ws"),
        diff: &brief_diff(Vec::new()),
        stacked_on: None,
        settings: &Settings::default(),
        general_rules: "",
        repository_rules: "",
        guide: Err("unsupported\nguide schema 2".into()),
    });
    assert!(output.contains("cannot be read (unsupported guide schema 2)"));
}

/// A workspace stacked on `below`: its task reaches the trunk, its own change
/// starts at the tip of `below`.
#[derive(Default)]
struct StackedVcs {
    no_layout: bool,
}

impl Vcs for StackedVcs {
    fn repo(&self, _cwd: &Path) -> Result<Repo, PortError> {
        Ok(repo())
    }

    fn workspaces(&self, _repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        Ok(vec![
            workspace("below", "/below"),
            workspace("default", "/ws"),
        ])
    }

    fn workspace_layout(&self, _repo: &Repo) -> Result<WorkspaceLayout, PortError> {
        if self.no_layout {
            return Err(PortError::Io(std::io::Error::other("no layout")));
        }
        Ok(WorkspaceLayout {
            parents: BTreeMap::from([(
                "default".to_string(),
                WorkspaceParent {
                    name: "below".to_string(),
                    tip: CommitId::new("below-tip"),
                },
            )]),
            ..WorkspaceLayout::default()
        })
    }

    fn diff(&self, _repo: &Repo, _ws: &Workspace, _snapshot: Snapshot) -> Result<Diff, PortError> {
        Ok(diff(
            "trunk",
            "head",
            vec![
                file("src/below.ts", None, 4, 0),
                file("src/a.ts", None, 1, 1),
            ],
        ))
    }

    fn compare(
        &self,
        _repo: &Repo,
        _ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        _snapshot: Snapshot,
    ) -> Result<Diff, PortError> {
        assert_eq!(head, None);
        Ok(diff(
            base.as_str(),
            "head",
            vec![file("src/a.ts", None, 1, 1)],
        ))
    }
}

#[test]
fn a_stacked_workspace_is_explained_from_the_workspace_below_it() {
    let ws = workspace("default", "/ws");
    let change =
        guide_change(&StackedVcs::default(), &repo(), &ws, Snapshot::Refresh).expect("change");
    assert_eq!(change.stacked_on.as_deref(), Some("below"));
    assert_eq!(change.diff.range.base, CommitId::new("below-tip"));
    let paths: Vec<&str> = change
        .diff
        .files
        .iter()
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(paths, ["src/a.ts"]);

    let below = guide_change(
        &StackedVcs::default(),
        &repo(),
        &workspace("below", "/below"),
        Snapshot::Refresh,
    )
    .expect("change");
    assert_eq!(below.stacked_on, None);
    assert_eq!(below.diff.range.base, CommitId::new("trunk"));

    // The app opens the whole task when it cannot read the layout.
    let unread = guide_change(
        &StackedVcs { no_layout: true },
        &repo(),
        &ws,
        Snapshot::Refresh,
    )
    .expect("change");
    assert_eq!(unread.stacked_on, None);
    assert_eq!(unread.diff.range.base, CommitId::new("trunk"));

    let images = FakeImages::accepting(&[]);
    let mut draft = draft_with_code(Vec::new());
    draft.set_aside = vec![SetAside {
        path: RepoPath::new("src/below.ts"),
        note: "De la otra tarea".to_string(),
    }];
    let problems = prepare(
        &StackedVcs::default(),
        &FakeGuides::with_current(None),
        &repo(),
        &ws,
        draft,
        PrepareContext {
            draft_dir: Path::new("/drafts"),
            thread_id: None,
            generated_at: "2026-12-21T10:00:00Z".to_string(),
            images: &images,
        },
    )
    .expect_err("a file of the workspace below is not part of this change");
    assert_eq!(problems.len(), 1);
    assert_eq!(problems[0].place, "set_aside[0].path");

    let guide = prepare(
        &StackedVcs::default(),
        &FakeGuides::with_current(None),
        &repo(),
        &ws,
        draft_with_code(Vec::new()),
        PrepareContext {
            draft_dir: Path::new("/drafts"),
            thread_id: None,
            generated_at: "2026-12-21T10:00:00Z".to_string(),
            images: &images,
        },
    )
    .expect("valid guide");
    assert_eq!(guide.source.base, CommitId::new("below-tip"));
}

#[test]
fn the_brief_names_the_workspace_the_change_is_stacked_on() {
    let ws = workspace("default", "/ws");
    let change =
        guide_change(&StackedVcs::default(), &repo(), &ws, Snapshot::Refresh).expect("change");
    let output = brief(&BriefInput {
        command: "reviu guide",
        workspace: &ws,
        diff: &change.diff,
        stacked_on: change.stacked_on.as_deref(),
        settings: &Settings::default(),
        general_rules: "",
        repository_rules: "",
        guide: Ok(None),
    });
    assert!(output.contains("Base: below-tip"));
    assert!(output.contains("Stacked on the workspace `below`"));
    assert!(!output.contains("src/below.ts"));
}
