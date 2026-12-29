use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use reviu_core::app::state::{Effect, Load, Msg, Ports, WorkspaceEntry};
use reviu_core::domain::diff::{Diff, parse_git_patch};
use reviu_core::domain::files::{FileBlame, FileContent};
use reviu_core::domain::guide::Guide;
use reviu_core::domain::review::{FeedbackAnswer, WorkspaceReview};
use reviu_core::domain::settings::{FileKind, Settings};
use reviu_core::domain::workspace::{
    BookmarkLevel, ChangeId, CommitId, DiffRange, HistoryCommit, RefsVersion, Repo, RepoPath,
    Revision, StackGraph, StackNode, Workspace, WorkspaceBookmarks, WorkspaceLayout,
    WorkspaceParent,
};
use reviu_core::ports::{
    AnswerStore, GuideStore, PortError, ReviewStore, SettingsStore, Snapshot, Threads, Vcs,
};
use zgx::scene::{Insets, NodeKind, Rect};
use zgx_script::testing::TestApp;
use zgx_script::{ScriptHost, Value};

use super::{Desktop, NoAnswers, NoPullRequests, NoThreads, install};

const FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)

local function dispatch(kind: string, value: any)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local function sidebar(): string
	local out = {}
	for _, project in model:get().sidebar do
		for _, rows in { project.rows, project.empty } do
			for _, item in rows do
				table.insert(
					out,
					item.name
						.. ":"
						.. item.status
						.. ":"
						.. tostring(item.working)
						.. ":"
						.. tostring(item.active)
						.. ":"
						.. tostring(item.hidden)
				)
			end
		end
	end
	return table.concat(out, ",")
end

local function home(): string
	local h = model:get().home
	local cards = {}
	for _, card in h.cards do
		local stats = card.stats
		table.insert(
			cards,
			card.name
				.. ":"
				.. card.status
				.. ":"
				.. stats.state
				.. ":"
				.. tostring(stats.files)
				.. ":"
				.. card.title
		)
	end
	return table.concat({
		tostring(h.reviewed),
		tostring(h.total),
		tostring(h.additions),
		tostring(h.deletions),
		tostring(h.drafts),
		tostring(h.has_hidden),
		tostring(h.next or ""),
		table.concat(cards, ";"),
	}, "|")
end

local function header(): string
	local h = model:get().header
	if not h then
		return ""
	end
	return h.name
		.. "|"
		.. h.base
		.. "|"
		.. h.head
		.. "|"
		.. tostring(h.files)
		.. "|"
		.. tostring(h.additions)
		.. "|"
		.. tostring(h.deletions)
		.. "|"
		.. h.status
end

return ui.column {
	w_full = true,
	h_full = true,
	items = "start",
	ui.row {
		ui.button { id = "open-a", "open", on_click = function() dispatch("open_workspace", "a") end },
		ui.button { id = "go-home", "home", on_click = function() dispatch("go_home") end },
		ui.button { id = "reload", "reload", on_click = function() dispatch("reload") end },
		ui.button { id = "theme-light", "light", on_click = function() dispatch("set_theme", "light") end },
	},
	ui.row {
		ui.button { id = "theme-dark", "dark", on_click = function() dispatch("set_theme", "dark") end },
		ui.button { id = "theme-system", "system", on_click = function() dispatch("set_theme", "system") end },
		ui.button { id = "review-on", "on", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = true }) end },
		ui.button { id = "review-off", "off", on_click = function() dispatch("set_reviewed", { workspace = "a", reviewed = false }) end },
	},
	ui.row {
		ui.button { id = "hide-a", "hide", on_click = function() dispatch("set_hidden", { workspace = "a", hidden = true }) end },
		ui.button { id = "show-hidden", "shown", on_click = function() dispatch("show_hidden", true) end },
		ui.button { id = "dismiss", "dismiss", on_click = function() dispatch("dismiss_notice") end },
		ui.button { id = "palette", "palette", on_click = function() dispatch("palette_open") end },
	},
	ui.text { id = "route", function() return model:get().route end },
	ui.text { id = "theme", function() return model:get().theme end },
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "error", function() return tostring(model:get().error or "") end },
	ui.text { id = "notice", function() return tostring(model:get().notice or "") end },
	ui.text { id = "show_hidden", function() return tostring(model:get().show_hidden) end },
	ui.text { id = "sidebar", sidebar },
	ui.text { id = "home", home },
	ui.text { id = "header", header },
	ui.text { id = "header-head-id", function()
		local h = model:get().header
		return if h then h.head_id else ""
	end },
}
"#;

const CODE_FIXTURE: &str = r#"
local store = ui.shared("app.model", nil :: any)
local model = ui.computed(function(): any
	return store:get()
end)

local function dispatch(kind: string, value: any)
	ui.invoke("app.dispatch", { kind = kind, value = value })
end

local function code(): any
	return model:get().code
end

local function sticky(): string
	local out = {}
	for _, row in code().sticky do
		table.insert(out, tostring(row))
	end
	return table.concat(out, ",")
end

local function tree(): string
	local out = {}
	for _, t in code().tree do
		table.insert(
			out,
			table.concat({
				tostring(t.depth),
				t.name,
				t.path,
				tostring(t.dir),
				tostring(t.collapsed),
				tostring(t.file or ""),
				tostring(t.status or ""),
				tostring(t.seen),
				tostring(t.selected),
			}, ":")
		)
	end
	return table.concat(out, ";")
end

local function scroll(): string
	local s = code().scroll_to
	if s == nil then
		return ""
	end
	return tostring(s.id) .. ":" .. tostring(s.row)
end

local function side(s: any): string
	if s == nil then
		return ""
	end
	return s.kind .. ":" .. tostring(s.no) .. ":" .. s.text
end

local function row(i: any): string
	local _ = code().version
	local r = ui.call_sync("diff.row", i)
	if r == nil then
		return ""
	end
	if r.type == "file_header" then
		return r.type
			.. "::"
			.. string.format(
				"%d|%s|%s|%s|%d|%d|%s|%s|%s",
				r.file,
				r.path,
				r.old_path or "",
				r.status,
				r.additions,
				r.deletions,
				tostring(r.seen),
				tostring(r.collapsed),
				tostring(r.selected)
			)
	elseif r.type == "hunk_header" then
		return r.type .. "::" .. r.text
	elseif r.type == "line" then
		return r.type
			.. "::"
			.. r.kind
			.. "|"
			.. (if r.old_no == nil then "" else tostring(r.old_no))
			.. "|"
			.. (if r.new_no == nil then "" else tostring(r.new_no))
			.. "|"
			.. r.text
	elseif r.type == "split_line" then
		return r.type .. "::" .. side(r.left) .. "|" .. side(r.right)
	elseif r.type == "note" then
		return r.type .. "::" .. r.note
	end
	return r.type
end

local function action(id: string, kind: string, value: any)
	return ui.button {
		id = id,
		".",
		on_click = function()
			dispatch(kind, value)
		end,
	}
end

return ui.column {
	w_full = true,
	h_full = true,
	ui.row {
		action("open-a", "open_workspace", "a"),
		action("go-home", "go_home", nil),
		action("reload", "reload", nil),
		action("toggle-seen-0", "toggle_seen", 0),
		action("toggle-seen-1", "toggle_seen", 1),
	},
	ui.row {
		action("toggle-collapsed-0", "toggle_collapsed", 0),
		action("toggle-collapsed-1", "toggle_collapsed", 1),
		action("layout-split", "set_layout", "split"),
		action("layout-unified", "set_layout", "unified"),
		action("layout-bad", "set_layout", "columns"),
	},
	ui.row {
		action("set-filter", "set_filter", "b"),
		action("set-filter-empty", "set_filter", ""),
		action("set-filter-number", "set_filter", 42),
		action("toggle-dir", "toggle_dir", "src"),
		action("toggle-dir-empty", "toggle_dir", ""),
	},
	ui.row {
		action("click-file-0", "click_file", { file = 0, shift = false, toggle = false }),
		action("click-file-1", "click_file", { file = 1, shift = false, toggle = false }),
		action("click-file-shift-0", "click_file", { file = 0, shift = true, toggle = false }),
		action("click-file-toggle-1", "click_file", { file = 1, shift = false, toggle = true }),
		action("click-file-oob", "click_file", { file = 2, shift = false, toggle = false }),
	},
	ui.row {
		action("click-file-neg", "click_file", { file = -1, shift = false, toggle = false }),
		action("click-file-missing", "click_file", { file = 0 }),
		action("click-file-badbool", "click_file", { file = 0, shift = "no", toggle = false }),
		action("mark-selected-seen", "mark_selected_seen", nil),
		action("scroll-applied", "scroll_applied", 1),
	},
	ui.row {
		action("scroll-applied-wrong", "scroll_applied", 99),
		action("scroll-applied-neg", "scroll_applied", -1),
		action("scroll-applied-frac", "scroll_applied", 1.5),
		action("next-change-1", "next_change", 1),
		action("next-change-4", "next_change", 4),
	},
	ui.row {
		action("next-change-0", "next_change", 0),
		action("next-change-oob", "next_change", 11),
		action("prev-change-9", "prev_change", 9),
		action("prev-file-7", "prev_file", 7),
		action("next-file-1", "next_file", 1),
	},
	ui.row {
		action("prev-file-0", "prev_file", 0),
		action("next-file-oob", "next_file", 11),
		action("toggle-seen-neg", "toggle_seen", -1),
		action("toggle-seen-oob", "toggle_seen", 2),
		action("toggle-collapsed-oob", "toggle_collapsed", 2),
	},
	ui.row {
		action("unknown-kind", "mystery", nil),
	},
	ui.text { id = "repo_state", function() return model:get().repo_state end },
	ui.text { id = "code_workspace", function() return code().workspace end },
	ui.text { id = "code_state", function() return code().state end },
	ui.text { id = "code_error", function() return tostring(code().error or "") end },
	ui.text { id = "code_layout", function() return code().layout end },
	ui.text { id = "code_count", function() return tostring(code().count) end },
	ui.text { id = "code_sticky", sticky },
	ui.text { id = "code_version", function() return tostring(code().version) end },
	ui.text { id = "code_scroll", scroll },
	ui.text { id = "code_filter", function() return code().filter end },
	ui.text { id = "code_tree", tree },
	ui.text { id = "code_selected", function() return tostring(code().selected_count) end },
	ui.text { id = "code_seen", function() return tostring(code().seen_count) end },
	ui.text { id = "code_files", function() return tostring(code().files) end },
	ui.text { id = "code_review_error", function() return tostring(code().review_error or "") end },
	ui.text { id = "row1", function() return row(1) end },
	ui.text { id = "row2", function() return row(2) end },
	ui.text { id = "row3", function() return row(3) end },
	ui.text { id = "row4", function() return row(4) end },
	ui.text { id = "row5", function() return row(5) end },
	ui.text { id = "row6", function() return row(6) end },
	ui.text { id = "row7", function() return row(7) end },
	ui.text { id = "row8", function() return row(8) end },
	ui.text { id = "row9", function() return row(9) end },
	ui.text { id = "row10", function() return row(10) end },
	ui.text {
		id = "row_invalid",
		function()
			return row(0) .. "|" .. row(11) .. "|" .. row(-1) .. "|" .. row(1.5) .. "|" .. row(true)
		end,
	},
}
"#;

#[derive(Clone, Default)]
struct Log {
    entries: Arc<Mutex<Vec<(String, ThreadId)>>>,
}

impl Log {
    fn push(&self, entry: impl Into<String>) {
        self.entries
            .lock()
            .expect("log lock")
            .push((entry.into(), thread::current().id()));
    }

    fn contains(&self, prefix: &str) -> bool {
        self.entries
            .lock()
            .expect("log lock")
            .iter()
            .any(|(name, _)| name.starts_with(prefix))
    }

    fn count(&self, prefix: &str) -> usize {
        self.entries
            .lock()
            .expect("log lock")
            .iter()
            .filter(|(name, _)| name.starts_with(prefix))
            .count()
    }

    /// The thread of the latest call whose entry starts with `prefix`.
    fn last_thread(&self, prefix: &str) -> Option<ThreadId> {
        self.entries
            .lock()
            .expect("log lock")
            .iter()
            .rev()
            .find(|(name, _)| name.starts_with(prefix))
            .map(|(_, id)| *id)
    }

    /// Threads of every port call except the startup settings read, which
    /// runs on the UI thread so the first frame has the saved theme.
    fn threads(&self) -> Vec<ThreadId> {
        let entries = self.entries.lock().expect("log lock");
        let startup_settings = entries.iter().position(|(name, _)| name == "settings.load");
        entries
            .iter()
            .enumerate()
            .filter(|(index, _)| Some(*index) != startup_settings)
            .map(|(_, (_, id))| *id)
            .collect()
    }
}

type DiffFn = Box<dyn Fn(&Workspace, Snapshot) -> Result<Diff, String> + Send + Sync>;
type ParentsFn = Box<dyn Fn() -> BTreeMap<String, WorkspaceParent> + Send + Sync>;

#[derive(Default)]
struct Gate {
    open: Mutex<bool>,
    signal: Condvar,
}

impl Gate {
    fn wait(&self) {
        let mut open = self.open.lock().expect("gate lock");
        while !*open {
            open = self.signal.wait(open).expect("gate wait");
        }
    }

    fn release(&self) {
        *self.open.lock().expect("gate lock") = true;
        self.signal.notify_all();
    }
}

struct FakeVcs {
    repo: Result<Repo, String>,
    workspaces: Result<Vec<Workspace>, String>,
    parents: BTreeMap<String, WorkspaceParent>,
    parents_read: Option<ParentsFn>,
    bookmarks: Mutex<BTreeMap<String, WorkspaceBookmarks>>,
    /// The refs version the layout and the probe report; `None` cannot tell.
    refs: Mutex<Option<RefsVersion>>,
    stack: Option<StackGraph>,
    diff: DiffFn,
    preview: Option<Diff>,
    base_file: Option<String>,
    source_trees: names::FakeSources,
    file_at_gate: Option<Arc<Gate>>,
    files: Vec<RepoPath>,
    list_error: Mutex<Option<String>>,
    revisions_error: Mutex<Option<String>>,
    contents: Mutex<HashMap<String, FileContent>>,
    read_error: Mutex<Option<String>>,
    list_gate: Option<Arc<Gate>>,
    read_gate: Option<Arc<Gate>>,
    blame: Mutex<HashMap<String, FileBlame>>,
    blame_error: Mutex<Option<String>>,
    blame_gate: Option<Arc<Gate>>,
    log: Log,
}

impl Vcs for FakeVcs {
    fn workspace_layout(&self, _: &Repo) -> Result<WorkspaceLayout, PortError> {
        self.log.push("layout");
        Ok(WorkspaceLayout {
            parents: self
                .parents_read
                .as_ref()
                .map_or_else(|| self.parents.clone(), |read| read()),
            bookmarks: self.bookmarks.lock().unwrap().clone(),
            refs: self.refs.lock().expect("refs lock").clone(),
        })
    }

    fn refs_version(&self, _: &Repo) -> Result<Option<RefsVersion>, PortError> {
        self.log.push("refs_version");
        Ok(self.refs.lock().expect("refs lock").clone())
    }

    fn stack_graph(&self, ws: &Workspace) -> Result<Option<StackGraph>, PortError> {
        if let Some(stack) = &self.stack {
            return Ok(Some(stack.clone()));
        }
        if ws.name != "stacked" {
            return Ok(None);
        }
        let base = CommitId::new("aaaaaaaaaaaa1111");
        let mut parent = base.clone();
        let mut nodes = vec![];
        for (commit, name) in [
            ("1111111111111111", "auth"),
            ("bbbbbbbbbbbb2222", "api"),
            ("3333333333333333", "docs"),
        ] {
            let commit = CommitId::new(commit);
            nodes.push(StackNode {
                commit: commit.clone(),
                parents: vec![parent],
                description: format!("feat({name}) change the product name for all users"),
                refs: vec![name.into()],
                workspaces: vec![],
                empty: false,
            });
            parent = commit;
        }
        Ok(Some(StackGraph {
            base,
            base_name: "main".into(),
            base_refs: Vec::new(),
            head: CommitId::new("bbbbbbbbbbbb2222"),
            nodes,
        }))
    }

    fn list_revisions(&self, _: &Workspace) -> Result<Vec<HistoryCommit>, PortError> {
        if let Some(error) = self
            .revisions_error
            .lock()
            .expect("revisions error")
            .as_deref()
        {
            return Err(PortError::InvalidData(error.to_owned()));
        }
        // `side` branched off beside `first`: the list puts it in between.
        let logged = |name: &str, commit: &str, parents: &[&str]| HistoryCommit {
            commit: CommitId::new(commit),
            description: name.to_string(),
            parents: parents.iter().copied().map(CommitId::new).collect(),
        };
        Ok(vec![
            logged(
                "third",
                "3333333333333333",
                &["2222222222222222", "5555555555555555"],
            ),
            logged("second", "2222222222222222", &["1111111111111111"]),
            logged("side", "5555555555555555", &["0000000000000000"]),
            logged("first", "1111111111111111", &["0000000000000000"]),
        ])
    }

    fn compare(
        &self,
        _: &Repo,
        ws: &Workspace,
        base: &CommitId,
        head: Option<&CommitId>,
        _: Snapshot,
    ) -> Result<Diff, PortError> {
        let mut diff = diff_of("comparison.rs", head.unwrap_or(&ws.head.commit).as_str());
        diff.range.base = base.clone();
        Ok(diff)
    }

    fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
        self.log.push(format!("repo:{}", cwd.display()));
        self.repo.clone().map_err(port_err)
    }

    fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError> {
        self.log.push(format!("workspaces:{}", repo.name));
        self.workspaces.clone().map_err(port_err)
    }

    fn file_at(
        &self,
        _ws: &Workspace,
        revision: &CommitId,
        path: &reviu_core::domain::workspace::RepoPath,
    ) -> Result<String, PortError> {
        self.log.push(format!("file:{revision}:{path}"));
        if let Some(gate) = &self.file_at_gate {
            gate.wait();
        }
        self.base_file
            .clone()
            .ok_or_else(|| port_err("missing base".into()))
    }

    fn source_tree(
        &self,
        workspace: &Workspace,
        revision: &CommitId,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn reviu_core::ports::SourceTree>, PortError> {
        self.log
            .push(format!("source:{}:{revision}", workspace.name));
        self.source_trees.tree(revision, wanted)
    }

    fn list_files(&self, ws: &Workspace, snapshot: Snapshot) -> Result<Vec<RepoPath>, PortError> {
        self.log
            .push(format!("files.list:{}:{snapshot:?}", ws.name));
        if let Some(gate) = &self.list_gate {
            gate.wait();
        }
        if let Some(error) = self.list_error.lock().expect("list error").as_deref() {
            return Err(port_err(error.to_string()));
        }
        Ok(self.files.clone())
    }

    fn read_file(&self, ws: &Workspace, path: &RepoPath) -> Result<FileContent, PortError> {
        self.log.push(format!("files.read:{}:{path}", ws.name));
        if let Some(gate) = &self.read_gate {
            gate.wait();
        }
        if let Some(error) = self.read_error.lock().expect("read error").as_deref() {
            return Err(port_err(error.to_string()));
        }
        Ok(self
            .contents
            .lock()
            .expect("contents")
            .get(path.as_str())
            .cloned()
            .unwrap_or(FileContent::Missing))
    }

    fn blame(&self, ws: &Workspace, path: &RepoPath, _text: &str) -> Result<FileBlame, PortError> {
        self.log.push(format!("files.blame:{}:{path}", ws.name));
        if let Some(gate) = &self.blame_gate {
            gate.wait();
        }
        if let Some(error) = self.blame_error.lock().expect("blame error").as_deref() {
            return Err(port_err(error.to_string()));
        }
        Ok(self
            .blame
            .lock()
            .expect("blame")
            .get(path.as_str())
            .cloned()
            .unwrap_or_else(|| FileBlame::new(Vec::new(), Vec::new())))
    }

    fn open_diff(
        &self,
        repo: &Repo,
        ws: &Workspace,
        target: reviu_core::ports::DiffTarget<'_>,
        snapshot: Snapshot,
        preview: &mut dyn FnMut(Diff),
    ) -> Result<Diff, PortError> {
        if let Some(diff) = &self.preview {
            preview(diff.clone());
        }
        match target {
            reviu_core::ports::DiffTarget::Task => self.diff(repo, ws, snapshot),
            reviu_core::ports::DiffTarget::Compare { base, head } => {
                self.compare(repo, ws, base, head, snapshot)
            }
        }
    }

    fn diff(&self, repo: &Repo, ws: &Workspace, snapshot: Snapshot) -> Result<Diff, PortError> {
        self.log
            .push(format!("diff:{}:{}:{snapshot:?}", repo.name, ws.name));
        (self.diff)(ws, snapshot).map_err(port_err)
    }
}

struct FirstReviewSave {
    started: mpsc::Sender<()>,
    release: mpsc::Receiver<()>,
}

struct FakeReviewStore {
    load: Result<WorkspaceReview, String>,
    save: Result<(), String>,
    saved: Arc<Mutex<Vec<(String, WorkspaceReview)>>>,
    first_save: Mutex<Option<FirstReviewSave>>,
    log: Log,
}

impl ReviewStore for FakeReviewStore {
    fn load(&self, _repo: &Repo, workspace: &str) -> Result<WorkspaceReview, PortError> {
        self.log.push(format!("review.load:{workspace}"));
        self.load.clone().map_err(port_err)
    }

    fn save(
        &self,
        _repo: &Repo,
        workspace: &str,
        review: &WorkspaceReview,
    ) -> Result<(), PortError> {
        self.log.push(format!("review.save:{workspace}"));
        if let Some(first) = self.first_save.lock().unwrap().take() {
            first.started.send(()).unwrap();
            first.release.recv().unwrap();
        }
        match &self.save {
            Ok(()) => {
                self.saved
                    .lock()
                    .expect("saved lock")
                    .push((workspace.to_string(), review.clone()));
                Ok(())
            }
            Err(text) => Err(port_err(text.clone())),
        }
    }
}

struct FakeSettingsStore {
    load: Result<Settings, String>,
    save: Result<(), String>,
    log: Log,
}

impl SettingsStore for FakeSettingsStore {
    fn load(&self) -> Result<Settings, PortError> {
        self.log.push("settings.load");
        self.load.clone().map_err(port_err)
    }

    fn save(&self, _settings: &Settings) -> Result<(), PortError> {
        self.log.push("settings.save");
        self.save.clone().map_err(port_err)
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(&self, _repo: &Repo, _rules: &str) -> Result<(), PortError> {
        Ok(())
    }
}

/// Settings whose every write waits for the test to say how it ends.
struct AnsweredSettings {
    answers: Mutex<std::sync::mpsc::Receiver<Result<(), &'static str>>>,
    asked: Mutex<Vec<u32>>,
}

impl SettingsStore for AnsweredSettings {
    fn load(&self) -> Result<Settings, PortError> {
        Ok(Settings::default())
    }

    fn save(&self, settings: &Settings) -> Result<(), PortError> {
        self.asked.lock().unwrap().push(settings.large_diff_lines);
        let answer = self.answers.lock().unwrap().recv();
        answer
            .unwrap_or(Err("the test ended"))
            .map_err(|error| port_err(error.into()))
    }

    fn guide_rules(&self, _repo: &Repo) -> Result<String, PortError> {
        Ok(String::new())
    }

    fn save_guide_rules(&self, _repo: &Repo, _rules: &str) -> Result<(), PortError> {
        Ok(())
    }
}

struct FakeAnswers {
    answers: Mutex<Result<BTreeMap<String, FeedbackAnswer>, String>>,
    loads: AtomicUsize,
}

impl Default for FakeAnswers {
    fn default() -> Self {
        Self {
            answers: Mutex::new(Ok(BTreeMap::new())),
            loads: AtomicUsize::new(0),
        }
    }
}

impl FakeAnswers {
    fn set(&self, id: &str, body: &str) {
        let mut stored = self.answers.lock().expect("answers lock");
        let mut map = match &*stored {
            Ok(map) => map.clone(),
            Err(_) => BTreeMap::new(),
        };
        map.insert(
            id.to_string(),
            FeedbackAnswer {
                body: body.to_string(),
                written_at: "2026-12-26T00:00:00Z".to_string(),
            },
        );
        *stored = Ok(map);
    }

    fn fail(&self, message: &str) {
        *self.answers.lock().expect("answers lock") = Err(message.to_string());
    }
}

impl AnswerStore for FakeAnswers {
    fn load(
        &self,
        _repo: &Repo,
        _workspace: &str,
    ) -> Result<BTreeMap<String, FeedbackAnswer>, PortError> {
        self.loads.fetch_add(1, Ordering::SeqCst);
        self.answers
            .lock()
            .expect("answers lock")
            .clone()
            .map_err(port_err)
    }
}

struct FakeGuideStore;

impl GuideStore for FakeGuideStore {
    fn load(&self, _repo: &Repo, _workspace: &str) -> Result<Option<Guide>, PortError> {
        Ok(None)
    }

    fn save(&self, _repo: &Repo, _workspace: &str, _guide: &Guide) -> Result<(), PortError> {
        Ok(())
    }

    fn images_dir(&self, _repo: &Repo, _workspace: &str) -> PathBuf {
        PathBuf::new()
    }

    fn settle(
        &self,
        _repo: &Repo,
        _workspace: &str,
        _reviewed_head: Option<&CommitId>,
        _days: u32,
        _verify: &dyn Fn(&CommitId) -> Result<bool, PortError>,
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
struct Harness {
    vcs: Arc<FakeVcs>,
    reviews: Arc<FakeReviewStore>,
    settings: Arc<FakeSettingsStore>,
    guides: Option<Arc<dyn GuideStore>>,
    answers: Option<Arc<FakeAnswers>>,
    threads: Option<Arc<dyn Threads>>,
    pull_requests: Option<Arc<dyn reviu_core::ports::PullRequests>>,
    log: Log,
}

impl Harness {
    fn ports(&self) -> Ports {
        Ports {
            vcs: self.vcs.clone(),
            reviews: self.reviews.clone(),
            guides: self
                .guides
                .clone()
                .unwrap_or_else(|| Arc::new(FakeGuideStore) as Arc<dyn GuideStore>),
            answers: self.answers.clone().map_or_else(
                || Arc::new(NoAnswers) as Arc<dyn AnswerStore>,
                |answers| answers as Arc<dyn AnswerStore>,
            ),
            threads: self
                .threads
                .clone()
                .unwrap_or_else(|| Arc::new(NoThreads) as Arc<dyn Threads>),
            pull_requests: self.pull_requests.clone().unwrap_or_else(|| {
                Arc::new(NoPullRequests) as Arc<dyn reviu_core::ports::PullRequests>
            }),
            settings: self.settings.clone(),
            config: Arc::new(crate::project::MemoryConfig::default()),
            launcher: Arc::new(crate::project::MacLauncher),
            vcs_for: Arc::new(crate::repository::PathVcs::default()),
        }
    }
}

fn port_err(message: String) -> PortError {
    PortError::Io(std::io::Error::other(message))
}

fn repo() -> Repo {
    Repo {
        root: PathBuf::from("/repo"),
        name: "reviu".to_string(),
    }
}

fn workspace(name: &str, head: &str) -> Workspace {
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

fn diff_of(path: &str, head: &str) -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new(head),
        },
        files: parse_git_patch(&added_patch(path)).expect("fixture patch parses"),
    }
}

fn empty_diff() -> Diff {
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: Vec::new(),
    }
}

fn code_diff() -> Diff {
    let patch = "\
diff --git a/src/a.rs b/src/a.rs
--- a/src/a.rs
+++ b/src/a.rs
@@ -1,2 +1,3 @@ fn main()
 ctx
-old
+new
+added
diff --git a/src/b.rs b/src/b.rs
new file mode 100644
--- /dev/null
+++ b/src/b.rs
@@ -0,0 +1,2 @@
+one
+two
";
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    }
}

fn tall_diff(label: &str, files: usize) -> Diff {
    let mut patch = String::new();
    for index in 0..files {
        let path = format!("f{index:02}.rs");
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\n\
new file mode 100644\n\
--- /dev/null\n\
+++ b/{path}\n\
@@ -0,0 +1 @@\n\
+{label}{index}\n"
        ));
    }
    Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(&patch).expect("tall fixture patch parses"),
    }
}

