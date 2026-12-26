use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};

use reviu_core::app::find::{FindSource, search_until_cancelled};
use reviu_core::app::state::Msg;

use zgx::compose::ViewHandle;
use zgx::scene::{NodeId, Rect, Scene};
use zgx_script::Value;

use super::{Desktop, Queue, Reply, as_text, as_u64};

pub(super) struct FindScene {
    root: ViewHandle,
    scene: Weak<RefCell<Scene>>,
}

impl Desktop {
    pub(crate) fn attach_find_scene(&self, root: ViewHandle, scene: &Rc<RefCell<Scene>>) {
        *self.find_scene.borrow_mut() = Some(FindScene {
            root,
            scene: Rc::downgrade(scene),
        });
    }
}

fn area_of(scene: &Scene, node: NodeId, start: usize, end: usize) -> Option<Rect> {
    scene.text_range_area(node, start..end).or_else(|| {
        scene
            .children(node)
            .iter()
            .find_map(|&node| area_of(scene, node, start, end))
    })
}

pub(super) fn match_box(desktop: &Desktop, arg: Value) -> Value {
    fn bounds(current: &FindScene, arg: &Value) -> Option<(Rect, Option<Rect>)> {
        let nodes = current.root.find_all(as_text(arg.field("id")?)?);
        let viewports = current.root.find_all(as_text(arg.field("viewport")?)?);
        let scene = current.scene.upgrade()?;
        let scene = scene.borrow();
        let laid_out = |id| {
            let rect = scene.bounds(id);
            (rect.width > 0. && rect.height > 0.).then_some(rect)
        };
        let start = as_u64(arg.field("start")?)? as usize;
        let end = as_u64(arg.field("finish")?)? as usize;
        // A virtual row may already have its id but not have been placed yet.
        let area = nodes.into_iter().find_map(|node| {
            laid_out(node)?;
            area_of(&scene, node, start, end).filter(|area| area.width > 0. && area.height > 0.)
        })?;
        Some((area, viewports.into_iter().find_map(laid_out)))
    }
    let current = desktop.find_scene.borrow();
    let Some((rect, viewport)) = current.as_ref().and_then(|current| bounds(current, &arg)) else {
        return Value::Nil;
    };
    Value::record([
        ("x", Value::Num(f64::from(rect.x))),
        ("y", Value::Num(f64::from(rect.y))),
        ("width", Value::Num(f64::from(rect.width))),
        ("height", Value::Num(f64::from(rect.height))),
        (
            "left",
            viewport.map_or(Value::Nil, |rect| Value::Num(f64::from(rect.x))),
        ),
        (
            "right",
            viewport.map_or(Value::Nil, |rect| {
                Value::Num(f64::from(rect.x + rect.width))
            }),
        ),
    ])
}

struct Job {
    request: u64,
    query: String,
    source: Arc<FindSource>,
}

#[derive(Default)]
struct Slot {
    running: bool,
    pending: Option<Job>,
}

#[derive(Default)]
pub(super) struct FindWorker {
    request: Arc<AtomicU64>,
    slot: Arc<Mutex<Slot>>,
}

impl FindWorker {
    pub(super) fn retain(&self, request: u64) {
        if self.request.swap(request, Relaxed) != request {
            self.slot.lock().expect("find worker slot poisoned").pending = None;
        }
    }

    #[cfg(test)]
    pub(super) fn retained_request(&self) -> u64 {
        self.request.load(Relaxed)
    }

    pub(super) fn submit(
        &self,
        request: u64,
        query: String,
        source: Arc<FindSource>,
        results: Arc<Queue<Reply>>,
    ) {
        let mut slot = self.slot.lock().expect("find worker slot poisoned");
        if self.request.load(Relaxed) != request {
            return;
        }
        slot.pending = Some(Job {
            request,
            query,
            source,
        });
        if slot.running {
            return;
        }
        slot.running = true;
        let slot = self.slot.clone();
        let latest = self.request.clone();
        std::thread::spawn(move || {
            loop {
                let job = {
                    let mut slot = slot.lock().expect("find worker slot poisoned");
                    let Some(job) = slot.pending.take() else {
                        slot.running = false;
                        break;
                    };
                    job
                };
                let cancelled = || latest.load(Relaxed) != job.request;
                if let Some(result) = search_until_cancelled(&job.source, &job.query, cancelled) {
                    results.push(Reply::Msg(Msg::FindMatches {
                        request: job.request,
                        result,
                    }));
                }
            }
        });
    }
}

impl Drop for FindWorker {
    fn drop(&mut self) {
        self.retain(0);
    }
}
