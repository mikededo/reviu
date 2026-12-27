use std::ops::Range;

use zgx::scene::{NodeId, NodeKind, Rect, Scene};
use zgx::text_layout::TextLayout;

/// A laid-out line of code, shaped again exactly as the window paints it:
/// zgx keeps its own layouts private.
pub(in crate::host) struct PaintedText {
    pub(super) node: NodeId,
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
    pub(super) fn skipped(&self, line: &str) -> Option<usize> {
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
    pub fn boxes(&self, scene: &Scene, range: Range<usize>) -> Vec<Rect> {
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

    /// The selectable text inside `area` that draws `line`, and how much of
    /// the line's start it skips.
    pub(super) fn of_line(scene: &Scene, line: &str, area: Rect) -> Option<(Self, usize)> {
        let mut nodes = vec![scene.root()];
        while let Some(node) = nodes.pop() {
            if !scene
                .visible_bounds(node)
                .is_some_and(|bounds| bounds.intersection(area).is_some())
            {
                continue;
            }
            if scene.is_selectable(node)
                && let Some(painted) = Self::of(scene, node)
                && let Some(skipped) = painted.skipped(line)
                && scene.bounds(node).y >= area.y - 1.
            {
                return Some((painted, skipped));
            }
            nodes.extend(scene.children(node));
        }
        None
    }

    /// The boxes on screen of a name placed in the whole line, `skipped`
    /// included. None when the text itself is off screen.
    pub(super) fn visible_boxes(
        &self,
        scene: &Scene,
        name: &Range<usize>,
        skipped: usize,
    ) -> Option<Vec<Rect>> {
        let clip = scene.visible_bounds(self.node)?;
        let drawn = name.start.saturating_sub(skipped)..name.end.saturating_sub(skipped);
        Some(
            self.boxes(scene, drawn)
                .into_iter()
                .filter_map(|area| area.intersection(clip))
                .collect(),
        )
    }
}