fn harness() -> Harness {
    let log = Log::default();
    Harness {
        vcs: Arc::new(FakeVcs {
            parents: BTreeMap::new(),
            parents_read: None,
            bookmarks: Mutex::default(),
            refs: Mutex::new(None),
            stack: None,
            base_file: None,
            source_trees: names::FakeSources::default(),
            file_at_gate: None,
            files: Vec::new(),
            list_error: Mutex::new(None),
            revisions_error: Mutex::new(None),
            contents: Mutex::new(HashMap::new()),
            read_error: Mutex::new(None),
            list_gate: None,
            read_gate: None,
            blame: Mutex::new(HashMap::new()),
            blame_error: Mutex::new(None),
            blame_gate: None,
            repo: Ok(repo()),
            workspaces: Ok(vec![
                workspace("default", "bbbbbbbbbbbb2222"),
                workspace("a", "bbbbbbbbbbbb2222"),
            ]),
            diff: Box::new(|_, _| Ok(diff_of("a.rs", "bbbbbbbbbbbb2222"))),
            preview: None,
            log: log.clone(),
        }),
        reviews: Arc::new(FakeReviewStore {
            load: Ok(WorkspaceReview::default()),
            save: Ok(()),
            saved: Arc::default(),
            first_save: Mutex::new(None),
            log: log.clone(),
        }),
        settings: Arc::new(FakeSettingsStore {
            load: Ok(Settings::default()),
            save: Ok(()),
            log: log.clone(),
        }),
        guides: None,
        answers: None,
        threads: None,
        pull_requests: None,
        log,
    }
}

fn mount(ports: Ports, system_dark: bool) -> TestApp {
    mount_fixture(ports, system_dark, FIXTURE)
}

fn mount_fixture(ports: Ports, system_dark: bool, fixture: &'static str) -> TestApp {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let app = TestApp::new(move |runtime| {
        let host = ScriptHost::inline(runtime, "fixture", fixture);
        let desktop = install(
            &host,
            runtime,
            ports,
            PathBuf::from("/work/repo"),
            move || system_dark,
        );
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    desktop.attach_find_scene(app.handle.clone(), &app.ui.scene);
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    app
}

#[test]
fn the_shell_starts_the_sidebar_at_the_window_top_and_insets_only_the_panel() {
    let harness = harness();
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()),
        "real shell did not render home: {:?}",
        app.error()
    );
    let sidebar = app.bounds("sidebar");
    let panel = app.bounds("main-panel");
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(
        near(sidebar.x, 0.) && near(sidebar.y, 0.),
        "sidebar {sidebar:?}"
    );
    assert!(
        near(sidebar.y + sidebar.height, 712.),
        "sidebar bottom {sidebar:?}"
    );
    assert!(
        near(panel.x, sidebar.width),
        "panel {panel:?} vs sidebar {sidebar:?}"
    );
    assert!(near(panel.y, 8.), "panel top {panel:?}");
    assert!(near(panel.x + panel.width, 1092.), "panel right {panel:?}");
    assert!(near(panel.y + panel.height, 712.), "panel bottom {panel:?}");
}

fn wait_text(app: &mut TestApp, id: &str, expected: &str) {
    let ok = app.wait_until(|app| app.text(id) == expected);
    assert!(ok, "`{id}` was {:?}, expected {expected:?}", app.text(id));
}

fn wait_contains(app: &mut TestApp, id: &str, needle: &str) {
    let ok = app.wait_until(|app| app.text(id).contains(needle));
    assert!(
        ok,
        "`{id}` was {:?}, expected to contain {needle:?}",
        app.text(id)
    );
}

#[test]
fn startup_publishes_core_view_models_and_dispatch_round_trips() {
    let harness = harness();
    let main_thread = thread::current().id();
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "ready");
    wait_text(
        &mut app,
        "home",
        "0|2|2|0|0|false|a|a:unreviewed:ready:1:a description;default:unreviewed:ready:1:default description",
    );
    assert_eq!(
        app.text("sidebar"),
        "a:unreviewed:false:false:false,default:unreviewed:false:false:false"
    );
    assert_eq!(app.text("route"), "home");
    assert_eq!(app.text("theme"), "dark");
    assert_eq!(app.text("header"), "");
    assert!(harness.log.threads().iter().all(|id| *id != main_thread));
    assert_eq!(
        harness.log.count("settings.load"),
        1,
        "read once, at startup"
    );
    assert!(harness.log.contains("repo:/work/repo"));
    assert!(harness.log.contains("workspaces:reviu"));

    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    wait_text(
        &mut app,
        "header",
        "a|aaaaaaaaaaaa|cambios locales|1|1|0|unreviewed",
    );
    assert_eq!(
        app.text("sidebar"),
        "a:unreviewed:false:true:false,default:unreviewed:false:false:false"
    );

    app.click("go-home");
    wait_text(&mut app, "route", "home");
    assert_eq!(app.text("header"), "");

    app.click("theme-light");
    assert!(app.wait_until(|app| {
        app.text("theme") == "light" && harness.log.contains("settings.save")
    }));
    app.click("theme-system");
    wait_text(&mut app, "theme", "dark");
    assert_eq!(app.text("repo_state"), "ready");
    assert_eq!(app.text("error"), "");
    assert_eq!(app.text("notice"), "");

    app.click("palette");
    assert_eq!(app.error(), None);
}

#[test]
fn hiding_and_showing_workspaces_updates_the_lists() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "ready");
    wait_contains(&mut app, "home", "a:unreviewed:");

    app.click("hide-a");
    wait_text(&mut app, "sidebar", "");
    wait_text(&mut app, "home", "0|0|0|0|0|true||");

    app.click("show-hidden");
    wait_text(&mut app, "sidebar", "a:unreviewed:false:false:true");
    assert_eq!(app.text("show_hidden"), "true");
    wait_contains(&mut app, "home", "0|1|");
}

#[test]
fn a_repo_failure_sets_the_error_state_and_a_dismissible_notice() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").repo = Err("missing repo".to_string());
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "failed");
    assert_eq!(app.text("error"), "missing repo");
    wait_text(&mut app, "notice", "No se pudo abrir el repositorio");
    assert_eq!(app.text("sidebar"), "");
    assert_eq!(app.text("home"), "0|0|0|0|0|false||");

    app.click("dismiss");
    wait_text(&mut app, "notice", "");
    assert_eq!(app.text("repo_state"), "failed");
}

#[test]
fn a_settings_failure_keeps_theme_changes_in_the_session_only() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(Vec::new());
    Arc::get_mut(&mut harness.settings)
        .expect("unique settings")
        .load = Err("broken settings".to_string());
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "notice", "No se pudo cargar la configuración");
    wait_text(&mut app, "repo_state", "ready");
    assert_eq!(app.text("theme"), "dark");

    app.click("theme-light");
    wait_text(&mut app, "theme", "light");
    app.frames(2);
    assert!(!harness.log.contains("settings.save"));
}

#[test]
fn a_review_read_failure_keeps_the_workspace_readable_and_blocks_writes() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Err("unreadable".to_string());
    let mut app = mount(harness.ports(), false);

    wait_text(&mut app, "notice", "No se pudo cargar la revisión");
    wait_text(&mut app, "repo_state", "ready");
    wait_contains(&mut app, "home", "a:unreviewed:");
    assert_eq!(app.text("sidebar"), "a:unreviewed:false:false:false");
    assert_eq!(app.text("theme"), "light");

    app.click("review-on");
    app.frames(2);
    assert!(!harness.log.contains("review.save"));
    assert!(app.text("home").contains("a:unreviewed:"));
}

#[test]
fn a_review_save_failure_shows_a_notice_after_the_optimistic_change() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .save = Err("disk full".to_string());
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "ready");
    wait_contains(&mut app, "home", "a:unreviewed:");

    app.click("review-on");
    wait_contains(&mut app, "home", "a:reviewed:");
    wait_text(&mut app, "notice", "No se pudo guardar");
    assert!(harness.log.contains("review.save:a"));
    assert_eq!(app.text("sidebar"), "a:reviewed:false:false:false");
}

#[test]
fn the_range_pill_names_bookmarks_and_keeps_ids_in_its_tooltip() {
    let mut harness = harness();
    let base = CommitId::new("aaaaaaaaaaaa1111");
    let head = CommitId::new("bbbbbbbbbbbb2222");
    Arc::get_mut(&mut harness.vcs)
        .expect("vcs")
        .bookmarks
        .get_mut()
        .unwrap()
        .insert(
            "a".to_string(),
            reviu_core::domain::workspace::WorkspaceBookmarks {
                base: base.clone(),
                tip: head.clone(),
                levels: vec![BookmarkLevel {
                    commit: base,
                    refs: vec!["main".to_string()],
                }],
            },
        );
    *harness.vcs.refs.lock().unwrap() = Some(RefsVersion::new("op0"));
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.text("workspace-range") == "main → cambios locales"),
        "{:?}",
        app.text("workspace-range")
    );
    app.hover("workspace-range");
    assert!(
        app.wait_until(|app| {
            app.texts()
                .iter()
                .any(|text| text == "Comparar revisiones · aaaaaaaaaaaa → bbbbbbbbbbbb")
        }),
        "{:?}",
        app.texts()
    );
    for (index, (refs, on_base, label)) in [
        (vec!["principal".into()], true, "principal"),
        (vec!["principal".into()], false, "aaaaaaaaaaaa"),
        (Vec::new(), false, "aaaaaaaaaaaa"),
    ]
    .into_iter()
    .enumerate()
    {
        let diff = desktop
            .state
            .borrow()
            .open
            .as_ref()
            .unwrap()
            .diff
            .ready()
            .unwrap()
            .clone();
        let mut bookmarks = harness.vcs.bookmarks.lock().unwrap();
        let levels = &mut bookmarks.get_mut("a").unwrap().levels;
        let base = diff.range.base.clone();
        let commit = if on_base {
            base
        } else {
            CommitId::new("cccccccccccc3333")
        };
        *levels = vec![BookmarkLevel { commit, refs }];
        drop(bookmarks);
        *harness.vcs.refs.lock().unwrap() = Some(RefsVersion::new(format!("op{}", index + 1)));
        let worker = desktop.clone();
        app.executor.borrow_mut().spawn(async move {
            worker.refresh_once(0).await;
        });
        let expected = format!("{label} → cambios locales");
        assert!(app.wait_until(|app| app.text("workspace-range") == expected));
        assert!(Arc::ptr_eq(
            &diff,
            desktop
                .state
                .borrow()
                .open
                .as_ref()
                .unwrap()
                .diff
                .ready()
                .unwrap()
        ));
    }
    assert_eq!(app.error(), None);
}

#[test]
fn a_long_range_name_truncates_without_pushing_the_header_actions() {
    let mut harness = harness();
    let base = CommitId::new("aaaaaaaaaaaa1111");
    let head = CommitId::new("bbbbbbbbbbbb2222");
    Arc::get_mut(&mut harness.vcs)
        .expect("vcs")
        .bookmarks
        .get_mut()
        .unwrap()
        .insert(
            "a".to_string(),
            reviu_core::domain::workspace::WorkspaceBookmarks {
                base: base.clone(),
                tip: head.clone(),
                levels: vec![BookmarkLevel {
                    commit: base,
                    refs: vec![
                        "una-rama-con-un-nombre-larguisimo-que-no-cabe-en-la-cabecera".to_string(),
                    ],
                }],
            },
        );
    let (_, mut app) = mount_shell_at(&harness, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.text("workspace-range")
        == "una-rama-con-un-nombre-larguisimo-que-no-cabe-en-la-cabecera → cambios locales"));
    app.frames(2);
    let panel = app.bounds("main-panel");
    let range = app.bounds("workspace-range");
    let mark = app.bounds("mark-done");
    let comments = app.bounds("comments-toggle");
    for rect in [range, mark, comments] {
        assert!(
            rect.x >= panel.x && rect.x + rect.width <= panel.x + panel.width + 0.02,
            "{rect:?} in {panel:?}"
        );
    }
    assert!(range.width < 760., "{range:?}");
    assert_eq!(app.error(), None);
}

#[test]
fn saves_are_ordered_and_run_off_the_ui_thread() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    let (started, entered) = mpsc::channel();
    let (unblock, release) = mpsc::channel();
    *harness.reviews.first_save.lock().unwrap() = Some(FirstReviewSave { started, release });
    let saved = harness.reviews.saved.clone();
    let main_thread = thread::current().id();
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "ready");
    wait_contains(&mut app, "home", "a:unreviewed:");

    app.click("review-on");
    entered.recv().unwrap();
    app.click("review-off");
    assert!(saved.lock().unwrap().is_empty());
    unblock.send(()).unwrap();
    let done = app.wait_until(|_| saved.lock().expect("saved lock").len() == 2);
    assert!(done, "both saves should finish");
    let saved = saved.lock().expect("saved lock").clone();
    assert_eq!(saved.len(), 2);
    assert_eq!(saved[0].0, "a");
    assert!(saved[0].1.reviewed_at.is_some());
    assert_eq!(saved[1].0, "a");
    assert!(saved[1].1.reviewed_at.is_none());
    assert!(harness.log.threads().iter().all(|id| *id != main_thread));
    wait_contains(&mut app, "home", "a:unreviewed:");
    assert_eq!(app.text("notice"), "");
}

#[test]
fn a_stale_diff_result_does_not_replace_the_newer_one() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let next_refresh = refresh_calls.clone();
    let entered_in_diff = entered.clone();
    let release_in_diff = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_ws, snapshot| match snapshot {
            Snapshot::Skip => Ok(diff_of("stat.rs", "9999999999999999")),
            Snapshot::Refresh => {
                let call = next_refresh.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    entered_in_diff
                        .lock()
                        .expect("entered lock")
                        .send(())
                        .expect("signal entered");
                    release_in_diff
                        .lock()
                        .expect("release lock")
                        .recv()
                        .expect("wait release");
                    Ok(diff_of("old.rs", "1111111111111111"))
                } else {
                    Ok(diff_of("new.rs", "2222222222222222"))
                }
            }
        });
    let mut app = mount(harness.ports(), true);

    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "route", "workspace");
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the first diff starts");

    app.click("reload");
    wait_text(&mut app, "header-head-id", "222222222222");

    release_tx.send(()).expect("release the stale diff");
    let deadline = Instant::now() + Duration::from_millis(100);
    while Instant::now() < deadline {
        app.frames(1);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(app.text("header-head-id"), "222222222222");
}

#[derive(Clone, Copy, Debug)]
struct HeaderBoxes {
    header: Rect,
    title: Rect,
    title_row: Rect,
    mark_done: Rect,
    comments: Rect,
    layout: Rect,
    tabs: Rect,
    tab_code: Rect,
    tab_guide: Rect,
}

fn header_boxes(app: &mut TestApp) -> HeaderBoxes {
    HeaderBoxes {
        header: app.bounds("titlebar"),
        title: app.bounds("workspace-title"),
        title_row: app.bounds("workspace-title-row"),
        mark_done: app.bounds("mark-done"),
        comments: app.bounds("comments-toggle"),
        layout: app.bounds("workspace-layout"),
        tabs: app.bounds("workspace-tabs"),
        tab_code: app.bounds("tab-code"),
        tab_guide: app.bounds("tab-guide"),
    }
}

fn assert_same_rect(what: &str, expected: Rect, actual: Rect) {
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(
        near(expected.x, actual.x)
            && near(expected.y, actual.y)
            && near(expected.width, actual.width)
            && near(expected.height, actual.height),
        "{what}: {actual:?} differs from {expected:?}"
    );
}

fn assert_same_header_line(what: &str, expected: HeaderBoxes, actual: HeaderBoxes) {
    assert_same_rect(&format!("{what}: header"), expected.header, actual.header);
    assert_same_rect(
        &format!("{what}: title row"),
        expected.title_row,
        actual.title_row,
    );
    assert_same_rect(
        &format!("{what}: comments"),
        expected.comments,
        actual.comments,
    );
    assert_same_rect(&format!("{what}: layout"), expected.layout, actual.layout);
    assert_same_rect(
        &format!("{what}: mark done"),
        expected.mark_done,
        actual.mark_done,
    );
    let near = |a: f32, b: f32| (a - b).abs() < 0.01;
    assert!(
        near(expected.title.x, actual.title.x)
            && near(expected.title.y, actual.title.y)
            && near(expected.title.height, actual.title.height),
        "{what}: title {actual:?} differs from {expected:?}"
    );
}

fn center_y(rect: Rect) -> f32 {
    rect.y + rect.height / 2.
}

fn right_edge(rect: Rect) -> f32 {
    rect.x + rect.width
}

fn bottom_edge(rect: Rect) -> f32 {
    rect.y + rect.height
}

fn assert_header_layout(app: &mut TestApp, boxes: HeaderBoxes) {
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    assert!(near(boxes.header.height, 44.), "{:?}", boxes.header);
    assert!(boxes.title_row.x >= boxes.header.x);
    assert!(right_edge(boxes.title_row) <= right_edge(boxes.header) + 0.02);
    assert!(near(center_y(boxes.title_row), center_y(boxes.header)));
    assert!(near(boxes.title_row.height, 40.));

    let title_mid = center_y(boxes.title_row);
    for (name, rect) in [
        ("title", boxes.title),
        ("mark done", boxes.mark_done),
        ("comments", boxes.comments),
    ] {
        assert!(
            near(center_y(rect), title_mid),
            "{name} {rect:?} is not centred on the title row {title_mid}"
        );
    }
    assert!(near(boxes.mark_done.height, 28.));
    assert!(near(boxes.comments.height, 28.));
    assert!(boxes.title.x >= boxes.title_row.x - 0.02);
    assert!(right_edge(boxes.title) <= boxes.mark_done.x + 0.02);
    assert!(boxes.comments.x >= right_edge(boxes.mark_done) + 0.02);
    assert!(right_edge(boxes.comments) <= right_edge(boxes.title_row) + 0.02);

    assert!(
        near(center_y(boxes.layout), title_mid),
        "layout {:?} is not centred on the title row {title_mid}",
        boxes.layout
    );
    // A control like its neighbours (The Baseline Rule): a 28 pt track, its options 22 pt
    // inside the border and inset, as the settings' segmented controls.
    assert!(
        near(boxes.layout.height, boxes.mark_done.height),
        "layout {:?} is not as tall as mark done {:?}",
        boxes.layout,
        boxes.mark_done
    );
    for id in ["view-unified", "view-split"] {
        let option = app.bounds(id);
        assert!(
            near(option.height, 22.) && near(option.width, 22.),
            "{id} {option:?}"
        );
        assert!(near(center_y(option), title_mid), "{id} {option:?}");
    }

    let panel = app.bounds("main-panel");
    // The header's own 44 pt row is the gap: the panel starts right under it.
    assert!(near(panel.y, bottom_edge(boxes.header)), "{panel:?}");
    assert!(near(boxes.tabs.y, panel.y + 1.));
    assert!(near(boxes.tabs.x, panel.x + 1.));
    assert!(near(boxes.tabs.height, 36.));
    assert!(boxes.tabs.width < boxes.header.width);
    assert!((center_y(boxes.tab_code) - center_y(boxes.tabs)).abs() <= 0.5);
    assert!(near(boxes.tab_code.height, 26.));
    // The first pill's round end shares the panel corner's centre: as far from
    // the panel's left edge as from its top, and the corner's radius is the
    // pill's plus that inset.
    let inset = boxes.tab_code.y - panel.y;
    assert!(
        near(boxes.tab_code.x - panel.x, inset),
        "{:?} in {panel:?}",
        boxes.tab_code
    );
    let radius = quad_style(app, "main-panel").expect("panel box").radius;
    assert!(
        near(radius, boxes.tab_code.height / 2. + inset),
        "panel radius {radius}, inset {inset}"
    );
    let label = app.find(r#"#tab-code >> "Cambios""#).expect("tab label");
    let label = app.ui.scene.borrow().bounds(label);
    let left = label.x - boxes.tab_code.x;
    let right = right_edge(boxes.tab_code) - right_edge(label);
    assert!(
        (left - right).abs() < 0.5,
        "the tab's label is off centre: {left} before, {right} after"
    );
    assert!(near(boxes.tab_guide.height, 26.));
    assert!(near(boxes.tab_guide.x, right_edge(boxes.tab_code) + 2.));
}

fn quad_style(app: &mut TestApp, id: &str) -> Option<zgx::scene::QuadStyle> {
    let node = app.find(id).unwrap_or_else(|| panic!("no node `{id}`"));
    app.ui.prepare_frame();
    app.ui.scene.borrow_mut().flush();
    match app.ui.scene.borrow().kind(node) {
        NodeKind::Panel { quad, .. } | NodeKind::Quad(quad) => Some(quad.clone()),
        NodeKind::Container(_) => None,
        other => panic!("`{id}` is not a box: {other:?}"),
    }
}

fn text_color(app: &mut TestApp, target: &str) -> zgx::scene::Color {
    let node = app
        .find(target)
        .unwrap_or_else(|| panic!("no node `{target}`"));
    app.ui.prepare_frame();
    match app.ui.scene.borrow().kind(node) {
        NodeKind::Text { color, .. } => *color,
        other => panic!("`{target}` is not text: {other:?}"),
    }
}

fn assert_hover_changes_fill_not_ink(app: &mut TestApp, id: &str, label: &str, away: &str) {
    let target = format!(r#"#{id} >> "{label}""#);
    let fill = |app: &mut TestApp| quad_style(app, id).map_or(0, |quad| quad.fill.3);
    app.hover(away);
    app.frames(20);
    let ink = text_color(app, &target);
    let bounds = app.bounds(id);
    assert_eq!(fill(app), 0);
    app.hover(id);
    app.frames(20);
    assert_eq!(text_color(app, &target), ink, "{label} ink on hover");
    assert!(fill(app) > 0, "{label} has no hover fill");
    assert_eq!(app.bounds(id), bounds);
    app.hover(away);
    app.frames(20);
    assert_eq!(fill(app), 0, "{label} kept its hover fill");
}

fn border_sides(app: &mut TestApp, id: &str) -> Insets {
    quad_style(app, id).map_or(Insets::default(), |quad| quad.border_sides())
}

fn assert_no_shadow(app: &mut TestApp, id: &str) {
    let Some(quad) = quad_style(app, id) else {
        return;
    };
    assert!(
        quad.shadow.is_none(),
        "`{id}` has a shadow: {:?}",
        quad.shadow
    );
    if let Some(decoration) = &quad.decoration {
        assert!(
            decoration
                .shadows
                .as_ref()
                .is_none_or(|shadows| shadows.is_empty()),
            "`{id}` has a shadow: {:?}",
            decoration.shadows
        );
    }
}

fn assert_single_borders(app: &mut TestApp) {
    let bottom_only = Insets {
        top: 0.,
        right: 0.,
        bottom: 1.,
        left: 0.,
    };
    assert_eq!(
        border_sides(app, "titlebar"),
        Insets::default(),
        "the title bar holding the header has no border"
    );
    assert_eq!(
        border_sides(app, "filter"),
        bottom_only,
        "the filter has only a bottom divider"
    );
    assert_eq!(
        border_sides(app, "tree-footer"),
        Insets::default(),
        "the tree footer adds no second divider"
    );
    let filter = app.bounds("filter");
    let header = app.bounds("#diff-list row 1");
    let tabs = app.bounds("workspace-tabs");
    let tree = app.bounds("role:tree");
    assert_eq!(filter.x, tree.x);
    assert_eq!(tabs.x, tree.x);
    assert_eq!(tabs.width, tree.width - 1.);
    assert_eq!(filter.width, tree.width - 1.);
    assert_eq!(header.y, tabs.y);
    assert_eq!(filter.y, bottom_edge(tabs));
    assert_eq!(filter.height, header.height);
    assert_eq!(filter.height, app.bounds("diff-sticky").height);
    for id in ["main-panel", "titlebar", "filter", "tree-footer"] {
        assert_no_shadow(app, id);
    }
}

fn mount_real_shell_with_desktop(harness: &Harness) -> (Rc<Desktop>, TestApp) {
    mount_shell_at(harness, None)
}

fn mount_shell_at(harness: &Harness, size: Option<(f32, f32)>) -> (Rc<Desktop>, TestApp) {
    mount_shell_with_ports(harness.ports(), size)
}

fn mount_shell_with_ports(ports: Ports, size: Option<(f32, f32)>) -> (Rc<Desktop>, TestApp) {
    mount_shell_with_host(ports, size, |runtime| {
        ScriptHost::bundled(runtime, &crate::UI, "app.luau")
    })
}

fn mount_shell_with_host(
    ports: Ports,
    size: Option<(f32, f32)>,
    make_host: impl FnOnce(&zgx::reactive::Runtime) -> ScriptHost,
) -> (Rc<Desktop>, TestApp) {
    let slot: Rc<RefCell<Option<Rc<Desktop>>>> = Rc::new(RefCell::new(None));
    let set = slot.clone();
    let app = TestApp::with_desktop(move |runtime| {
        let host = make_host(runtime);
        if let Some(size) = size {
            host.window_size(runtime.signal(size));
        }
        let desktop = install(&host, runtime, ports, PathBuf::from("/work/repo"), || true);
        crate::project::install_switch(&host, Rc::downgrade(&desktop));
        *set.borrow_mut() = Some(desktop);
        host
    });
    let desktop = slot.borrow().clone().expect("desktop installed");
    desktop.attach_name_scene(&app.ui.scene);
    desktop.attach_find_scene(app.handle.clone(), &app.ui.scene);
    super::install_selection(&app.host, &app.ui);
    app.executor.borrow_mut().spawn(desktop.clone().run());
    desktop.start();
    app.frames(1);
    (desktop, app)
}

fn mount_real_shell(harness: &Harness) -> TestApp {
    mount_real_shell_with_desktop(harness).1
}

#[test]
fn an_update_cannot_restart_while_settings_are_unsaved() {
    let (answer, answers) = std::sync::mpsc::channel();
    let store = Arc::new(AnsweredSettings {
        answers: Mutex::new(answers),
        asked: Mutex::new(Vec::new()),
    });
    let mut ports = harness().ports();
    ports.settings = store.clone();
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    let asked = || store.asked.lock().unwrap().clone();
    let write = || {
        let writes = desktop.settings_writes.borrow();
        let (_, status) = writes.get(&None).expect("a settings write");
        *status.lock().unwrap()
    };
    let refused = || {
        reviu_core::app::view::installed_update(&desktop.state.borrow()).is_some_and(|update| {
            update.restart == reviu_core::app::state::RestartState::SettingsNotSaved
        })
    };
    desktop.apply(Msg::BuildInstalled {
        build: "build-one".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: None,
    });
    desktop.apply(Msg::SetLargeDiffLines(1234));

    // Still writing: the restart waits and asks for nothing more.
    assert!(app.wait_until(|_| asked() == [1234]));
    desktop.request_update_restart(false);
    assert!(refused());
    assert_eq!(asked(), [1234]);

    // Failed: the restart writes again, and is refused until that lands.
    answer.send(Err("disk full")).unwrap();
    assert!(app.wait_until(|_| write() == super::WriteStatus::Failed));
    desktop.apply(Msg::UpdateRestartCancelled);
    desktop.request_update_restart(false);
    assert!(refused());
    assert!(app.wait_until(|_| asked() == [1234, 1234]));
    assert!(!desktop.restarting());

    answer.send(Ok(())).unwrap();
    assert!(app.wait_until(|_| write() == super::WriteStatus::Saved));
    desktop.request_update_restart(false);
    assert!(desktop.restarting());
    desktop.shutdown();
}

#[test]
fn an_update_cannot_restart_after_a_guide_rules_write_fails() {
    let dir = std::env::temp_dir().join(format!("reviu-rules-{}", std::process::id()));
    let _cleanup = RemoveDir(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(reviu_store::FsStore::new(dir.clone()));
    let mut ports = harness().ports();
    ports.settings = store.clone();
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .guide_rules
            .repo_load
            .ready()
            .is_some()
    }));
    let repo = desktop.state.borrow().repo.ready().unwrap().clone();
    let blocked = dir.join("repos");
    std::fs::write(&blocked, "Not a directory").unwrap();
    desktop.apply(Msg::SetRepoGuideRules("Conservar estas reglas".into()));
    desktop.apply(Msg::SaveRepoGuideRules);
    assert!(app.wait_until(|_| {
        reviu_core::app::state::repo_guide_rules_view(&desktop.state.borrow())
            .is_some_and(|view| view.retry_label.is_some())
    }));
    assert!(store.guide_rules(&repo).is_err());

    desktop.apply(Msg::BuildInstalled {
        build: "build-one".into(),
        bundle: "/Applications/Reviu.app".into(),
        commit: None,
    });
    desktop.request_update_restart(false);
    assert!(!desktop.restarting());
    desktop.save_barrier().unwrap().recv().unwrap();
    // A disk that keeps failing doesn't keep the update out: restarting
    // anyway goes on, and a refused close puts the choice back.
    desktop.request_update_restart(true);
    assert!(desktop.restarting());
    desktop.apply(Msg::UpdateRestartCancelled);
    assert!(!desktop.restarting());
    assert!(app.wait_until(|_| {
        reviu_core::app::state::repo_guide_rules_view(&desktop.state.borrow())
            .is_some_and(|view| view.retry_label.is_some())
    }));
    std::fs::remove_file(blocked).unwrap();
    desktop.request_update_restart(false);
    assert!(app.wait_until(|_| !desktop.state.borrow().has_unsaved_repo_guide_rules()));
    assert_eq!(store.guide_rules(&repo).unwrap(), "Conservar estas reglas");
    desktop.request_update_restart(false);
    assert!(desktop.close_requested());
    desktop.shutdown();
}

