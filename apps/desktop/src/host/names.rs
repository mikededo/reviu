use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use reviu_core::app::state::names::{self, CodeLine, Message, PointedName, Work};
use reviu_core::domain::files::{FileContent, FileText};
use reviu_core::domain::names::{Language, NameAsk, NameEvent, NameSite};
use reviu_core::domain::review::Side;
use reviu_core::domain::workspace::{DiffRange, RepoPath, Workspace};
use reviu_core::ports::{PortError, SourceTree, Vcs};
use reviu_names::{Names, Versions};
use zgx::scene::{NodeId, NodeKind, Rect, Scene};

use super::{
    AppState, Desktop, Msg, Reply, ScriptHost, Shared, Value, as_text, as_u64, one_based_index,
    update,
};
use crate::syntax::SyntaxToken;
use zgx::text_layout::TextLayout;

/// A laid-out line of code, shaped again exactly as the window paints it:
/// zgx keeps its own layouts private.
pub(super) struct PaintedText {
    node: NodeId,
    pub text: String,
    layout: Box<dyn TextLayout>,
}

impl PaintedText {
    pub fn under(scene: &Scene, x: f32, y: f32) -> Option<Self> {
        scene
            .hit_test_all(x, y)
            .into_iter()
            .find(|&node| {
                matches!(
                    scene.kind(node),
                    NodeKind::Text { .. } | NodeKind::RichText { .. }
                )
            })
            .and_then(|node| Self::of(scene, node))
    }

    fn of(scene: &Scene, node: NodeId) -> Option<Self> {
        let width = scene.layout_bounds(node).width;
        let (wrap, _) = scene.text_wrap(node, width);
        let (text, layout) = match scene.kind(node) {
            NodeKind::Text {
                text, font_size, ..
            } => (
                text.to_string(),
                scene.shape_text_with_font(text, *font_size, Some(wrap), scene.font(node)),
            ),
            NodeKind::RichText { text } => (
                text.text().to_string(),
                scene.shape_rich_text(text, Some(wrap)),
            ),
            _ => return None,
        };
        Some(Self { node, text, layout })
    }

    /// How much of the line's start is drawn apart: wrapped code hangs from
    /// its indentation, which is not in the text. None if it is another line.
    fn skipped(&self, line: &str) -> Option<usize> {
        let indent = line.strip_suffix(self.text.as_str())?;
        indent
            .bytes()
            .all(|byte| byte == b' ')
            .then_some(indent.len())
    }

    /// The character drawn at a window point, or none past the text's ink.
    pub fn offset_at(&self, scene: &Scene, x: f32, y: f32) -> Option<usize> {
        let (x, y) = scene.local_point(self.node, x, y);
        let offset = self.layout.hit_test(x, y);
        let before = self.text[..offset].char_indices().next_back();
        let after = self.text[offset..].chars().next();
        let covers = |start: usize, end: usize| {
            self.layout.selection(start..end).iter().any(|area| {
                x >= area.x && x < area.x + area.width && y >= area.y && y < area.y + area.height
            })
        };
        if let Some(next) = after
            && covers(offset, offset + next.len_utf8())
        {
            return Some(offset);
        }
        before
            .filter(|(start, _)| covers(*start, offset))
            .map(|(start, _)| start)
    }

    /// Where a range is painted, one box per visual line, in window points.
    pub fn boxes(&self, scene: &Scene, range: std::ops::Range<usize>) -> Vec<Rect> {
        let bounds = scene.bounds(self.node);
        self.layout
            .selection(range)
            .into_iter()
            .map(|area| Rect {
                x: area.x + bounds.x,
                y: area.y + bounds.y,
                ..area
            })
            .collect()
    }
}

const SITE_BATCH: usize = 256;
pub(super) const CURSOR_SCAN_LINES: usize = 1_000;

