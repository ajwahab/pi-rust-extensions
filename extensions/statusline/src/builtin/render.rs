use pi_ext_sdk::style::{bold, truncate, visible_width};

use super::BuiltinStatusLine;
use crate::chips::{Chip, join};
use crate::model::StatusSnapshot;
use crate::segments::{Item, ItemKind, Segment, segment_text};

const MIN_RIGHT: usize = 8;

fn model(item: &Item) -> bool {
    matches!(
        item.kind,
        ItemKind::Segment(Segment::Model | Segment::ModelWithReasoning)
    )
}

fn thinking(item: &Item) -> bool {
    matches!(
        item.kind,
        ItemKind::Segment(Segment::ModelWithReasoning | Segment::Thinking)
    )
}

impl BuiltinStatusLine {
    /// Insert the default indicator only at render time, leaving saved layouts intact.
    pub fn render(&self, snapshot: &StatusSnapshot, width: usize) -> Vec<String> {
        if width <= self.padding {
            return Vec::new();
        }
        let inner = width - self.padding;
        let pad = " ".repeat(self.padding);
        let mut automatic = !self.shows(Segment::FastMode) && self.show_fast(snapshot);
        let mut lines = Vec::new();
        for line in &self.lines {
            let mut expanded;
            let mut row = line.as_slice();
            if automatic && let Some(index) = line.iter().position(model) {
                let thinking = line
                    .get(index + 1)
                    .is_some_and(|item| item.kind == ItemKind::Segment(Segment::Thinking));
                expanded = line.clone();
                expanded.insert(
                    index + 1 + usize::from(thinking),
                    Item::segment(Segment::FastMode),
                );
                row = &expanded;
                automatic = false;
            }
            for items in row.split(|item| self.layout == "stacked" && item.is_fill()) {
                if let Some(text) = self.render_line(items, snapshot, inner) {
                    lines.push(format!("{pad}{text}"));
                }
            }
        }
        lines
    }

    pub(super) fn show_fast(&self, snapshot: &StatusSnapshot) -> bool {
        snapshot.fast_mode.is_some_and(|mode| {
            mode.available
                && match self.fast_mode_display.as_str() {
                    "hidden" => false,
                    "available" => true,
                    _ => mode.active,
                }
        })
    }

    fn render_line(
        &self,
        line: &[Item],
        snapshot: &StatusSnapshot,
        width: usize,
    ) -> Option<String> {
        let split = line
            .iter()
            .position(|item| self.layout != "compact" && item.is_fill())
            .unwrap_or(line.len());
        let first = &line[..split];
        let second = line.get(split + 1..).unwrap_or_default();
        let (left, left_controls) = self.group(first, snapshot, width, false);
        let (right, right_controls) = self.group(second, snapshot, width, true);
        let (lw, rw) = (visible_width(&left), visible_width(&right));
        if lw == 0 && rw == 0 {
            return None;
        }
        if left_controls && right_controls && lw + 1 + rw > width {
            return Some(self.compact_model(line, snapshot, width));
        }
        // Keep the model controls visible when a long path competes for the same row.
        if lw > 0 && rw > 0 && (right_controls || lw + 1 + rw <= width) {
            let left = truncate(&left, width.saturating_sub(rw + 1));
            let gap = width - rw - visible_width(&left);
            return Some(format!("{left}{}{right}", " ".repeat(gap)));
        }
        if lw == 0 || rw == 0 {
            return Some(truncate(if lw > 0 { &left } else { &right }, width));
        }
        if lw + 1 + MIN_RIGHT <= width {
            let right = truncate(&right, width - lw - 1);
            let gap = width - lw - visible_width(&right);
            return Some(format!("{left}{}{right}", " ".repeat(gap)));
        }
        Some(truncate(&left, width))
    }

    fn group(
        &self,
        items: &[Item],
        snapshot: &StatusSnapshot,
        width: usize,
        right: bool,
    ) -> (String, bool) {
        let mut pieces = Vec::new();
        let mut priority = false;
        for item in items {
            if let Some(piece) = self.piece(item, snapshot) {
                priority |= thinking(item) || item.kind == ItemKind::Segment(Segment::FastMode);
                pieces.push(piece);
            }
        }
        let mut text = join(self.chip, &pieces, &self.separator, right);
        if priority && visible_width(&text) > width {
            text = self.compact_model(items, snapshot, width);
        }
        (text, priority)
    }

    fn compact_model(&self, items: &[Item], snapshot: &StatusSnapshot, width: usize) -> String {
        let badge = items
            .iter()
            .find(|item| item.kind == ItemKind::Segment(Segment::FastMode))
            .and_then(|item| self.piece(item, snapshot));
        let mut suffix = String::new();
        if let Some(mut badge) = badge {
            let active = snapshot.fast_mode.is_some_and(|mode| mode.active);
            if visible_width(&badge.text) > width {
                badge.text = match (active, width) {
                    (true, 4..) => bold("FAST"),
                    (true, 2..) => bold("⚡"),
                    (false, 3..) => "off".into(),
                    _ => return String::new(),
                };
            }
            suffix = join(Chip::Plain, &[badge], "", false);
        }
        if items.iter().any(thinking)
            && let Some(level) = segment_text(Segment::Thinking, snapshot)
        {
            if suffix.is_empty() {
                suffix = truncate(&level, width);
            } else if visible_width(&level) + 1 + visible_width(&suffix) <= width {
                suffix = format!("{level} {suffix}");
            }
        }
        if suffix.is_empty() {
            return snapshot
                .model
                .as_ref()
                .map(|model| truncate(&model.id, width))
                .unwrap_or_default();
        }
        let space = width.saturating_sub(visible_width(&suffix) + 1);
        if space > 1
            && items.iter().any(model)
            && let Some(model) = &snapshot.model
        {
            return format!("{} {suffix}", truncate(&model.id, space));
        }
        suffix
    }
}