#[test]
fn rules_that_cannot_be_saved_ask_and_never_trap_the_window() {
    let dir = std::env::temp_dir().join(format!("reviu-stuck-rules-{}", std::process::id()));
    let _cleanup = RemoveDir(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(reviu_store::FsStore::new(dir.clone()));
    let mut ports = harness().ports();
    ports.settings = store.clone();
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .guide_rules
            .repo_load
            .ready()
            .is_some()
    }));
    std::fs::write(dir.join("repos"), "Not a directory").unwrap();
    let closed = Rc::new(std::cell::Cell::new(None));
    let (weak, seen) = (Rc::downgrade(&desktop), closed.clone());
    desktop.on_request_close(move || seen.set(weak.upgrade().map(|d| d.close_requested())));
    let saved = |app: &mut TestApp| {
        assert!(app.wait_until(|_| !desktop.state.borrow().repo_guide_rules_saving()));
    };
    let asks = || desktop.state.borrow().asks_before_closing();
    desktop.apply(Msg::SetRepoGuideRules("Conservar estas reglas".into()));

    // Going back to the text gives up the close that waits for the rules.
    desktop.unsaved_text.set(true.into());
    assert!(!desktop.close_requested());
    desktop.close_anyway();
    assert_eq!(closed.get(), Some(false), "the rules are being saved");
    assert!(!desktop.close_requested());
    assert!(asks(), "nothing can be typed while the close waits");
    desktop.keep_editing();
    saved(&mut app);
    assert!(!asks());
    desktop.unsaved_text.set(false.into());

    assert!(!desktop.close_requested());
    assert!(!asks(), "they may still be saved");
    saved(&mut app);
    assert!(app.wait_until(|_| asks()));
    desktop.close_anyway();
    assert_eq!(closed.get(), Some(true));
    desktop.shutdown();
}

/// crates.io's winit lets ⌘Q leave without asking the window.
#[test]
fn quitting_asks_the_window_because_winit_is_the_one_in_zgx() {
    let lock = include_str!("../../../../Cargo.lock");
    let winit = lock
        .split("[[package]]")
        .find(|p| p.contains("name = \"winit\"\n"));
    assert!(
        winit
            .unwrap()
            .contains("source = \"git+https://github.com/zeronsh/zgx?")
    );
}

#[test]
fn close_flushes_guide_rules_and_waits_for_a_successful_acknowledgment() {
    let dir = std::env::temp_dir().join(format!("reviu-close-rules-{}", std::process::id()));
    let _cleanup = RemoveDir(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let store = Arc::new(reviu_store::FsStore::new(dir.clone()));
    let mut ports = harness().ports();
    ports.settings = store.clone();
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .guide_rules
            .repo_load
            .ready()
            .is_some()
    }));
    let repo = desktop.state.borrow().repo.ready().unwrap().clone();
    let blocked = dir.join("repos");
    std::fs::write(&blocked, "Not a directory").unwrap();
    let closes = Rc::new(std::cell::Cell::new(0));
    let requested = closes.clone();
    desktop.on_request_close(move || requested.set(requested.get() + 1));
    desktop.apply(Msg::SetRepoGuideRules("Conservar estas reglas".into()));
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|_| {
        reviu_core::app::state::repo_guide_rules_view(&desktop.state.borrow())
            .is_some_and(|view| view.retry_label.is_some())
    }));
    assert_eq!(closes.get(), 0);
    assert!(store.guide_rules(&repo).is_err());

    std::fs::remove_file(blocked).unwrap();
    assert!(!desktop.close_requested());
    assert!(app.wait_until(|_| closes.get() == 1));
    assert!(desktop.close_requested());
    assert_eq!(store.guide_rules(&repo).unwrap(), "Conservar estas reglas");
    desktop.shutdown();
}

#[test]
fn install_frames_show_an_update_without_using_the_open_or_focus_path() {
    use crate::instance::{self, Claim};

    let (desktop, mut app) = mount_real_shell_with_desktop(&harness());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("code-ready") && app.shown("filter")));
    app.click("filter");
    let focus = app.ui.input.focused();
    assert!(focus.is_some());
    let panel = app.bounds("main-panel");
    let route = desktop.state.borrow().route.clone();
    assert!(!app.shown("update-button"));

    use std::os::unix::fs::PermissionsExt;

    let dir = std::env::temp_dir().join(format!("reviu-install-{}", std::process::id()));
    let _cleanup = RemoveDir(&dir);
    let bundle = dir.join("Reviu Test.app");
    let executable = bundle.join("Contents/MacOS/reviu");
    std::fs::create_dir_all(executable.parent().unwrap()).unwrap();
    std::fs::write(&executable, "").unwrap();
    std::fs::set_permissions(&executable, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::fs::write(bundle.join("Contents/Info.plist"), "").unwrap();
    let Claim::Primary {
        lock: _lock,
        listener: Ok(listener),
    } = instance::claim(&dir).unwrap()
    else {
        panic!("a fresh instance listens");
    };
    let (opens, _open_requests) = zgx::task::latest();
    let (installs, installed) = zgx::task::latest();
    instance::serve(listener, opens, installs, |_, _, _| panic!("not a handoff"));
    let updates = desktop.clone();
    app.executor
        .borrow_mut()
        .spawn(async move { updates.receive_installs(installed).await });
    let commit = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    for build in ["one", "one", "two"] {
        let dir = dir.clone();
        let executable = executable.clone();
        let side = thread::spawn(move || {
            instance::notify_installed(&dir, build, &executable, Some(commit))
        });
        assert!(app.wait_until(|_| side.is_finished()));
        assert_eq!(side.join().unwrap(), Ok(String::new()));
        assert!(app.wait_until(|app| app.shown("update-button")));
        assert!(!app.shown("update-action"));
        assert_eq!(app.ui.input.focused(), focus);
        assert_eq!(desktop.state.borrow().route, route);
        assert_eq!(app.bounds("main-panel"), panel);
        assert_eq!(
            reviu_core::app::view::installed_update(&desktop.state.borrow())
                .unwrap()
                .commit,
            Some(CommitId::new(commit))
        );
    }
    app.click("update-button");
    assert!(app.wait_until(|app| app.shown("update-action")));
    app.click("update-action");
    assert_eq!(
        desktop.restart_bundle(),
        Some(bundle.canonicalize().unwrap())
    );
}

#[test]
fn home_outside_a_repository_lists_known_projects_and_reports_one_that_is_gone() {
    let gone = "/reviu-test-missing/lim";
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").repo =
        Err("not a repository: /work/repo".to_string());
    Arc::get_mut(&mut fixture.settings)
        .expect("unique settings")
        .load = Ok(Settings {
        projects: vec![Repo {
            root: PathBuf::from(gone),
            name: "lim".to_string(),
        }],
        ..Settings::default()
    });
    let mut app = mount_real_shell(&fixture);
    app.ui.scene.borrow_mut().resize(1100., 720.);

    let home_row = format!("home-project-{gone}");
    let sidebar_row = format!("project-{gone}");
    assert!(
        app.wait_until(|app| app.shown(&home_row) && app.shown(&sidebar_row)),
        "known project missing: {:?}",
        app.error()
    );
    assert!(app.text(&home_row).contains("lim"));

    app.click(&home_row);
    assert!(
        app.wait_until(|app| app
            .texts()
            .iter()
            .any(|text| text == "La carpeta del proyecto ya no es un repositorio")),
        "the missing project did not explain itself: {:?}",
        app.texts()
    );
    assert!(
        app.shown(&home_row),
        "a failed switch must keep Home as it was"
    );
}

#[test]
fn a_bare_relaunch_returns_home_with_or_without_a_thread() {
    let dir = std::env::temp_dir().join(format!("reviu-relaunch-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let _cleanup = RemoveDir(&dir);
    assert!(
        std::process::Command::new("git")
            .args(["init", "-q"])
            .current_dir(&dir)
            .status()
            .unwrap()
            .success()
    );
    let path = dir.canonicalize().unwrap();
    let (desktop, mut app) = mount_real_shell_with_desktop(&harness());

    for thread in [None, Some("launching-thread")] {
        let opening = desktop.clone();
        let path = path.clone();
        let completed = Rc::new(RefCell::new(None));
        let result = completed.clone();
        app.executor.borrow_mut().spawn(async move {
            use crate::instance::{CheckoutLocation, Request, Target};
            let checkout = thread.map(|_| CheckoutLocation {
                repo_root: path.clone(),
                checkout_path: path.clone(),
            });
            let request = Request {
                path,
                target: Target::Project,
                thread: thread.map(str::to_string),
                checkout,
                launched_at_ms: thread.map(|_| 100),
            };
            result.replace(Some(
                crate::project::open_requested(&opening, request).await,
            ));
        });
        assert!(app.wait_until(|_| completed.borrow().is_some()));
        assert_eq!(completed.borrow_mut().take().unwrap(), Ok(String::new()));
        let state = desktop.state.borrow();
        assert_eq!(state.route, reviu_core::app::state::Route::Home);
        assert_eq!(state.workspaces.len(), 1);
        assert_eq!(
            state.workspaces[0].workspace.path,
            dir.canonicalize().unwrap()
        );
        let name = state.workspaces[0].workspace.name.clone();
        drop(state);
        desktop.apply(Msg::OpenWorkspace(name));
    }
}

struct RemoveDir<'a>(&'a Path);

impl Drop for RemoveDir<'_> {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(self.0);
    }
}

#[test]
fn home_backdrop_covers_the_viewport_even_when_the_list_scrolls() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs)
        .expect("unique vcs")
        .workspaces = Ok(["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l"]
        .into_iter()
        .map(|name| workspace(name, "aaaaaaaaaaaa1111"))
        .collect());
    // Home lists five workspaces at most, so only a short window makes it scroll.
    let (_, mut app) = mount_shell_at(&fixture, Some((760., 320.)));
    app.ui.scene.borrow_mut().resize(760., 320.);
    assert!(app.wait_until(|app| app.shown("home-workspace-/repo/a")));
    let viewport = app.bounds("home-scroll");
    let backdrop = app.bounds("home-backdrop");
    assert!(
        backdrop.x <= viewport.x
            && backdrop.y <= viewport.y
            && backdrop.x + backdrop.width >= viewport.x + viewport.width
            && backdrop.y + backdrop.height >= viewport.y + viewport.height,
        "the backdrop {backdrop:?} leaves part of {viewport:?} bare"
    );
    let before = app.bounds("home-copy");
    app.scroll("home-scroll", 120.);
    app.frames(3);
    assert!(app.bounds("home-copy").y < before.y);
    assert_eq!(app.bounds("home-backdrop"), backdrop);
}

#[test]
fn home_backdrop_keeps_one_size_while_the_sidebar_folds() {
    fn sizes_until_sidebar_is(app: &mut TestApp, width: f32) -> Vec<(f32, f32)> {
        let mut sizes = Vec::new();
        while app.bounds("sidebar").width != width {
            assert!(sizes.len() < 120, "the sidebar never reached {width}");
            app.frames(1);
            let (backdrop, home) = (app.bounds("home-backdrop"), app.bounds("home"));
            sizes.push((backdrop.width, backdrop.height));
            assert_eq!(backdrop.y, home.y);
            assert!(
                (backdrop.x + backdrop.width / 2. - home.x - home.width / 2.).abs() < 0.5,
                "the backdrop {backdrop:?} is off the centre of {home:?}"
            );
        }
        sizes
    }
    let (_, mut app) = mount_shell_at(&harness(), Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("home-workspace-/repo/a")));
    let sidebar = app.bounds("sidebar").width;
    let open = app.bounds("home");

    app.click("sidebar-collapse");
    let folding = sizes_until_sidebar_is(&mut app, 46.);
    let folded = app.bounds("home");
    assert!(folded.width > open.width && folded.height < open.height);
    app.click("sidebar-reopen");
    let opening = sizes_until_sidebar_is(&mut app, sidebar);

    for size in folding.into_iter().chain(opening) {
        assert_eq!(
            size,
            (folded.width, open.height),
            "each new size paints the backdrop again"
        );
    }
}

#[test]
fn home_lists_workspace_names_in_the_sans_and_projects_in_the_mono() {
    let mut app = mount_real_shell(&harness());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("home-workspace-/repo/a")));
    let name = app.find(r#"#home-workspace-/repo/a >> "a""#).expect("name");
    let project = app
        .find(r#"#home-workspace-/repo/a >> "reviu""#)
        .expect("project name");
    let scene = app.ui.scene.borrow();
    assert_eq!(scene.font(name).family, "Inter Variable".into());
    assert_eq!(
        scene.font(project).family,
        "JetBrainsMono Nerd Font Mono".into()
    );
}

#[test]
fn wide_home_draws_its_backdrop_on_the_gpu() {
    use zgx::canvas::{Brush, Draw};
    let mut app = mount_real_shell(&harness());
    app.ui.scene.borrow_mut().resize(2560., 1410.);
    assert!(app.wait_until(|app| app.shown("home") && app.shown("workspace-a")));
    let backdrop = app.find("home-backdrop").expect("Home backdrop");
    let scene = app.ui.scene.borrow();
    assert!(
        scene.layer_shader(backdrop).is_some(),
        "the glow and the fade come from the layer shader"
    );
    let Some(NodeKind::Canvas(canvas)) = scene
        .children(backdrop)
        .first()
        .map(|&child| scene.kind(child))
    else {
        panic!("the backdrop holds no canvas");
    };
    assert!(
        canvas
            .commands()
            .iter()
            .any(|draw| matches!(draw, Draw::Stroke { .. }))
    );
    for draw in canvas.commands() {
        if let Draw::Fill { brush, .. } | Draw::Stroke { brush, .. } = draw {
            assert!(
                matches!(brush, Brush::Solid(_)),
                "a gradient rasterizes the canvas on the CPU at every size"
            );
        }
    }
}

#[test]
fn home_backdrop_renders_without_a_cpu_raster_at_retina_sizes() {
    const SCALE: f32 = 2.;
    const SIZES: [(f32, f32); 2] = [(1100., 720.), (2400., 1350.)];
    let (w, h) = SIZES[1];
    // Skips as zgx's `crates/zgx-desktop/tests/chip_selection.rs` does.
    let Ok(mut gpu) = zgx_gpu::GpuRenderer::new((w * SCALE) as u32, (h * SCALE) as u32) else {
        eprintln!("skipped: no GPU adapter");
        return;
    };
    gpu.set_scale_factor(SCALE);
    let mut app = mount_real_shell(&harness());
    gpu.install_text(&mut app.ui.scene.borrow_mut());
    let mut render = |app: &mut TestApp, (w, h): (f32, f32)| {
        app.ui.scene.borrow_mut().resize(w, h);
        app.frames(1);
        gpu.resize((w * SCALE) as u32, (h * SCALE) as u32);
        let stats = gpu
            .render(&app.ui.scene.borrow(), &[Rect::new(0., 0., w, h)])
            .expect("render");
        // Inside a layer zgx counts no `canvas_quads`: a repaint is the
        // backdrop's canvas drawn, and with no raster it drew in quads.
        assert!(stats.layer_repaints > 0, "the backdrop drew nothing");
        assert_eq!(stats.canvas_rasterizations, 0, "rasterized at {w}x{h}");
    };
    app.ui.scene.borrow_mut().resize(w, h);
    assert!(app.wait_until(|app| backdrop_opacity(app) > 0.));
    render(&mut app, SIZES[0]);
    assert!(backdrop_opacity(&mut app) < 1., "drawn after the fade");
    assert!(app.wait_until(|app| backdrop_opacity(app) == 1.));
    render(&mut app, SIZES[1]);
    render(&mut app, SIZES[0]);
}

fn backdrop_opacity(app: &mut TestApp) -> f32 {
    match app.find("home-backdrop") {
        Some(_) => app.opacity("home-backdrop"),
        None => 0.,
    }
}

#[test]
fn home_backdrop_fades_in_only_the_first_time_home_shows() {
    let mut app = mount_real_shell(&harness());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| backdrop_opacity(app) > 0. && backdrop_opacity(app) < 1.));
    assert!(app.wait_until(|app| backdrop_opacity(app) == 1.));

    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find("home").is_none()));
    app.click("inicio");
    assert!(app.wait_until(|app| app.find("home-backdrop").is_some()));
    assert_eq!(app.opacity("home-backdrop"), 1.);
}

