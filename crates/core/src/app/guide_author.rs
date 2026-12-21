use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::domain::diff::Diff;
use crate::domain::guide::{
    CodeRef, CodeRefProblem, GUIDE_SCHEMA, Guide, GuideDraft, GuideProblem, GuideSource, Visual,
};
use crate::domain::review::Side;
use crate::domain::settings::{FileKind, FileRule, Settings, file_kind};
use crate::domain::workspace::{Repo, RepoPath, Workspace};
use crate::ports::{GuideStore, PortError, Snapshot, Vcs};

const FILE_LIST_LIMIT: usize = 200;
const CHANGE_LINES_LIMIT: u32 = 40;

pub trait ImageSource {
    fn canonical_path(&self, path: &Path) -> Result<PathBuf, String>;
    fn validate_image(&self, path: &Path) -> Result<(), String>;
}

pub struct PrepareContext<'a> {
    pub draft_dir: &'a Path,
    pub thread_id: Option<String>,
    pub generated_at: String,
    pub images: &'a dyn ImageSource,
}

/// What a guide explains: what the workspace adds to the one it is stacked on,
/// or its whole task. The same change the workspace opens on.
pub struct GuideChange {
    pub diff: Diff,
    pub stacked_on: Option<String>,
}

pub fn guide_change(
    vcs: &dyn Vcs,
    repo: &Repo,
    workspace: &Workspace,
    snapshot: Snapshot,
) -> Result<GuideChange, PortError> {
    // Without a layout the app opens the whole task, so the guide explains that.
    let parent = vcs
        .workspace_layout(repo)
        .ok()
        .and_then(|mut layout| layout.parents.remove(&workspace.name));
    let diff = match &parent {
        Some(parent) => vcs.compare(repo, workspace, &parent.tip, None, snapshot)?,
        None => vcs.diff(repo, workspace, snapshot)?,
    };
    Ok(GuideChange {
        diff,
        stacked_on: parent.map(|parent| parent.name),
    })
}

pub struct BriefInput<'a> {
    pub command: &'a str,
    pub workspace: &'a Workspace,
    pub diff: &'a Diff,
    /// The workspace this one is stacked on, whose changes the diff leaves out.
    pub stacked_on: Option<&'a str>,
    pub settings: &'a Settings,
    pub general_rules: &'a str,
    pub repository_rules: &'a str,
    /// The stored guide, or why it cannot be read.
    pub guide: Result<Option<&'a Guide>, String>,
}

pub fn parse_draft(json: &str) -> Result<GuideDraft, serde_json::Error> {
    serde_json::from_str(json)
}

pub fn show_guide(guide: &Guide) -> Result<String, serde_json::Error> {
    serde_json::to_string_pretty(&guide.guide)
}

