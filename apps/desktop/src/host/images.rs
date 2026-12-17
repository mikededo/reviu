//! The images of the open guide. A bundled UI reads nothing from the disk, so Reviu reads
//! them and hands them to the script under the name the model publishes.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;

use reviu_core::app::state::{AppState, GuideLoad, ResolvedGuide};
use reviu_core::domain::guide::{GuideDraft, Visual};
use zgx_script::ScriptHost;

pub(super) struct GuideImages {
    host: ScriptHost,
    guide: Option<Arc<ResolvedGuide>>,
    shown: BTreeSet<String>,
}

impl GuideImages {
    pub(super) fn new(host: &ScriptHost) -> Self {
        Self {
            host: host.clone(),
            guide: None,
            shown: BTreeSet::new(),
        }
    }

    /// Without a guide the last images stay: its screen may still be on its way out.
    pub(super) fn sync(&mut self, state: &AppState, dir: Option<&Path>) {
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
            if self.shown.contains(&name) {
                shown.insert(name);
                continue;
            }
            // A missing or broken one keeps the placeholder of the figure.
            let image = std::fs::read(&path)
                .ok()
                .and_then(|bytes| zgx_gpu::assets::decode_image_kept(bytes.into()).ok());
            if let Some(image) = image {
                self.host.image(&name, Some(image));
                shown.insert(name);
            }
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