#[test]
fn the_code_tab_shows_readable_rows_before_the_full_diff_arrives() {
    let gate = Arc::new(Gate::default());
    let worker = gate.clone();
    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    let mut first = code_diff();
    first.files.pop();
    vcs.preview = Some(first);
    vcs.diff = Box::new(move |_, snapshot| {
        if snapshot == Snapshot::Skip {
            return Err("no cached stats".into());
        }
        worker.wait();
        Ok(code_diff())
    });
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.find("workspace-a").is_some()));
    app.click("workspace-a");
    let readable = app.wait_until(|app| {
        app.find(r#"#diff-list row 5 >> "new""#).is_some()
            && app.find(r#"role:treeitem "a.rs""#).is_some()
            && app.find(r#""Cargando más archivos…""#).is_some()
            && app.find("comments-panel-slot").is_none()
    });
    gate.release();
    assert!(readable, "no early code: {:?}", app.error());
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "b.rs""#).is_some()));
    assert!(app.find(r#""Cargando más archivos…""#).is_none());
}

#[test]
fn the_real_shell_renders_the_code_tab_and_navigates_workspaces() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(|ws, _| match ws.name.as_str() {
            "a" => Ok(code_diff()),
            _ => Ok(diff_of("other.rs", "cccccccccccc3333")),
        });
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);

    assert!(app.wait_until(|app| { app.error().is_none() && app.find("workspace-a").is_some() }));
    app.click("workspace-a");
    let ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find("filter").is_some()
            && app.find("diff-list").is_some()
    });
    assert!(
        ready,
        "real shell did not render the code tab: {:?}",
        app.error()
    );
    assert!(app.find(r#"role:treeitem "src""#).is_some());
    assert!(app.find(r#"role:treeitem "a.rs""#).is_some());
    assert!(app.find(r#"role:treeitem "b.rs""#).is_some());
    for (row, needle) in [
        (1, "a.rs"),
        (2, "fn main()"),
        (3, "ctx"),
        (4, "old"),
        (5, "new"),
        (6, "added"),
        (7, "b.rs"),
        (9, "one"),
        (10, "two"),
    ] {
        let target = format!(r#"#diff-list row {row} >> "{needle}""#);
        assert!(
            app.find(&target).is_some(),
            "diff row {row} did not show {needle:?}: {}",
            app.tree()
        );
    }

    app.fill("filter", "b");
    let filtered = app.wait_until(|app| {
        app.find(r#"role:treeitem "b.rs""#).is_some()
            && app.find(r#"role:treeitem "a.rs""#).is_none()
    });
    assert!(filtered, "tree filter did not hide a.rs: {}", app.tree());
    let list_before = app.find("diff-list").expect("diff");
    app.fill("filter", "controllerasd");
    assert!(app.wait_until(|app| app.shown("tree-empty-label")));
    assert_eq!(
        app.bounds("tree-empty-label").x,
        app.bounds("workspace-title").x
    );
    assert_eq!(app.find("diff-list"), Some(list_before));
    assert!(app.find(r#"#diff-list row 4 >> "old""#).is_some());
    app.fill("filter", "");
    assert!(app.wait_until(|app| { app.find(r#"role:treeitem "a.rs""#).is_some() }));

    let list = app.find("diff-list").expect("diff list");
    app.click(r#"role:treeitem "b.rs""#);
    app.frames(1);
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "selection remounted the diff"
    );
    assert_eq!(app.error(), None);
    assert!(app.find("code-ready").is_some());

    app.click(r#"role:treeitem "a.rs" >> role:checkbox"#);
    assert!(app.wait_until(|app| app.find("#diff-list row 6").is_none()));
    assert_eq!(app.error(), None);

    app.click("inicio");
    let home = app.wait_until(|app| {
        app.error().is_none() && app.find("home").is_some() && app.find("workspace").is_none()
    });
    assert!(home, "real shell did not return home: {:?}", app.error());

    app.click("workspace-default");
    let default_ready = app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.text("workspace-title").contains("default")
            && app.find(r#"#diff-list row 1 >> "other.rs""#).is_some()
    });
    assert!(
        default_ready,
        "real shell did not show the default workspace diff: {:?}",
        app.error()
    );
}

fn code_version(app: &mut TestApp) -> u64 {
    app.text("code_version")
        .parse()
        .expect("code version is a number")
}

fn wait_scroll_row(app: &mut TestApp, row: u32) {
    let suffix = format!(":{row}");
    let ok = app.wait_until(|app| app.text("code_scroll").ends_with(&suffix));
    assert!(ok, "code scroll was {:?}", app.text("code_scroll"));
}

fn open_code_workspace(diff: Diff) -> (Harness, TestApp) {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let mut app = mount_fixture(harness.ports(), true, CODE_FIXTURE);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "code_state", "ready");
    (harness, app)
}

#[test]
fn code_snapshot_exposes_model_fields_and_rows_on_demand() {
    let (_, mut app) = open_code_workspace(code_diff());
    assert_eq!(app.text("code_workspace"), "a");
    assert_eq!(app.text("code_error"), "");
    assert_eq!(app.text("code_layout"), "unified");
    assert_eq!(app.text("code_count"), "10");
    assert_eq!(app.text("code_sticky"), "1,7");
    assert_eq!(app.text("code_scroll"), "");
    assert_eq!(app.text("code_filter"), "");
    assert_eq!(app.text("code_selected"), "0");
    assert_eq!(app.text("code_seen"), "0");
    assert_eq!(app.text("code_files"), "2");
    assert_eq!(app.text("code_review_error"), "");
    assert_eq!(
        app.text("code_tree"),
        "0:src:src:true:false:::false:false;1:a.rs:src/a.rs:false:false:0:modified:false:false;1:b.rs:src/b.rs:false:false:1:added:false:false"
    );
    assert_eq!(app.error(), None);
    assert_eq!(
        app.text("row1"),
        "file_header::0|src/a.rs||modified|2|1|false|false|false"
    );
    assert_eq!(app.text("row2"), "hunk_header::@@ -1,2 +1,3 @@ fn main()");
    assert_eq!(app.text("row3"), "line::context|1|1|ctx");
    assert_eq!(app.text("row4"), "line::removed|2||old");
    assert_eq!(app.text("row5"), "line::added||2|new");
    assert_eq!(app.text("row6"), "line::added||3|added");
    assert_eq!(
        app.text("row7"),
        "file_header::1|src/b.rs||added|2|0|false|false|false"
    );
    assert_eq!(app.text("row8"), "hunk_header::@@ -0,0 +1,2 @@");
    assert_eq!(app.text("row9"), "line::added||1|one");
    assert_eq!(app.text("row10"), "line::added||2|two");
    assert_eq!(app.text("row_invalid"), "||||");
}

#[test]
fn code_snapshot_starts_idle_before_a_workspace_is_open() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let mut app = mount_fixture(harness.ports(), true, CODE_FIXTURE);
    wait_text(&mut app, "repo_state", "ready");
    assert_eq!(app.text("code_workspace"), "");
    assert_eq!(app.text("code_state"), "idle");
    assert_eq!(app.text("code_error"), "");
    assert_eq!(app.text("code_layout"), "unified");
    assert_eq!(app.text("code_count"), "0");
    assert_eq!(app.text("code_sticky"), "");
    assert_eq!(app.text("code_version"), "0");
    assert_eq!(app.text("code_scroll"), "");
    assert_eq!(app.text("code_filter"), "");
    assert_eq!(app.text("code_tree"), "");
    assert_eq!(app.text("code_selected"), "0");
    assert_eq!(app.text("code_seen"), "0");
    assert_eq!(app.text("code_files"), "0");
    assert_eq!(app.text("code_review_error"), "");
    assert_eq!(app.text("row1"), "");
}

#[test]
fn code_bridge_actions_update_rows_tree_scroll_and_selection() {
    let (harness, mut app) = open_code_workspace(code_diff());
    let base = code_version(&mut app);

    app.click("click-file-1");
    wait_text(&mut app, "code_scroll", "1:7");
    assert_eq!(app.text("code_selected"), "1");
    assert!(
        app.text("code_tree")
            .contains("1:b.rs:src/b.rs:false:false:1:added:false:true")
    );
    let selected_version = code_version(&mut app);
    assert_eq!(selected_version, base);

    app.click("scroll-applied-wrong");
    app.frames(1);
    assert_eq!(app.text("code_scroll"), "1:7");
    assert_eq!(code_version(&mut app), selected_version);
    app.click("scroll-applied");
    wait_text(&mut app, "code_scroll", "");
    assert_eq!(code_version(&mut app), selected_version);

    app.click("click-file-shift-0");
    wait_text(&mut app, "code_selected", "2");
    assert_eq!(app.text("code_scroll"), "");
    let shifted_version = code_version(&mut app);
    assert_eq!(shifted_version, selected_version);
    app.click("click-file-toggle-1");
    wait_text(&mut app, "code_selected", "1");
    assert_eq!(app.text("code_scroll"), "");
    assert_eq!(code_version(&mut app), shifted_version);

    app.click("mark-selected-seen");
    wait_text(&mut app, "code_count", "5");
    wait_text(&mut app, "code_sticky", "1,2");
    wait_text(&mut app, "code_seen", "1");
    wait_text(
        &mut app,
        "row1",
        "file_header::0|src/a.rs||modified|2|1|true|true|true",
    );
    assert!(
        app.text("code_tree")
            .contains("1:a.rs:src/a.rs:false:false:0:modified:true:true")
    );
    assert!(app.wait_until(|_| harness.log.contains("review.save:a")));

    app.click("toggle-seen-0");
    wait_text(&mut app, "code_count", "10");
    wait_text(&mut app, "code_seen", "0");
    wait_text(&mut app, "code_sticky", "1,7");
    wait_text(
        &mut app,
        "row1",
        "file_header::0|src/a.rs||modified|2|1|false|false|true",
    );

    app.click("toggle-collapsed-1");
    wait_text(&mut app, "code_count", "7");
    wait_text(&mut app, "code_sticky", "1,7");
    wait_text(
        &mut app,
        "row7",
        "file_header::1|src/b.rs||added|2|0|false|true|false",
    );
    app.click("toggle-collapsed-1");
    wait_text(&mut app, "code_count", "10");

    app.click("layout-split");
    wait_text(&mut app, "code_layout", "split");
    wait_text(&mut app, "code_count", "9");
    wait_text(&mut app, "code_sticky", "1,6");
    wait_text(&mut app, "row4", "split_line::removed:2:old|added:2:new");
    wait_text(&mut app, "row5", "split_line::|added:3:added");
    let split_version = code_version(&mut app);
    app.click("layout-unified");
    wait_text(&mut app, "code_layout", "unified");
    wait_text(&mut app, "code_count", "10");
    wait_text(&mut app, "code_sticky", "1,7");
    wait_text(&mut app, "row4", "line::removed|2||old");
    assert!(code_version(&mut app) > split_version);

    let before_filter = code_version(&mut app);
    app.click("set-filter");
    wait_text(&mut app, "code_filter", "b");
    assert_eq!(
        app.text("code_tree"),
        "0:src:src:true:false:::false:false;1:b.rs:src/b.rs:false:false:1:added:false:false"
    );
    assert_eq!(code_version(&mut app), before_filter);
    app.click("set-filter-empty");
    wait_text(&mut app, "code_filter", "");
    assert_eq!(code_version(&mut app), before_filter);
    app.click("toggle-dir");
    assert_eq!(app.text("code_tree"), "0:src:src:true:true:::false:false");
    assert_eq!(code_version(&mut app), before_filter);
    app.click("toggle-dir");
    assert!(app.text("code_tree").contains("1:a.rs:src/a.rs"));
    assert_eq!(code_version(&mut app), before_filter);

    app.click("next-change-1");
    wait_scroll_row(&mut app, 4);
    app.click("next-change-4");
    wait_scroll_row(&mut app, 9);
    app.click("prev-change-9");
    wait_scroll_row(&mut app, 4);
    app.click("next-file-1");
    wait_scroll_row(&mut app, 7);
    app.click("prev-file-7");
    wait_scroll_row(&mut app, 1);
    assert_eq!(app.error(), None);
}

#[test]
fn code_bridge_rejects_invalid_values_without_changing_state() {
    let (harness, mut app) = open_code_workspace(code_diff());
    let snapshot = (
        app.text("code_layout"),
        app.text("code_count"),
        app.text("code_sticky"),
        app.text("code_version"),
        app.text("code_scroll"),
        app.text("code_filter"),
        app.text("code_tree"),
        app.text("code_selected"),
        app.text("code_files"),
    );
    for id in [
        "layout-bad",
        "scroll-applied-neg",
        "scroll-applied-frac",
        "set-filter-number",
        "toggle-dir-empty",
        "click-file-oob",
        "click-file-neg",
        "click-file-missing",
        "click-file-badbool",
        "next-change-0",
        "next-change-oob",
        "prev-file-0",
        "next-file-oob",
        "toggle-seen-neg",
        "toggle-seen-oob",
        "toggle-collapsed-oob",
        "unknown-kind",
    ] {
        app.click(id);
        app.frames(1);
    }
    let after = (
        app.text("code_layout"),
        app.text("code_count"),
        app.text("code_sticky"),
        app.text("code_version"),
        app.text("code_scroll"),
        app.text("code_filter"),
        app.text("code_tree"),
        app.text("code_selected"),
        app.text("code_files"),
    );
    assert_eq!(after, snapshot);
    assert_eq!(app.text("code_state"), "ready");
    assert!(!harness.log.contains("review.save"));
    assert_eq!(app.error(), None);
}

#[test]
fn code_snapshot_exposes_loading_and_failed_diff_states() {
    let mut harness = harness();
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    let refresh_calls = Arc::new(AtomicUsize::new(0));
    let next_refresh = refresh_calls.clone();
    let entered_in_diff = entered.clone();
    let release_in_diff = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, snapshot| match snapshot {
            Snapshot::Skip => Err("stats unavailable".to_string()),
            Snapshot::Refresh => {
                let call = next_refresh.fetch_add(1, Ordering::SeqCst);
                if call == 0 {
                    entered_in_diff
                        .lock()
                        .expect("entered lock")
                        .send(())
                        .expect("signal entered");
                    release_in_diff
                        .lock()
                        .expect("release lock")
                        .recv()
                        .expect("wait release");
                }
                Err("boom".to_string())
            }
        });
    let mut app = mount_fixture(harness.ports(), true, CODE_FIXTURE);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "code_state", "loading");
    assert_eq!(app.text("code_workspace"), "a");
    assert_eq!(app.text("code_count"), "0");
    assert_eq!(app.text("code_files"), "0");
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the diff starts");
    release_tx.send(()).expect("release the diff");
    wait_text(&mut app, "code_state", "failed");
    assert_eq!(app.text("code_error"), "boom");
    assert_eq!(app.text("code_count"), "0");
    assert_eq!(app.text("code_sticky"), "");
    assert_eq!(app.text("code_files"), "0");
    assert_eq!(app.text("row1"), "");
}

#[test]
fn code_snapshot_exposes_review_error_and_blocks_review_mutations() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("a", "bbbbbbbbbbbb2222")]);
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Err("unreadable".to_string());
    let mut app = mount_fixture(harness.ports(), true, CODE_FIXTURE);
    wait_text(&mut app, "repo_state", "ready");
    app.click("open-a");
    wait_text(&mut app, "code_state", "ready");
    wait_text(&mut app, "code_review_error", "unreadable");
    assert_eq!(app.text("code_workspace"), "a");
    assert_eq!(app.text("code_files"), "2");
    app.click("toggle-seen-0");
    app.click("mark-selected-seen");
    app.frames(2);
    assert_eq!(
        app.text("row1"),
        "file_header::0|src/a.rs||modified|2|1|false|false|false"
    );
    assert!(!harness.log.contains("review.save"));
    assert_eq!(app.error(), None);
}

#[test]
fn background_jj_failures_keep_the_diff_and_show_only_actionable_notices() {
    struct RefreshVcs {
        fixture: Arc<FakeVcs>,
        mode: AtomicUsize,
    }

    impl Vcs for RefreshVcs {
        fn repo(&self, cwd: &Path) -> Result<Repo, PortError> {
            self.fixture.repo(cwd)
        }

        fn workspaces(&self, repo: &Repo) -> Result<Vec<Workspace>, PortError> {
            if self.mode.load(Ordering::SeqCst) == 1 {
                return Err(PortError::JjDivergentOperations);
            }
            self.fixture.workspaces(repo)
        }

        fn diff(
            &self,
            repo: &Repo,
            workspace: &Workspace,
            snapshot: Snapshot,
        ) -> Result<Diff, PortError> {
            match (self.mode.load(Ordering::SeqCst), snapshot) {
                (2, Snapshot::Refresh) => Err(PortError::JjStaleWorkingCopy),
                (3, Snapshot::Refresh) => Err(PortError::InvalidData("transient".into())),
                _ => self.fixture.diff(repo, workspace, snapshot),
            }
        }
    }

    let harness = harness();
    let vcs = Arc::new(RefreshVcs {
        fixture: harness.vcs.clone(),
        mode: AtomicUsize::new(0),
    });
    let mut ports = harness.ports();
    ports.vcs = vcs.clone();
    let (desktop, mut app) = mount_shell_with_ports(ports, None);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("code-ready")));
    let diff = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .unwrap()
            .diff
            .ready()
            .unwrap()
            .clone()
    };
    let last_good = diff();
    for (mode, expected) in [
        (3, None),
        (1, Some("operaciones divergentes")),
        (1, Some("operaciones divergentes")),
        (0, None),
        (2, Some("desactualizada")),
        (2, Some("desactualizada")),
        (3, Some("desactualizada")),
        (0, None),
    ] {
        vcs.mode.store(mode, Ordering::SeqCst);
        let worker = desktop.clone();
        let done = Rc::new(std::cell::Cell::new(false));
        let finished = done.clone();
        app.executor.borrow_mut().spawn(async move {
            worker.refresh_once(0).await;
            finished.set(true);
        });
        assert!(app.wait_until(|_| done.get()));
        let notice = desktop.state.borrow().notice.clone();
        if let Some(expected) = expected {
            assert!(
                notice.is_some_and(|notice| notice.text.contains(expected)),
                "mode={mode}, expected {expected}"
            );
        } else {
            assert_eq!(notice, None, "mode={mode}");
        }
        assert_eq!(diff(), last_good);
    }
}

#[test]
fn a_repaired_review_unlocks_and_only_merges_pending_drafts_and_marks() {
    use reviu_core::domain::review::{Comment, StopMark, Target};

    for manual in [false, true] {
        for pending in [false, true] {
            for repair in ["equal", "other drafts", "missing draft"] {
                let case = format!("manual={manual}, pending={pending}, repair={repair}");
                let dir = std::env::temp_dir().join(format!(
                    "reviu-repair-{}-{manual}-{pending}-{repair}",
                    std::process::id()
                ));
                let _cleanup = RemoveDir(&dir);
                let store = Arc::new(reviu_store::FsStore::new(dir.clone()));
                let harness = harness();
                let repo = harness.vcs.repo.as_ref().unwrap().clone();
                let local = Comment {
                    id: "local".into(),
                    body: "Local".into(),
                    target: Target::File(RepoPath::new("src/a.rs")),
                    reply_to: None,
                    made_at: CommitId::new("bbbbbbbbbbbb2222"),
                };
                let initial = WorkspaceReview {
                    drafts: vec![local.clone()],
                    seen: BTreeMap::from([(
                        RepoPath::new("src/a.rs"),
                        reviu_core::domain::review::SeenMark::Legacy(1),
                    )]),
                    read_stops: BTreeMap::from([("local-stop".into(), StopMark::Legacy(2))]),
                    ..WorkspaceReview::default()
                };
                ReviewStore::save(&*store, &repo, "a", &initial).unwrap();
                let images = store.images_dir(&repo, "a");
                let review_path = images
                    .parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join("review.json");
                let mut ports = harness.ports();
                ports.reviews = store.clone();
                let (desktop, mut app) = mount_shell_with_ports(ports, None);
                assert!(app.wait_until(|app| app.shown("workspace-a")), "{case}");
                let poll = || {
                    let msg = super::run_effect(
                        &desktop.ports.borrow(),
                        Effect::PollRepo {
                            cwd: repo.root.clone(),
                        },
                    );
                    assert!(desktop.apply_background(msg), "{case}");
                };
                std::fs::write(&review_path, "unreadable").unwrap();
                let retained = if pending {
                    desktop.apply(Msg::EditDraft {
                        workspace: "a".into(),
                        id: "local".into(),
                        body: "Unsaved".into(),
                    });
                    desktop.apply(Msg::SetReviewed {
                        workspace: "a".into(),
                        reviewed: true,
                    });
                    desktop.save_barrier().unwrap().recv().unwrap();
                    assert!(desktop.feedback_write_state().1, "{case}");
                    let state = desktop.state.borrow();
                    let review = state
                        .workspaces
                        .iter()
                        .find(|entry| entry.workspace.name == "a")
                        .unwrap()
                        .review
                        .clone();
                    assert_eq!(review.drafts[0].body, "Unsaved", "{case}");
                    review
                } else {
                    initial
                };
                poll();
                assert!(
                    desktop.state.borrow().review_is_locked(&repo.root, "a"),
                    "{case}"
                );
                desktop.retry_failed_feedback();
                assert_eq!(
                    std::fs::read_to_string(&review_path).unwrap(),
                    "unreadable",
                    "{case}"
                );

                let mut disk = retained.clone();
                if repair != "equal" {
                    let other = Comment {
                        id: "disk".into(),
                        body: "Disk".into(),
                        ..local.clone()
                    };
                    disk.drafts = if repair == "other drafts" {
                        vec![local.clone(), other]
                    } else {
                        vec![other]
                    };
                    disk.seen.clear();
                    disk.read_stops.clear();
                    disk.reviewed_at = None;
                    disk.last_mark = None;
                }
                std::fs::remove_file(&review_path).unwrap();
                ReviewStore::save(&*store, &repo, "a", &disk).unwrap();
                if manual {
                    desktop.apply(Msg::Reload);
                    assert!(
                        app.wait_until(|_| !desktop.state.borrow().repo_reload_pending()),
                        "{case}"
                    );
                } else {
                    poll();
                }
                let state = desktop.state.borrow();
                assert!(!state.review_is_locked(&repo.root, "a"), "{case}");
                let mut expected = disk;
                if pending && repair != "equal" {
                    if repair == "missing draft" {
                        expected.drafts.push(retained.drafts[0].clone());
                    } else {
                        expected.drafts[0].clone_from(&retained.drafts[0]);
                    }
                    expected.seen = retained.seen;
                    expected.read_stops = retained.read_stops;
                    expected.reviewed_at = retained.reviewed_at;
                    expected.last_mark = retained.last_mark;
                }
                assert_eq!(
                    state
                        .workspaces
                        .iter()
                        .find(|entry| entry.workspace.name == "a")
                        .unwrap()
                        .review,
                    expected,
                    "{case}"
                );
                drop(state);
                if let Some(done) = desktop.save_barrier() {
                    done.recv().unwrap();
                }
                assert!(!desktop.feedback_write_state().1, "{case}");
                assert_eq!(
                    ReviewStore::load(&*store, &repo, "a").unwrap(),
                    expected,
                    "{case}"
                );
                desktop.shutdown();
            }
        }
    }
}

#[test]
fn the_title_names_the_review_status_only_once_there_is_one() {
    let harness = harness();
    let (_desktop, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    assert!(app.find("workspace-status").is_none());

    app.click("mark-done");
    assert!(app.wait_until(|app| app.find("workspace-status").is_some()));
    assert_eq!(app.text(r#"#workspace-status >> "Revisada""#), "Revisada");
    let (title, chip) = (
        app.bounds("workspace-title"),
        app.bounds("workspace-status"),
    );
    assert!((chip.x - right_edge(title) - 8.).abs() < 0.02);
    assert!((center_y(chip) - center_y(title)).abs() < 0.5);
    assert!((chip.height - 20.).abs() < 0.02);
    let circle = {
        let node = app.find("workspace-status").expect("status chip");
        let scene = app.ui.scene.borrow();
        scene.bounds(scene.children(node)[0])
    };
    let (side, top) = (circle.x - chip.x, circle.y - chip.y);
    assert!(
        (side - top).abs() < 0.5,
        "the status circle is not concentric with the chip's end: {side} from the side, {top} from the top"
    );

    app.click("mark-done");
    assert!(app.wait_until(|app| app.find("workspace-status").is_none()));
    assert_eq!(app.error(), None);
}

#[test]
fn header_geometry_stays_fixed_across_loading_ready_empty_failed_and_long_names() {
    const LONG: &str = "a-workspace-name-long-enough-to-need-truncation-in-the-header";
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![
        workspace("pending", "bbbbbbbbbbbb2222"),
        workspace("empty", "bbbbbbbbbbbb2222"),
        workspace("fail", "bbbbbbbbbbbb2222"),
        workspace(LONG, "2222222222222222"),
    ]);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    let entered_in_diff = entered.clone();
    let release_in_diff = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |ws, snapshot| match snapshot {
            Snapshot::Skip => match ws.name.as_str() {
                "empty" => Ok(empty_diff()),
                _ if ws.name == LONG => Ok(diff_of("long.rs", "2222222222222222")),
                _ => Err("stats unavailable".to_string()),
            },
            Snapshot::Refresh => match ws.name.as_str() {
                "pending" => {
                    entered_in_diff
                        .lock()
                        .expect("entered lock")
                        .send(())
                        .expect("signal entered");
                    release_in_diff
                        .lock()
                        .expect("release lock")
                        .recv()
                        .expect("wait release");
                    Ok(code_diff())
                }
                "empty" => Ok(empty_diff()),
                "fail" => Err("boom".to_string()),
                _ => Ok(diff_of("long.rs", "2222222222222222")),
            },
        });
    let mut app = mount_real_shell(&harness);
    let viewport: zgx::reactive::Signal<(f32, f32)> = app.ui.runtime.signal((1100., 720.));
    app.host.window_size(viewport.clone());
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert!(
        app.wait_until(|app| app.error().is_none() && app.find("workspace-pending").is_some()),
        "real shell did not render workspaces: {:?}",
        app.error()
    );

    app.click("workspace-pending");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-loading").is_some()
            && app.text("workspace-title") == "pending"
    }));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the pending diff starts");
    let loading = header_boxes(&mut app);
    assert_header_layout(&mut app, loading);
    release_tx.send(()).expect("release the pending diff");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.text("workspace-title") == "pending"
    }));
    let ready = header_boxes(&mut app);
    assert_same_header_line("loading to ready", loading, ready);
    assert_single_borders(&mut app);
    let range = app.bounds("workspace-range");
    assert!(
        (range.height - 22.).abs() < 0.02,
        "revision box {range:?} is not the compact 22pt box"
    );
    assert!(
        (center_y(range) - center_y(ready.title_row)).abs() < 0.02,
        "revision box {range:?} is not centred on the header {:?}",
        ready.title_row
    );

    app.click("inicio");
    assert!(app.wait_until(|app| app.error().is_none() && app.find("home").is_some()));
    assert!(app.find("workspace-empty").is_none());
    app.click("empty-/repo");
    assert!(app.wait_until(|app| app.find("workspace-empty").is_some()));
    app.click("workspace-empty");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-empty").is_some()
            && app.text("workspace-title") == "empty"
    }));
    let raised = quad_style(&mut app, "code-reload").expect("raised reload action");
    let action_height = app.bounds("code-reload").height;
    let empty = header_boxes(&mut app);
    assert_same_header_line("empty", loading, empty);

    app.click("inicio");
    assert!(app.wait_until(|app| app.error().is_none() && app.find("home").is_some()));
    app.click("workspace-fail");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-error").is_some()
            && app.text("workspace-title") == "fail"
    }));
    let retry = quad_style(&mut app, "code-retry").expect("raised retry action");
    assert_eq!(retry.fill, raised.fill);
    assert_eq!(retry.border_color, raised.border_color);
    assert_eq!(retry.radius, raised.radius);
    assert_eq!(app.bounds("code-retry").height, action_height);
    let failed = header_boxes(&mut app);
    assert_same_header_line("failed", loading, failed);
    assert_eq!(app.text("workspace-files"), "Sin datos");
    assert!(
        app.texts().iter().all(|text| !text.contains("Cargando")),
        "the failed header still claimed to be loading: {:?}",
        app.texts()
    );

    app.click("inicio");
    assert!(app.wait_until(|app| app.error().is_none() && app.find("home").is_some()));
    app.click(&format!("workspace-{LONG}"));
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.text("workspace-title") == LONG
    }));
    let long = header_boxes(&mut app);
    assert_same_header_line("long name", loading, long);
    assert!(
        long.title.x >= long.title_row.x
            && long.title.x + long.title.width <= long.title_row.x + long.title_row.width + 0.01,
        "long title {long:?} spills out of its row"
    );
    assert!(right_edge(long.title) <= long.mark_done.x + 0.02);
    assert!(right_edge(long.comments) <= right_edge(long.title_row) + 0.02);

    viewport.set((760., 720.));
    app.ui.scene.borrow_mut().resize(760., 720.);
    app.frames(2);
    let narrow = header_boxes(&mut app);
    assert_header_layout(&mut app, narrow);
    assert!(narrow.layout.x >= narrow.title_row.x);
    assert!(
        right_edge(narrow.layout) <= right_edge(narrow.title_row) + 0.02,
        "layout switch {narrow:?} spills past the header"
    );
    assert!(
        narrow.layout.width > 0.
            && app.find("view-unified").is_some()
            && app.find("view-split").is_some(),
        "the icon-only layout switch hid a button at 760pt"
    );
    assert!(right_edge(narrow.comments) <= right_edge(narrow.title_row) + 0.02);
    assert_eq!(app.error(), None);
}

#[test]
fn cold_loading_reserves_the_tree_and_diff_without_previous_contents() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![
        workspace("a", "aaaaaaaaaaaa3333"),
        workspace("b", "bbbbbbbbbbbb2222"),
    ]);
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let entered = Arc::new(Mutex::new(entered_tx));
    let release = Arc::new(Mutex::new(release_rx));
    let entered_in_diff = entered.clone();
    let release_in_diff = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |ws, snapshot| match snapshot {
            Snapshot::Skip => match ws.name.as_str() {
                "a" => Ok(diff_of("a-only.rs", "aaaaaaaaaaaa3333")),
                _ => Err("stats unavailable".to_string()),
            },
            Snapshot::Refresh => match ws.name.as_str() {
                "b" => {
                    entered_in_diff
                        .lock()
                        .expect("entered lock")
                        .send(())
                        .expect("signal entered");
                    release_in_diff
                        .lock()
                        .expect("release lock")
                        .recv()
                        .expect("wait release");
                    Ok(diff_of("b-only.rs", "bbbbbbbbbbbb2222"))
                }
                _ => Ok(diff_of("a-only.rs", "aaaaaaaaaaaa3333")),
            },
        });
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    app.frames(2);
    assert!(app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"role:treeitem "a-only.rs""#).is_some()
    }));

    app.click("inicio");
    assert!(app.wait_until(|app| app.error().is_none() && app.find("home").is_some()));
    app.click("workspace-b");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-loading").is_some()
            && app.text("workspace-title") == "b"
    }));
    entered_rx
        .recv_timeout(Duration::from_secs(2))
        .expect("the pending diff starts");
    assert!(
        app.find(r#"role:treeitem "a-only.rs""#).is_none(),
        "previous tree content stayed while loading"
    );
    assert!(
        app.find("diff-list").is_none(),
        "previous diff stayed while loading"
    );
    assert!(app.find("code-loading-tree").is_some());
    assert!(app.find("code-loading-diff").is_some());
    let loading_labels = app
        .texts()
        .iter()
        .filter(|text| text.contains("Cargando"))
        .count();
    assert_eq!(
        loading_labels,
        1,
        "expected one loading label, got {:?}",
        app.texts()
    );
    let loading_header = header_boxes(&mut app);
    let loading_root = app.bounds("code-loading");
    let loading_tree = app.bounds("code-loading-tree");
    let loading_filter = app.bounds("code-loading-filter");
    let loading_diff = app.bounds("code-loading-diff");

    release_tx.send(()).expect("release the pending diff");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"role:treeitem "b-only.rs""#).is_some()
    }));
    let ready_header = header_boxes(&mut app);
    assert_same_rect(
        "loading filter to ready",
        loading_filter,
        app.bounds("filter"),
    );
    assert_same_header_line("cold load to ready", loading_header, ready_header);
    assert_same_rect(
        "loading root to ready",
        loading_root,
        app.bounds("code-ready"),
    );
    assert_same_rect(
        "loading tree to ready",
        loading_tree,
        app.bounds("role:tree"),
    );
    assert_same_rect(
        "loading diff to ready",
        loading_diff,
        app.bounds("code-ready-diff"),
    );

    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"role:treeitem "a-only.rs""#).is_some()
    }));
    let warm_header = header_boxes(&mut app);
    assert_same_header_line("warm switch", loading_header, warm_header);
    assert_same_rect("warm root", loading_root, app.bounds("code-ready"));
    assert_same_rect("warm tree", loading_tree, app.bounds("role:tree"));
    assert_same_rect("warm diff", loading_diff, app.bounds("code-ready-diff"));
    assert_eq!(app.error(), None);
}

#[path = "tests/find.rs"]
mod find;

#[path = "tests/palette.rs"]
mod palette;

#[test]
fn consecutive_keyboard_jumps_keep_the_diff_list_focused_and_advance() {
    let mut harness = harness();
    let diff = tall_diff("a", 40);
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1000., 360.);
    app.frames(2);
    assert!(app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find("diff-list").is_some()
            && app.find(r#"#diff-list >> "a0""#).is_some()
    }));

    app.click(r#"#diff-list >> "a0""#);
    let focused = app
        .ui
        .input
        .focused()
        .expect("the diff takes keyboard focus");
    let list = app.find("diff-list").expect("diff list");
    let list_top = app.bounds("diff-list").y;
    let a0_before = app.bounds(r#"#diff-list >> "a0""#).y;

    app.frames(3);
    app.keys("n");
    app.frames(3);
    assert_eq!(
        app.ui.input.focused(),
        Some(focused),
        "focus left the diff after n"
    );
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "the diff list remounted after n"
    );
    let a0_after = app.bounds(r#"#diff-list >> "a0""#).y;
    assert!(
        a0_after < a0_before - 1.0,
        "first n did not scroll: {a0_before} -> {a0_after}"
    );

    app.keys("n");
    app.frames(3);
    assert_eq!(
        app.ui.input.focused(),
        Some(focused),
        "focus left the diff after the second n"
    );
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "the diff list remounted after the second n"
    );
    let a1 = app.bounds(r#"#diff-list >> "a1""#);
    assert!(
        a1.y < list_top + 70.0,
        "second n did not advance the change jump: a1 at {a1:?}, list top {list_top}"
    );

    app.keys("j");
    app.frames(3);
    assert_eq!(
        app.ui.input.focused(),
        Some(focused),
        "focus left the diff after j"
    );
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "the diff list remounted after j"
    );
    app.keys("j");
    app.frames(3);
    assert_eq!(
        app.ui.input.focused(),
        Some(focused),
        "focus left the diff after the second j"
    );
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "the diff list remounted after the second j"
    );
    let f3 = app.bounds(r#"#diff-list >> "f03.rs""#);
    assert!(
        f3.y < list_top + 45.0,
        "second j did not advance the file jump: f03.rs at {f3:?}, list top {list_top}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn reading_follows_the_pinned_file_without_changing_selection_or_focus() {
    let mut fixture = harness();
    let diff = tall_diff("a", 80);
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    let first = app.bounds(r#"role:treeitem "f00.rs""#);
    let filter_bounds = app.bounds("filter");
    assert_eq!(first.y, bottom_edge(filter_bounds));
    assert_eq!(
        (first.x, first.width),
        (filter_bounds.x, filter_bounds.width)
    );
    for file in [0, 1] {
        desktop.apply(Msg::ClickFile {
            file,
            shift: false,
            toggle: true,
        });
    }
    app.frames(5);
    app.click("filter");
    let filter = app.find("filter").expect("filter");
    let active = quad_style(&mut app, r#"role:treeitem "f00.rs""#).expect("active row");
    assert_ne!(active.fill.3, 0);
    assert!(
        quad_style(&mut app, r#"role:treeitem "f01.rs""#)
            .is_none_or(|selected| selected.fill.3 == 0),
        "a selected file looked current"
    );
    // Recycle rows before their deferred visibility events are delivered.
    for delta in [880., -880.] {
        for _ in 0..8 {
            app.scroll("diff-list", delta);
        }
    }
    app.frames(3);
    for delta in [100_000., -100_000.] {
        app.scroll("diff-list", delta);
        app.frames(6);
        let name = app.text("diff-sticky");
        assert_eq!(name == "f00.rs", delta < 0., "{name}");
        let item = format!(r#"role:treeitem "{name}""#);
        assert!(app.find(&item).is_some());
        if delta > 0. {
            app.fill("filter", "no-such-file");
            app.frames(3);
            assert!(app.find(&item).is_none());
            assert_eq!(app.text("diff-sticky"), name);
            app.fill("filter", "");
            app.frames(5);
        }
        let row = app.find(&item).expect("current file mounted in tree");
        let bounds = app.ui.scene.borrow().hit_bounds(row);
        assert!(bounds.y >= bottom_edge(app.bounds("filter")));
        assert!(bottom_edge(bounds) <= app.bounds("tree-footer").y);
        assert_eq!(app.ui.input.focused(), Some(filter));
        let state = desktop.state.borrow();
        assert_eq!(
            state.open.as_ref().expect("workspace").selected,
            [0, 1].into()
        );
    }
    app.keys("ArrowDown");
    app.frames(4);
    let focused = app.find(r#"role:treeitem "f00.rs""#).expect("first row");
    assert_eq!(app.ui.input.focused(), Some(focused));
    app.scroll("diff-list", 100_000.);
    app.frames(6);
    assert_eq!(app.ui.input.focused(), Some(focused));
    let name = app.text("diff-sticky");
    assert_ne!(name, "f00.rs");
    app.click("filter");
    app.frames(5);
    assert!(app.find(&format!(r#"role:treeitem "{name}""#)).is_some());
    assert_eq!(app.error(), None);
}

#[test]
fn a_solid_control_fades_into_its_hover_wash_without_a_flash() {
    let (_desktop, mut app) = mount_shell_at(&harness(), Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-range")));
    let fill = |app: &mut TestApp, id: &str| quad_style(app, id).expect("a filled box").fill;
    let idle = fill(&mut app, "workspace-range");
    assert_eq!(idle.3, 255, "the control's own fill is solid");
    let backdrop = fill(&mut app, "reviu");
    assert_eq!(backdrop.3, 255, "the shell's backdrop is solid");
    // What shows: a frame's fill over the shell behind the control.
    let shown = |c: zgx::scene::Color| {
        let a = f32::from(c.3) / 255.;
        f32::from(c.0) * a + f32::from(backdrop.0) * (1. - a)
    };
    app.hover("workspace-range");
    // The pointer's frame first, then each display frame.
    let mut frames = vec![fill(&mut app, "workspace-range")];
    for _ in 0..16 {
        app.frame();
        frames.push(fill(&mut app, "workspace-range"));
    }
    let hot = *frames.last().expect("frames");
    assert_eq!(frames[frames.len() - 2], hot, "the fade settles");
    assert!(hot.3 < 255, "the hover is a translucent wash");
    let (from, to) = (shown(idle), shown(hot));
    let (low, high) = (from.min(to), from.max(to));
    assert!(high - low > 4., "the hover shows: {from} to {to}");
    for frame in &frames {
        let red = shown(*frame);
        assert!(
            red >= low - 1. && red <= high + 1.,
            "a frame showed {red} outside {from} to {to}: {frames:?}"
        );
    }
    assert!(
        frames
            .iter()
            .any(|frame| (shown(*frame) - low).min(high - shown(*frame)) > 1.),
        "the hover snapped instead of fading: {frames:?}"
    );
    assert_ne!(frames[0], idle, "the pointer's frame showed no hover");
    // The largest move a frame makes as it fades in, from the idle fill on.
    let step = std::iter::once(idle)
        .chain(frames.iter().copied())
        .collect::<Vec<_>>()
        .windows(2)
        .map(|pair| (shown(pair[1]) - shown(pair[0])).abs())
        .fold(0., f32::max);
    // Left halfway and entered again halfway back: each reversal goes on from
    // where the fill is, with no jump.
    app.hover("workspace-title");
    app.frames(16);
    assert_eq!(
        fill(&mut app, "workspace-range"),
        idle,
        "the fade out settles"
    );
    app.hover("workspace-range");
    let mut path = vec![fill(&mut app, "workspace-range")];
    for (target, frames) in [("workspace-title", 3), ("workspace-range", 1)] {
        for _ in 0..frames {
            app.frame();
            path.push(fill(&mut app, "workspace-range"));
        }
        app.hover(target);
        path.push(fill(&mut app, "workspace-range"));
    }
    for _ in 0..16 {
        app.frame();
        path.push(fill(&mut app, "workspace-range"));
    }
    assert_eq!(*path.last().expect("path"), hot, "the fade in settles");
    for pair in path.windows(2) {
        let moved = (shown(pair[1]) - shown(pair[0])).abs();
        assert!(moved <= step + 1., "the fill jumped {moved}: {path:?}");
    }
    // A reversal turns where the fill is: its own frame moves nothing.
    for at in [4, 6] {
        assert_eq!(path[at], path[at - 1], "reversal {at} jumped: {path:?}");
    }
    assert_eq!(app.error(), None);
}

#[test]
fn review_progress_animates_from_its_current_width_and_respects_reduced_motion() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(tall_diff("a", 4)));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1100., 720.)));
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tree-progress-track")));
    let track = app.bounds("tree-progress-track").width;
    let width = |app: &mut TestApp| app.bounds("tree-progress-fill").width;
    assert_eq!(width(&mut app), 0.);

    desktop.apply(Msg::ToggleSeen(0));
    app.frames(3);
    let rising = width(&mut app);
    assert!(
        rising > 0. && rising < track / 4.,
        "width was {rising} of {track}"
    );
    assert!(app.find(r#""1/4 vistos""#).is_some());

    desktop.apply(Msg::ToggleSeen(0));
    assert!((width(&mut app) - rising).abs() < 0.5);
    app.frames(3);
    let falling = width(&mut app);
    assert!(
        falling > 0. && falling < rising,
        "reversal: {rising} → {falling}"
    );
    app.frames(10);
    assert_eq!(width(&mut app), 0.);

    desktop.apply(Msg::ToggleSeen(1));
    app.frames(3);
    assert!(width(&mut app) < track / 4.);
    app.ui
        .theme()
        .set_system_preferences(zgx::theme::SystemPreferences {
            reduced_motion: true,
            ..Default::default()
        });
    app.frame();
    assert!((width(&mut app) - track / 4.).abs() < 0.5);
    desktop.apply(Msg::ToggleSeen(2));
    app.frames(2);
    assert!((width(&mut app) - track / 2.).abs() < 0.5);
    assert_eq!(app.error(), None);
}

#[test]
fn tree_progress_animates_from_its_last_shown_width_when_batch_controls_leave() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(tall_diff("a", 4)));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1100., 720.)));
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("tree-progress-track")));
    let track = app.bounds("tree-progress-track").width;
    let width = |app: &mut TestApp| app.bounds("tree-progress-fill").width;
    assert_eq!(width(&mut app), 0.);

    desktop.apply(Msg::ClickFile {
        file: 0,
        shift: false,
        toggle: false,
    });
    desktop.apply(Msg::ClickFile {
        file: 1,
        shift: true,
        toggle: false,
    });
    app.frames(2);
    assert!(!app.shown("tree-progress-track"));
    assert!(app.shown("tree-footer"));
    desktop.apply(Msg::MarkSelectedSeen);
    app.frames(2);
    assert_eq!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("open workspace")
            .selected
            .len(),
        2
    );
    assert!(!app.shown("tree-progress-track"));

    desktop.apply(Msg::ClickFile {
        file: 0,
        shift: false,
        toggle: false,
    });
    app.frames(1);
    assert!(app.shown("tree-progress-track"));
    let first = width(&mut app);
    assert!(
        first < track / 2. - 0.5,
        "the bar reappeared at {first} of {track}, not its last shown width"
    );
    app.frames(3);
    let rising = width(&mut app);
    assert!(
        rising > first && rising < track / 2.,
        "the bar did not ease from {first} toward {}: got {rising}",
        track / 2.
    );
    app.frames(12);
    assert!((width(&mut app) - track / 2.).abs() < 0.5);

    app.ui
        .theme()
        .set_system_preferences(zgx::theme::SystemPreferences {
            reduced_motion: true,
            ..Default::default()
        });
    app.frame();
    desktop.apply(Msg::ClickFile {
        file: 2,
        shift: false,
        toggle: false,
    });
    desktop.apply(Msg::ClickFile {
        file: 3,
        shift: true,
        toggle: false,
    });
    app.frames(2);
    assert!(!app.shown("tree-progress-track"));
    desktop.apply(Msg::MarkSelectedSeen);
    app.frames(2);
    assert_eq!(
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("open workspace")
            .selected
            .len(),
        2
    );
    desktop.apply(Msg::ClickFile {
        file: 2,
        shift: false,
        toggle: false,
    });
    app.frames(2);
    assert!(app.shown("tree-progress-track"));
    assert!((width(&mut app) - track).abs() < 0.5);
    assert_eq!(app.error(), None);
}

