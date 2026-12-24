//! A recap as a chat card, as the lines of the widget above the editor, and as Markdown for
//! the clients of `rpc` and ACP mode.

mod preview;

use pi_ext_sdk::Theme;
use pi_ext_sdk::style::{bold, char_width, truncate, visible_width};
use preview::Preview;

use crate::episode::clock;
use crate::recap::{DONE, NEEDS_YOU, RUNNING, Recap, Section, Source, span};

const MAX_CARD_WIDTH: usize = 100;
const MIN_CARD_WIDTH: usize = 20;
const PREVIEW_ITEMS: usize = 3;
const HEADLINE_LINES: usize = 3;
const ITEM_LINES: usize = 2;
const WIDGET_HEADLINE_LINES: usize = 2;
const WIDGET_LEAD: &str = "✻ Recap";

/// `14:32 · 2 runs · 14 min · by the agent`.
pub fn meta(recap: &Recap) -> String {
    let mut parts = vec![clock(recap.created_at)];
    if recap.runs > 1 {
        parts.push(format!("{} runs", recap.runs));
    }
    if recap.minutes > 0 {
        parts.push(span(recap.minutes));
    }
    parts.push(match recap.source {
        Source::Agent => "by the agent".to_owned(),
        Source::Model => {
            let model = recap.model.as_deref().unwrap_or("model");
            format!("by {}", model.rsplit('/').next().unwrap_or(model))
        }
        Source::Digest => "digest".to_owned(),
    });
    parts.retain(|part| !part.is_empty());
    parts.join(" · ")
}

/// The mark before each item of a section, and its color token.
fn mark(title: &str) -> (&'static str, &'static str) {
    match title {
        DONE => ("✓", "success"),
        NEEDS_YOU => ("!", "warning"),
        RUNNING => ("○", "muted"),
        _ => ("•", "muted"),
    }
}

fn label(title: &str) -> &str {
    match title {
        RUNNING => "Running",
        _ => title,
    }
}

/// The card shows the same preview as chat until the user expands it.
pub fn card(
    recap: &Recap,
    width: usize,
    theme: &Theme,
    expanded: bool,
    expand_key: &str,
) -> Vec<String> {
    let width = width.min(MAX_CARD_WIDTH);
    if width < MIN_CARD_WIDTH {
        let preview = Preview::new(recap, 1);
        let line = format!("{} {}", theme.fg("accent", "✻"), preview.headline);
        return vec![truncate(&line, width)];
    }
    let inner = width - 4;
    let (body, hint) = if expanded {
        (full_card(recap, inner, theme), meta(recap))
    } else {
        preview_card(recap, inner, theme, expand_key)
    };
    let border = |text: &str| theme.fg("borderMuted", text);
    let title = format!(" {} ", theme.fg("accent", &bold("Recap")));
    let info = if hint.is_empty() {
        String::new()
    } else {
        format!(" {} ", truncate(&hint, width - 13))
    };
    let fill = width - 4 - visible_width(&title) - visible_width(&info);
    let mut lines = vec![format!(
        "{}{title}{}{}{}",
        border("╭─"),
        border(&"─".repeat(fill)),
        theme.fg("muted", &info),
        border("─╮")
    )];
    for line in body {
        let pad = inner.saturating_sub(visible_width(&line));
        lines.push(format!(
            "{} {line}{} {}",
            border("│"),
            " ".repeat(pad),
            border("│")
        ));
    }
    lines.push(border(&format!("╰{}╯", "─".repeat(width - 2))));
    lines
}

fn preview_card(
    recap: &Recap,
    width: usize,
    theme: &Theme,
    expand_key: &str,
) -> (Vec<String>, String) {
    let preview = Preview::new(recap, PREVIEW_ITEMS);
    let mut more = preview.more;
    let mut up_to = |text: &str, max: usize| {
        let (lines, cut) = wrap_at_most(text, width, max);
        more |= cut;
        lines
    };
    let mut body: Vec<_> = up_to(&preview.headline, HEADLINE_LINES)
        .iter()
        .map(|line| bold(line))
        .collect();
    for (title, item) in preview.items {
        let prefix = format!("{}:", label(title));
        let styled = theme.fg(mark(title).1, &bold(&prefix));
        let mut lines = up_to(&format!("{prefix} {item}"), ITEM_LINES);
        lines[0] = lines[0].replacen(&prefix, &styled, 1);
        body.extend(lines);
    }
    let hint = if !more {
        String::new()
    } else if visible_width(expand_key) + 20 > width {
        expand_key.to_owned()
    } else {
        format!("{expand_key} to expand")
    };
    (body, hint)
}

fn full_card(recap: &Recap, width: usize, theme: &Theme) -> Vec<String> {
    let mut body: Vec<_> = wrap(&recap.headline, width)
        .iter()
        .map(|line| bold(line))
        .collect();
    for section in &recap.sections {
        if !body.is_empty() {
            body.push(String::new());
        }
        let title = match section.title.as_str() {
            NEEDS_YOU => theme.fg("warning", &bold(&section.title)),
            _ => bold(&section.title),
        };
        body.push(title);
        body.extend(section_lines(section, width, theme));
    }
    body
}

