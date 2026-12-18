//! The images of the open guide. A bundled UI reads nothing from the disk, so Reviu reads
//! them and hands them to the script under the name the model publishes.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, Sender};

use reviu_core::app::state::{AppState, GuideLoad, ResolvedGuide};
use reviu_core::domain::guide::{GuideDraft, Visual};
use zgx_script::ScriptHost;

struct Ready {
    name: String,
    ok: bool,
    install: Box<dyn FnOnce(&ScriptHost) + Send>,
}

pub(super) struct GuideImages {
    host: ScriptHost,
    guide: Option<Arc<ResolvedGuide>>,
    shown: BTreeSet<String>,
    inflight: BTreeSet<String>,
    sender: Sender<Ready>,
    incoming: Receiver<Ready>,
}

impl GuideImages {
    pub(super) fn new(host: &ScriptHost) -> Self {
        let (sender, incoming) = mpsc::channel();
        Self {
            host: host.clone(),
            guide: None,
            shown: BTreeSet::new(),
            inflight: BTreeSet::new(),
            sender,
            incoming,
        }
    }

    pub(super) fn queue_ready(&mut self) {
        self.drain();
    }

    fn drain(&mut self) {
        while let Ok(ready) = self.incoming.try_recv() {
            self.inflight.remove(&ready.name);
            if ready.ok {
                (ready.install)(&self.host);
                self.shown.insert(ready.name);
            }
        }
    }

    /// Decoding runs off the UI thread. `wake` runs on that worker when an image is ready.
    pub(super) fn queue(
        &mut self,
        state: &AppState,
        dir: Option<&Path>,
        wake: &Arc<dyn Fn() + Send + Sync>,
    ) {
        self.drain();
        let Some(GuideLoad::Ready(resolved)) = state.open.as_ref().map(|open| &open.guide_load)
        else {
            return;
        };
        let Some(dir) = dir else {
            return;
        };
        if self
            .guide
            .as_ref()
            .is_some_and(|guide| Arc::ptr_eq(guide, resolved))
        {
            return;
        }
        self.guide = Some(Arc::clone(resolved));
        let mut shown = BTreeSet::new();
        for file in files(&resolved.guide.guide) {
            let path = dir.join(file);
            let name = path.to_string_lossy().into_owned();
            // The store names an image after its content: the same name is the same image.
            if self.shown.contains(&name) || self.inflight.contains(&name) {
                if self.shown.contains(&name) {
                    shown.insert(name);
                }
                continue;
            }
            self.inflight.insert(name.clone());
            let sender = self.sender.clone();
            let wake = Arc::clone(wake);
            std::thread::spawn(move || {
                let image = std::fs::read(&path).ok().and_then(|bytes| {
                    let bytes: Arc<[u8]> = Arc::from(bytes.into_boxed_slice());
                    zgx_gpu::assets::decode_image_kept(bytes).ok()
                });
                let ok = image.is_some();
                let _ = sender.send(Ready {
                    name: name.clone(),
                    ok,
                    install: Box::new(move |host| {
                        if let Some(image) = image {
                            host.image(&name, Some(image));
                        }
                    }),
                });
                wake();
            });
        }
        for name in self.shown.difference(&shown) {
            self.host.image(name, None);
        }
        self.shown = shown;
    }
}

fn files(guide: &GuideDraft) -> impl Iterator<Item = &str> {
    guide
        .stops
        .iter()
        .flat_map(|stop| {
            let context = stop.context.iter().filter_map(|item| item.visual.as_ref());
            stop.visual.iter().chain(context)
        })
        .filter_map(|visual| match visual {
            Visual::Images(images) => Some(&images.items),
            _ => None,
        })
        .flatten()
        .map(|image| image.file.as_str())
}
