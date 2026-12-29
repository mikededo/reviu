use std::collections::{HashMap, VecDeque};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use reviu_core::app::references::{mentions, reference};
use reviu_core::app::state::Msg;
use reviu_core::domain::files::FileContent;
use reviu_core::domain::markdown::{
    Destination, MAX_IMAGE_BYTES, destination, relative_path, split_front_matter,
};
use reviu_core::domain::workspace::Workspace;
use zgx::task::latest;
use zgx_script::{ScriptHost, Value};

use super::{Desktop, Reply, as_text, as_u64};
use crate::{model, syntax};

const MAX_IMAGES: usize = 8;
// What zgx parses with, so that both read the same blocks.
const PARSER_OPTIONS: Options = Options::ENABLE_TABLES
    .union(Options::ENABLE_STRIKETHROUGH)
    .union(Options::ENABLE_TASKLISTS);
const MAX_FENCE_BYTES: usize = 64 * 1024;
const MAX_HIGHLIGHT_BYTES: usize = 512 * 1024;
const WORKERS: usize = 2;

#[cfg(target_os = "macos")]
const NONBLOCK: i32 = 0x0004;
#[cfg(target_os = "linux")]
const NONBLOCK: i32 = 0x0800;

type Deliver = Box<dyn FnOnce(&Desktop) + Send>;
type Work = Box<dyn FnOnce(&AtomicBool) -> Deliver + Send>;

struct Job {
    mount: u64,
    run: Work,
}

pub(super) struct Finished {
    mount: u64,
    deliver: Deliver,
}

struct Mount {
    workspace: Option<Workspace>,
    document: Option<String>,
    page: Option<String>,
    cancelled: Arc<AtomicBool>,
    images: Vec<PathBuf>,
    highlight_bytes: usize,
    next_fence: u64,
    highlights: HashMap<u64, syntax::HighlightedFile>,
}

pub(super) struct Markdown {
    host: ScriptHost,
    serial: u64,
    mounts: HashMap<u64, Mount>,
    pending: VecDeque<Job>,
    running: usize,
    #[cfg(test)]
    pub(super) image_loads: usize,
}

impl Markdown {
    pub(super) fn new(host: &ScriptHost) -> Self {
        Self {
            host: host.clone(),
            serial: 0,
            mounts: HashMap::new(),
            pending: VecDeque::new(),
            running: 0,
            #[cfg(test)]
            image_loads: 0,
        }
    }
}

pub(super) fn register<F: Fn(Value) -> Value + 'static>(
    host: &ScriptHost,
    desktop: &Rc<Desktop>,
    call: &impl Fn(fn(&Desktop, Value) -> Value) -> F,
) {
    host.function("files.markdown", call(Desktop::files_markdown));
    host.function("markdown.mount", call(Desktop::mount_markdown));
    host.function("markdown.unmount", call(Desktop::unmount_markdown));
    host.function("markdown.link", call(Desktop::markdown_link));
    host.function("markdown.mentions", call(Desktop::markdown_mentions));
    host.function("markdown.activate", call(Desktop::activate_markdown_link));
    host.function("markdown.image", call(Desktop::markdown_image));
    host.function("markdown.image_links", |text| {
        as_text(&text).map_or(Value::Nil, image_links)
    });
    let weak = Rc::downgrade(desktop);
    host.async_action("markdown.open_image_link", move |arg| {
        let url = weak.upgrade().and_then(|desktop| {
            (desktop.activate_markdown_link(arg.clone()) == Value::Bool(true))
                .then(|| {
                    arg.field("href")
                        .and_then(as_text)
                        .map(|href| href.trim().to_owned())
                })
                .flatten()
        });
        async move {
            if let Some(url) = url {
                super::browser::open(url).await;
            }
            Ok(Value::Nil)
        }
    });
    host.function(
        "markdown.highlight_rows",
        call(Desktop::markdown_highlight_rows),
    );
    let weak = Rc::downgrade(desktop);
    host.async_action("markdown.highlight", move |arg| {
        let desktop = weak.upgrade();
        async move {
            let Some(desktop) = desktop else {
                return Ok(Value::Nil);
            };
            let (send, mut receive) = latest();
            desktop.queue_markdown_code(&arg, move |fence| {
                send.send(fence);
            });
            drop(desktop);
            Ok(receive
                .recv()
                .await
                .map_or(Value::Nil, |id| Value::Num(id as f64)))
        }
    });
    let weak = Rc::downgrade(desktop);
    host.async_action("markdown.images", move |arg| {
        let desktop = weak.upgrade();
        async move {
            let Some(desktop) = desktop else {
                return Ok(Value::Nil);
            };
            let Some(mount) = as_u64(&arg) else {
                return Ok(Value::Nil);
            };
            let (send, mut receive) = latest();
            desktop.queue_markdown_images(mount, move || {
                send.send(());
            });
            drop(desktop);
            receive.recv().await;
            Ok(Value::Nil)
        }
    });
}