/// The wrapped lines of one section, with its mark before each item.
fn section_lines(section: &Section, width: usize, theme: &Theme) -> Vec<String> {
    let mut lines = Vec::new();
    if section.plain {
        for item in &section.items {
            lines.extend(wrap(item, width));
        }
        return lines;
    }
    let (glyph, color) = mark(&section.title);
    for item in &section.items {
        for (index, line) in wrap(item, width.saturating_sub(2)).into_iter().enumerate() {
            let lead = if index == 0 {
                theme.fg(color, glyph)
            } else {
                " ".into()
            };
            lines.push(format!("{lead} {line}"));
        }
    }
    lines
}

/// The widget above the editor, in at most `max_lines` lines.
pub fn widget(recap: &Recap, width: Option<usize>, theme: &Theme, max_lines: usize) -> Vec<String> {
    let fit = |line: String| match width {
        Some(width) => truncate(&line, width),
        None => line,
    };
    let preview = Preview::new(recap, max_lines.saturating_sub(1));
    // The headline ends with where the work stands, so it gets a second line before the items
    // that would share it. One line stays for the first item, which is the most urgent.
    let reserved = usize::from(!preview.items.is_empty() && max_lines > 1);
    let budget = max_lines
        .saturating_sub(reserved)
        .clamp(1, WIDGET_HEADLINE_LINES);
    let lead_width = visible_width(WIDGET_LEAD) + 1;
    let mut head = match width {
        Some(width) => wrap_at_most(&preview.headline, width.saturating_sub(lead_width), budget).0,
        None => vec![preview.headline.clone()],
    };
    if head.is_empty() {
        head.push(String::new());
    }
    let mut lines = Vec::new();
    for (index, text) in head.iter().enumerate() {
        let lead = match index {
            0 => theme.fg("accent", WIDGET_LEAD),
            _ => " ".repeat(lead_width - 1),
        };
        lines.push(fit(format!("{lead} {text}")));
    }
    let room = max_lines.saturating_sub(lines.len());
    for (title, item) in preview.items.into_iter().take(room) {
        let (glyph, color) = mark(title);
        lines.push(fit(format!("  {} {item}", theme.fg(color, glyph))));
    }
    lines
}

/// `text` wrapped to `width` in at most `max` lines; the last line ends with `…` when the text
/// did not fit. Also returns whether it was cut.
fn wrap_at_most(text: &str, width: usize, max: usize) -> (Vec<String>, bool) {
    let mut lines = wrap(text, width);
    let max = max.max(1);
    if lines.len() <= max {
        return (lines, false);
    }
    lines.truncate(max);
    lines[max - 1] = truncate(&format!("{}…", lines[max - 1]), width);
    (lines, true)
}

/// The recap as one message for `rpc` and ACP clients. Paseo's pi provider shows it as plain
/// text and ACP clients render it as Markdown, so it uses only what reads well in both: plain
/// titles, `-` lists, and paragraphs between blank lines.
pub fn message(recap: &Recap) -> String {
    let preview = Preview::new(recap, PREVIEW_ITEMS);
    let mut parts = Vec::new();
    if !preview.headline.is_empty() {
        parts.push(preview.headline);
    }
    if !preview.items.is_empty() {
        let items = preview
            .items
            .iter()
            .map(|(title, item)| format!("- {}: {item}", label(title)));
        parts.push(items.collect::<Vec<_>>().join("\n"));
    }
    if preview.more {
        parts.push("More: /recap full".into());
    }
    parts.join("\n\n")
}

pub fn full_message(recap: &Recap) -> String {
    let mut parts = vec![format!("Recap · {}", meta(recap))];
    if !recap.headline.is_empty() {
        parts.push(recap.headline.clone());
    }
    for section in &recap.sections {
        let body = if section.plain {
            format!("\n{}", paragraphs(&section.items))
        } else {
            let items = section.items.iter().map(|item| format!("- {item}"));
            items.collect::<Vec<_>>().join("\n")
        };
        parts.push(format!("{}\n{body}", section.title));
    }
    parts.join("\n\n")
}

/// Lines as blocks between blank lines: list items stay together, and each other line is its
/// own paragraph, so Markdown does not join them.
fn paragraphs(lines: &[String]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut in_list = false;
    for line in lines {
        let item = line.strip_prefix("• ");
        if !out.is_empty() && !(in_list && item.is_some()) {
            out.push(String::new());
        }
        out.push(item.map_or_else(|| line.clone(), |item| format!("- {item}")));
        in_list = item.is_some();
    }
    out.join("\n")
}

/// `text` in lines of at most `width` columns, broken at spaces; longer words are split.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let (mut line, mut used) = (String::new(), 0);
    for word in text.split_whitespace() {
        let size = visible_width(word);
        if used > 0 && used + 1 + size > width {
            lines.push(std::mem::take(&mut line));
            used = 0;
        }
        if used > 0 {
            line.push(' ');
            used += 1;
        }
        for c in word.chars() {
            let w = char_width(c);
            if used + w > width && used > 0 {
                lines.push(std::mem::take(&mut line));
                used = 0;
            }
            line.push(c);
            used += w;
        }
    }
    if !line.is_empty() {
        lines.push(line);
    }
    lines
}