pub fn prepare(
    vcs: &dyn Vcs,
    guides: &dyn GuideStore,
    repo: &Repo,
    workspace: &Workspace,
    mut draft: GuideDraft,
    context: PrepareContext<'_>,
) -> Result<Guide, Vec<GuideProblem>> {
    let mut problems = draft.problems();
    let diff = match guide_change(vcs, repo, workspace, Snapshot::Refresh) {
        Ok(change) => change.diff,
        Err(error) => {
            problems.push(GuideProblem {
                place: "workspace".to_string(),
                message: one_line(&error.to_string()),
            });
            return Err(problems);
        }
    };

    let changed: BTreeSet<&str> = diff.files.iter().map(|file| file.path.as_str()).collect();
    for (index, item) in draft.set_aside.iter().enumerate() {
        if !changed.contains(item.path.as_str()) {
            problems.push(GuideProblem {
                place: format!("set_aside[{index}].path"),
                message: format!("`{}` is not a changed file", item.path),
            });
        }
    }

    {
        let mut sources = Sources::new(vcs, workspace, &diff);
        for (stop_index, stop) in draft.stops.iter_mut().enumerate() {
            let stop_place = format!("stops[{stop_index}] \"{}\"", stop.id);
            for (change_index, change) in stop.changes.iter_mut().enumerate() {
                let change_place = format!("{stop_place} · changes[{change_index}]");
                // Only for a new draft: a guide already stored stays readable without it.
                if !change.code.is_empty() && change.body.trim().is_empty() {
                    problems.push(GuideProblem {
                        place: format!("{change_place}.body"),
                        message: "the code has no explanation: say what it does now and why"
                            .to_string(),
                    });
                }
                for (code_index, reference) in change.code.iter_mut().enumerate() {
                    let place = format!("{change_place}.code[{code_index}]");
                    let lines = reference
                        .end
                        .saturating_sub(reference.start)
                        .saturating_add(1);
                    if lines > CHANGE_LINES_LIMIT {
                        problems.push(GuideProblem {
                            place: place.clone(),
                            message: format!(
                                "{lines} lines, the limit is {CHANGE_LINES_LIMIT}: show the ones the text explains and move the rest to `more`"
                            ),
                        });
                    }
                    locate_reference(&mut sources, reference, &place, &mut problems);
                }
            }
            for (test_index, reference) in stop.tests.iter_mut().enumerate() {
                let place = format!("{stop_place} · tests[{test_index}]");
                locate_reference(&mut sources, reference, &place, &mut problems);
            }
            for (more_index, reference) in stop.more.iter_mut().enumerate() {
                let place = format!("{stop_place} · more[{more_index}]");
                locate_reference(&mut sources, reference, &place, &mut problems);
            }
        }
    }

    let stored_images = guides
        .load(repo, &workspace.name)
        .ok()
        .flatten()
        .map(|guide| image_names(&guide.guide))
        .unwrap_or_default();
    let images_dir = guides.images_dir(repo, &workspace.name);
    let roots = [context.draft_dir, workspace.path.as_path()]
        .into_iter()
        .filter_map(|dir| context.images.canonical_path(dir).ok())
        .collect::<Vec<_>>();
    for (stop_index, stop) in draft.stops.iter_mut().enumerate() {
        let stop_place = format!("stops[{stop_index}] \"{}\"", stop.id);
        if let Some(visual) = &mut stop.visual {
            prepare_visual(
                visual,
                &format!("{stop_place} · visual"),
                &context,
                &roots,
                &stored_images,
                &images_dir,
                &mut problems,
            );
        }
        if let Some(stop_context) = &mut stop.context
            && let Some(visual) = &mut stop_context.visual
        {
            prepare_visual(
                visual,
                &format!("{stop_place} · context.visual"),
                &context,
                &roots,
                &stored_images,
                &images_dir,
                &mut problems,
            );
        }
    }

    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(Guide {
        schema: GUIDE_SCHEMA,
        source: GuideSource {
            workspace: workspace.name.clone(),
            base: diff.range.base,
            head: diff.range.head,
            thread_id: context.thread_id.filter(|id| !id.is_empty()),
            generated_at: context.generated_at,
        },
        guide: draft,
    })
}