impl Desktop {
    fn files_markdown(&self, arg: Value) -> Value {
        let Some(path) = as_text(&arg) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(tab) = state
            .file_browser()
            .and_then(|browser| browser.active_file())
            .filter(|tab| {
                tab.path.as_str() == path && tab.markdown(state.settings.markdown_view).formatted
            })
        else {
            return Value::Nil;
        };
        let Some(FileContent::Text(text)) = tab.content.ready().map(AsRef::as_ref) else {
            return Value::Nil;
        };
        let text = text.as_str();
        let (front, body) = split_front_matter(text);
        let before = text[..text.len() - body.len()].matches('\n').count();
        let (kinds, lines) = source_lines(body, before + 1);
        Value::record([
            ("text", Value::from(body)),
            ("kinds", Value::from(kinds.as_str())),
            ("lines", Value::List(lines.into())),
            ("front", front.map_or(Value::Nil, Value::from)),
        ])
    }

    fn mount_markdown(&self, arg: Value) -> Value {
        let workspace = self.state.borrow().markdown_workspace().cloned();
        let mut markdown = self.markdown.borrow_mut();
        markdown.serial += 1;
        let id = markdown.serial;
        markdown.mounts.insert(
            id,
            Mount {
                workspace,
                document: arg.field("document").and_then(as_text).map(str::to_owned),
                page: arg.field("page").and_then(as_text).map(str::to_owned),
                cancelled: Arc::new(AtomicBool::new(false)),
                images: Vec::new(),
                highlight_bytes: 0,
                next_fence: 0,
                highlights: HashMap::new(),
            },
        );
        Value::Num(id as f64)
    }

    fn unmount_markdown(&self, id: Value) -> Value {
        let Some(id) = as_u64(&id) else {
            return Value::Nil;
        };
        let mut markdown = self.markdown.borrow_mut();
        if let Some(mount) = markdown.mounts.remove(&id) {
            mount.cancelled.store(true, Ordering::Relaxed);
            markdown.pending.retain(|job| job.mount != id);
            for index in 0..mount.images.len() {
                markdown.host.image(&image_name(id, index), None);
            }
        }
        Value::Nil
    }

    fn markdown_link(&self, arg: Value) -> Value {
        let markdown = self.markdown.borrow();
        let Some((_, mount, href)) = link_args(&markdown, &arg) else {
            return Value::Nil;
        };
        match link(mount, href) {
            Some(Destination::Web(url)) => {
                let found = mount.page.as_deref().and_then(|page| reference(url, page));
                let short = found.as_ref().and_then(|found| found.short.as_deref());
                Value::record([
                    ("target", Value::from(url)),
                    ("web", Value::Bool(true)),
                    (
                        "place",
                        found
                            .as_ref()
                            .map_or(Value::Nil, |found| Value::from(found.place.as_str())),
                    ),
                    ("short", short.map_or(Value::Nil, Value::from)),
                ])
            }
            Some(Destination::Local(path)) => {
                let root = mount.workspace.as_ref().map(|workspace| &workspace.path);
                root.map_or(Value::Nil, |root| {
                    Value::record([
                        (
                            "target",
                            Value::from(root.join(path).to_string_lossy().as_ref()),
                        ),
                        ("web", Value::Bool(false)),
                    ])
                })
            }
            None => Value::Nil,
        }
    }