#[test]
fn large_scroll_steps_return_to_the_first_unmeasured_wrapped_line() {
    check_scroll_round_trip(0);
    check_scroll_round_trip(41);
}

fn check_scroll_round_trip(short_lines: usize) {
    let mut fixture = harness();
    let mut diff = tall_diff("a", 1);
    let mut patch = String::from(
        "diff --git a/a.rs b/a.rs\nnew file mode 100644\n--- /dev/null\n+++ b/a.rs\n@@ -0,0 +1,1000 @@\n",
    );
    for i in 0..1000 {
        if i < short_lines {
            patch.push_str("+x\n");
            continue;
        }
        patch.push_str(&format!("+pub fn item_{i}(x: u32) -> u32 {{ x + {i} }}\n"));
    }
    diff.files = parse_git_patch(&patch).expect("wrapped lines");
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (_, mut app) = mount_shell_at(&fixture, Some((760., 500.)));
    // A cold flick can arrive before the host has any spare time to measure ahead.
    app.ui.host_spare_time();
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    let first = "line-gutter-new-3";
    assert!(app.wait_until(|app| app.shown(first)));
    for layout in ["view-unified", "view-split"] {
        app.click(layout);
        app.frames(5);
        let start = app.bounds(first);
        assert_eq!(start.height > 19., short_lines == 0, "{layout}: {start:?}");
        for delta in [880., -880.] {
            for _ in 0..12 {
                app.scroll("diff-list", delta);
                app.frames(2);
            }
            if delta > 0. {
                assert!(app.find(first).is_none());
                // Let the host catch up only at the turnaround.
                app.spend_spare_time();
            }
        }
        assert_eq!(app.bounds(first).y, start.y, "{layout}");
    }
    assert_eq!(app.error(), None);
}

#[test]
fn filter_edits_keep_the_diff_and_workspace_switch_restores_scroll_with_filter_focus() {
    let mut harness = harness();
    let a_diff = tall_diff("a", 40);
    let b_diff = tall_diff("b", 40);
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |ws, _| {
        Ok(if ws.name == "a" {
            a_diff.clone()
        } else {
            b_diff.clone()
        })
    });
    let (desktop, mut app) = mount_real_shell_with_desktop(&harness);
    app.ui.scene.borrow_mut().resize(1000., 360.);
    app.frames(2);
    assert!(app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()));

    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"#diff-list >> "a0""#).is_some()
    }));
    app.click("workspace-default");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"#diff-list >> "b0""#).is_some()
    }));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"#diff-list >> "a0""#).is_some()
    }));

    let filter = app.find("filter").expect("filter");
    let idle = quad_style(&mut app, "filter").expect("filter divider");
    app.click("filter");
    assert_eq!(app.ui.input.focused(), Some(filter));
    let focused = quad_style(&mut app, "filter").expect("focused filter divider");
    assert_eq!(focused.fill.3, 0, "focus added a background");
    assert_eq!(focused.border_sides(), idle.border_sides());
    assert_eq!(focused.border_color, idle.border_color);
    let list = app.find("diff-list").expect("diff list");

    app.fill("filter", "f1");
    assert!(app.wait_until(|app| {
        app.find(r#"role:treeitem "f01.rs""#).is_some()
            && app.find(r#"role:treeitem "f00.rs""#).is_none()
    }));
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "filter edit remounted the diff list"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(filter),
        "filter edit moved focus out of the filter"
    );
    app.fill("filter", "");
    assert!(app.wait_until(|app| app.find(r#"role:treeitem "f00.rs""#).is_some()));
    assert_eq!(
        app.find("diff-list"),
        Some(list),
        "clearing the filter remounted the diff list"
    );
    assert_eq!(
        app.ui.input.focused(),
        Some(filter),
        "clearing the filter moved focus out of the filter"
    );

    app.scroll("diff-list", 560.);
    app.frames(3);
    let marker = r#"#diff-list >> "a7""#;
    let before = app.bounds(marker);
    assert!(before.y >= bottom_edge(app.bounds("diff-sticky")));
    assert!(bottom_edge(before) <= bottom_edge(app.bounds("diff-list")));
    assert_eq!(
        app.ui.input.focused(),
        Some(filter),
        "scrolling moved focus out of the filter"
    );

    desktop.apply(Msg::OpenWorkspace("default".to_string()));
    app.frames(3);
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.text("workspace-title") == "default"
            && app.find(r#"#diff-list >> "b0""#).is_some()
    }));
    assert_eq!(
        app.ui.input.focused(),
        Some(filter),
        "workspace switch moved focus out of the filter"
    );

    desktop.apply(Msg::OpenWorkspace("a".to_string()));
    app.frames(3);
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.text("workspace-title") == "a"
            && app.find(r#"#diff-list >> "a7""#).is_some()
    }));
    assert_eq!(
        app.ui.input.focused(),
        Some(filter),
        "returning moved focus out of the filter"
    );
    assert_eq!(app.bounds(marker).y, before.y);
    assert_eq!(app.error(), None);
}

#[test]
fn late_context_above_the_viewport_preserves_the_exact_reading_position() {
    for layout in ["view-unified", "view-split"] {
        let mut harness = harness();
        let mut diff = tall_diff("a", 40);
        let patch =
            "diff --git a/f00.rs b/f00.rs\n--- a/f00.rs\n+++ b/f00.rs\n@@ -81 +81 @@\n-old\n+a0\n";
        diff.files[0] = parse_git_patch(patch).expect("first file").remove(0);
        diff.files[8].hunks[0].lines[0].text = "a very long identifier ".repeat(70).into();
        let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
        vcs.diff = Box::new(move |_, _| Ok(diff.clone()));
        vcs.base_file = Some("before\n".repeat(80) + "old\n");
        let (desktop, mut app) = mount_real_shell_with_desktop(&harness);
        app.ui.scene.borrow_mut().resize(1000., 360.);
        assert!(app.wait_until(|app| app.find("workspace-a").is_some()));
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("expand-context-2")));
        app.click(layout);
        app.frames(3);
        let click = desktop.state.borrow().fold_at(1).expect("first fold");
        let load = super::update(&mut desktop.state.borrow_mut(), Msg::ExpandContext(click))
            .pop()
            .expect("pending read");
        let row = if layout == "view-unified" { 28 } else { 27 };
        let anchor = format!("line-gutter-new-{row}");
        app.scroll("diff-list", 460.);
        app.frames(3);
        let viewport = app.bounds("diff-list");
        let offset = app.bounds(&anchor).y - viewport.y + 67.;
        app.scroll("diff-list", offset);
        app.frames(3);
        let before = app.bounds(&anchor);
        assert!(before.y < viewport.y - 19. && bottom_edge(before) > viewport.y);
        let reply = super::run_effect(&desktop.ports.borrow(), load);
        desktop.apply(reply);
        let restored = format!("line-gutter-new-{}", row + 80);
        for _ in 0..6 {
            app.frame();
            assert_eq!(app.bounds(&restored).y, before.y, "{layout}");
        }
        app.click("tab-guide");
        app.frames(3);
        app.click("tab-code");
        app.frames(3);
        assert_eq!(app.bounds(&restored).y, before.y, "{layout}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn returning_from_guide_preserves_a_wrapped_final_line_after_resize() {
    let mut harness = harness();
    let mut diff = tall_diff("a", 5);
    for file in &mut diff.files[2..] {
        file.hunks[0].lines[0].text = "a very long identifier ".repeat(70).into();
    }
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1180., 440.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.click(r#"role:treeitem "f04.rs""#);
    app.frames(4);
    let anchor = "line-gutter-new-15";
    let offset = app.bounds(anchor).y - app.bounds("diff-list").y + 67.;
    app.scroll("diff-list", offset);
    app.frames(3);
    app.ui.scene.borrow_mut().resize(980., 440.);
    app.frames(4);
    app.scroll("diff-list", 17.);
    app.frames(3);
    let before = app.bounds(anchor);
    let top = app.bounds("diff-list").y;
    assert!(before.y < top - 19. && bottom_edge(before) > top);
    app.click("tab-guide");
    app.frames(3);
    app.click("tab-code");
    app.frames(4);
    assert_eq!(app.bounds(anchor).y, before.y);
    assert_eq!(app.error(), None);
}

#[test]
fn expanding_a_visible_gap_keeps_the_preceding_lines_in_place() {
    let mut harness = harness();
    let mut diff = tall_diff("a", 40);
    let patch =
        "diff --git a/f08.rs b/f08.rs\n--- a/f08.rs\n+++ b/f08.rs\n@@ -81 +81 @@\n-old\n+a8\n";
    diff.files[8] = parse_git_patch(patch).expect("patch").remove(0);
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.diff = Box::new(move |_, _| Ok(diff.clone()));
    vcs.base_file = Some("before\n".repeat(80) + "old\n");
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1000., 360.);
    assert!(app.wait_until(|app| app.find("workspace-a").is_some()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    app.scroll("diff-list", 475.);
    app.frames(3);
    let expand = "expand-context-26";
    let viewport = app.bounds("diff-list");
    let offset = app.bounds(expand).y - viewport.y - 143.;
    app.scroll("diff-list", offset);
    app.frames(3);
    let marker = r#"#diff-list >> "a7""#;
    let before = app.bounds(marker);
    assert!(before.y > bottom_edge(app.bounds("diff-sticky")));
    app.click(expand);
    assert!(app.wait_until(|app| {
        assert_eq!(app.bounds(marker), before);
        app.find(expand).is_none() && app.find("line-gutter-new-27").is_some()
    }));
    app.frames(3);
    assert_eq!(app.bounds(marker), before);
    assert_eq!(app.error(), None);
}

/// Click and stop at the first frame a window would paint. `TestApp` reads run
/// the timers that layout makes due, which hides what that frame showed.
fn click_to_first_paint(app: &mut TestApp, target: &str) {
    let bounds = app.bounds(target);
    let (x, y) = (bounds.x + bounds.width / 2., bounds.y + bounds.height / 2.);
    let button = zgx::input::PointerButton::Primary;
    app.ui
        .dispatch(zgx::input::InputEvent::PointerMove { x, y });
    app.ui
        .dispatch(zgx::input::InputEvent::PointerDown { x, y, button });
    app.ui
        .dispatch(zgx::input::InputEvent::PointerUp { x, y, button });
    app.settle();
    app.ui.prepare_frame();
}

fn painted_texts(app: &TestApp, root: &str) -> Vec<String> {
    let scene = app.ui.scene.borrow();
    let mut nodes = vec![app.handle.find(root).expect("painted root")];
    let mut texts = Vec::new();
    while let Some(node) = nodes.pop() {
        match scene.kind(node) {
            NodeKind::Text { text, .. } => texts.push(text.to_string()),
            NodeKind::RichText { text } => texts.push(text.text().to_string()),
            _ => {}
        }
        nodes.extend(scene.children(node).iter().rev());
    }
    texts
}

/// Every text of the diff and its pinned header, where the window shows it.
fn painted_diff(app: &TestApp) -> Vec<(String, i32)> {
    let scene = app.ui.scene.borrow();
    let list = app.handle.find("diff-list").expect("diff list");
    let view = scene.bounds(list);
    let mut nodes = vec![list, app.handle.find("diff-sticky").expect("pinned header")];
    let mut texts = Vec::new();
    while let Some(node) = nodes.pop() {
        let text = match scene.kind(node) {
            NodeKind::Text { text, .. } => text.to_string(),
            NodeKind::RichText { text } => text.text().to_string(),
            _ => String::new(),
        };
        let bounds = scene.hit_bounds(node);
        if !text.is_empty() && bottom_edge(bounds) > view.y && bounds.y < bottom_edge(view) {
            texts.push((text.chars().take(24).collect(), bounds.y.round() as i32));
        }
        nodes.extend(scene.children(node));
    }
    texts.sort();
    texts
}

/// The app showing the task of `patch` in a short window.
fn reading_patch(patch: &str) -> (Harness, Rc<Desktop>, TestApp) {
    reading_patch_with(patch, harness())
}

fn reading_patch_with(patch: &str, mut fixture: Harness) -> (Harness, Rc<Desktop>, TestApp) {
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("fixture patch parses"),
    };
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    (fixture, desktop, app)
}

/// The app showing files of `lines` lines each, with `file` at the top and
/// `scroll` points scrolled into it.
fn reading_files(lines: &[usize], file: usize, scroll: f32) -> (Harness, Rc<Desktop>, TestApp) {
    let mut patch = String::new();
    for (index, lines) in lines.iter().enumerate() {
        let path = format!("f{index:02}.rs");
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n"
        ));
        for line in 1..=*lines {
            patch.push_str(&format!("+f{index:02}-line{line}\n"));
        }
    }
    let (fixture, desktop, mut app) = reading_patch(&patch);
    desktop.apply(Msg::ClickFile {
        file,
        shift: false,
        toggle: false,
    });
    app.frames(5);
    app.scroll("diff-list", scroll);
    app.frames(4);
    (fixture, desktop, app)
}

#[test]
fn a_visible_file_body_folds_away_without_moving_the_pinned_header() {
    let (_fixture, _desktop, mut app) = reading_files(&[20; 12], 5, 90.);
    let name = r#"#diff-sticky >> "f05.rs""#;
    let header = app.bounds(name);
    let fold = "diff-collapsing-body";
    click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    assert_eq!(app.error(), None);
    let overlay = app.handle.find(fold).expect("the outgoing diff body");
    assert!(
        painted_texts(&app, fold)
            .iter()
            .any(|text| text.starts_with("f05-line"))
    );
    assert!(
        !painted_diff(&app)
            .iter()
            .any(|(text, _)| text.starts_with("f05-line"))
    );
    let body = |app: &TestApp| {
        let scene = app.ui.scene.borrow();
        scene.hit_bounds(scene.children(overlay)[0])
    };
    let next = |app: &TestApp| {
        painted_diff(app)
            .into_iter()
            .find(|(text, _)| text == "f06.rs")
            .map(|(_, y)| y)
    };
    let sticky = app.bounds("diff-sticky");
    let pinned = bottom_edge(sticky);
    // Where a header's name sits inside its row.
    let inset = header.y - sticky.y;
    let start = body(&app);
    assert_eq!(start.y, pinned, "the body starts under its header");
    app.frames(3);
    let shrinking = body(&app);
    assert!(
        shrinking.height < start.height,
        "the fold should shrink towards its header"
    );
    assert_eq!(shrinking.y, start.y, "the body stays under its header");
    let riding = next(&app).expect("the next file rises into view");
    assert!(
        (riding - (bottom_edge(shrinking) + inset).round() as i32).abs() <= 1,
        "the next file rides the body's bottom edge: {riding} vs {shrinking:?}"
    );
    assert_eq!(app.bounds(name), header);
    assert!(app.wait_until(|app| app.find(fold).is_none()));
    assert_eq!(
        next(&app),
        Some((pinned + inset).round() as i32),
        "the next file settles under the collapsed header"
    );

    let (_fixture, _desktop, mut app) = reading_files(&[20; 12], 5, 90.);
    click_to_first_paint(
        &mut app,
        r#"#diff-sticky >> role:button "Colapsar archivo""#,
    );
    assert!(
        app.handle.find(fold).is_some(),
        "manual collapse also folds"
    );
    app.ui
        .theme()
        .set_system_preferences(zgx::theme::SystemPreferences {
            reduced_motion: true,
            ..Default::default()
        });
    app.frames(1);
    assert!(
        app.find(fold).is_none(),
        "reduced motion stops an active fold"
    );
    let (_fixture, _desktop, mut app) = reading_files(&[20; 12], 5, 90.);
    app.ui
        .theme()
        .set_system_preferences(zgx::theme::SystemPreferences {
            reduced_motion: true,
            ..Default::default()
        });
    click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    assert!(app.find(fold).is_none(), "reduced motion skips new folds");
    assert_eq!(app.error(), None);
}