pub fn brief(input: &BriefInput<'_>) -> String {
    let workspace = shell_quote(&input.workspace.path.to_string_lossy());
    let mut output = include_str!("guide_brief.md")
        .replace("{command}", input.command)
        .replace("{workspace}", &workspace);

    let general = input.general_rules.trim();
    let repository = input.repository_rules.trim();
    if !general.is_empty() || !repository.is_empty() {
        output.push_str("\n## The reviewer's rules\n");
        if !general.is_empty() {
            output.push_str("\n### General\n\n");
            output.push_str(general);
            output.push('\n');
        }
        if !repository.is_empty() {
            output.push_str("\n### This repository\n\n");
            output.push_str(repository);
            output.push('\n');
        }
        if !general.is_empty() && !repository.is_empty() {
            output.push_str(
                "\nThe rules for this repository win when they conflict with the general ones.\n",
            );
        }
    }

    output.push_str("\n## This change\n\n");
    let _ = writeln!(output, "Workspace: {}", input.workspace.path.display());
    let _ = writeln!(output, "Base: {}", input.diff.range.base);
    let _ = writeln!(output, "Head: {}", input.diff.range.head);
    if let Some(parent) = input.stacked_on {
        let _ = writeln!(
            output,
            "Stacked on the workspace `{parent}`: the guide covers only what this one adds. Leave what `{parent}` changed out, even if this conversation also worked on it."
        );
    }
    output.push('\n');
    for file in input.diff.files.iter().take(FILE_LIST_LIMIT) {
        let rule = input.settings.rule_for(file.path.as_str());
        let annotation = if rule == FileRule::Show {
            String::new()
        } else if let Some(kind) = file_kind(file.path.as_str()) {
            format!(" ({}, {})", kind_label(kind), rule_label(rule))
        } else {
            format!(" ({})", rule_label(rule))
        };
        let _ = writeln!(
            output,
            "- {} +{} −{}{}",
            file.path, file.additions, file.deletions, annotation
        );
    }
    if input.diff.files.len() > FILE_LIST_LIMIT {
        let rest = input.diff.files.len() - FILE_LIST_LIMIT;
        let _ = writeln!(output, "{rest} more changed files not listed.");
    }

    if let Err(error) = &input.guide {
        let _ = writeln!(
            output,
            "\n## The current guide\n\nThe stored guide cannot be read ({}). Write a new one: saving replaces it.",
            one_line(error)
        );
    }
    if let Ok(Some(guide)) = &input.guide {
        output.push_str("\n## The current guide\n\n");
        if guide.is_stale_for(&input.diff.range) {
            let _ = writeln!(
                output,
                "The current guide is stale for this change (it was written for base {} and head {}).",
                guide.source.base, guide.source.head
            );
        } else {
            output.push_str("The current guide is up to date (not stale).\n");
        }
        for stop in &guide.guide.stops {
            let _ = writeln!(output, "- {}: {}", stop.id, stop.title);
        }
        let _ = writeln!(
            output,
            "\nRun `{} show --workspace {}` to read the full draft.",
            input.command, workspace
        );
    }
    output
}

struct Sources<'a> {
    vcs: &'a dyn Vcs,
    workspace: &'a Workspace,
    diff: &'a Diff,
    cache: BTreeMap<(u8, RepoPath), Result<String, String>>,
}

impl<'a> Sources<'a> {
    fn new(vcs: &'a dyn Vcs, workspace: &'a Workspace, diff: &'a Diff) -> Self {
        Self {
            vcs,
            workspace,
            diff,
            cache: BTreeMap::new(),
        }
    }

    fn read(&mut self, side: Side, path: &RepoPath) -> Result<String, String> {
        let resolved = match side {
            Side::Old => self
                .diff
                .files
                .iter()
                .find(|file| file.path == *path)
                .and_then(|file| file.old_path.as_ref())
                .unwrap_or(path),
            Side::New => path,
        };
        let key = (side_key(side), resolved.clone());
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }
        let revision = match side {
            Side::Old => &self.diff.range.base,
            Side::New => &self.diff.range.head,
        };
        let result = self
            .vcs
            .file_at(self.workspace, revision, resolved)
            .map_err(|error| error.to_string());
        self.cache.insert(key, result.clone());
        result
    }
}

fn side_key(side: Side) -> u8 {
    match side {
        Side::Old => 0,
        Side::New => 1,
    }
}