    fn markdown_mentions(&self, arg: Value) -> Value {
        let markdown = self.markdown.borrow();
        let page = arg
            .field("mount")
            .and_then(as_u64)
            .and_then(|id| markdown.mounts.get(&id)?.page.as_deref());
        let (Some(page), Some(text)) = (page, arg.field("text").and_then(as_text)) else {
            return Value::Nil;
        };
        Value::List(
            mentions(text, page)
                .into_iter()
                .map(|mention| {
                    Value::record([
                        ("start", Value::Num(mention.at.start as f64)),
                        ("finish", Value::Num(mention.at.end as f64)),
                        ("url", Value::from(mention.url.as_str())),
                    ])
                })
                .collect(),
        )
    }

    fn activate_markdown_link(&self, arg: Value) -> Value {
        let markdown = self.markdown.borrow();
        let Some((id, mount, href)) = link_args(&markdown, &arg) else {
            return Value::Nil;
        };
        if !self
            .state
            .borrow()
            .markdown_workspace()
            .zip(mount.workspace.as_ref())
            .is_some_and(|(active, drawn)| {
                active.path == drawn.path && active.name == drawn.name && active.kind == drawn.kind
            })
        {
            return Value::Nil;
        }
        match link(mount, href) {
            Some(Destination::Web(_)) => return Value::Bool(true),
            Some(Destination::Local(path)) => {
                let Some(workspace) = mount.workspace.clone() else {
                    return Value::Nil;
                };
                drop(markdown);
                self.queue_markdown(id, move |_| {
                    let resolved = resolve_file(&workspace.path, &path);
                    Box::new(move |desktop| {
                        if let Some(path) = resolved {
                            desktop.apply(Msg::OpenMarkdownLink { workspace, path });
                        }
                    })
                });
            }
            None => {}
        }
        Value::Nil
    }

    fn markdown_image(&self, arg: Value) -> Value {
        let Some(id) = arg.field("mount").and_then(as_u64) else {
            return Value::Nil;
        };
        let Some(source) = arg.field("src").and_then(as_text) else {
            return Value::Nil;
        };
        let mut markdown = self.markdown.borrow_mut();
        let Some(mount) = markdown.mounts.get_mut(&id) else {
            return Value::Nil;
        };
        let Some(document) = &mount.document else {
            return Value::Nil;
        };
        if mount.images.len() == MAX_IMAGES
            || mount
                .workspace
                .as_ref()
                .and_then(Workspace::checkout_path)
                .is_none()
        {
            return Value::Nil;
        }
        let Some(Destination::Local(path)) = destination(document, source) else {
            return Value::Nil;
        };
        let name = image_name(id, mount.images.len());
        mount.images.push(path);
        Value::from(format!("host:{name}").as_str())
    }

    fn queue_markdown_images(&self, id: u64, ready: impl FnOnce() + Send + 'static) {
        let markdown = self.markdown.borrow();
        let Some(mount) = markdown.mounts.get(&id) else {
            return;
        };
        let Some(root) = mount.workspace.as_ref().and_then(Workspace::checkout_path) else {
            return;
        };
        if mount.images.is_empty() {
            return;
        }
        let paths = mount.images.clone();
        let root = root.to_path_buf();
        #[cfg(test)]
        let count = paths.len();
        drop(markdown);
        #[cfg(test)]
        {
            self.markdown.borrow_mut().image_loads += count;
        }
        self.queue_markdown(id, move |cancelled| {
            let images = paths
                .into_iter()
                .enumerate()
                .take_while(|_| !cancelled.load(Ordering::Relaxed))
                .filter_map(|(index, path)| Some((index, load_image(&root, &path)?)))
                .collect::<Vec<_>>();
            Box::new(move |desktop| {
                let markdown = desktop.markdown.borrow();
                for (index, image) in images {
                    markdown.host.image(&image_name(id, index), Some(image));
                }
                ready();
            })
        });
    }