/// The first sites go at once; the rest wait for each other, so thousands do
/// not repaint the window one by one.
#[derive(Default)]
pub(super) struct Batches {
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

pub(super) struct Host {
    scene: RefCell<Weak<RefCell<Scene>>>,
    engine: OnceLock<Arc<Names>>,
    trees: RefCell<Option<Arc<SourceVersions>>>,
    cursor: Cell<Option<NodeId>>,
    running: RefCell<Option<(u64, Arc<AtomicBool>)>>,
    model: Shared,
    pub dirty: Cell<bool>,
}

impl Host {
    pub fn new(host: &ScriptHost) -> Self {
        Self {
            scene: RefCell::default(),
            engine: OnceLock::new(),
            trees: RefCell::default(),
            running: RefCell::default(),
            cursor: Cell::new(None),
            model: host.shared("app.names", Value::Nil),
            dirty: Cell::new(false),
        }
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
            !matches!(&state.route, super::Route::Workspace { name, .. } if name == &sources.workspace.name)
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
}

impl Desktop {
    pub(crate) fn attach_name_scene(&self, scene: &Rc<RefCell<Scene>>) {
        *self.names.scene.borrow_mut() = Rc::downgrade(scene);
    }

    pub(super) fn apply_names(&self, message: Message) {
        let effects = {
            let mut state = self.state.borrow_mut();
            if !state.awaits_name_reply(&message) {
                return;
            }
            update(&mut state, Msg::Names(Box::new(message)))
        };
        self.names.dirty.set(true);
        self.publish_names();
        self.spawn_effects(effects);
    }

    pub(super) fn publish_names(&self) {
        if !self.defer_publish.get() && self.names.dirty.replace(false) {
            let value = self
                .state
                .borrow()
                .name_reading()
                .map_or(Value::Nil, reading_value);
            let _ = self.names.model.set(value);
        }
    }

