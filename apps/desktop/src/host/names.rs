mod painted;
mod search;
mod values;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use reviu_core::app::state::names::{self, CodeLine, Message, PointedName};
use reviu_core::domain::names::NameAsk;
use reviu_core::domain::review::Side;
use zgx::scene::{NodeId, Scene};

use super::{
    AppState, Desktop, Msg, ScriptHost, Shared, Value, as_text, as_u64, one_based_index, update,
};
use crate::syntax::SyntaxToken;
pub(super) use painted::PaintedText;
#[cfg(test)]
pub(super) use search::Batches;
use search::Searches;
use values::{boxes_value, name_value, pointer, read_side, reading_value, site_value, value_rect};

pub(super) const CURSOR_SCAN_LINES: usize = 1_000;

pub(super) struct Host {
    scene: RefCell<Weak<RefCell<Scene>>>,
    cursor: Cell<Option<NodeId>>,
    pub searches: Searches,
    model: Shared,
    pub dirty: Cell<bool>,
}

impl Host {
    pub fn new(host: &ScriptHost) -> Self {
        Self {
            scene: RefCell::default(),
            cursor: Cell::new(None),
            searches: Searches::default(),
            model: host.shared("app.names", Value::Nil),
            dirty: Cell::new(false),
        }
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

    /// Where the answer sits in the diff, and whether the diff has its selected site.
    pub(super) fn name_place(&self, _: Value) -> Value {
        let state = self.state.borrow();
        state.name_row().map_or(Value::Nil, |row| {
            Value::record([
                ("row", Value::Num((row + 1) as f64)),
                ("in_change", Value::Bool(state.name_site_in_change())),
            ])
        })
    }

    pub(super) fn name_site(&self, arg: Value) -> Value {
        let Some(index) = one_based_index(&arg) else {
            return Value::Nil;
        };
        let state = self.state.borrow();
        let Some(reading) = state.name_reading() else {
            return Value::Nil;
        };
        site_value(reading, index)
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
        let boxes = boxes_value(painted.visible_boxes(&scene, &name.painted, skipped));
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
        PaintedText::of_line(&scene, &line.display, rect)
            .map_or(Value::Nil, |(painted, skipped)| {
                boxes_value(painted.visible_boxes(&scene, &word.painted, skipped))
            })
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