#[test]
fn the_copy_of_a_header_that_slides_down_shows_it_as_it_last_drew() {
    // Every text under the opening body, and the ids of its nodes.
    let opening = |app: &TestApp| {
        let scene = app.ui.scene.borrow();
        let mut texts = Vec::new();
        let mut nodes = app
            .handle
            .find("diff-opening-body")
            .into_iter()
            .collect::<Vec<_>>();
        while let Some(node) = nodes.pop() {
            if let NodeKind::Text { text, .. } = scene.kind(node) {
                texts.push(text.to_string());
            }
            nodes.extend(scene.children(node));
        }
        texts
    };
    for (case, show) in [("shown since it mounted", true), ("still held", false)] {
        // Only f06 is above the limit.
        let mut lines = [1; 12];
        lines[6] = 3;
        let (_fixture, desktop, mut app) = reading_files(&lines, 5, 0.);
        desktop.apply(Msg::SetLargeDiffLines(2));
        app.settle();
        assert!(app.wait_until(|app| app.shown("show-large-6")), "{case}");
        if show {
            desktop.apply(Msg::ShowLargeFile(6));
            app.settle();
            assert!(
                app.wait_until(|app| app.find("show-large-6").is_none()),
                "{case}"
            );
        }
        desktop.apply(Msg::ToggleCollapsed(5));
        app.settle();
        assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
        app.frames(2);
        desktop.apply(Msg::ToggleCollapsed(5));
        app.settle();
        app.frames(2);
        let texts = opening(&app);
        assert!(
            texts.iter().any(|text| text == "f06.rs"),
            "{case}: {texts:?}"
        );
        assert_eq!(
            texts.iter().any(|text| text == "Mostrar"),
            !show,
            "{case}: {texts:?}"
        );
        // The copy draws the button's look, never a second target.
        assert!(
            app.find(r#"#diff-opening-body >> #show-large-6"#).is_none(),
            "{case}"
        );
        assert!(app.wait_until(|app| app.find("diff-opening-body").is_none()));
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_selection_in_a_background_window_keeps_the_app_colour_over_the_system_one() {
    use zgx::theme::tok;
    let harness = harness();
    let (_desktop, app) = mount_shell_at(&harness, None);
    let themes = app.ui.theme();
    // What macOS gives the inactive selection: a near-opaque grey that would
    // wash out the code under it.
    let system = zgx::scene::Color(200, 200, 200, 230);
    themes.set_system_tokens([(tok::SELECTION_INACTIVE.0, system.into())]);
    for name in ["reviu-dark", "reviu-light"] {
        themes.set(name).expect("reviu theme");
        let active = themes.root().color(tok::SELECTION);
        let inactive = themes.root().color(tok::SELECTION_INACTIVE);
        assert_ne!(inactive, system, "{name}");
        // The same hue, quieter than the focused selection.
        assert_eq!(
            (inactive.0, inactive.1, inactive.2),
            (active.0, active.1, active.2),
            "{name}"
        );
        assert!(inactive.3 < active.3, "{name}: {inactive:?} {active:?}");
    }
}

#[test]
fn an_opening_file_pushes_the_files_below_down_as_it_shows() {
    for (case, lines) in [("short", [3; 12]), ("taller than the window", [40; 12])] {
        let (_fixture, desktop, mut app) = reading_files(&lines, 5, 0.);
        desktop.apply(Msg::ToggleCollapsed(5));
        app.settle();
        assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
        app.frames(2);
        // Where the next file's name shows, in the list or sliding down.
        let next = |app: &TestApp, root: &str| {
            let scene = app.ui.scene.borrow();
            let mut nodes = vec![app.handle.find(root)?];
            while let Some(node) = nodes.pop() {
                if matches!(scene.kind(node), NodeKind::Text { text, .. } if &**text == "f06.rs") {
                    return Some(scene.hit_bounds(node).y.round() as i32);
                }
                nodes.extend(scene.children(node));
            }
            None
        };
        let closed = next(&app, "diff-list").expect("the next file under the closed one");
        desktop.apply(Msg::ToggleCollapsed(5));
        app.settle();
        app.ui.prepare_frame();
        assert_eq!(
            next(&app, "diff-opening-body"),
            Some(closed),
            "{case}: the next file starts where it was"
        );
        app.frames(4);
        let opening = next(&app, "diff-opening-body").expect("the next file sliding down");
        assert!(
            opening > closed,
            "{case}: the body pushes the next file down"
        );
        assert!(app.wait_until(|app| app.find("diff-opening-body").is_none()));
        app.frames(2);
        match next(&app, "diff-list") {
            Some(open) => assert!(open > opening, "{case}: {closed} -> {opening} -> {open}"),
            None => assert_eq!(case, "taller than the window"),
        }
        assert_eq!(app.error(), None);
    }
}

/// New test files, each with `tests` tests of `lines` lines.
fn reading_tests(files: usize, tests: usize, lines: usize) -> (Harness, Rc<Desktop>, TestApp) {
    let mut patch = String::new();
    for file in 0..files {
        let path = format!("t{file}.test.ts");
        let total = tests * lines;
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{total} @@\n"
        ));
        for test in 0..tests {
            patch.push_str(&format!("+it('case {file}-{test:02}', () => {{\n"));
            for line in 2..lines {
                patch.push_str(&format!("+  body{file}{test}line{line}()\n"));
            }
            patch.push_str("+})\n");
        }
    }
    let (fixture, desktop, mut app) = reading_patch(&patch);
    assert!(app.wait_until(|app| app.shown(r#"role:button "case 0-00""#)));
    app.frames(4);
    (fixture, desktop, app)
}

/// Where `text` shows inside `root`, if the window paints it there.
fn painted_at(app: &TestApp, root: &str, text: &str) -> Option<i32> {
    let scene = app.ui.scene.borrow();
    let area = app.handle.find(root)?;
    let mut nodes = vec![area];
    while let Some(node) = nodes.pop() {
        if matches!(scene.kind(node), NodeKind::Text { text: shown, .. } if &**shown == text) {
            let y = scene.hit_bounds(node).y;
            return (y < bottom_edge(scene.bounds(area))).then_some(y.round() as i32);
        }
        nodes.extend(scene.children(node));
    }
    None
}

#[test]
fn a_test_opens_and_folds_with_the_motion_of_a_file() {
    let (opening, folding) = ("diff-opening-body", "diff-collapsing-body");
    for (case, lines) in [("short", 4), ("taller than the window", 40)] {
        let (_fixture, _desktop, mut app) = reading_tests(1, 4, lines);
        let row = r#"role:button "case 0-01""#;
        let next = "case 0-02";
        let own = app.bounds(row);
        let closed = painted_at(&app, "diff-list", next).expect("the next test");

        click_to_first_paint(&mut app, row);
        assert_eq!(app.error(), None, "{case}");
        assert_eq!(
            painted_at(&app, opening, next),
            Some(closed),
            "{case}: the next test starts where it was"
        );
        assert_eq!(
            painted_at(&app, opening, "case 0-01"),
            None,
            "{case}: the opened test stays in the list"
        );
        app.frames(4);
        let moving = painted_at(&app, opening, next).expect("the next test sliding down");
        assert!(
            moving > closed,
            "{case}: the body pushes the next test down"
        );
        assert!(app.wait_until(|app| app.find(opening).is_none()));
        app.frames(2);
        assert_eq!(app.bounds(row), own, "{case}: the opened test stays put");
        let open = painted_at(&app, "diff-list", next);
        match open {
            Some(open) => assert!(open > moving, "{case}: {closed} -> {moving} -> {open}"),
            None => assert_eq!(case, "taller than the window"),
        }

        click_to_first_paint(&mut app, row);
        let bodies = painted_texts(&app, folding);
        assert!(
            bodies.iter().any(|text| text.contains("body01line2")),
            "{case}: {bodies:?}"
        );
        assert!(
            !bodies.iter().any(|text| text.starts_with("case 0-")),
            "{case}: only its own body folds: {bodies:?}"
        );
        if let Some(open) = open {
            assert_eq!(painted_at(&app, "diff-list", next), Some(open), "{case}");
        }
        app.frames(4);
        let rising = painted_at(&app, "diff-list", next).expect("the next test rising");
        assert!(rising > closed, "{case}: the next test rides the body up");
        assert!(app.wait_until(|app| app.find(folding).is_none()));
        assert_eq!(painted_at(&app, "diff-list", next), Some(closed), "{case}");
        assert_eq!(app.bounds(row), own, "{case}");

        app.ui
            .theme()
            .set_system_preferences(zgx::theme::SystemPreferences {
                reduced_motion: true,
                ..Default::default()
            });
        app.frames(1);
        for motion in [opening, folding] {
            click_to_first_paint(&mut app, row);
            assert!(app.find(motion).is_none(), "{case}: reduced motion");
        }
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_test_folds_its_own_body_while_another_changes_beside_it() {
    let (_fixture, desktop, mut app) = reading_tests(1, 4, 4);
    // Rows 0 and 1 are the file and the sort header; the tests follow.
    desktop.apply(Msg::ToggleTest(2));
    app.settle();
    assert!(app.wait_until(|app| app.handle.find("diff-opening-body").is_none()));
    app.frames(2);
    // One closes and another opens at once: the file keeps its row count.
    reviu_core::app::state::update(&mut desktop.state.borrow_mut(), Msg::ToggleTest(2));
    desktop.apply(Msg::ToggleTest(4));
    app.settle();
    app.ui.prepare_frame();
    let bodies = painted_texts(&app, "diff-collapsing-body");
    assert!(
        bodies.iter().any(|text| text.contains("body00line2")),
        "{bodies:?}"
    );
    assert!(
        !bodies.iter().any(|text| text.contains("body02")),
        "{bodies:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn folding_the_last_test_slides_every_row_down_from_where_it_was() {
    // The end of the diff comes into view: the list scrolls back, and another
    // file's header may end up pinned.
    for (case, files, tests) in [("same file pinned", 1, 14), ("another file pinned", 6, 2)] {
        let (_fixture, _desktop, mut app) = reading_tests(files, tests, 14);
        let name = format!("case {}-{:02}", files - 1, tests - 1);
        let row = format!(r#"role:button "{name}""#);
        app.scroll("diff-list", 5000.);
        app.frames(4);
        app.click(&row);
        assert!(app.wait_until(|app| app.find("diff-opening-body").is_none()));
        app.scroll("diff-list", 5000.);
        app.frames(4);
        let pinned = app.text("diff-sticky");
        let header = painted_at(&app, "diff-sticky", &pinned).expect("the pinned file");
        let before = painted_at(&app, "diff-list", &name).expect("the open test");

        click_to_first_paint(&mut app, &row);
        assert!(app.handle.find("diff-collapsing-body").is_some(), "{case}");
        // The pinned header, or the file's own row standing in its place.
        let shown_header = |app: &TestApp| {
            let scene = app.ui.scene.borrow();
            let sticky = app.handle.find("diff-sticky").expect("pinned header");
            let covered = scene.effects(sticky).opacity > 0.;
            drop(scene);
            painted_at(
                app,
                if covered { "diff-sticky" } else { "diff-list" },
                &pinned,
            )
        };
        assert_eq!(
            shown_header(&app),
            Some(header),
            "{case}: the header jumped"
        );
        assert_eq!(
            painted_at(&app, "diff-list", &name),
            Some(before),
            "{case}: the test jumped"
        );
        app.frames(4);
        let moving = painted_at(&app, "diff-list", &name).expect("the folding test");
        assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
        let settled = painted_at(&app, "diff-list", &name).expect("the closed test");
        assert!(
            before < moving && moving < settled,
            "{case}: {before} -> {moving} -> {settled}"
        );
        assert_eq!(app.text("diff-sticky") == pinned, files == 1, "{case}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn a_folding_test_file_keeps_its_test_rows_in_view() {
    let (_fixture, _desktop, mut app) = reading_tests(1, 4, 4);
    click_to_first_paint(
        &mut app,
        r#"#diff-sticky >> role:button "Colapsar archivo""#,
    );
    let bodies = painted_texts(&app, "diff-collapsing-body");
    assert!(bodies.iter().any(|text| text == "case 0-03"), "{bodies:?}");
    // The copies are pictures of the rows: Tab must not land on one.
    let copies = app.handle.find("diff-collapsing-body").expect("a fold");
    let semantics = app.ui.semantics.borrow();
    let scene = app.ui.scene.borrow();
    let mut nodes = vec![copies];
    while let Some(node) = nodes.pop() {
        assert!(
            !semantics
                .get(node)
                .is_some_and(|semantic| semantic.role == zgx::semantics::Role::Button),
            "a copy kept a button"
        );
        nodes.extend(scene.children(node));
    }
    drop((scene, semantics));
    assert_eq!(app.error(), None);
}

#[test]
fn a_scroll_during_a_fold_carries_the_outgoing_body_with_the_list() {
    // macOS coasts a trackpad scroll on for up to two seconds after the
    // fingers lift, so the click that folds a file often lands in one.
    let (_fixture, _desktop, mut app) = reading_files(&[20; 12], 5, 90.);
    click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    let overlay = app.handle.find("diff-collapsing-body").expect("a fold");
    let body = |app: &TestApp| {
        let scene = app.ui.scene.borrow();
        scene.hit_bounds(scene.children(overlay)[0])
    };
    let before = body(&app);
    app.scroll("diff-list", 20.);
    app.ui.prepare_frame();
    assert_eq!(
        app.handle.find("diff-collapsing-body"),
        Some(overlay),
        "a scroll keeps the fold going"
    );
    let after = body(&app);
    assert!(
        (after.y - (before.y - 20.)).abs() < 0.5,
        "the body scrolls with the list: {before:?} -> {after:?}"
    );
    assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
    assert_eq!(app.error(), None);
}

#[test]
fn clicking_outgoing_code_does_not_mark_the_rising_header_seen() {
    let (_fixture, desktop, mut app) = reading_files(&[20; 12], 5, 90.);
    let checkbox = app.bounds(r#"#diff-sticky >> role:checkbox"#);
    let sticky = app.bounds("diff-sticky");
    click_to_first_paint(&mut app, r#"#diff-sticky >> role:checkbox"#);
    assert!(app.handle.find("diff-collapsing-body").is_some());
    // Where the next file's checkbox lands once the body is gone: the
    // outgoing body still covers it.
    let x = checkbox.x + checkbox.width / 2.;
    let y = bottom_edge(sticky) + checkbox.y - sticky.y + checkbox.height / 2.;
    let click = |app: &mut TestApp| {
        let button = zgx::input::PointerButton::Primary;
        app.ui
            .dispatch(zgx::input::InputEvent::PointerMove { x, y });
        app.ui
            .dispatch(zgx::input::InputEvent::PointerDown { x, y, button });
        app.ui
            .dispatch(zgx::input::InputEvent::PointerUp { x, y, button });
        app.settle();
    };
    let seen = || desktop.state.borrow().workspaces[0].review.seen.len();
    assert_eq!(seen(), 1);
    click(&mut app);
    assert_eq!(
        seen(),
        1,
        "a checkbox still rising must not receive the click"
    );
    assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
    click(&mut app);
    assert_eq!(seen(), 2, "the same point now hits the revealed checkbox");
}

#[test]
fn collapsing_while_a_file_jump_is_pending_does_not_animate_the_old_viewport() {
    let (_fixture, desktop, app) = reading_files(&[20; 12], 5, 90.);
    desktop.apply(Msg::ClickFile {
        file: 2,
        shift: false,
        toggle: false,
    });
    let scroll = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.scroll_to)
    };
    let pending = scroll().expect("file jump requested");
    desktop.apply(Msg::ToggleCollapsed(5));
    assert_eq!(scroll(), Some(pending));
    app.settle();
    app.ui.prepare_frame();
    assert!(app.handle.find("diff-collapsing-body").is_none());
}

#[test]
fn marking_two_visible_files_seen_folds_both_bodies() {
    let (_fixture, desktop, app) = reading_files(&[3; 12], 5, 0.);
    desktop.apply(Msg::ClickFile {
        file: 6,
        shift: true,
        toggle: false,
    });
    app.frames(1);
    desktop.apply(Msg::MarkSelectedSeen);
    app.settle();
    app.ui.prepare_frame();
    let bodies = painted_texts(&app, "diff-collapsing-body");
    for file in ["f05-line", "f06-line"] {
        assert!(
            bodies.iter().any(|text| text.starts_with(file)),
            "{file}: {bodies:?}"
        );
    }
    assert!(!bodies.iter().any(|text| text.starts_with("f07-line")));
    assert_eq!(app.error(), None);
}

#[test]
fn collapsing_the_pinned_file_starts_from_where_it_was() {
    // In the middle, with the next header pushing the pinned one, and last in
    // the list, where it can't reach the top once collapsed.
    for (case, lines, file, scroll) in [
        ("middle", [20; 12], 5, 140.),
        ("header under the pinned one", [20; 12], 5, 12.),
        ("pushed by the next header", [3; 12], 5, 78.),
        ("last file", [20; 12], 11, 60.),
    ] {
        let (_fixture, desktop, mut app) = reading_files(&lines, file, scroll);
        let name = format!("f{file:02}.rs");
        assert_eq!(app.text("diff-sticky"), name, "{case}");
        let before = painted_diff(&app);
        desktop.apply(Msg::ToggleSeen(file));
        app.settle();
        app.ui.prepare_frame();
        // Where the header's name shows, once whether pinned or in the list.
        let header = |texts: &[(String, i32)]| {
            let mut ys: Vec<i32> = texts
                .iter()
                .filter(|(text, _)| *text == name)
                .map(|(_, y)| *y)
                .collect();
            ys.dedup();
            ys
        };
        let first = painted_diff(&app);
        // The pinned one: a row behind it may snap into its place unseen.
        let pinned = *header(&before).last().expect("a pinned header");
        assert!(
            header(&first).contains(&pinned),
            "{case}: the header jumped"
        );
        app.frames(4);
        let moving = header(&painted_diff(&app));
        assert!(app.wait_until(|app| app.find("diff-collapsing-body").is_none()));
        let settled = painted_diff(&app);
        assert_ne!(before, settled, "{case}: nothing collapsed");
        if case == "last file" {
            // The end of the diff comes into view: the header slides down to
            // where the list can hold it.
            let (from, to) = (header(&first)[0], *header(&settled).last().unwrap());
            assert!(from < to, "{case}");
            assert!(
                moving.iter().any(|y| from < *y && *y < to),
                "{case}: {moving:?}"
            );
        } else {
            assert_eq!(header(&first), header(&settled), "{case}");
        }
        app.frames(6);
        assert_eq!(settled, painted_diff(&app), "{case}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn the_pinned_header_never_covers_the_next_one_in_the_frame_it_changes() {
    // Scrolled back over a file's header, the one before is pinned again,
    // pushed up by it from its first painted frame on: in small steps, and in
    // steps that bring the next header in from out of view.
    let names = ["f00.rs", "f01.rs", "f02.rs"];
    // Each file name the window paints in `root`, inside its clip, and where.
    let headers = |app: &TestApp, root: &str| {
        let scene = app.ui.scene.borrow();
        let root = app.handle.find(root).expect("painted root");
        let clip = scene.bounds(root);
        let mut nodes = vec![root];
        let mut found = Vec::new();
        while let Some(node) = nodes.pop() {
            let bounds = scene.hit_bounds(node);
            if let NodeKind::Text { text, .. } = scene.kind(node)
                && names.contains(&text.as_ref())
                && bottom_edge(bounds) > clip.y
                && bounds.y < bottom_edge(clip)
            {
                found.push((text.to_string(), bounds.y.round() as i32));
            }
            nodes.extend(scene.children(node));
        }
        found
    };
    // Last, from below the last file's header, out of view until the first
    // step brings it back 7 pt under the top.
    for (step, start) in [(6., 0.), (47., 0.), (47., 40.)] {
        let (_fixture, _desktop, mut app) = reading_files(&[3, 3, 40], 2, start);
        let sticky = app.bounds("diff-sticky");
        // How far down its row a header's name sits.
        let inset = headers(&app, "diff-sticky")[0].1 - sticky.y.round() as i32;
        let mut pinned_on_the_way_up = vec![headers(&app, "diff-sticky")[0].0.clone()];
        let steps = (240. / step) as usize + 1;
        for dy in std::iter::repeat_n(-step, steps).chain(std::iter::repeat_n(step, steps)) {
            let list = app.handle.find("diff-list").expect("diff list");
            let view = app.ui.scene.borrow().bounds(list);
            app.ui.dispatch(zgx::input::InputEvent::Scroll {
                x: view.x + view.width / 2.,
                y: view.y + view.height / 2.,
                delta_x: 0.,
                delta_y: dy,
            });
            app.settle();
            app.ui.prepare_frame();
            let pinned = headers(&app, "diff-sticky");
            assert!(pinned.len() <= 1, "step {step} from {start}: {pinned:?}");
            let name = pinned.first().map(|(name, _)| name.clone());
            // The pinned header's box, pushed or not; its name may be pushed
            // out of view while the box still shows.
            let shifted = {
                let scene = app.ui.scene.borrow();
                let overlay = app.handle.find("diff-sticky").expect("pinned header");
                scene.hit_bounds(scene.children(overlay)[0])
            };
            assert!(
                shifted.y <= sticky.y + 0.5 && bottom_edge(shifted) > sticky.y,
                "step {step} from {start}: the pinned header left its place: {shifted:?}"
            );
            let mut listed = headers(&app, "diff-list");
            listed.sort_by_key(|(_, y)| *y);
            // The file the top of the list is in: the one before the first
            // header below the top.
            if let (Some(name), Some((below, _))) = (
                name.as_ref(),
                listed
                    .iter()
                    .find(|(_, y)| (y - inset) as f32 > sticky.y + 0.5),
            ) {
                let index = names.iter().position(|n| n == below).expect("a file");
                if index > 0 {
                    assert_eq!(
                        name,
                        names[index - 1],
                        "step {step} from {start}: {listed:?}"
                    );
                }
            }
            for (other, y) in listed {
                let row = (y - inset) as f32;
                if Some(&other) != name.as_ref() && row >= sticky.y - 0.5 {
                    assert!(
                        bottom_edge(shifted) <= row + 1.,
                        "step {step} from {start}: pinned {name:?} down to {} covers {other} at {row}",
                        bottom_edge(shifted)
                    );
                }
            }
            let Some(name) = name else {
                app.frame();
                continue;
            };
            if dy < 0. && pinned_on_the_way_up.last() != Some(&name) {
                pinned_on_the_way_up.push(name);
            }
            app.frame();
        }
        // Long steps may pass a short file while its header is pushed.
        let mut expected = vec!["f02.rs", "f01.rs", "f00.rs"];
        if step > 6. {
            expected.retain(|name| pinned_on_the_way_up.iter().any(|seen| seen == name));
            assert_eq!(
                (expected.first(), expected.last()),
                (Some(&"f02.rs"), Some(&"f00.rs"))
            );
        }
        assert_eq!(pinned_on_the_way_up, expected, "step {step} from {start}");
        assert_eq!(app.error(), None);
    }
}

#[test]
fn large_change_counts_show_shortened_everywhere() {
    let (_fixture, _desktop, mut app) = reading_files(&[12_345], 0, 0.);
    let shown = |app: &mut TestApp, text: &str| app.texts().iter().filter(|t| *t == text).count();
    assert!(
        app.wait_until(|app| app.find(r#"#workspace-a >> "+12.3k""#).is_some()),
        "the sidebar row: {:?}",
        app.texts()
    );
    for surface in ["workspace-a", "changes-tree", "diff-list"] {
        assert!(
            app.find(&format!(r#"#{surface} >> "+12.3k""#)).is_some(),
            "{surface}: {:?}",
            app.texts()
        );
    }
    assert_eq!(shown(&mut app, "+12345"), 0, "{:?}", app.texts());
    assert_eq!(app.error(), None);
}

#[test]
fn marking_files_above_twice_in_a_frame_keeps_the_reader_still() {
    let (_fixture, desktop, app) = reading_files(&[20; 12], 5, 147.);
    let before = painted_diff(&app);
    for marks in [[1, 2], [2, 1]] {
        for file in marks {
            desktop.apply(Msg::ToggleSeen(file));
        }
        app.settle();
        app.ui.prepare_frame();
        assert_eq!(painted_diff(&app), before);
        app.frames(6);
        assert_eq!(painted_diff(&app), before);
    }
    assert_eq!(app.error(), None);
}

#[test]
fn a_refresh_that_wraps_the_line_above_keeps_the_pinned_header() {
    let diff = tall_diff("a", 40);
    let mut next = diff.clone();
    next.files[7].hunks[0].lines[0].text = "a very long identifier ".repeat(70).into();
    next.files[7].fingerprint = next.files[7].fingerprint.wrapping_add(1);
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    desktop.apply(Msg::ClickFile {
        file: 8,
        shift: false,
        toggle: false,
    });
    app.frames(5);
    // The line that changes sits hidden under the pinned header.
    let shown = |app: &TestApp| {
        let mut texts = painted_diff(app);
        let top = app
            .ui
            .scene
            .borrow()
            .bounds(app.handle.find("diff-sticky").unwrap())
            .y;
        texts.retain(|(_, y)| *y as f32 > top);
        texts
    };
    let before = shown(&app);
    assert_eq!(app.text("diff-sticky"), "f08.rs");
    let request = desktop.state.borrow().open.as_ref().expect("open").request;
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(next),
    });
    app.settle();
    app.ui.prepare_frame();
    assert_eq!(shown(&app), before);
    app.frames(6);
    assert_eq!(shown(&app), before);
    assert_eq!(app.error(), None);
}

#[test]
fn a_refresh_inside_a_huge_wrapped_line_keeps_the_reader_in_it() {
    let mut diff = tall_diff("a", 12);
    diff.files[5].hunks[0].lines[0].text = "a very long identifier ".repeat(600).into();
    let mut next = diff.clone();
    next.files[5].fingerprint = next.files[5].fingerprint.wrapping_add(1);
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    desktop.apply(Msg::ClickFile {
        file: 5,
        shift: false,
        toggle: false,
    });
    app.frames(5);
    app.scroll("diff-list", 1500.);
    app.frames(4);
    assert_eq!(app.text("diff-sticky"), "f05.rs");
    let before = painted_diff(&app);
    let request = desktop.state.borrow().open.as_ref().expect("open").request;
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(next),
    });
    app.settle();
    app.ui.prepare_frame();
    assert_eq!(painted_diff(&app), before);
    app.frames(6);
    assert_eq!(painted_diff(&app), before);
    assert_eq!(app.error(), None);
}

#[test]
fn toggling_a_seen_header_updates_the_diff_in_place_without_a_jump() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(tall_diff("a", 40)));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("diff-list").is_some()
            && app.find(r#"#diff-list >> "f00.rs""#).is_some()
    }));
    app.scroll("diff-list", 578.);
    app.frames(3);

    let viewport = app.bounds("diff-list");
    let sticky_bottom = bottom_edge(app.bounds("diff-sticky"));
    let mut chosen = None;
    for file in 1..40 {
        let selector = format!(r#"#diff-list >> "f{file:02}.rs""#);
        if app.find(&selector).is_some() {
            let bounds = app.bounds(&selector);
            if bounds.y >= sticky_bottom && bottom_edge(bounds) <= bottom_edge(viewport) {
                chosen = Some((file, bounds));
                break;
            }
        }
    }
    let (file, header_before) = chosen.expect("a file header in view");
    let header_selector = format!(r#"#diff-list >> "f{file:02}.rs""#);
    let above_selector = format!(r#"#diff-list >> "a{}""#, file - 1);
    let above_before = app
        .find(&above_selector)
        .map(|_| app.bounds(&above_selector));
    let top_before = app.text("diff-sticky");
    let list = app.find("diff-list").expect("diff list");
    let checkbox = format!(
        r#"#diff-list row {} >> role:checkbox "Marcar como visto""#,
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("open")
            .rows
            .row_of_file(file)
            .expect("file row")
            + 1
    );
    click_to_first_paint(&mut app, &checkbox);
    let fresh = app.find(&header_selector).expect("header after click");
    let painted = app.ui.scene.borrow().bounds(fresh);
    assert!(
        (painted.y - header_before.y).abs() < 0.01,
        "the toggled header jumped for a frame: {header_before:?} -> {painted:?}"
    );
    let path = reviu_core::domain::workspace::RepoPath::new(format!("f{file:02}.rs"));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.collapsed.contains(&path))
    }));
    app.frames(4);

    assert_eq!(app.find("diff-list"), Some(list), "the diff list remounted");
    assert_eq!(app.text("diff-sticky"), top_before);
    let header_after = app.bounds(&header_selector);
    assert!(
        (header_after.y - header_before.y).abs() < 0.01,
        "the toggled header moved: {header_before:?} -> {header_after:?}"
    );
    if let Some(before) = above_before {
        let after = app.bounds(&above_selector);
        assert!(
            (after.y - before.y).abs() < 0.01,
            "a row above the toggled header moved: {before:?} -> {after:?}"
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn collapsing_the_pinned_file_leaves_its_header_at_the_top_in_place() {
    let mut patch = String::new();
    for file in 0..12 {
        let path = format!("f{file:02}.rs");
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,20 @@\n"
        ));
        for line in 1..=20 {
            patch.push_str(&format!("+f{file}-line{line}\n"));
        }
    }
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(&patch).expect("fixture patch parses"),
    };
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    desktop.apply(Msg::ClickFile {
        file: 5,
        shift: false,
        toggle: false,
    });
    app.frames(5);
    app.scroll("diff-list", 140.);
    app.frames(4);
    assert_eq!(app.text("diff-sticky"), "f05.rs");
    let list = app.find("diff-list").expect("diff list");
    let list_bounds = app.bounds("diff-list");
    click_to_first_paint(
        &mut app,
        r#"#diff-sticky >> role:checkbox "Marcar como visto""#,
    );
    let pinned = painted_texts(&app, "diff-sticky");
    assert!(
        pinned.iter().any(|text| text == "f05.rs"),
        "another file was pinned for a frame: {pinned:?}"
    );
    let path = reviu_core::domain::workspace::RepoPath::new("f05.rs");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.collapsed.contains(&path))
    }));
    let selector = r#"#diff-list >> "f05.rs""#;
    let at_top = |app: &mut TestApp| {
        if app.find(selector).is_none() {
            return false;
        }
        let bounds = app.bounds(selector);
        let sticky = app.bounds("diff-sticky");
        bounds.y >= list_bounds.y - 0.75 && bottom_edge(bounds) <= bottom_edge(sticky) + 0.75
    };
    assert!(
        app.wait_until(|app| at_top(app)),
        "pinned header was not left at the top: {:?}",
        app.find(selector).map(|_| app.bounds(selector))
    );
    app.frames(3);
    assert!(at_top(&mut app), "pinned header moved after settling");
    assert_eq!(app.find("diff-list"), Some(list), "the diff list remounted");
    assert_eq!(app.text("diff-sticky"), "f05.rs");
    assert_eq!(app.error(), None);
}

#[test]
fn a_new_patch_updates_the_diff_in_place_and_keeps_the_reading_position() {
    let mut fixture = harness();
    let diff = tall_diff("a", 40);
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("diff-list").is_some()
            && app.find(r#"#diff-list >> "f00.rs""#).is_some()
    }));
    app.scroll("diff-list", 620.);
    app.frames(3);
    let sticky_before = app.text("diff-sticky");
    let marker = format!(r#"#diff-list >> "{sticky_before}""#);
    let marker_before = app.bounds(&marker);
    let list = app.find("diff-list").expect("diff list");
    let request = desktop.state.borrow().open.as_ref().expect("open").request;

    let mut next = tall_diff("a", 40);
    next.files[0].hunks[0].lines[0].text = "edited earlier file".into();
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(next),
    });
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .is_some_and(|diff| diff.files[0].hunks[0].lines[0].text == "edited earlier file")
    }));
    app.frames(4);
    assert_eq!(app.find("diff-list"), Some(list), "the diff list remounted");
    assert_eq!(app.text("diff-sticky"), sticky_before);
    let marker_after = app.bounds(&marker);
    assert!(
        (marker_after.y - marker_before.y).abs() < 0.01,
        "the reading position moved: {marker_before:?} -> {marker_after:?}"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn a_refresh_that_moves_the_read_line_keeps_it_at_the_same_y_every_frame() {
    let make_diff = |first_lines: usize, last_lines: usize| -> Diff {
        let mut patch = String::new();
        for file in 0..12 {
            let path = format!("f{file:02}.rs");
            let lines = if file == 0 {
                first_lines
            } else if file == 11 {
                last_lines
            } else {
                30
            };
            patch.push_str(&format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n"
            ));
            for line in 1..=lines {
                patch.push_str(&format!("+f{file:02}-line{line}\n"));
            }
        }
        Diff {
            range: DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: parse_git_patch(&patch).expect("fixture patch parses"),
        }
    };
    let initial = make_diff(30, 30);
    let updated = make_diff(50, 10);
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff = Box::new(move |_, snapshot| {
        if snapshot == Snapshot::Refresh && count.fetch_add(1, Ordering::SeqCst) > 0 {
            Ok(updated.clone())
        } else {
            Ok(initial.clone())
        }
    });
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 620.)));
    app.ui.scene.borrow_mut().resize(1000., 620.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("diff-list").is_some()
            && app.find(r#"#diff-list >> "f00-line1""#).is_some()
    }));
    desktop.apply(Msg::ClickFile {
        file: 5,
        shift: false,
        toggle: false,
    });
    app.frames(4);
    app.scroll("diff-list", 120.);
    app.frames(3);
    let marker = r#"#diff-list >> "f05-line15""#;
    let before_y = app.bounds(marker).y;
    let key = crate::model::reading_key(&desktop.state.borrow());
    let old_row = desktop
        .reading_rows
        .get()
        .field(&key)
        .and_then(crate::host::one_based_index)
        .expect("reading row");
    let worker = desktop.clone();
    let done = Rc::new(std::cell::Cell::new(false));
    let finished = done.clone();
    let referee = desktop.clone();
    app.executor.borrow_mut().spawn(async move {
        worker.refresh_once(0).await;
        finished.set(true);
    });
    let ok = app.wait_until(|app| {
        if let Some(node) = app.find(marker) {
            let y = app.ui.scene.borrow().bounds(node).y;
            assert!(
                (y - before_y).abs() < 0.01,
                "the read line moved while refreshing: {before_y} -> {y}"
            );
        }
        let changed = referee
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.diff.ready())
            .is_some_and(|diff| diff.files[0].hunks[0].lines.len() == 50);
        changed && done.get()
    });
    assert!(ok, "background refresh did not apply");
    for _ in 0..4 {
        app.frame();
        let node = app.find(marker).expect("marker remains mounted");
        let y = app.ui.scene.borrow().bounds(node).y;
        assert!(
            (y - before_y).abs() < 0.01,
            "the read line moved after the refresh: {before_y} -> {y}"
        );
    }
    let new_row = desktop
        .reading_rows
        .get()
        .field(&key)
        .and_then(crate::host::one_based_index)
        .expect("remapped reading row");
    assert_eq!(new_row, old_row + 20, "the reading row was not remapped");
    assert_eq!(app.error(), None);
}

#[test]
fn unrelated_model_updates_do_not_republish_row_keys() {
    let harness = harness();
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    let before = desktop.row_projection.version();
    desktop.apply(Msg::ClickFile {
        file: 0,
        shift: false,
        toggle: true,
    });
    app.frames(2);
    assert_eq!(
        desktop.row_projection.version(),
        before,
        "selection republished the row keys"
    );
    desktop.apply(Msg::Palette(reviu_core::app::palette::PaletteMsg::Open));
    app.frames(2);
    assert_eq!(
        desktop.row_projection.version(),
        before,
        "opening the palette republished the row keys"
    );
    desktop.apply(Msg::ToggleSeen(0));
    assert_ne!(
        desktop.row_projection.version(),
        before,
        "a rows change did not republish the row keys"
    );
}

#[test]
fn a_rename_note_ends_where_the_header_does_in_both_layouts() {
    // The file with a hunk shows which layout is on screen: only split draws `split-*` sides.
    let patch = concat!(
        "diff --git a/old.rs b/app.rs\nsimilarity index 100%\nrename from old.rs\nrename to app.rs\n",
        "diff --git a/main.rs b/main.rs\n--- a/main.rs\n+++ b/main.rs\n@@ -1 +1 @@\n-old\n+new\n",
    );
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(patch).expect("rename patch parses"),
    };
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let (_, mut app) = mount_shell_at(&fixture, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    let note = r#"#diff-list >> "Sin cambios de contenido""#;
    assert!(app.wait_until(|app| app.shown(note)));
    let split_side = |app: &mut TestApp| (0..8).any(|row| app.shown(&format!("split-right-{row}")));
    for (layout, split) in [("view-split", true), ("view-unified", false)] {
        app.click(layout);
        assert!(
            app.wait_until(|app| split_side(app) == split),
            "{layout} is not on screen"
        );
        // The seen box is the header's last control; the rename header comes first.
        let seen = app.bounds(r#"#diff-list row 1 >> role:checkbox"#);
        let box_ = app.bounds(note);
        assert!(
            seen.y < box_.y && box_.y - seen.y < 60.,
            "{layout}: not the rename header: {seen:?} {box_:?}"
        );
        assert!(
            (box_.x + box_.width - (seen.x + seen.width)).abs() < 0.5,
            "{layout}: the note ends at {}, the header at {}",
            box_.x + box_.width,
            seen.x + seen.width
        );
    }
    assert_eq!(app.error(), None);
}

#[test]
fn going_home_and_reopening_a_workspace_keeps_the_visible_diff_row() {
    let mut harness = harness();
    let diff = tall_diff("a", 40);
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff =
        Box::new(move |_, _| Ok(diff.clone()));
    let mut app = mount_real_shell(&harness);
    app.ui.scene.borrow_mut().resize(1000., 360.);
    app.frames(2);
    assert!(app.wait_until(|app| app.error().is_none() && app.find("workspace-a").is_some()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none()
            && app.find("code-ready").is_some()
            && app.find(r#"#diff-list >> "a0""#).is_some()
    }));

    app.scroll("diff-list", 560.);
    app.frames(3);
    let marker = r#"#diff-list >> "a7""#;
    let before = app.bounds(marker);
    assert!(before.y >= bottom_edge(app.bounds("diff-sticky")));
    assert!(bottom_edge(before) <= bottom_edge(app.bounds("diff-list")));

    app.click("inicio");
    assert!(app.wait_until(|app| app.error().is_none() && app.find("home").is_some()));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find("code-ready").is_some() && app.find("diff-list").is_some()
    }));
    app.frames(3);
    assert_eq!(app.bounds(marker).y, before.y);
    assert_eq!(app.error(), None);
}