fn locate_reference(
    sources: &mut Sources<'_>,
    reference: &mut CodeRef,
    place: &str,
    problems: &mut Vec<GuideProblem>,
) {
    if reference.start == 0 || reference.start > reference.end {
        return;
    }
    if reference.path.as_str().trim().is_empty() {
        return;
    }
    let source = match sources.read(reference.side, &reference.path) {
        Ok(source) => source,
        Err(message) => {
            problems.push(GuideProblem {
                place: format!("{place}.path"),
                message: one_line(&format!("cannot read `{}`: {message}", reference.path)),
            });
            return;
        }
    };
    match reference.locate(&source) {
        Ok(exact) => reference.excerpt = exact,
        Err(CodeRefProblem::InvalidRange { .. }) => {}
        Err(error) => {
            let field = match error {
                CodeRefProblem::PastEnd { .. } => "end",
                CodeRefProblem::ExcerptMismatch { .. } => "start",
                CodeRefProblem::InvalidRange { .. } => return,
            };
            problems.push(GuideProblem {
                place: format!("{place}.{field}"),
                message: error.to_string(),
            });
        }
    }
}

fn image_names(draft: &GuideDraft) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for stop in &draft.stops {
        if let Some(visual) = &stop.visual {
            collect_image_names(visual, &mut names);
        }
        if let Some(context) = &stop.context
            && let Some(visual) = &context.visual
        {
            collect_image_names(visual, &mut names);
        }
    }
    names
}

fn collect_image_names(visual: &Visual, names: &mut BTreeSet<String>) {
    if let Visual::Images(images) = visual {
        for item in &images.items {
            names.insert(item.file.clone());
        }
    }
}

fn prepare_visual(
    visual: &mut Visual,
    place: &str,
    context: &PrepareContext<'_>,
    roots: &[PathBuf],
    stored_images: &BTreeSet<String>,
    images_dir: &Path,
    problems: &mut Vec<GuideProblem>,
) {
    let Visual::Images(images) = visual else {
        return;
    };
    for (index, image) in images.items.iter_mut().enumerate() {
        let image_place = format!("{place}.items[{index}]");
        if image.file.trim().is_empty() {
            continue;
        }
        let source = Path::new(&image.file);
        let stored =
            stored_images.contains(&image.file) && source.file_name() == Some(source.as_os_str());
        let resolved = if stored {
            Ok(images_dir.join(source))
        } else {
            resolve_image(context.images, &context.draft_dir.join(source), roots)
        };
        let validated = resolved.and_then(|path| {
            context.images.validate_image(&path)?;
            Ok(path)
        });
        match validated {
            Ok(_) if stored => {}
            Ok(resolved) => match resolved.to_str() {
                Some(text) => image.file = text.to_string(),
                None => problems.push(GuideProblem {
                    place: format!("{image_place}.file"),
                    message: format!("image path {} is not valid UTF-8", resolved.display()),
                }),
            },
            Err(message) => problems.push(GuideProblem {
                place: format!("{image_place}.file"),
                message: one_line(&message),
            }),
        }
    }
}

fn resolve_image(
    images: &dyn ImageSource,
    source: &Path,
    roots: &[PathBuf],
) -> Result<PathBuf, String> {
    let resolved = images.canonical_path(source)?;
    if !roots.iter().any(|root| resolved.starts_with(root)) {
        return Err(format!(
            "{}: image is outside the draft directory and workspace",
            source.display()
        ));
    }
    Ok(resolved)
}

fn kind_label(kind: FileKind) -> &'static str {
    match kind {
        FileKind::Generated => "generated",
        FileKind::Lockfile => "lockfile",
        FileKind::Vendored => "vendored",
        FileKind::AgentConfig => "agent config",
        FileKind::Test => "test",
    }
}

fn rule_label(rule: FileRule) -> &'static str {
    match rule {
        FileRule::Show => "shown",
        FileRule::Fold => "folded",
        FileRule::Apart => "set apart",
    }
}

/// A POSIX shell argument that survives any path, quoted only when it has to be.
pub fn shell_quote(text: &str) -> String {
    let safe = !text.is_empty()
        && text
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'/' | b'-'));
    if safe {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', "'\\''"))
}

fn one_line(message: &str) -> String {
    message.split_whitespace().collect::<Vec<_>>().join(" ")
}
