use std::collections::{HashMap, HashSet};

use pi_ext_sdk::list::ListOverflow;
use pi_ext_sdk::style::{self, Color, bold, dim, fit, truncate, visible_width};
use pi_ext_todo::format::sanitize;
use pi_ext_todo::model::{Task, TaskStatus, TodoState};
use pi_ext_todo::widget::task_line;

use super::{Page, View, settings};
use crate::{Config, tree};

fn accent(text: &str) -> String {
    style::fg(Color::Cyan, text)
}

fn pointer(selected: bool) -> String {
    if selected {
        accent("→ ")
    } else {
        "  ".into()
    }
}

fn owner(task: &Task) -> Option<String> {
    task.owner
        .as_deref()
        .map(sanitize)
        .filter(|s| !s.trim().is_empty())
}

pub(super) struct Row<'a> {
    pub task: &'a Task,
    pub depth: usize,
    pub folded: bool,
    progress: Option<(usize, usize)>,
    guide: String,
}

pub(super) fn rows<'a>(state: &'a TodoState, folded: &HashSet<u64>) -> Vec<Row<'a>> {
    let order = tree::rows(state);
    let mut progress = HashMap::<u64, (usize, usize)>::new();
    let mut last = HashSet::new();
    // Reverse preorder visits each parent's last child first, with its leaf totals ready.
    for (_, task) in order.iter().rev() {
        if let Some(parent) = task.parent_id {
            let (done, total) = progress
                .get(&task.id)
                .copied()
                .unwrap_or((usize::from(task.status == TaskStatus::Completed), 1));
            let count = progress.entry(parent).or_insert_with(|| {
                last.insert(task.id);
                (0, 0)
            });
            count.0 += done;
            count.1 += total;
        }
    }
    let mut guides = Vec::<&str>::new();
    let mut out = Vec::new();
    let mut limit = usize::MAX;
    for (depth, task) in order {
        if depth > limit {
            continue;
        }
        let progress = progress.get(&task.id).copied();
        let folded = progress.is_some() && folded.contains(&task.id);
        limit = if folded { depth } else { usize::MAX };
        guides.truncate(depth);
        let end = last.contains(&task.id);
        let mut guide = guides.concat();
        if progress.is_none() {
            guide.push_str(match (depth, end) {
                (0, _) => "  ",
                (_, true) => "└ ",
                (_, false) => "├ ",
            });
        }
        guides.push(if depth == 0 || end { "  " } else { "│ " });
        out.push(Row {
            task,
            depth,
            folded,
            progress,
            guide,
        });
    }
    out
}

impl Row<'_> {
    pub(super) fn branch(&self) -> bool {
        self.progress.is_some()
    }

    fn keys(&self, width: usize) -> String {
        let nav = if width >= 60 {
            "↑↓ move · ←→ fold · "
        } else {
            ""
        };
        let enter = match self.task.status {
            _ if self.folded => "expand",
            _ if self.branch() => "fold",
            TaskStatus::Pending => "start",
            TaskStatus::InProgress => "finish",
            TaskStatus::Completed => "reopen",
            TaskStatus::Deleted => unreachable!(),
        };
        let child = if self.depth + 1 < tree::LEVELS {
            " · c child"
        } else {
            ""
        };
        let delete = if self.branch() { "" } else { " · d delete" };
        format!(
            "{nav}enter {enter} · a add{child} · e edit · o owner · n note · v view{delete} · s settings · q close"
        )
    }

    fn line(&self, width: usize) -> String {
        let mut metadata = Vec::new();
        let marker = if let Some((done, total)) = self.progress {
            metadata.push(format!("{done}/{total}"));
            accent(if self.folded { "▸ " } else { "▾ " })
        } else {
            String::new()
        };
        if let Some(owner) = owner(self.task) {
            metadata.push(truncate(&format!("@{owner}"), (width / 4).max(6)));
        }
        match self.task.comments.len() {
            0 => {}
            1 => metadata.push("1 note".into()),
            n => metadata.push(format!("{n} notes")),
        }
        let line = format!("{}{marker}{}", dim(&self.guide), task_line(self.task, true));
        let right = metadata.join(" ");
        let left = width.min(96).saturating_sub(visible_width(&right) + 2);
        if !right.is_empty() && left >= 16 + self.depth * 2 {
            format!("{}  {}", fit(&line, left), dim(&right))
        } else {
            truncate(&line, width)
        }
    }
}

fn heading(state: &TodoState) -> String {
    let (done, total) = tree::counts(state);
    format!(
        "{}  {}",
        accent(&bold("Todo tree")),
        dim(&format!("{done}/{total} done"))
    )
}

pub(crate) fn widget(state: &TodoState, config: &Config, width: usize) -> Vec<String> {
    if !config.widget {
        return Vec::new();
    }
    let mut rows = rows(state, &HashSet::new());
    if rows.is_empty() {
        return Vec::new();
    }
    let mut title = heading(state);
    let active = |row: &Row| !row.branch() && row.task.status == TaskStatus::InProgress;
    if config.collapsed {
        if let Some(row) = rows.iter().find(|r| active(r)) {
            title.push_str(&format!("  {}", task_line(row.task, true)));
        }
        return vec![truncate(&title, width)];
    }
    let total = rows.len();
    let budget = config.max_lines.saturating_sub(1);
    if total > budget {
        rows.retain(|row| row.task.status != TaskStatus::Completed);
        title.push_str(&dim(&format!("  +{} more", total - rows.len().min(budget))));
    }
    let at = rows.iter().position(active).unwrap_or(0);
    let start = (at + 1).saturating_sub(budget);
    let mut lines = vec![truncate(&title, width)];
    lines.extend(
        rows.iter()
            .skip(start)
            .take(budget)
            .map(|row| row.line(width)),
    );
    lines
}