fn row_projection_keys(desktop: &Desktop) -> Vec<u64> {
    let key = crate::model::reading_key(&desktop.state.borrow());
    let value = desktop.row_projection.get();
    let Some(entry) = value.field(&key) else {
        panic!("row projection has no entry for {key}");
    };
    let Some(Value::List(keys)) = entry.field("keys") else {
        panic!("row projection has no keys");
    };
    keys.iter()
        .map(|key| key.as_f64().expect("numeric row key").to_bits())
        .collect()
}

#[test]
fn outline_edits_preserve_reading_and_row_keys() {
    use reviu_core::domain::review::Side;
    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).unwrap();
    vcs.base_file = Some("one\ntwo\nthree\nfour\nfive\nsix\n".into());
    vcs.diff = Box::new(|_, _| {
        Ok(Diff {
            files: parse_git_patch(
                "diff --git a/a.test.ts b/a.test.ts\n--- a/a.test.ts\n+++ b/a.test.ts\n\
                 @@ -6,0 +7,2 @@\n+outside\n+it('works', fn)\n",
            )
            .unwrap(),
            ..empty_diff()
        })
    });
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    let rows = || desktop.state.borrow().open.as_ref().unwrap().rows.clone();
    assert!(app.wait_until(|_| rows().rows.len() == 4));
    desktop.apply(Msg::ToggleTest(2));
    let add = |line| Msg::AddDraft {
        workspace: "a".into(),
        id: format!("d{line}"),
        base: CommitId::new("aaaaaaaaaaaa1111"),
        head: CommitId::new("bbbbbbbbbbbb2222"),
        path: RepoPath::new("a.test.ts"),
        side: Side::New,
        start: line,
        end: line,
        body: "Check".into(),
    };
    desktop.apply(add(5));
    // Sort, test, outside header, outside context, test code, changed outside line.
    for (action, msg, from, to) in [
        ("add", add(1), [1, 2, 4, 5, 3, 9], [1, 2, 4, 7, 3, 11]),
        (
            "remove",
            Msg::DeleteDraft {
                workspace: "a".into(),
                id: "d1".into(),
            },
            [1, 2, 4, 5, 3, 11],
            [1, 2, 4, 4, 3, 9],
        ),
        (
            "edit",
            Msg::EditDraft {
                workspace: "a".into(),
                id: "d5".into(),
                body: "Edited".into(),
            },
            [1, 2, 4, 5, 3, 9],
            [1, 2, 4, 5, 3, 9],
        ),
        (
            "disable",
            Msg::SetSimplifiedTests(false),
            [1, 2, 4, 5, 3, 9],
            [0, 3, 2, 1, 3, 2],
        ),
    ] {
        let before = rows();
        let keys = row_projection_keys(&desktop);
        desktop.apply(msg);
        let after = rows();
        let next = row_projection_keys(&desktop);
        let state = desktop.state.borrow();
        let diff = state.open.as_ref().unwrap().diff.ready().unwrap();
        assert_eq!(keys[0], next[0]);
        assert_eq!(
            next.iter().collect::<std::collections::HashSet<_>>().len(),
            next.len()
        );
        for (old, expected) in from.into_iter().zip(to) {
            let restored = after
                .restore_reading(&before, diff, diff, old, &mut None)
                .unwrap();
            let survives = expected != 0 && !(action == "remove" && old == 5);
            assert_eq!(
                (restored.row, restored.keep_inset),
                (expected, survives),
                "{action}: {old}"
            );
            if survives && action != "disable" {
                assert_eq!(keys[old], next[expected], "{action}: {old}");
            } else {
                assert!(!next.contains(&keys[old]), "{action}: {old}");
            }
        }
        if action != "disable" {
            assert_eq!(
                before.projection(0).unwrap().syntax_key,
                after.projection(0).unwrap().syntax_key
            );
        }
        if action == "edit" {
            assert!(Arc::ptr_eq(&before, &after));
        }
    }
}

#[test]
fn shipped_row_keys_are_unique_and_follow_rows_across_rebuilds() {
    use std::collections::HashSet;

    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("diff-list")));
    let before = row_projection_keys(&desktop);
    let count = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .expect("open")
        .rows
        .rows
        .len();
    assert_eq!(before.len(), count);
    assert_eq!(before.iter().collect::<HashSet<_>>().len(), count);

    let second_header = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .and_then(|open| open.rows.row_of_file(1))
        .expect("second file header");
    let first_header = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .and_then(|open| open.rows.row_of_file(0))
        .expect("first file header");
    desktop.apply(Msg::ToggleSeen(0));
    app.frames(2);
    let after = row_projection_keys(&desktop);
    assert_eq!(
        after[desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.rows.row_of_file(0))
            .expect("first header")],
        before[first_header]
    );
    assert_eq!(
        after[desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| open.rows.row_of_file(1))
            .expect("second header")],
        before[second_header]
    );
    assert_eq!(
        after.iter().collect::<HashSet<_>>().len(),
        after.len(),
        "keys were not unique after collapsing a file"
    );
}

#[test]
fn a_warm_workspace_switch_reuses_prepared_row_keys() {
    let harness = {
        let mut harness = harness();
        Arc::get_mut(&mut harness.vcs).expect("vcs").workspaces = Ok(vec![
            workspace("a", "bbbbbbbbbbbb2222"),
            workspace("b", "bbbbbbbbbbbb2222"),
        ]);
        let diff = Box::new(|ws: &Workspace, _: Snapshot| {
            Ok(tall_diff(if ws.name == "a" { "a" } else { "b" }, 12))
        });
        Arc::get_mut(&mut harness.vcs).expect("vcs").diff = diff;
        harness
    };
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.find("diff-list").is_some() && app.find(r#"#diff-list >> "a0""#).is_some()
    }));
    let keyed_a = desktop.rows_keyed.get();
    app.click("workspace-b");
    assert!(app.wait_until(|app| {
        app.find("diff-list").is_some() && app.find(r#"#diff-list >> "b0""#).is_some()
    }));
    let keyed_b = desktop.rows_keyed.get();
    assert!(keyed_b > keyed_a);
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.find("diff-list").is_some() && app.find(r#"#diff-list >> "a0""#).is_some()
    }));
    app.frames(2);
    assert_eq!(
        desktop.rows_keyed.get(),
        keyed_b,
        "the warm switch rebuilt row keys"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn warm_row_keys_are_released_when_a_background_read_replaces_the_cached_patch() {
    let shrunk = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let harness = {
        let mut harness = harness();
        Arc::get_mut(&mut harness.vcs).expect("vcs").workspaces = Ok(vec![
            workspace("a", "bbbbbbbbbbbb2222"),
            workspace("b", "bbbbbbbbbbbb2222"),
        ]);
        let shrunk = shrunk.clone();
        let diff = Box::new(move |ws: &Workspace, _: Snapshot| {
            Ok(match ws.name.as_str() {
                // A replaced patch is a new commit. The same range keeps the cached diff.
                "a" if shrunk.load(Ordering::SeqCst) => {
                    let mut diff = tall_diff("a", 1);
                    diff.range.head = CommitId::new("cccccccccccccccc3333");
                    diff
                }
                "a" => tall_diff("a", 12),
                _ => tall_diff("b", 12),
            })
        });
        Arc::get_mut(&mut harness.vcs).expect("vcs").diff = diff;
        harness
    };
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "a0""#).is_some()));
    let key_a = crate::model::reading_key(&desktop.state.borrow());
    app.click("workspace-b");
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "b0""#).is_some()));
    assert!(desktop.warm_row_keys.borrow().contains_key(&key_a));
    assert!(desktop.row_projection.get().field(&key_a).is_some());

    shrunk.store(true, Ordering::SeqCst);
    let a_shrunk = |desktop: &Desktop| {
        desktop.state.borrow().workspaces.iter().any(|entry| {
            entry.workspace.name == "a"
                && entry
                    .stats
                    .ready()
                    .is_some_and(|stats| stats.additions == 1)
        })
    };
    // A pass skips its reads while another load is still in flight.
    for _ in 0..5 {
        if a_shrunk(&desktop) {
            break;
        }
        let worker = desktop.clone();
        let done = Rc::new(std::cell::Cell::new(false));
        let finished = done.clone();
        app.executor.borrow_mut().spawn(async move {
            worker.refresh_once(0).await;
            finished.set(true);
        });
        assert!(app.wait_until(|_| done.get()));
        app.frames(2);
    }
    assert!(
        a_shrunk(&desktop),
        "the background read never replaced a's patch"
    );
    // Highlight workers may still hold the old patch; the next publish after
    // they let go releases its keys.
    assert!(
        app.wait_until(|_| {
            desktop.publish();
            !desktop.warm_row_keys.borrow().contains_key(&key_a)
        }),
        "the replaced patch's row keys stayed warm"
    );
    assert!(desktop.row_projection.get().field(&key_a).is_none());
    assert!(app.find(r#"#diff-list >> "b0""#).is_some());
    assert_eq!(app.error(), None);
}

#[test]
fn row_key_storage_is_dropped_on_home_and_bounded_when_projection_shrinks() {
    let make_diff = |lines: usize| -> Diff {
        let mut patch = String::new();
        for file in 0..4 {
            let path = format!("f{file:02}.rs");
            patch.push_str(&format!(
                "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,{lines} @@\n"
            ));
            for line in 1..=lines {
                patch.push_str(&format!("+f{file}-line{line}\n"));
            }
        }
        Diff {
            range: DiffRange {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: CommitId::new("bbbbbbbbbbbb2222"),
            },
            files: parse_git_patch(&patch).expect("fixture patch"),
        }
    };
    let large = make_diff(400);
    let small = make_diff(1);
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("vcs").diff = Box::new(move |_, _| Ok(large.clone()));
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 500.)));
    app.ui.scene.borrow_mut().resize(1000., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find("diff-list").is_some()));
    let large_rows = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .expect("open")
        .rows
        .rows
        .len();
    assert!(
        desktop
            .row_keys
            .borrow()
            .as_ref()
            .expect("prepared keys")
            .ids
            .capacity()
            >= large_rows
    );
    let request = desktop.state.borrow().open.as_ref().expect("open").request;
    desktop.apply(Msg::DiffLoaded {
        request,
        result: Ok(small),
    });
    app.frames(2);
    let small_rows = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .expect("open")
        .rows
        .rows
        .len();
    assert!(small_rows < 20);
    let active = desktop.row_keys.borrow();
    let keys = active.as_ref().expect("prepared keys");
    assert_eq!(keys.ids.len(), small_rows);
    assert!(
        keys.ids.capacity() < 64,
        "row key map kept its large allocation: {}",
        keys.ids.capacity()
    );
    drop(active);
    let key = crate::model::reading_key(&desktop.state.borrow());
    desktop.apply(Msg::GoHome);
    app.frames(2);
    assert!(desktop.row_keys.borrow().is_none());
    assert!(desktop.warm_row_keys.borrow().is_empty());
    assert!(desktop.row_projection.get().field(&key).is_none());
}

#[test]
fn returning_to_the_full_task_restores_the_reading_position_after_hiding_a_file() {
    use reviu_core::app::state::Comparison;

    let mut patch = String::new();
    for file in 0..12 {
        let path = format!("f{file:02}.rs");
        patch.push_str(&format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,20 @@\n"
        ));
        for line in 1..=20 {
            patch.push_str(&format!("+f{file}-line{line}\n"));
        }
    }
    patch.push_str(&added_patch("Cargo.lock"));
    let diff = Diff {
        range: DiffRange {
            base: CommitId::new("aaaaaaaaaaaa1111"),
            head: CommitId::new("bbbbbbbbbbbb2222"),
        },
        files: parse_git_patch(&patch).expect("fixture patch"),
    };
    let base = CommitId::new("e".repeat(40));
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("vcs").diff = Box::new(move |_, _| Ok(diff.clone()));
    Arc::get_mut(&mut harness.reviews).expect("reviews").load = Ok(WorkspaceReview {
        reviewed_at: Some(base.clone()),
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = mount_shell_at(&harness, Some((1000., 620.)));
    app.ui.scene.borrow_mut().resize(1000., 620.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find("diff-list").is_some()));
    desktop.apply(Msg::SetFileHidden {
        kind: FileKind::Lockfile,
        hidden: false,
    });
    desktop.apply(Msg::ClickFile {
        file: 5,
        shift: false,
        toggle: false,
    });
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.scroll_to.is_none())
    }));
    app.frames(3);
    app.scroll("diff-list", 140.);
    app.frames(4);
    let marker = r#"#diff-list >> "f5-line15""#;
    assert!(app.find(marker).is_some(), "{}", app.tree());
    let before = app.bounds(marker).y;
    desktop.apply(Msg::SelectComparison(Comparison::SinceReview {
        base: base.clone(),
        mark: reviu_core::domain::review::ReviewMark::Reviewed,
    }));
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.open.as_ref().is_some_and(|open| {
            open.comparison
                == Comparison::SinceReview {
                    base: base.clone(),
                    mark: reviu_core::domain::review::ReviewMark::Reviewed,
                }
                && open.pending_comparison.is_none()
                && open.diff.ready().is_some()
        })
    }));
    desktop.apply(Msg::SetFileHidden {
        kind: FileKind::Lockfile,
        hidden: true,
    });
    app.frames(2);
    desktop.apply(Msg::SelectComparison(Comparison::Task));
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.open.as_ref().is_some_and(|open| {
            open.comparison == Comparison::Task
                && open.pending_comparison.is_none()
                && open.diff.ready().is_some()
        })
    }));
    app.frames(4);
    assert_eq!(
        app.bounds(marker).y,
        before,
        "the reading position was lost returning to the task"
    );
    assert_eq!(app.error(), None);
}

#[path = "tests/comments.rs"]
mod comments;
mod feedback;
mod guide;
#[path = "tests/home.rs"]
mod home;
#[path = "tests/model.rs"]
mod model;
mod names;
#[path = "tests/pull_request.rs"]
mod pull_request;
#[path = "tests/seen.rs"]
mod seen;
#[path = "tests/settings.rs"]
mod settings;
#[path = "tests/sidebar.rs"]
mod sidebar;
#[path = "tests/syntax.rs"]
mod syntax;
#[path = "tests/theme_tokens.rs"]
mod theme_tokens;
#[path = "tests/themes.rs"]
mod themes;
mod ui_checks;
#[path = "tests/visuals.rs"]
mod visuals;

#[test]
fn launching_outside_a_repository_keeps_home_and_the_project_picker() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").repo =
        Err(PortError::NotARepo("/tmp".into()).to_string());
    let mut app = mount_real_shell(&harness);
    assert!(app.wait_until(|app| app.shown("home") && app.shown("home-open-project")));
    assert!(
        app.shown("home-search"),
        "the palette still reaches the listed projects' workspaces"
    );
    assert_eq!(app.error(), None);
}

#[test]
fn the_revision_picker_retries_a_failed_history_read() {
    let harness = harness();
    *harness.vcs.revisions_error.lock().unwrap() = Some("historial no disponible".into());
    let (_desktop, mut app) = mount_shell_at(&harness, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-range")));
    app.click("workspace-range");
    assert!(
        app.wait_until(|app| app.shown("comparison-retry")),
        "{}",
        app.tree()
    );
    *harness.vcs.revisions_error.lock().unwrap() = None;
    app.click("comparison-retry");
    assert!(app.wait_until(|app| app.shown("comparison-commit-1111111111111111")));
    assert!(!app.shown("comparison-retry"));
}

#[test]
fn the_revision_picker_compares_two_commits_and_returns_to_the_full_task() {
    let (desktop, mut app) = mount_shell_at(&harness(), Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(
        app.wait_until(|app| app.shown("workspace-a")),
        "{:?}",
        app.error()
    );
    app.click("workspace-a");
    assert!(
        app.wait_until(|app| app.shown("workspace-range")),
        "{:?}",
        app.error()
    );
    app.click("workspace-range");
    assert!(
        app.wait_until(|app| app.shown("comparison-commit-1111111111111111")),
        "{:?}",
        app.error()
    );
    app.frames(16);
    let panel = app.bounds("comparison-panel");
    assert!(panel.width <= 760. && panel.height <= 500., "{panel:?}");
    app.click("comparison-apply");
    app.frames(2);
    assert!(app.shown("comparison-panel"), "a range needs its start");
    app.click("comparison-commit-1111111111111111");
    assert_eq!(
        app.text(r#"#comparison-head >> "Copia de trabajo""#),
        "Copia de trabajo"
    );
    // Both ends on one commit is a choice too: neither field moves the other.
    app.click("comparison-commit-2222222222222222");
    let chosen = app.text("comparison-commit-2222222222222222");
    app.click("comparison-base");
    app.click("comparison-commit-2222222222222222");
    for field in ["comparison-base", "comparison-head"] {
        assert!(
            app.find(&format!(r#"#{field} >> "{chosen}""#)).is_some(),
            "{field}: {}",
            app.tree()
        );
    }
    app.click("comparison-base");
    app.click("comparison-commit-1111111111111111");
    app.frames(2);
    // The range is what its end builds on: a side branch listed inside it
    // counts only from the merge that brought it in.
    let ink = |app: &mut TestApp, commit: &str, title: &str| {
        text_color(app, &format!(r#"#comparison-commit-{commit} >> "{title}""#))
    };
    let lit = ink(&mut app, "2222222222222222", "second");
    assert_ne!(ink(&mut app, "5555555555555555", "side"), lit);
    app.click("comparison-commit-3333333333333333");
    assert_eq!(ink(&mut app, "5555555555555555", "side"), lit);
    app.click("comparison-commit-2222222222222222");
    app.click("comparison-apply");
    assert!(
        app.wait_until(|app| !app.shown("comparison-panel")
            && app.text("workspace-range").contains("111111111111")),
        "{:?}",
        app.error()
    );
    let displayed = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|op| op.diff.ready())
            .map(|diff| diff.range.clone())
    };
    assert_eq!(
        displayed(),
        Some(DiffRange {
            base: CommitId::new("1111111111111111"),
            head: CommitId::new("2222222222222222")
        })
    );
    let range_key = crate::model::reading_key(&desktop.state.borrow());
    let owner = crate::model::workspace_key(&desktop.state.borrow());
    let expected_task_key =
        crate::model::checkout_identity(Path::new("/repo"), Path::new("/repo/a"));
    assert_ne!(range_key, expected_task_key);
    let positions = desktop
        .reading_rows
        .get()
        .set_path(
            &[zgx_script::PathKey::Key(range_key.as_str().into())],
            zgx_script::Value::Num(80.),
        )
        .expect("historical position");
    desktop.reading_rows.set(positions);
    app.click("mark-done");
    assert!(app.wait_until(|_| {
        desktop.state.borrow().workspaces.iter().any(|entry| {
            entry.workspace.name == "a"
                && entry.review.reviewed_at == Some(CommitId::new("2222222222222222"))
        })
    }));
    app.click("workspace-range");
    assert!(app.wait_until(|app| app.shown("comparison-task")));
    app.frames(16);
    app.click("comparison-task");
    assert!(
        app.wait_until(|app| !app.shown("comparison-panel")
            && app.text("workspace-range").contains("cambios locales")),
        "{:?}",
        app.error()
    );
    assert!(desktop.reading_rows.get().field(&range_key).is_none());
    assert_eq!(owner, crate::model::workspace_key(&desktop.state.borrow()));
    assert_eq!(
        expected_task_key,
        crate::model::reading_key(&desktop.state.borrow())
    );
    assert_eq!(
        displayed().expect("task restored").head.as_str(),
        "bbbbbbbbbbbb2222"
    );
}

#[test]
fn the_picker_uses_the_saved_review_and_closes_when_home_shows() {
    let mut harness = harness();
    let base = CommitId::new("e".repeat(40));
    Arc::get_mut(&mut harness.reviews)
        .expect("unique reviews")
        .load = Ok(WorkspaceReview {
        reviewed_at: Some(base.clone()),
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.shown("workspace-range")));
    app.click("workspace-range");
    assert!(app.wait_until(|app| app.shown("comparison-since")));
    app.frames(16);
    app.click("comparison-since");
    assert!(
        app.wait_until(|app| !app.shown("comparison-panel")
            && app
                .text("workspace-range")
                .starts_with("Desde mi última revisión")),
        "{:?}",
        app.error()
    );
    let state = desktop.state.borrow();
    let diff = state
        .open
        .as_ref()
        .and_then(|op| op.diff.ready())
        .expect("range");
    assert_eq!(diff.range.base, base);
    assert_eq!(diff.range.head.as_str(), "bbbbbbbbbbbb2222");
    drop(state);
    app.click("workspace-range");
    assert!(app.wait_until(|app| app.shown("comparison-panel")));
    desktop.apply(Msg::GoHome);
    assert!(app.wait_until(|app| !app.shown("comparison-panel") && app.shown("home")));
}

#[test]
fn the_since_picker_says_which_mark_it_uses() {
    let reviewed = CommitId::new("e".repeat(40));
    let feedback = CommitId::new("f".repeat(40));
    for (review, expected_label, expected_hint) in [
        (
            WorkspaceReview {
                reviewed_at: Some(reviewed.clone()),
                ..WorkspaceReview::default()
            },
            "Desde mi última revisión",
            "eeeeeeee",
        ),
        (
            WorkspaceReview {
                feedback_sent_at: Some(feedback.clone()),
                ..WorkspaceReview::default()
            },
            "Desde el último feedback",
            "ffffffff",
        ),
        (
            WorkspaceReview {
                reviewed_at: Some(reviewed.clone()),
                feedback_sent_at: Some(feedback.clone()),
                last_mark: Some(reviu_core::domain::review::ReviewMark::Feedback),
                ..WorkspaceReview::default()
            },
            "Desde el último feedback",
            "ffffffff",
        ),
    ] {
        let mut harness = harness();
        Arc::get_mut(&mut harness.reviews)
            .expect("unique reviews")
            .load = Ok(review);
        let (_desktop, mut app) = mount_shell_at(&harness, Some((1100., 720.)));
        app.ui.scene.borrow_mut().resize(1100., 720.);
        assert!(app.wait_until(|app| app.shown("workspace-a")));
        app.click("workspace-a");
        assert!(app.wait_until(|app| app.shown("workspace-range")));
        app.click("workspace-range");
        assert!(app.wait_until(|app| app.shown("comparison-since")));
        assert!(
            app.texts().iter().any(|text| text == expected_label),
            "missing {expected_label}: {:?}",
            app.texts()
        );
        assert!(
            app.texts().iter().any(|text| text == expected_hint),
            "missing {expected_hint}: {:?}",
            app.texts()
        );
    }
}

#[test]
fn a_new_review_updates_the_since_preset_without_moving_the_open_diff() {
    let mut harness = harness();
    let base = CommitId::new("e".repeat(40));
    let head = "b".repeat(40);
    let vcs = Arc::get_mut(&mut harness.vcs).unwrap();
    vcs.workspaces = Ok(vec![workspace("a", &head)]);
    vcs.diff = Box::new(|ws, _| Ok(diff_of("a.rs", ws.head.commit.as_str())));
    Arc::get_mut(&mut harness.reviews).unwrap().load = Ok(WorkspaceReview {
        reviewed_at: Some(base.clone()),
        ..WorkspaceReview::default()
    });
    let (desktop, mut app) = mount_shell_at(&harness, None);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(app.wait_until(|app| app.shown("workspace-range")));
    let choose_since = || {
        let msg = super::parse_dispatch(
            &Value::record([
                ("kind", Value::from("select_comparison")),
                (
                    "value",
                    Value::record([("kind", Value::from("since_review"))]),
                ),
            ]),
            &desktop.state.borrow(),
        )
        .unwrap();
        desktop.apply(msg);
    };
    let actual_base = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .and_then(|open| Some(open.diff.ready()?.range.base.clone()))
    };
    let comparison_field = |field: &str| {
        desktop
            .model
            .with_untracked(|model| model.field("comparison")?.field(field).cloned())
    };
    choose_since();
    assert!(app.wait_until(|_| actual_base() == Some(base.clone())));
    assert_eq!(
        comparison_field("shown_since_label"),
        Some(Value::from("Desde mi última revisión"))
    );
    assert_eq!(comparison_field("since_shown"), Some(Value::Bool(true)));

    desktop.apply(Msg::SetReviewed {
        workspace: "a".into(),
        reviewed: true,
    });
    assert_eq!(actual_base(), Some(base));
    assert_eq!(
        comparison_field("shown_since_label"),
        Some(Value::from("Desde una revisión anterior"))
    );
    assert_eq!(comparison_field("since_shown"), Some(Value::Bool(false)));
    assert_eq!(
        comparison_field("since_hint"),
        Some(Value::from("bbbbbbbb"))
    );

    choose_since();
    assert!(app.wait_until(|_| actual_base() == Some(CommitId::new(&head))));
    assert_eq!(
        comparison_field("shown_since_label"),
        Some(Value::from("Desde mi última revisión"))
    );
    assert_eq!(comparison_field("since_shown"), Some(Value::Bool(true)));
    assert!(app.error().is_none(), "{:?}", app.error());
}

#[test]
fn a_row_projection_observer_can_dispatch_back_into_the_desktop() {
    let (desktop, mut app) = mount_real_shell_with_desktop(&harness());
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    let projection = desktop.row_projection.clone();
    let initial = projection.get();
    let target = Rc::downgrade(&desktop);
    let runtime = app.ui.runtime.clone();
    let _observer = app.ui.runtime.effect(move || {
        if projection.get() != initial
            && let Some(desktop) = target.upgrade()
        {
            // The observer follows the projection only, not what the
            // dispatch reads.
            runtime.untracked(|| desktop.apply(Msg::ToggleProject(repo().root)));
        }
    });
    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .folded_projects
            .contains(&repo().root)
    }));
}

#[test]
fn sidebar_more_unfolds_and_refolds_its_descendants() {
    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).unwrap();
    let stack = [
        ("root", "1111111111111111"),
        ("middle", "2222222222222222"),
        ("child", "3333333333333333"),
        ("top", "4444444444444444"),
    ];
    vcs.workspaces = Ok(stack
        .iter()
        .map(|(name, head)| workspace(name, head))
        .collect());
    vcs.parents = stack
        .windows(2)
        .map(|pair| {
            (
                pair[1].0.to_owned(),
                WorkspaceParent {
                    name: pair[0].0.to_owned(),
                    tip: CommitId::new(pair[0].1),
                },
            )
        })
        .collect();
    let (desktop, mut app) = mount_real_shell_with_desktop(&harness);
    app.ui.scene.borrow_mut().resize(1100., 720.);
    assert!(
        app.wait_until(|app| {
            if !app.shown("stack-more-middle") {
                return false;
            }
            let state = desktop.state.borrow();
            state
                .workspaces
                .iter()
                .all(|entry| entry.stats.ready().is_some())
                && ["middle", "child", "top"]
                    .into_iter()
                    .all(|name| state.parent_stats(&repo().root, name).is_some())
        }),
        "{:?}",
        app.error()
    );
    assert_eq!(app.text("stack-more-middle"), "+2");
    assert!(app.shown("workspace-root") && app.shown("workspace-middle"));
    assert!(!app.shown("workspace-child") && !app.shown("workspace-top"));
    app.click("stack-more-middle");
    assert!(
        app.wait_until(|app| app.shown("workspace-child") && app.shown("workspace-top")),
        "{:?}; sidebar: {:?}",
        app.error(),
        reviu_core::app::view::sidebar(&desktop.state.borrow())
    );
    let middle = app.bounds("workspace-middle");
    let child = app.bounds("workspace-child");
    let top = app.bounds("workspace-top");
    assert!(middle.y < child.y && child.y < top.y);
    app.click("stack-more-middle");
    assert!(app.wait_until(|app| !app.shown("workspace-child") && !app.shown("workspace-top")));
    assert!(app.shown("workspace-middle"));
}

