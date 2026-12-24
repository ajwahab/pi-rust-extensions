use pi_ext_sdk::style::{self, truncate, visible_width};

use super::{SettingItem, SettingsList, VISIBLE, value_label};
use crate::colors::{RESET, ThemeColor, foreground};
use crate::themes::{Palette, Role, parse_badge_hex};

fn color_sample(id: &str, value: &str) -> Option<String> {
    match id {
        "theme" => {
            let palette = Palette::named(value)?;
            let mut sample = String::new();
            for role in [
                Role::Model,
                Role::Thinking,
                Role::Path,
                Role::ContextOk,
                Role::ContextWarn,
            ] {
                sample.push_str(&foreground(palette.rgb(role)));
                sample.push('■');
            }
            sample.push_str(RESET);
            Some(sample)
        }
        "foreground" | "background" => {
            let rgb = parse_badge_hex(value)
                .or_else(|| ThemeColor::from_name(value).map(ThemeColor::rgb))?;
            Some(format!("{}■■{RESET}", foreground(rgb)))
        }
        _ => None,
    }
}

fn fitting_hint(width: usize, hints: &[&'static str]) -> &'static str {
    hints
        .iter()
        .copied()
        .find(|hint| visible_width(hint) <= width)
        .unwrap_or("")
}

fn rows(
    lines: &mut Vec<String>,
    cursor: usize,
    count: usize,
    width: usize,
    text: impl Fn(usize) -> String,
) {
    let start = cursor
        .saturating_sub(VISIBLE / 2)
        .min(count.saturating_sub(VISIBLE));
    let end = (start + VISIBLE).min(count);
    for index in start..end {
        let label = text(index);
        lines.push(if index == cursor {
            ThemeColor::Accent.paint(&format!("→ {label}"))
        } else {
            format!("  {label}")
        });
    }
    if count > VISIBLE {
        let mut position = format!("{}/{count}", cursor + 1);
        if start > 0 {
            position.push_str(&format!(" ↑{start}"));
        }
        if end < count {
            position.push_str(&format!(" ↓{}", count - end));
        }
        position.push_str(fitting_hint(
            width.saturating_sub(visible_width(&position)),
            &[" · Home/End · PgUp/PgDn", " · PgUp/PgDn", " Pg↑↓"],
        ));
        lines.push(style::dim(&position));
    }
}

fn setting(item: &SettingItem, label_width: usize, width: usize) -> String {
    if item.current.is_empty() && !item.values.iter().any(String::is_empty) {
        return item.label.clone();
    }
    let current = value_label(&item.current);
    // Reserve the arrow and a gap. Keep part of a long label even for oversized values.
    let room = width.saturating_sub(3);
    let columns = (label_width + 1).min(room.saturating_sub(visible_width(current)).max(room / 4));
    format!("{} {current}", style::fit(&item.label, columns))
}

impl SettingsList {
    pub fn render(&self, width: usize) -> Vec<String> {
        let mut lines = Vec::new();
        let hints = if let Some(submenu) = &self.submenu {
            let item = &self.items[submenu.item];
            lines.push(style::bold(&item.label));
            lines.push(style::dim(&item.description));
            lines.push(format!("Search: {}", submenu.filter));
            let values = self.filtered(submenu);
            rows(&mut lines, submenu.cursor, values.len(), width, |index| {
                let value = &values[index];
                let label = value_label(value);
                let mut text = if *value == item.current {
                    format!("{} ✓", truncate(label, width.saturating_sub(4)))
                } else {
                    label.to_string()
                };
                if let Some(sample) = color_sample(&item.id, value) {
                    let column = 17.min(width.saturating_sub(visible_width(&sample) + 2));
                    if visible_width(&text) < column {
                        text = format!("{}{sample}", style::fit(&text, column));
                    }
                }
                text
            });
            if values.is_empty() {
                lines.push(style::dim("  No match"));
            }
            [
                "Type to search · Enter select · Esc back",
                "Type · Enter select · Esc back",
                "Type · Enter · Esc back",
                "Type Enter Esc",
                "↵ Esc",
            ]
        } else {
            let label_width = self
                .items
                .iter()
                .map(|item| visible_width(&item.label))
                .max()
                .unwrap_or(0);
            rows(
                &mut lines,
                self.selected,
                self.items.len(),
                width,
                |index| setting(&self.items[index], label_width, width),
            );
            if let Some(item) = self.items.get(self.selected) {
                lines.push(style::dim(&item.description));
            }
            [
                "↑↓ move · Enter change · Esc close",
                "↑↓ · Enter edit · Esc close",
                "↑↓ · Enter · Esc close",
                "↑↓ Enter Esc",
                "↵ Esc",
            ]
        };
        lines.push(style::dim(fitting_hint(width, &hints)));
        lines
            .into_iter()
            .map(|line| truncate(&line, width))
            .collect()
    }
}