    pub(super) fn spawn_name_work(&self, work: Work) {
        let vcs = self.ports.borrow().vcs.clone();
        let replies = self.results.clone();
        match work {
            Work::Stop(request) => {
                if self
                    .names
                    .running
                    .borrow()
                    .as_ref()
                    .is_some_and(|(active, _)| *active == request)
                {
                    self.names.stop();
                }
            }
            Work::Search {
                request,
                workspace,
                range,
                changed,
                query,
            } => {
                let trees = self.names.versions(workspace, range);
                let stop = Arc::new(AtomicBool::new(false));
                *self.names.running.borrow_mut() = Some((request, stop.clone()));
                let engine = self.names.engine.get_or_init(Arc::default).clone();
                std::thread::spawn(move || {
                    let reply = |events, end| {
                        replies.push(Reply::Msg(Msg::Names(Box::new(Message::Answer {
                            request,
                            events,
                            end,
                        }))));
                    };
                    use reviu_core::domain::names::NameEnd;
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
            Work::Open {
                request,
                workspace,
                range,
                side,
                site,
            } => {
                let trees = self.names.versions(workspace, range);
                std::thread::spawn(move || {
                    let result = trees
                        .text(side, &site.path, vcs.as_ref())
                        .ok_or_else(|| "No se pudo leer esta versión del archivo".to_owned())
                        .and_then(|text| {
                            let text = FileText::new(text);
                            if site
                                .line
                                .checked_sub(1)
                                .and_then(|line| text.line(line as usize))
                                .is_some_and(|line| names::has_site(line, &site))
                            {
                                Ok(Arc::new(FileContent::Text(text)))
                            } else {
                                Err("El nombre ya no está en esta línea".to_owned())
                            }
                        });
                    replies.push(Reply::Msg(Msg::Names(Box::new(Message::File {
                        request,
                        result,
                    }))));
                });
            }
        }
    }

    pub(super) fn name_site(&self, arg: Value) -> Value {
        let Some(index) = one_based_index(&arg) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(reading) = state.name_reading() else {
            return Value::Nil;
        };
        let Some(site) = reading.sites.get(index) else {
            return Value::Nil;
        };
        let start = site.name.start as usize;
        let end = site.name.end as usize;
        Value::record([
            ("path", Value::from(site.path.as_str())),
            (
                "group",
                Value::Bool(index == 0 || reading.sites[index - 1].path != site.path),
            ),
            ("line", Value::Num(f64::from(site.line))),
            (
                "before",
                Value::from(site.text.get(..start).unwrap_or_default().trim_start()),
            ),
            (
                "name",
                Value::from(site.text.get(start..end).unwrap_or_default()),
            ),
            (
                "after",
                Value::from(site.text.get(end..).unwrap_or_default()),
            ),
            ("defines", Value::Bool(site.defines)),
        ])
    }

    pub(super) fn name_line(&self, arg: Value) -> Value {
        let Some(index) = arg.field("line").and_then(one_based_index) else {
            return Value::Nil;
        };
        let source = {
            let state = self.state.borrow();
            let Some(file) = state
                .name_reading()
                .and_then(|reading| reading.file.as_ref())
            else {
                return Value::Nil;
            };
            if arg.field("request").and_then(as_u64) != Some(file.request) {
                return Value::Nil;
            }
            file.content
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map(|file_text| (file.site.path.clone(), file_text.clone()))
        };
        source.map_or(Value::Nil, |(path, content)| {
            self.file_line_value(path.as_str(), index, content)
        })
    }

    pub(super) fn names_on_row<'a>(
        &self,
        state: &'a AppState,
        index: usize,
        side: Option<Side>,
    ) -> Option<(CodeLine<'a>, Vec<PointedName>)> {
        let row = state.open.as_ref()?.rows.rows.get(index)?;
        let line = names::code_line(state, row, side)?;
        let hidden = self.row_syntax(state, row).unwrap_or_default();
        let spans = match side {
            None => hidden.line,
            Some(Side::Old) => hidden.left,
            Some(Side::New) => hidden.right,
        };
        let excluded = spans
            .into_iter()
            .filter_map(|span| {
                matches!(
                    span.token,
                    SyntaxToken::Keyword
                        | SyntaxToken::Comment
                        | SyntaxToken::String
                        | SyntaxToken::Number
                )
                .then_some(span.start..span.end)
            })
            .collect::<Vec<_>>();
        let words = line.names(&excluded);
        Some((line, words))
    }

    pub(super) fn name_clear_pointer(&self, _: Value) -> Value {
        self.name_cursor_shape(None);
        Value::Nil
    }

    fn name_cursor_shape(&self, node: Option<NodeId>) {
        if self.names.cursor.get() == node {
            return;
        }
        if let Some(scene) = self.names.scene.borrow().upgrade() {
            let mut scene = scene.borrow_mut();
            if let Some(previous) = self
                .names
                .cursor
                .replace(node)
                .filter(|id| scene.contains(*id))
            {
                scene.set_cursor(previous, None);
            }
            if let Some(node) = node {
                scene.set_cursor(node, Some(zgx::cursor::Cursor::Pointer));
            }
        }
    }

    pub(super) fn name_pointer(&self, arg: Value) -> Value {
        let result = self.name_pointer_hit(&arg);
        self.name_cursor_shape(result.as_ref().map(|(node, _)| *node));
        result.map_or(Value::Nil, |(_, value)| value)
    }

    fn name_pointer_hit(&self, arg: &Value) -> Option<(NodeId, Value)> {
        let (index, x, y) = pointer(arg)?;
        let scene = self.names.scene.borrow().upgrade()?;
        let scene = scene.borrow();
        let painted =
            PaintedText::under(&scene, x, y).filter(|text| scene.is_selectable(text.node))?;
        let hit = painted.offset_at(&scene, x, y)?;
        let side = read_side(arg.field("side"));
        let state = self.state.borrow();
        let (line, words) = self.names_on_row(&state, index, side)?;
        let skipped = painted.skipped(&line.display)?;
        let offset = hit + skipped;
        let name = words
            .into_iter()
            .find(|word| word.painted.contains(&offset))?;
        let boxes = painted_boxes(&scene, &painted, drawn(&name.painted, skipped));
        Some((
            painted.node,
            name_value(index, side, self.rows_version.get(), &name, boxes),
        ))
    }

    pub(super) fn name_cursor(&self, arg: Value) -> Value {
        let Some(index) = arg.field("row").and_then(one_based_index) else {
            return Value::Nil;
        };
        let Some(mode) = arg.field("move").and_then(as_text) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(open) = &state.open else {
            return Value::Nil;
        };
        let split = state.settings.layout == super::DiffLayout::Split;
        let sides: &[Option<Side>] = if split {
            &[Some(Side::Old), Some(Side::New)]
        } else {
            &[None]
        };
        let backwards = matches!(mode, "left" | "up");
        let vertical = matches!(mode, "up" | "down");
        let previous = read_side(arg.field("side"));
        let column = arg.field("column").and_then(as_u64);
        let mut row = if vertical {
            let Some(next) = index.checked_add_signed(if backwards { -1 } else { 1 }) else {
                return Value::Nil;
            };
            next
        } else {
            index
        };
        let mut scanned = 0;
        while row < open.rows.rows.len() && scanned < CURSOR_SCAN_LINES {
            let order = |side| match side {
                Some(Side::New) => 1,
                _ => 0,
            };
            let lines: Vec<_> = sides
                .iter()
                .filter_map(|&side| Some((side, self.names_on_row(&state, row, side)?.1)))
                .collect();
            scanned += lines.len();
            let mut entries = lines
                .into_iter()
                .flat_map(|(side, words)| words.into_iter().map(move |word| (side, word)))
                .filter(|(side, word)| {
                    if row != index || column.is_none() {
                        return true;
                    }
                    let position = (order(*side), u64::from(word.query.column));
                    let previous = (order(previous), column.unwrap_or_default());
                    if backwards {
                        position < previous
                    } else {
                        position > previous
                    }
                });
            let found = if backwards && !vertical {
                entries.next_back()
            } else {
                entries.next()
            };
            if let Some((side, word)) = found {
                return name_value(row, side, self.rows_version.get(), &word, Value::Nil);
            }
            let Some(next) = row.checked_add_signed(if backwards { -1 } else { 1 }) else {
                break;
            };
            row = next;
        }
        Value::Nil
    }

    pub(super) fn name_paint(&self, arg: Value) -> Value {
        let Some(target) = arg.field("target") else {
            return Value::Nil;
        };
        if target.field("version").and_then(as_u64) != Some(self.rows_version.get()) {
            return Value::Nil;
        }
        let Some(row) = target.field("row").and_then(one_based_index) else {
            return Value::Nil;
        };
        let Some(rect) = arg.field("bounds").and_then(value_rect) else {
            return Value::Nil;
        };
        let Some(column) = target.field("column").and_then(as_u64) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some((line, words)) = self.names_on_row(&state, row, read_side(target.field("side")))
        else {
            return Value::Nil;
        };
        let Some(word) = words
            .into_iter()
            .find(|word| u64::from(word.query.column) == column)
        else {
            return Value::Nil;
        };
        let Some(scene) = self.names.scene.borrow().upgrade() else {
            return Value::Nil;
        };
        let scene = scene.borrow();
        let mut nodes = vec![scene.root()];
        while let Some(node) = nodes.pop() {
            if !scene
                .visible_bounds(node)
                .is_some_and(|bounds| bounds.intersection(rect).is_some())
            {
                continue;
            }
            if scene.is_selectable(node)
                && let Some(painted) = PaintedText::of(&scene, node)
                && let Some(skipped) = painted.skipped(&line.display)
                && scene.bounds(node).y >= rect.y - 1.
            {
                return painted_boxes(&scene, &painted, drawn(&word.painted, skipped));
            }
            nodes.extend(scene.children(node));
        }
        Value::Nil
    }

    pub(super) fn ask_name(&self, arg: &Value) {
        let Some(target) = arg.field("value") else {
            return;
        };
        let Some(index) = target.field("row").and_then(one_based_index) else {
            return;
        };
        if target.field("version").and_then(as_u64) != Some(self.rows_version.get()) {
            return;
        }
        let message = {
            let state = self.state.borrow();
            let Some(range) = state.name_range() else {
                return;
            };
            let Some((_, words)) =
                self.names_on_row(&state, index, read_side(target.field("side")))
            else {
                return;
            };
            let column = target.field("column").and_then(as_u64);
            let Some(word) = words.into_iter().find(|word| {
                Some(u64::from(word.query.column)) == column
                    && Some(word.query.name.as_str()) == target.field("name").and_then(as_text)
            }) else {
                return;
            };
            let mut query = word.query;
            if matches!(target.field("uses"), Some(Value::Bool(true))) {
                query.ask = NameAsk::Uses;
            }
            Message::Ask {
                range: range.clone(),
                query,
            }
        };
        self.apply(Msg::Names(Box::new(message)));
    }
}

fn reading_value(reading: &names::Reading) -> Value {
    let ask = reading
        .heading
        .map_or(reading.query.ask, |heading| heading.ask);
    Value::record([
        ("request", Value::Num(reading.request as f64)),
        ("name", Value::from(reading.query.name.as_str())),
        ("uses", Value::Bool(ask == NameAsk::Uses)),
        ("count", Value::Num(reading.sites.len() as f64)),
        ("selected", Value::Num((reading.selected + 1) as f64)),
        ("searching", Value::Bool(reading.searching)),
        ("capped", Value::Bool(reading.capped)),
        ("panel", Value::Bool(reading.panel)),
        ("notice", reading.notice.map_or(Value::Nil, Value::from)),
        (
            "warning",
            reading
                .heading
                .and_then(names::match_warning)
                .map_or(Value::Nil, Value::from),
        ),
        ("file", reading.file.as_ref().map_or(Value::Nil, file_value)),
    ])
}

fn file_value(file: &names::OpenedSite) -> Value {
    let (lines, columns, error) = match &file.content {
        Some(Ok(content)) => match content.as_ref() {
            FileContent::Text(text) => (text.line_count(), text.columns(), Value::Nil),
            _ => (
                0,
                0,
                Value::from("No se pudo leer esta versión del archivo"),
            ),
        },
        Some(Err(error)) => (0, 0, Value::from(error.as_str())),
        None => (0, 0, Value::Nil),
    };
    Value::record([
        ("request", Value::Num(file.request as f64)),
        ("path", Value::from(file.site.path.as_str())),
        ("line", Value::Num(f64::from(file.site.line))),
        ("revision", Value::from(file.revision.short().as_str())),
        ("old", Value::Bool(file.side == Side::Old)),
        ("lines", Value::Num(lines as f64)),
        ("columns", Value::Num(columns as f64)),
        ("error", error),
    ])
}

fn name_value(
    row: usize,
    side: Option<Side>,
    version: u64,
    name: &PointedName,
    boxes: Value,
) -> Value {
    Value::record([
        ("row", Value::Num((row + 1) as f64)),
        (
            "side",
            side.map_or(Value::Nil, |side| {
                Value::from(if side == Side::Old { "old" } else { "new" })
            }),
        ),
        ("version", Value::Num(version as f64)),
        ("column", Value::Num(f64::from(name.query.column))),
        ("name", Value::from(name.query.name.as_str())),
        ("boxes", boxes),
    ])
}

fn drawn(name: &std::ops::Range<usize>, skipped: usize) -> std::ops::Range<usize> {
    name.start.saturating_sub(skipped)..name.end.saturating_sub(skipped)
}

fn painted_boxes(scene: &Scene, text: &PaintedText, range: std::ops::Range<usize>) -> Value {
    let Some(clip) = scene.visible_bounds(text.node) else {
        return Value::Nil;
    };
    Value::List(
        text.boxes(scene, range)
            .into_iter()
            .filter_map(|area| area.intersection(clip))
            .map(|area| {
                Value::record([
                    ("x", Value::Num(f64::from(area.x))),
                    ("y", Value::Num(f64::from(area.y))),
                    ("w", Value::Num(f64::from(area.width))),
                    ("h", Value::Num(f64::from(area.height))),
                ])
            })
            .collect::<Vec<_>>()
            .into(),
    )
}

fn number(value: &Value) -> Option<f32> {
    match value {
        Value::Num(value) if value.is_finite() => Some(*value as f32),
        _ => None,
    }
}

fn pointer(arg: &Value) -> Option<(usize, f32, f32)> {
    Some((
        one_based_index(arg.field("row")?)?,
        number(arg.field("x")?)?,
        number(arg.field("y")?)?,
    ))
}

fn value_rect(arg: &Value) -> Option<Rect> {
    Some(Rect::new(
        number(arg.field("x")?)?,
        number(arg.field("y")?)?,
        number(arg.field("w")?)?,
        number(arg.field("h")?)?,
    ))
}

fn read_side(value: Option<&Value>) -> Option<Side> {
    match value.and_then(as_text)? {
        "old" => Some(Side::Old),
        "new" => Some(Side::New),
        _ => None,
    }
}