fn details(task: &Task, state: &TodoState, width: usize) -> Vec<String> {
    let wrap = |text: &str| ListOverflow::Wrap.row("  ", &sanitize(text), width, false, 0);
    let mut lines = wrap(&task.subject);
    let mut meta = vec![task.status.as_str().replace('_', " ")];
    if let Some(name) = owner(task) {
        meta.push(format!("@{name}"));
    }
    if let Some(phase) = task.phase.and_then(|id| state.phase(id)) {
        meta.push(phase.title.clone());
    }
    if !task.blocked_by.is_empty() {
        let ids = task
            .blocked_by
            .iter()
            .map(|id| format!("#{id}"))
            .collect::<Vec<_>>();
        meta.push(format!("after {}", ids.join(", ")));
    }
    lines.extend(wrap(&meta.join(" · ")).iter().map(|s| dim(s)));
    if let Some(text) = &task.description {
        lines.extend(wrap(text));
    }
    if task.comments.is_empty() {
        lines.push(dim("  No notes. Press n to add one."));
    }
    for note in &task.comments {
        let text = format!(
            "{}: {}",
            accent(&sanitize(&note.author)),
            sanitize(&note.text)
        );
        lines.extend(ListOverflow::Wrap.row("  ", &text, width, false, 0));
    }
    lines
}

fn hints(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    let mut line = String::new();
    for hint in text.split(" · ") {
        if !line.is_empty() && visible_width(&line) + 3 + visible_width(hint) > width {
            lines.push(dim(&line));
            line.clear();
        }
        if !line.is_empty() {
            line.push_str(" · ");
        }
        line.push_str(hint);
    }
    lines.push(dim(&line));
    lines
}

impl View {
    pub(super) fn render(
        &mut self,
        state: &TodoState,
        config: &Config,
        width: usize,
        height: usize,
    ) -> Vec<String> {
        let rows = rows(state, &self.folded);
        let cursor = self.index(&rows);
        let selected = rows.get(cursor);
        let task_id = selected.map(|row| row.task.id);
        if (task_id.is_none() || self.selected != task_id)
            && matches!(self.page, Page::Details { .. })
        {
            self.page = Page::Tree;
        }
        self.selected = task_id;
        let (mut title, keys) = match self.page {
            Page::Tree => match selected {
                Some(row) => (heading(state), row.keys(width)),
                None => (accent(&bold("Todo tree")), "s settings · q close".into()),
            },
            Page::Details { .. } => (
                accent(&bold(&format!("Task #{}", rows[cursor].task.id))),
                "↑↓ scroll · n note · esc back".into(),
            ),
            Page::Settings { direct, .. } => (
                accent(&bold("Todo tree settings")),
                if direct {
                    "↑↓ select · ←→ change · esc close".into()
                } else {
                    "↑↓ select · ←→ change · esc back".into()
                },
            ),
        };
        let height = height.saturating_sub(3).max(1); // pi's footer and top row.
        let mut footer = hints(&keys, width);
        if !self.message.is_empty() {
            footer.insert(0, sanitize(&self.message));
        }
        footer.truncate(height.saturating_sub(3));
        if height >= footer.len() + 9 {
            footer.insert(0, String::new());
        }
        let rules = height >= footer.len() + 7;
        let header = height > 1;
        let budget = height - footer.len() - usize::from(header) - 2 * usize::from(rules);
        let mut window = |len: usize, index: usize| {
            if len > budget {
                title.push_str(&dim(&format!("  ({}/{len})", index + 1)));
            }
            index
                .saturating_sub(budget / 2)
                .min(len.saturating_sub(budget))
        };
        let body = match &mut self.page {
            Page::Tree if rows.is_empty() => vec!["  No tasks. Press a to add one.".to_owned()],
            Page::Tree => {
                let start = window(rows.len(), cursor);
                rows.iter()
                    .enumerate()
                    .skip(start)
                    .take(budget)
                    .map(|(i, row)| {
                        format!(
                            "{}{}",
                            pointer(i == cursor),
                            row.line(width.saturating_sub(2))
                        )
                    })
                    .collect()
            }
            Page::Settings { index, .. } => {
                let start = window(settings::ITEMS.len(), *index);
                settings::ITEMS
                    .iter()
                    .enumerate()
                    .skip(start)
                    .take(budget)
                    .map(|(i, setting)| {
                        let (label, value) = setting.field(config);
                        let span = width.saturating_sub(4 + visible_width(&value)).min(22);
                        format!(
                            "{}{}  {}",
                            pointer(i == *index),
                            fit(label, span),
                            accent(&value)
                        )
                    })
                    .collect()
            }
            Page::Details { scroll } => {
                let lines = details(rows[cursor].task, state, width);
                *scroll = (*scroll).min(lines.len().saturating_sub(budget));
                if lines.len() > budget {
                    title.push_str(&dim(&format!(
                        "  {}–{} of {}",
                        *scroll + 1,
                        *scroll + budget,
                        lines.len()
                    )));
                }
                lines.into_iter().skip(*scroll).take(budget).collect()
            }
        };
        let rule = dim(&"─".repeat(width.min(160)));
        let mut lines = Vec::new();
        if rules {
            lines.push(rule.clone());
        }
        if header {
            lines.push(title);
        }
        lines.extend(body);
        lines.extend(footer);
        if rules {
            lines.push(rule);
        }
        lines
            .into_iter()
            .map(|line| truncate(&line, width))
            .collect()
    }
}