/// AppKit keeps a child window under the menu bar, and zgx sizes a popup's window to its
/// shadow: a shadow reaching above the screen's visible top pushed the whole stack popover
/// down, off its button, in a window maximised under the menu bar.
#[test]
fn the_stack_popover_and_its_shadow_stay_under_the_screens_visible_top() {
    use reviu_core::domain::settings::ThemeChoice;
    for mode in [ThemeChoice::Dark, ThemeChoice::Light] {
        let mut harness = harness();
        Arc::get_mut(&mut harness.vcs).expect("fixture").workspaces =
            Ok(vec![workspace("stacked", "bbbbbbbbbbbb2222")]);
        Arc::get_mut(&mut harness.settings).expect("fixture").load = Ok(Settings {
            theme: mode,
            ..Settings::default()
        });
        let (_, mut app) = mount_shell_at(&harness, Some((760., 500.)));
        app.ui.scene.borrow_mut().resize(760., 500.);
        // The screen's visible area starts where the window does.
        app.ui
            .set_popup_screens(vec![zgx::scene::Rect::new(0., 0., 760., 500.)]);
        assert!(
            app.wait_until(|app| app.shown("workspace-stacked")),
            "{:?}",
            app.error()
        );
        app.click("workspace-stacked");
        assert!(app.wait_until(|app| app.shown("workspace-stack")));
        app.click("workspace-stack");
        assert!(app.wait_until(|app| app.shown("stack-level-3")));
        app.frames(16);
        let anchor = app.bounds("workspace-stack");
        let scene = app.ui.scene.borrow();
        let frames: Vec<_> = scene
            .popups()
            .iter()
            .filter_map(|root| scene.popup_bounds(*root))
            .collect();
        assert!(!frames.is_empty(), "the stack shows in a popup window");
        for frame in frames {
            assert!(
                frame.y >= 0.,
                "{mode:?}: the popup window {frame:?} reaches above the screen, under {anchor:?}"
            );
        }
    }
}

#[test]
fn stack_level_applies_its_range_immediately_and_the_anchor_has_no_text() {
    use reviu_core::app::state::Comparison;
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs).expect("fixture").workspaces =
        Ok(vec![workspace("stacked", "bbbbbbbbbbbb2222")]);
    Arc::get_mut(&mut harness.settings).expect("fixture").load = Ok(Settings {
        dark_theme: None,
        light_theme: None,
        ..Settings::default()
    });
    let (desktop, mut app) = mount_shell_at(&harness, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(
        app.wait_until(|app| app.shown("workspace-stacked")),
        "{:?}",
        app.error()
    );
    app.click("workspace-stacked");
    assert!(
        app.wait_until(|app| app.shown("workspace-stack")),
        "{:?}",
        app.error()
    );
    let displayed = || {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .expect("active")
            .comparison
            .clone()
    };
    assert_eq!(displayed(), Comparison::Task);
    assert!(
        !app.texts().iter().any(|text| text == "2 de 3"),
        "the stack anchor shows no position text: {:?}",
        app.texts()
    );
    let anchor = app.bounds("workspace-stack");
    assert!(
        (anchor.width - anchor.height).abs() < 0.02,
        "the round stack button is not square: {anchor:?}"
    );
    app.hover("workspace-stack");
    assert!(app.wait_until(|app| app.texts().iter().any(|text| text == "Stack")));
    let tip = {
        let scene = app.ui.scene.borrow();
        let mut stack = vec![scene.root()];
        let mut found = None;
        while let Some(n) = stack.pop() {
            if matches!(scene.kind(n), zgx::scene::NodeKind::Text { text, .. } if text.as_ref() == "Stack")
            {
                found = Some(scene.bounds(n));
            }
            stack.extend(scene.children(n).iter().rev());
        }
        found.expect("tooltip text")
    };
    assert!(
        tip.x >= anchor.x + anchor.width && tip.y + tip.height <= anchor.y + anchor.height,
        "the tooltip {tip:?} must sit beside the stack button {anchor:?}, clear of the stack below it"
    );

    app.click("workspace-stack");
    assert!(app.wait_until(|app| app.shown("stack-level-3")));
    assert!(app.find("stack-level-0").is_none());
    assert!(app.find("stack-trunk").is_some());
    app.frames(16);
    assert!(app.bounds("stack-level-3").y < app.bounds("stack-level-2").y);
    assert!(app.bounds("stack-level-2").y < app.bounds("stack-level-1").y);
    assert!(app.bounds("stack-level-1").y < app.bounds("stack-trunk").y);
    // A row's tooltip would cover the rows below it: hovering past the tooltip delay adds
    // no text.
    let texts = app.texts();
    app.hover("stack-level-3");
    app.frames(90);
    assert_eq!(app.texts(), texts, "hovering a stack row shows a tooltip");
    let fill = |app: &mut TestApp| quad_style(app, "workspace-stack").map_or(0, |quad| quad.fill.3);
    assert!(
        fill(&mut app) > 0,
        "the stack button lost its fill while its popover is open"
    );
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("stack-level-3")));
    app.frames(30);
    assert_eq!(
        fill(&mut app),
        0,
        "the closed stack keeps its button filled"
    );

    // The levels whose label stands out: heavier than the rest, and brighter.
    let marked = |app: &TestApp| {
        let scene = app.ui.scene.borrow();
        let labels: Vec<_> = (1..=3)
            .filter_map(|level| Some((level, app.handle.find(&format!("stack-level-{level}"))?)))
            .map(|(level, row)| {
                let mut nodes = vec![row];
                while let Some(node) = nodes.pop() {
                    if let NodeKind::Text { color, .. } = scene.kind(node) {
                        return (level, scene.font(node).weight, color.3);
                    }
                    nodes.extend(scene.children(node));
                }
                panic!("level {level} has no label");
            })
            .collect();
        let regular = labels.iter().map(|label| label.1).min().expect("levels");
        let dim = labels.iter().map(|label| label.2).min().expect("levels");
        let marked: Vec<_> = labels
            .iter()
            .filter(|label| label.1 > regular)
            .map(|label| label.0)
            .collect();
        for (level, weight, alpha) in &labels {
            assert_eq!(*weight > regular, *alpha > dim, "level {level}: {labels:?}");
        }
        marked
    };
    // The task spans more than the checkout's level: no level is marked.
    app.click("workspace-stack");
    assert!(app.wait_until(|app| app.shown("stack-level-3")));
    app.frames(16);
    assert_eq!(marked(&app), Vec::<usize>::new());
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("stack-level-3")));

    for (index, expected) in [
        (
            3,
            Comparison::Range {
                base: CommitId::new("bbbbbbbbbbbb2222"),
                head: Some(CommitId::new("3333333333333333")),
            },
        ),
        (
            2,
            Comparison::Range {
                base: CommitId::new("1111111111111111"),
                head: None,
            },
        ),
        (
            1,
            Comparison::Range {
                base: CommitId::new("aaaaaaaaaaaa1111"),
                head: Some(CommitId::new("1111111111111111")),
            },
        ),
    ] {
        app.click("workspace-stack");
        assert!(
            app.wait_until(|app| app.shown(&format!("stack-level-{index}"))),
            "{:?}",
            app.error()
        );
        app.click(&format!("stack-level-{index}"));
        assert!(
            app.wait_until(|_| displayed() == expected),
            "{:?} expected {expected:?}, got {:?}",
            app.error(),
            displayed()
        );
        assert!(!app.shown("comparison-panel"));
        // Opened again, the level it shows is the one that stands out.
        app.click("workspace-stack");
        assert!(app.wait_until(|app| app.shown(&format!("stack-level-{index}"))));
        app.frames(16);
        assert_eq!(marked(&app), [index], "after picking level {index}");
        app.keys("Escape");
        assert!(app.wait_until(|app| !app.shown("stack-level-3")));
    }
    // A read that lands while the stack is open moves the mark there.
    app.click("workspace-stack");
    assert!(app.wait_until(|app| app.shown("stack-level-3")));
    let top = Comparison::Range {
        base: CommitId::new("bbbbbbbbbbbb2222"),
        head: Some(CommitId::new("3333333333333333")),
    };
    // The keyboard on that level: the mark it gains keeps its button.
    for _ in 0..8 {
        if app.ui.input.focused() == app.find("stack-level-3") {
            break;
        }
        app.keys("Tab");
        app.frames(1);
    }
    let focused = app.find("stack-level-3");
    assert_eq!(app.ui.input.focused(), focused, "Tab never reached level 3");
    desktop.apply(Msg::SelectComparison(top.clone()));
    assert!(app.wait_until(|_| displayed() == top));
    app.frames(4);
    assert!(app.shown("stack-level-3"), "the stack closed");
    assert_eq!(marked(&app), [3]);
    assert_eq!(
        app.find("stack-level-3"),
        focused,
        "the marked row was built again"
    );
    assert_eq!(
        app.ui.input.focused(),
        focused,
        "the focus left the marked row"
    );
    let title = app.text("stack-level-3");
    // A refresh that drops a level below: the open stack follows, and the
    // mark stays with its bookmark, now one row down the list.
    {
        let mut state = desktop.state.borrow_mut();
        let stack = state
            .open
            .as_mut()
            .and_then(|open| open.stack.as_mut())
            .expect("a stack");
        stack.levels.remove(1);
        for level in &mut stack.levels[1..] {
            level.parent = level.parent.map(|parent| parent.saturating_sub(1));
        }
        stack.current -= 1;
    }
    desktop.publish();
    assert!(app.wait_until(|app| !app.shown("stack-level-3")));
    app.frames(4);
    assert_eq!(app.text("stack-level-2"), title);
    assert_eq!(marked(&app), [2]);
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("stack-level-2")));

    app.click("workspace-range");
    assert!(
        app.wait_until(|app| app.shown("comparison-panel")),
        "{:?}",
        app.error()
    );
    let before = displayed();
    app.keys("Escape");
    assert!(app.wait_until(|app| !app.shown("comparison-panel")));
    assert_eq!(displayed(), before);
    assert_eq!(app.error(), None);
}

#[test]
fn stack_branch_child_connector_hangs_from_its_branch_marker() {
    let mut harness = harness();
    let base = CommitId::new("aaaaaaaaaaaa1111");
    let node = |commit: &str, parent: &str, label: &str| StackNode {
        commit: CommitId::new(commit),
        parents: vec![CommitId::new(parent)],
        description: format!("feat({label}) change"),
        refs: vec![label.into()],
        workspaces: vec![],
        empty: false,
    };
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").stack = Some(StackGraph {
        base: base.clone(),
        base_name: "main".into(),
        base_refs: Vec::new(),
        head: CommitId::new("bbbbbbbbbbbb2222"),
        nodes: vec![
            node("bbbbbbbbbbbb2222", base.as_str(), "layers"),
            node("2222222222222222", "bbbbbbbbbbbb2222", "beta"),
            node("3333333333333333", "2222222222222222", "beta-child"),
            node("4444444444444444", "bbbbbbbbbbbb2222", "Alpha"),
        ],
    });
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(vec![workspace("stacked", "bbbbbbbbbbbb2222")]);
    let (_, mut app) = mount_shell_at(&harness, Some((760., 500.)));
    app.ui.scene.borrow_mut().resize(760., 500.);
    assert!(
        app.wait_until(|app| app.shown("workspace-stacked")),
        "{:?}",
        app.error()
    );
    app.click("workspace-stacked");
    assert!(
        app.wait_until(|app| app.shown("workspace-stack")),
        "{:?}",
        app.error()
    );
    app.click("workspace-stack");
    assert!(app.wait_until(|app| app.shown("stack-level-3")));

    let branch_marker = app.bounds("stack-marker-3");
    let child_connector = app.bounds("stack-connector-4");
    let spine = app.bounds("stack-spine-1-above");
    let near = |a: f32, b: f32| (a - b).abs() < 0.02;
    assert!(
        app.find("stack-spine-4").is_none(),
        "the topmost row has only a branch-to-branch edge"
    );
    // The context menu's panel with denser rows: 24 pt rows 6 pt inside a 264 pt panel.
    let panel = app.bounds("stack-timeline");
    let branch_row = app.bounds("stack-level-3");
    assert!(near(branch_row.height, 24.), "row {branch_row:?}");
    assert!(near(panel.width, 264. - 12.), "panel content {panel:?}");
    // The parent's line comes up the spine and turns right into the branch ring through a
    // quarter circle: the arc's box starts at the spine's left edge and the horizontal
    // line's top edge, and the spine starts where the arc ends.
    let top_spine = app.bounds("stack-spine-3");
    let elbow = app.bounds("stack-connector-3");
    let center = branch_marker.y + branch_marker.height / 2.;
    assert!(near(elbow.x, top_spine.x), "{elbow:?} {top_spine:?}");
    assert!(near(elbow.y, center - 0.5), "{elbow:?} at {center}");
    assert!(
        near(elbow.x + elbow.width, branch_marker.x),
        "{elbow:?} {branch_marker:?}"
    );
    assert!(
        near(top_spine.y, elbow.y + elbow.height),
        "{top_spine:?} {elbow:?}"
    );
    assert!(app.find("stack-connector-3-arc").is_some());
    // Down the spine, every piece starts where the one above ends or, on a row whose
    // marker sits on the spine, at that ring's bottom: lines never cross a ring.
    let mut bottom = top_spine.y + top_spine.height;
    for index in (0..=2).rev() {
        let through = format!("stack-spine-{index}");
        if app.find(&through).is_some() {
            // A branch row: its marker sits off the spine, which runs straight past it.
            let piece = app.bounds(&through);
            assert!(
                near(piece.y, bottom),
                "spine pieces must tile: {piece:?} after {bottom}"
            );
            bottom = piece.y + piece.height;
            continue;
        }
        let marker = app.bounds(&format!("stack-marker-{index}"));
        let above = app.bounds(&format!("stack-spine-{index}-above"));
        assert!(
            near(above.y, bottom),
            "spine pieces must tile: {above:?} after {bottom}"
        );
        assert!(
            near(above.y + above.height, marker.y),
            "the spine {above:?} runs into the ring {marker:?}"
        );
        if index == 0 {
            assert!(app.find("stack-spine-0-below").is_none());
            break;
        }
        let below = app.bounds(&format!("stack-spine-{index}-below"));
        assert!(
            near(below.y, marker.y + marker.height),
            "the spine {below:?} starts inside the ring {marker:?}"
        );
        bottom = below.y + below.height;
    }
    let branch_center_x = branch_marker.x + branch_marker.width / 2.;
    let spine_center_x = spine.x + spine.width / 2.;
    assert!(
        near(
            child_connector.x + child_connector.width / 2.,
            branch_center_x
        ),
        "the child connector {child_connector:?} hangs from the branch marker {branch_marker:?}, not the spine at {spine_center_x}"
    );
    assert!(
        !near(branch_center_x, spine_center_x),
        "the branch marker must sit off the main spine"
    );
    assert!(
        near(child_connector.y + child_connector.height, branch_marker.y),
        "the child connector {child_connector:?} ends at the branch marker's ring {branch_marker:?}"
    );
    let child_marker = app.bounds("stack-marker-4");
    assert!(
        near(child_connector.y, child_marker.y + child_marker.height),
        "the child connector {child_connector:?} starts at its own ring's bottom {child_marker:?}"
    );
}

#[test]
fn slow_parents_read_coalesces_two_head_changes_into_one_follow_up() {
    let mut harness = harness();
    let vcs = Arc::get_mut(&mut harness.vcs).expect("unique vcs");
    vcs.workspaces = Ok(["base", "child"]
        .map(|name| workspace(name, "bbbbbbbbbbbb2222"))
        .into());
    let calls = Arc::new(AtomicUsize::new(0));
    let worker_calls = calls.clone();
    let gate = Arc::new(Gate::default());
    let worker_gate = gate.clone();
    vcs.parents_read = Some(Box::new(move || {
        let first = worker_calls.fetch_add(1, Ordering::SeqCst) == 0;
        if first {
            worker_gate.wait();
        }
        BTreeMap::from([(
            "child".into(),
            WorkspaceParent {
                name: "base".into(),
                tip: CommitId::new(if first {
                    "1111111111111111"
                } else {
                    "3333333333333333"
                }),
            },
        )])
    }));
    let (desktop, mut app) = mount_shell_at(&harness, None);
    assert!(app.wait_until(|_| calls.load(Ordering::SeqCst) == 1));
    let poll = |head| {
        let mut listing = desktop.state.borrow().workspaces.clone();
        listing[1].workspace.head.commit = CommitId::new(head);
        desktop
            .state
            .borrow_mut()
            .accept_background(Msg::RepoLoaded(Ok((repo(), listing))))
            .unwrap_or_default()
    };
    let mut overlapping_reads = 0;
    for head in ["2222222222222222", "3333333333333333"] {
        let effects = poll(head);
        overlapping_reads += effects
            .iter()
            .filter(|effect| matches!(effect, Effect::LoadParents { .. }))
            .count();
        desktop.spawn_effects(effects);
    }
    gate.release();
    assert_eq!(
        overlapping_reads, 0,
        "a parents worker was queued before the first finished"
    );
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .parents
            .get("child")
            .is_some_and(|parent| parent.tip.as_str() == "3333333333333333")
    }));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert!(
        poll("3333333333333333")
            .iter()
            .all(|effect| !matches!(effect, Effect::LoadParents { .. })),
        "the follow-up should have used the newest listing"
    );
}

#[test]
fn stats_fanout_caps_workers_and_never_gates_foreground_work() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(["a", "b", "c", "d", "e"]
        .into_iter()
        .map(|name| workspace(name, "bbbbbbbbbbbb2222"))
        .collect());
    let in_flight = Arc::new(AtomicUsize::new(0));
    let max_in_flight = Arc::new(AtomicUsize::new(0));
    let started = Arc::new(Mutex::new(Vec::new()));
    let stats_started = started.clone();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Arc::new(Mutex::new(release_rx));
    let stats_in_flight = in_flight.clone();
    let stats_max = max_in_flight.clone();
    let stats_release = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |ws, snapshot| {
        if snapshot == Snapshot::Skip {
            let current = stats_in_flight.fetch_add(1, Ordering::SeqCst) + 1;
            stats_max.fetch_max(current, Ordering::SeqCst);
            stats_started
                .lock()
                .expect("started lock")
                .push(ws.name.clone());
            let _ = stats_release.lock().expect("release lock").recv();
            stats_in_flight.fetch_sub(1, Ordering::SeqCst);
            if ws.name == "c" {
                return Err("stats failed".to_string());
            }
        }
        Ok(diff_of(&format!("{}.rs", ws.name), "bbbbbbbbbbbb2222"))
    });
    let (desktop, mut app) = mount_shell_at(&harness, None);
    assert!(app.wait_until(|_| desktop.state.borrow().repo.ready().is_some()));
    let cap = super::STATS_FANOUT_WORKERS;
    assert!(app.wait_until(|_| started.lock().expect("started lock").len() == cap));
    let first = started.lock().expect("started lock").clone();
    assert!(first.iter().any(|name| name == "a"));
    assert!(first.iter().any(|name| name == "b"));
    assert!(first.iter().any(|name| name == "c"));
    assert!(first.iter().any(|name| name == "d"));
    assert_eq!(in_flight.load(Ordering::SeqCst), cap);
    assert_eq!(max_in_flight.load(Ordering::SeqCst), cap);

    // Discovery replaces the workspace still waiting behind the cap.
    let mut listing = desktop.state.borrow().workspaces.clone();
    listing[4].workspace = workspace("f", "bbbbbbbbbbbb2222");
    let effects = desktop
        .state
        .borrow_mut()
        .accept_background(Msg::RepoLoaded(Ok((repo(), listing))))
        .expect("changed listing");
    desktop.spawn_effects(effects);
    let deadline = Instant::now() + Duration::from_millis(80);
    while Instant::now() < deadline {
        app.frames(1);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        started.lock().expect("started lock").len(),
        cap,
        "a stats worker started past the cap"
    );
    assert_eq!(in_flight.load(Ordering::SeqCst), cap);

    desktop.apply(Msg::OpenWorkspace("a".into()));
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.diff.ready().is_some())
    }));
    desktop.apply(Msg::SetReviewed {
        workspace: "a".into(),
        reviewed: true,
    });
    assert!(app.wait_until(|_| harness.log.contains("review.save:a")));
    assert_eq!(in_flight.load(Ordering::SeqCst), cap);

    for _ in 0..cap {
        release_tx.send(()).expect("release a blocked worker");
    }
    assert!(app.wait_until(|_| started.lock().expect("started lock").len() == cap + 1));
    assert!(max_in_flight.load(Ordering::SeqCst) <= cap);
    release_tx.send(()).expect("release last worker");
    assert!(app.wait_until(|_| {
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .all(|entry| matches!(entry.stats, Load::Ready(_) | Load::Failed(_)))
    }));
    assert_eq!(max_in_flight.load(Ordering::SeqCst), cap);
    let mut started = started.lock().expect("started lock").clone();
    started.sort();
    assert_eq!(started, vec!["a", "b", "c", "d", "f"]);
    let state = desktop.state.borrow();
    let failed: Vec<&str> = state
        .workspaces
        .iter()
        .filter(|entry| matches!(entry.stats, Load::Failed(_)))
        .map(|entry| entry.workspace.name.as_str())
        .collect();
    assert_eq!(failed, vec!["c"]);
}

#[test]
fn replacing_the_project_drops_queued_stats_and_ignores_stale_results() {
    let mut harness = harness();
    Arc::get_mut(&mut harness.vcs)
        .expect("unique vcs")
        .workspaces = Ok(["old-a", "old-b", "old-c", "old-d"]
        .into_iter()
        .map(|name| workspace(name, "bbbbbbbbbbbb2222"))
        .collect());
    let started = Arc::new(Mutex::new(Vec::new()));
    let stats_started = started.clone();
    let (release_tx, release_rx) = mpsc::channel();
    let release = Arc::new(Mutex::new(release_rx));
    let stats_release = release.clone();
    Arc::get_mut(&mut harness.vcs).expect("unique vcs").diff = Box::new(move |ws, snapshot| {
        if snapshot == Snapshot::Skip {
            stats_started
                .lock()
                .expect("started lock")
                .push(ws.name.clone());
            let _ = stats_release.lock().expect("release lock").recv();
        }
        Ok(diff_of(&format!("{}.rs", ws.name), "bbbbbbbbbbbb2222"))
    });
    let (desktop, mut app) = mount_shell_at(&harness, None);
    assert!(app.wait_until(|_| {
        let state = desktop.state.borrow();
        state.repo.ready().is_some() && state.config.ready().is_some()
    }));
    let cap = super::STATS_FANOUT_WORKERS;
    assert!(app.wait_until(|_| started.lock().expect("started lock").len() == cap));
    {
        let started = started.lock().expect("started lock");
        assert!(started.iter().all(|name| name.starts_with("old-")));
    }

    let other = Repo {
        root: PathBuf::from("/other"),
        name: "other".into(),
    };
    let entries: Vec<WorkspaceEntry> = ["new-a", "new-b", "new-c"]
        .into_iter()
        .map(|name| WorkspaceEntry {
            workspace: workspace(name, "bbbbbbbbbbbb2222"),
            review: WorkspaceReview::default(),
            review_error: None,
            threads: Vec::new(),
            stats: Load::Idle,
        })
        .collect();
    desktop.apply(Msg::RepoLoaded(Ok((other, entries))));
    let deadline = Instant::now() + Duration::from_millis(80);
    while Instant::now() < deadline {
        app.frames(1);
        thread::sleep(Duration::from_millis(5));
    }
    assert_eq!(
        started.lock().expect("started lock").len(),
        cap,
        "new project stats bypassed the old active workers"
    );

    let new_ready = |desktop: &Desktop| {
        let state = desktop.state.borrow();
        state.workspaces.len() == 3
            && state.workspaces.iter().all(|entry| {
                entry.workspace.name.starts_with("new-") && matches!(entry.stats, Load::Ready(_))
            })
    };
    assert!(
        drive_blocked(&mut app, &release_tx, || new_ready(&desktop)),
        "new project stats after {cap} old workers: started {:?}, workspaces {:?}",
        started.lock().expect("started lock"),
        desktop
            .state
            .borrow()
            .workspaces
            .iter()
            .map(|entry| (entry.workspace.name.clone(), format!("{:?}", entry.stats)))
            .collect::<Vec<_>>()
    );
    let overview_ready = |desktop: &Desktop| {
        desktop.state.borrow().projects.iter().any(|slot| {
            slot.overview.ready().is_some_and(|overview| {
                overview.workspaces.len() == 4
                    && overview.workspaces.iter().all(|entry| {
                        entry.workspace.name.starts_with("old-") && entry.stats.ready().is_some()
                    })
            })
        })
    };
    assert!(
        drive_blocked(&mut app, &release_tx, || overview_ready(&desktop)),
        "demoted project stats stayed blocked: {:?}",
        started.lock().expect("started lock")
    );
    let started = started.lock().expect("started lock");
    assert!(
        started
            .iter()
            .filter(|name| name.starts_with("new-"))
            .count()
            >= 3
    );
    assert!(
        started
            .iter()
            .filter(|name| name.starts_with("old-"))
            .count()
            >= cap + 4
    );
}

/// Unblock stats workers until `done`. A later read can start only after an
/// earlier one leaves the fan-out, so releases have to follow the workers.
fn drive_blocked(
    app: &mut TestApp,
    release: &mpsc::Sender<()>,
    mut done: impl FnMut() -> bool,
) -> bool {
    let deadline = Instant::now() + Duration::from_secs(4);
    while Instant::now() < deadline {
        if done() {
            return true;
        }
        release.send(()).expect("release a blocked stats worker");
        app.frames(1);
    }
    done()
}

#[test]
fn collapse_all_folds_every_file_keeps_the_read_file_and_expands_back() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff =
        Box::new(|_, _| Ok(tall_diff("a", 40)));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 420.)));
    app.ui.scene.borrow_mut().resize(1000., 420.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| {
        app.error().is_none() && app.find(r#"#diff-list >> "f00.rs""#).is_some()
    }));
    let (button, filter) = (app.bounds("collapse-all"), app.bounds("filter"));
    assert_eq!(button.x + button.width, filter.x + filter.width - 8.);
    app.scroll("diff-list", 620.);
    app.frames(3);
    let reading = app.text("diff-sticky");

    click_to_first_paint(&mut app, r#"role:button "Colapsar todo""#);
    assert!(app.handle.find("diff-collapsing-body").is_some());
    let collapsed = |desktop: &Desktop| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .map_or(0, |open| open.collapsed.len())
    };
    assert!(app.wait_until(|_| collapsed(&desktop) == 40));
    assert!(app.wait_until(|app| app.find(r#"role:button "Expandir todo""#).is_some()));
    app.frames(4);
    assert_eq!(
        app.text("diff-sticky"),
        reading,
        "the read file left the top"
    );

    app.click(r#"role:button "Expandir todo""#);
    assert!(app.wait_until(|_| collapsed(&desktop) == 0));
    assert!(app.wait_until(|app| app.find(r#"role:button "Colapsar todo""#).is_some()));
}

#[path = "tests/files.rs"]
mod files;
mod map;
mod review_end;

#[test]
fn clicking_a_file_path_folds_and_unfolds_it_without_a_status_label() {
    let mut fixture = harness();
    Arc::get_mut(&mut fixture.vcs).expect("unique vcs").diff = Box::new(|_, _| Ok(code_diff()));
    let (desktop, mut app) = mount_shell_at(&fixture, Some((1000., 600.)));
    app.ui.scene.borrow_mut().resize(1000., 600.);
    assert!(app.wait_until(|app| app.shown("workspace-a")));
    app.click("workspace-a");
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "added""#).is_some()));
    // One file is modified and the other new.
    for label in ["Modificado", "Nuevo", "Añadido"] {
        assert!(
            app.find(&format!(r#"#diff-list >> "{label}""#)).is_none(),
            "{label}"
        );
    }
    let b_row = desktop
        .state
        .borrow()
        .open
        .as_ref()
        .and_then(|open| open.rows.row_of_file(1))
        .expect("b.rs header")
        + 1;
    let collapsed = |desktop: &Desktop| {
        desktop
            .state
            .borrow()
            .open
            .as_ref()
            .is_some_and(|open| open.collapsed.iter().any(|p| p.as_str() == "src/b.rs"))
    };

    let name = format!(r#"#diff-list row {b_row} >> "b.rs""#);
    let underline = |app: &mut TestApp| {
        let node = app.find(&name).expect("path text");
        app.ui.scene.borrow().font(node).underline.is_some()
    };
    assert!(!underline(&mut app), "the path is not underlined at rest");
    app.hover(&name);
    assert!(
        app.wait_until(|app| underline(app)),
        "hover underlines the path"
    );

    // The path button holds the name, so the click lands on the text.
    app.click(&format!(r#"#diff-list row {b_row} >> "b.rs""#));
    assert!(app.wait_until(|_| collapsed(&desktop)));
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "two""#).is_none()));

    app.click(&format!(r#"#diff-list row {b_row} >> "b.rs""#));
    assert!(app.wait_until(|_| !collapsed(&desktop)));
    assert!(app.wait_until(|app| app.find(r#"#diff-list >> "two""#).is_some()));
}
