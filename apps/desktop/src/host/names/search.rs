use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use reviu_core::app::state::names::{Message, Work, has_site};
use reviu_core::domain::files::{FileContent, FileText};
use reviu_core::domain::names::{Language, NameEnd, NameEvent, NameQuery, NameSite};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{DiffRange, RepoPath, Workspace};
use reviu_core::ports::{PortError, SourceTree, Vcs};
use reviu_names::{Names, Versions};

use crate::host::{AppState, Msg, Queue, Reply, Route};

const SITE_BATCH: usize = 256;

/// The first sites go at once; the rest wait for each other, so thousands do
/// not repaint the window one by one.
#[derive(Default)]
pub(in crate::host) struct Batches {
    held: Vec<NameSite>,
    started: bool,
}

impl Batches {
    pub fn add(&mut self, sites: Vec<NameSite>) -> Option<Vec<NameSite>> {
        self.held.extend(sites);
        let ready = !std::mem::replace(&mut self.started, true) || self.held.len() >= SITE_BATCH;
        ready.then(|| std::mem::take(&mut self.held))
    }
}

/// Runs the work names ask for on its own threads. A stopped search may still
/// be ending when the next one starts. The last range's file lists are kept.
#[derive(Default)]
pub(in crate::host) struct Searches {
    engine: OnceLock<Arc<Names>>,
    trees: RefCell<Option<Arc<SourceVersions>>>,
    running: RefCell<Option<(u64, Arc<AtomicBool>)>>,
}

impl Searches {
    pub fn submit(&self, work: Work, vcs: Arc<dyn Vcs>, replies: Arc<Queue<Reply>>) {
        match work {
            Work::Stop(request) => {
                if self
                    .running
                    .borrow()
                    .as_ref()
                    .is_some_and(|(active, _)| *active == request)
                {
                    self.stop();
                }
            }
            Work::Search {
                request,
                workspace,
                range,
                changed,
                query,
            } => {
                let trees = self.versions(workspace, range);
                self.find(request, query, changed, trees, vcs, replies);
            }
            Work::Open {
                request,
                workspace,
                range,
                side,
                site,
            } => {
                let trees = self.versions(workspace, range);
                std::thread::spawn(move || {
                    let result = trees.read_site(side, &site, vcs.as_ref());
                    replies.push(Reply::Msg(Msg::Names(Box::new(Message::File {
                        request,
                        result,
                    }))));
                });
            }
        }
    }

    fn find(
        &self,
        request: u64,
        query: NameQuery,
        changed: Vec<RepoPath>,
        trees: Arc<SourceVersions>,
        vcs: Arc<dyn Vcs>,
        replies: Arc<Queue<Reply>>,
    ) {
        let stop = Arc::new(AtomicBool::new(false));
        *self.running.borrow_mut() = Some((request, stop.clone()));
        let engine = self.engine.get_or_init(Arc::default).clone();
        std::thread::spawn(move || {
            let reply = |events, end| {
                replies.push(Reply::Msg(Msg::Names(Box::new(Message::Answer {
                    request,
                    events,
                    end,
                }))));
            };
            if stop.load(Ordering::Relaxed) {
                reply(Vec::new(), Some(Ok(NameEnd::Stopped)));
                return;
            }
            let mut batches = Batches::default();
            let result = trees.tree(Side::New, vcs.as_ref()).and_then(|new| {
                let old = || trees.tree(Side::Old, vcs.as_ref());
                let versions = Versions {
                    new,
                    old: &old,
                    changed: &changed,
                };
                engine.find(&query, &versions, &stop, &mut |event| match event {
                    NameEvent::Heading(_) => reply(vec![event], None),
                    NameEvent::Sites(sites) => {
                        if let Some(sites) = batches.add(sites) {
                            reply(vec![NameEvent::Sites(sites)], None);
                        }
                    }
                })
            });
            drop(trees);
            let tail = if batches.held.is_empty() {
                Vec::new()
            } else {
                vec![NameEvent::Sites(batches.held)]
            };
            reply(tail, Some(result.map_err(|error| error.to_string())));
        });
    }

    fn versions(&self, workspace: Workspace, range: DiffRange) -> Arc<SourceVersions> {
        let mut slot = self.trees.borrow_mut();
        if let Some(cached) = slot
            .as_ref()
            .filter(|cached| cached.is_for(&workspace) && cached.range == range)
        {
            return Arc::clone(cached);
        }
        let sources = Arc::new(SourceVersions {
            workspace,
            range,
            new: Mutex::default(),
            old: Mutex::default(),
        });
        *slot = Some(sources.clone());
        sources
    }

    pub fn clear_trees(&self) {
        self.trees.borrow_mut().take();
    }

    pub fn reconcile_trees(&self, state: &AppState) {
        if self.trees.borrow().as_ref().is_some_and(|sources| {
            !matches!(&state.route, Route::Workspace { name, .. } if name == &sources.workspace.name)
                || !state.workspaces.iter().any(|entry| sources.is_for(&entry.workspace))
        }) {
            self.clear_trees();
        }
    }

    pub fn stop(&self) {
        if let Some((_, flag)) = self.running.borrow_mut().take() {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

struct SourceVersions {
    workspace: Workspace,
    range: DiffRange,
    new: Mutex<Option<Arc<dyn SourceTree>>>,
    old: Mutex<Option<Arc<dyn SourceTree>>>,
}

impl SourceVersions {
    fn is_for(&self, workspace: &Workspace) -> bool {
        self.workspace.path == workspace.path
            && self.workspace.name == workspace.name
            && self.workspace.kind == workspace.kind
    }

    fn tree(&self, side: Side, vcs: &dyn Vcs) -> Result<Arc<dyn SourceTree>, PortError> {
        let (slot, revision) = match side {
            Side::Old => (&self.old, &self.range.base),
            Side::New => (&self.new, &self.range.head),
        };
        let mut slot = slot
            .lock()
            .map_err(|error| PortError::InvalidData(error.to_string()))?;
        if let Some(tree) = &*slot {
            return Ok(tree.clone());
        }
        let tree = vcs.source_tree(&self.workspace, revision, &|path| {
            Language::of(path).is_some()
        })?;
        *slot = Some(tree.clone());
        Ok(tree)
    }

    fn text(&self, side: Side, path: &RepoPath, vcs: &dyn Vcs) -> Option<String> {
        let tree = self.tree(side, vcs).ok()?;
        let index = tree
            .files()
            .binary_search_by(|file| file.path.cmp(path))
            .ok()?;
        let mut reader = tree.reader().ok()?;
        let bytes = reader.read(index).ok()??;
        String::from_utf8(bytes.to_vec()).ok()
    }

    fn read_site(
        &self,
        side: Side,
        site: &NameSite,
        vcs: &dyn Vcs,
    ) -> Result<Arc<FileContent>, String> {
        self.text(side, &site.path, vcs)
            .ok_or_else(|| "No se pudo leer esta versión del archivo".to_owned())
            .and_then(|text| {
                let text = FileText::new(text);
                if site
                    .line
                    .checked_sub(1)
                    .and_then(|line| text.line(line as usize))
                    .is_some_and(|line| has_site(line, site))
                {
                    Ok(Arc::new(FileContent::Text(text)))
                } else {
                    Err("El nombre ya no está en esta línea".to_owned())
                }
            })
    }
}
