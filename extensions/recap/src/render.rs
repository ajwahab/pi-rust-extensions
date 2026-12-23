//! A recap as a chat card, as the lines of the widget above the editor, and as Markdown for
//! the clients of `rpc` and ACP mode.

use pi_ext_sdk::Theme;
use pi_ext_sdk::style::{bold, char_width, truncate, visible_width};

use crate::episode::clock;
use crate::recap::{DONE, NEEDS_YOU, RUNNING, Recap, Section, Source, span};

const MAX_CARD_WIDTH: usize = 100;
const MIN_CARD_WIDTH: usize = 20;
/// Wrapped lines of a section while the card is collapsed.
const COLLAPSED_LINES: usize = 6;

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
fn mark(section: &Section) -> (&'static str, &'static str) {
    match section.title.as_str() {
        DONE => ("✓", "success"),
        NEEDS_YOU => ("!", "warning"),
        RUNNING => ("○", "muted"),
        _ => ("•", "muted"),
    }
}

/// The card in the chat: a rounded frame with the headline and the sections. Collapsed, each
/// section shows at most [`COLLAPSED_LINES`] lines.
pub fn card(
    recap: &Recap,
    width: usize,
    theme: &Theme,
    expanded: bool,
    expand_key: &str,
) -> Vec<String> {
    let width = width.min(MAX_CARD_WIDTH);
    if width < MIN_CARD_WIDTH {
        return compact(recap, width, theme);
    }
    let inner = width - 4;
    let mut body: Vec<String> = Vec::new();
    for line in wrap(&recap.headline, inner) {
        body.push(bold(&line));
    }
    for section in &recap.sections {
        if !body.is_empty() {
            body.push(String::new());
        }
        let title = match section.title.as_str() {
            NEEDS_YOU => theme.fg("warning", &bold(&section.title)),
            _ => bold(&section.title),
        };
        body.push(title);
        let lines = section_lines(section, inner, theme);
        let hidden = if expanded {
            0
        } else {
            lines.len().saturating_sub(COLLAPSED_LINES)
        };
        let shown = lines.len() - hidden;
        body.extend(lines.into_iter().take(shown));
        if hidden > 0 {
            let plural = if hidden == 1 { "" } else { "s" };
            let note = format!("… {hidden} more line{plural} · {expand_key} to expand");
            body.push(theme.fg("muted", &truncate(&note, inner)));
        }
    }
    let border = |text: &str| theme.fg("borderMuted", text);
    let title = format!(" {} ", theme.fg("accent", &bold("Recap")));
    let meta = format!(" {} ", meta(recap));
    let meta = truncate(&meta, width.saturating_sub(12));
    let fill = width.saturating_sub(4 + visible_width(&title) + visible_width(&meta));
    let mut lines = vec![format!(
        "{}{title}{}{}{}",
        border("╭─"),
        border("─"),
        theme.fg("muted", &meta),
        border(&format!("{}╮", "─".repeat(fill)))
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

/// The wrapped lines of one section, with its mark before each item.
fn section_lines(section: &Section, width: usize, theme: &Theme) -> Vec<String> {
    let mut lines = Vec::new();
    if section.plain {
        for item in &section.items {
            lines.extend(wrap(item, width));
        }
        return lines;
    }
    let (glyph, color) = mark(section);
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

/// One line for a terminal too narrow for the frame.
fn compact(recap: &Recap, width: usize, theme: &Theme) -> Vec<String> {
    let line = format!("{} {}", theme.fg("accent", "✻"), recap.headline);
    vec![truncate(&line, width)]
}

/// The widget above the editor: the headline, then what needs the user, what still runs, and
/// what is done, in at most `max_lines` lines.
pub fn widget(recap: &Recap, width: Option<usize>, theme: &Theme, max_lines: usize) -> Vec<String> {
    let fit = |line: String| match width {
        Some(width) => truncate(&line, width),
        None => line,
    };
    let head = format!(
        "{} {} {}",
        theme.fg("accent", "✻ Recap"),
        theme.fg("muted", &format!("{} ·", clock(recap.created_at))),
        recap.headline
    );
    let mut lines = vec![fit(head)];
    for title in [NEEDS_YOU, RUNNING, DONE] {
        let Some(section) = recap.sections.iter().find(|s| s.title == title) else {
            continue;
        };
        let (glyph, color) = mark(section);
        for item in &section.items {
            if lines.len() >= max_lines {
                return lines;
            }
            lines.push(fit(format!("  {} {item}", theme.fg(color, glyph))));
        }
    }
    lines.truncate(max_lines.max(1));
    lines
}

/// The recap as one message for `rpc` and ACP clients. Paseo's pi provider shows it as plain
/// text and ACP clients render it as Markdown, so it uses only what reads well in both: plain
/// titles, `-` lists, and paragraphs between blank lines.
pub fn message(recap: &Recap) -> String {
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