    fn queue_markdown_code(&self, arg: &Value, ready: impl FnOnce(u64) + Send + 'static) {
        let Some((id, lang, text)) = fence_args(arg) else {
            return;
        };
        let fence = {
            let mut markdown = self.markdown.borrow_mut();
            let Some(mount) = markdown.mounts.get_mut(&id) else {
                return;
            };
            if mount.highlight_bytes + text.len() > MAX_HIGHLIGHT_BYTES {
                return;
            }
            mount.highlight_bytes += text.len();
            mount.next_fence += 1;
            mount.next_fence
        };
        let lang = lang.to_owned();
        let text = text.to_owned();
        self.queue_markdown(id, move |_| {
            let highlighted = syntax::highlight_fenced(&lang, &text);
            Box::new(move |desktop| {
                let mut markdown = desktop.markdown.borrow_mut();
                if let Some(mount) = markdown.mounts.get_mut(&id)
                    && !matches!(highlighted, syntax::HighlightedFile::Plain)
                {
                    mount.highlights.insert(fence, highlighted);
                    ready(fence);
                }
            })
        });
    }

    fn markdown_highlight_rows(&self, arg: Value) -> Value {
        let (Some(id), Some(fence), Some(first), Some(last)) = (
            arg.field("mount").and_then(as_u64),
            arg.field("fence").and_then(as_u64),
            arg.field("first").and_then(as_u64),
            arg.field("last").and_then(as_u64),
        ) else {
            return Value::Nil;
        };
        if first == 0 || last < first || last > MAX_FENCE_BYTES as u64 + 1 {
            return Value::Nil;
        }
        let markdown = self.markdown.borrow();
        let Some(highlighted) = markdown
            .mounts
            .get(&id)
            .and_then(|mount| mount.highlights.get(&fence))
        else {
            return Value::Nil;
        };
        Value::List(
            (first as usize - 1..last as usize)
                .map(|line| model::spans_value(Some(highlighted.line_spans(line))))
                .collect(),
        )
    }

    fn queue_markdown(
        &self,
        mount: u64,
        run: impl FnOnce(&AtomicBool) -> Deliver + Send + 'static,
    ) {
        self.markdown.borrow_mut().pending.push_back(Job {
            mount,
            run: Box::new(run),
        });
        self.pump_markdown();
    }

    fn pump_markdown(&self) {
        let mut markdown = self.markdown.borrow_mut();
        while markdown.running < WORKERS {
            let Some(job) = markdown.pending.pop_front() else {
                break;
            };
            let Some(mount) = markdown.mounts.get(&job.mount) else {
                continue;
            };
            let cancelled = mount.cancelled.clone();
            let results = self.results.clone();
            markdown.running += 1;
            std::thread::spawn(move || {
                let deliver = (job.run)(&cancelled);
                results.push(Reply::Markdown(Finished {
                    mount: job.mount,
                    deliver,
                }));
            });
        }
    }

    pub(super) fn complete_markdown(&self, done: Finished) {
        let mut markdown = self.markdown.borrow_mut();
        markdown.running -= 1;
        let mounted = markdown.mounts.contains_key(&done.mount);
        drop(markdown);
        if mounted {
            (done.deliver)(self);
        }
        self.pump_markdown();
    }

    #[cfg(test)]
    pub(super) fn markdown_image_loads(&self) -> usize {
        self.markdown.borrow().image_loads
    }
}

fn fence_args(arg: &Value) -> Option<(u64, &str, &str)> {
    let id = arg.field("mount").and_then(as_u64)?;
    let lang = arg.field("lang").and_then(as_text)?;
    let text = arg.field("text").and_then(as_text)?;
    (!text.is_empty() && text.len() <= MAX_FENCE_BYTES && syntax::supports_fence(lang))
        .then_some((id, lang, text))
}

fn link_args<'a, 'b>(markdown: &'a Markdown, arg: &'b Value) -> Option<(u64, &'a Mount, &'b str)> {
    let id = arg.field("mount").and_then(as_u64)?;
    Some((
        id,
        markdown.mounts.get(&id)?,
        arg.field("href").and_then(as_text)?,
    ))
}

fn link<'a>(mount: &Mount, href: &'a str) -> Option<Destination<'a>> {
    match destination(mount.document.as_deref().unwrap_or_default(), href)? {
        Destination::Web(url) => {
            let parsed = gix::url::parse(url).ok()?;
            (matches!(
                parsed.scheme,
                gix::url::Scheme::Http | gix::url::Scheme::Https
            ) && parsed.host().is_some_and(|host| !host.is_empty()))
            .then_some(Destination::Web(url))
        }
        Destination::Local(path) => {
            mount.workspace.as_ref()?.checkout_path()?;
            Some(Destination::Local(path))
        }
    }
}

fn resolve_file(root: &Path, path: &Path) -> Option<reviu_core::domain::workspace::RepoPath> {
    let checked = root.join(path).canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    checked
        .is_file()
        .then(|| relative_path(&root, &checked))
        .flatten()
}

// zgx's blocks do not say where they come from. The same parser does: one
// letter and one source line for each block, in the order they appear.
fn source_lines(text: &str, first: usize) -> (String, Vec<Value>) {
    let (mut kinds, mut lines) = (String::new(), Vec::new());
    let (mut line, mut read) = (first, 0);
    for (event, range) in Parser::new_ext(text, PARSER_OPTIONS).into_offset_iter() {
        let kind = match event {
            Event::Start(Tag::Paragraph) => 'p',
            Event::Start(Tag::Heading { .. }) => 'h',
            Event::Start(Tag::CodeBlock(_)) => 'c',
            Event::Start(Tag::Table(_)) => 't',
            Event::Start(Tag::Item) => 'l',
            Event::Rule => 'r',
            _ => continue,
        };
        if let Some(passed) = text.get(read..range.start) {
            line += passed.matches('\n').count();
            read = range.start;
        }
        kinds.push(kind);
        lines.push(Value::Num(line as f64));
    }
    (kinds, lines)
}

// zgx retains the link on a picture in a text run, but not when it promotes
// the picture to a block. Track link targets by each source's occurrence.
fn image_links(text: &str) -> Value {
    let mut links = HashMap::<_, Vec<Value>>::new();
    let mut link = None;
    for event in Parser::new_ext(text, PARSER_OPTIONS) {
        match event {
            Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url),
            Event::End(TagEnd::Link) => link = None,
            Event::Start(Tag::Image { dest_url, .. }) => {
                let value = link.as_deref().map_or(Value::Bool(false), Value::from);
                links.entry(dest_url).or_default().push(value);
            }
            _ => {}
        }
    }
    Value::record(links.into_iter().filter_map(|(src, targets)| {
        targets
            .iter()
            .any(|target| matches!(target, Value::Str(_)))
            .then(|| (src.into_string(), Value::List(targets.into())))
    }))
}

fn image_name(id: u64, index: usize) -> String {
    format!("markdown-{id}-{index}")
}

fn load_image(root: &Path, relative: &Path) -> Option<Arc<zgx::image::ImageData>> {
    let path = root.join(relative);
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(NONBLOCK)
        .open(&path)
        .ok()?;
    let bytes = checked_image_bytes(root, &path, file)?;
    zgx_gpu::assets::decode_image_kept(bytes).ok()
}

fn checked_image_bytes(root: &Path, path: &Path, file: File) -> Option<Arc<[u8]>> {
    let opened = file.metadata().ok()?;
    if !opened.is_file() || opened.len() > MAX_IMAGE_BYTES {
        return None;
    }
    let checked = path.canonicalize().ok()?;
    let root = root.canonicalize().ok()?;
    relative_path(&root, &checked)?;
    let checked = std::fs::metadata(&checked).ok()?;
    if !checked.is_file() || (checked.dev(), checked.ino()) != (opened.dev(), opened.ino()) {
        return None;
    }
    read_bounded(file)
}

fn read_bounded(file: File) -> Option<Arc<[u8]>> {
    let mut bytes = Vec::new();
    file.take(MAX_IMAGE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= MAX_IMAGE_BYTES).then(|| bytes.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, os::unix::fs::symlink};

    #[test]
    fn only_a_regular_in_checkout_image_with_the_same_open_inode_can_be_read() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("checkout");
        fs::create_dir(&root).unwrap();
        let image = root.join("image.png");
        let other = temp.path().join("outside.png");
        let renamed = root.join("renamed.png");
        fs::write(&image, b"local").unwrap();
        fs::write(&other, b"outside").unwrap();
        assert_eq!(
            &*checked_image_bytes(&root, &image, File::open(&image).unwrap()).unwrap(),
            b"local"
        );
        let open = File::open(&image).unwrap();
        fs::rename(&image, &renamed).unwrap();
        fs::write(&image, b"other inode").unwrap();
        assert!(checked_image_bytes(&root, &image, open).is_none());
        fs::remove_file(&image).unwrap();
        symlink(&other, &image).unwrap();
        assert!(checked_image_bytes(&root, &image, File::open(&image).unwrap()).is_none());
        assert!(resolve_file(&root, Path::new("image.png")).is_none());
        assert!(resolve_file(&root, Path::new("../outside.png")).is_none());
        assert_eq!(
            resolve_file(&root, Path::new("renamed.png"))
                .unwrap()
                .as_str(),
            "renamed.png"
        );
        assert!(checked_image_bytes(&root, &root, File::open(&root).unwrap()).is_none());
        let oversized = File::create(&renamed).unwrap();
        oversized.set_len(MAX_IMAGE_BYTES + 1).unwrap();
        assert!(checked_image_bytes(&root, &renamed, File::open(&renamed).unwrap()).is_none());
        assert!(read_bounded(File::open(&renamed).unwrap()).is_none());
    }

    #[test]
    fn a_bookmark_mount_only_activates_parsed_web_links() {
        use reviu_core::domain::workspace::{ChangeId, CommitId, Revision, WorkspaceKind};
        let workspace = Workspace {
            name: "saved".into(),
            path: "/checkout".into(),
            head: Revision {
                commit: CommitId::new("bbbbbbbbbbbb2222"),
                change: ChangeId::new("zzzz"),
                description: String::new(),
            },
            is_default: false,
            kind: WorkspaceKind::Bookmark,
            active_at: None,
        };
        let mount = Mount {
            workspace: Some(workspace),
            document: Some("docs/readme.md".into()),
            page: None,
            cancelled: Arc::new(AtomicBool::new(false)),
            images: Vec::new(),
            highlight_bytes: 0,
            next_fence: 0,
            highlights: HashMap::new(),
        };
        assert!(matches!(
            link(&mount, "https://example.test/guide"),
            Some(Destination::Web(_))
        ));
        for target in [
            "doc.md",
            "https:// bad",
            "http://:80/guide",
            "https://[broken/guide",
            "https://example.test/%09",
        ] {
            assert!(link(&mount, target).is_none(), "{target:?}");
        }
    }
}
