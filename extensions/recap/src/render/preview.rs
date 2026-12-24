//! The short view shared by the card, widget and client message. The saved recap stays intact.

use pi_ext_sdk::style::{truncate, visible_width};

use crate::recap::{DONE, NEEDS_YOU, REPORT, RUNNING, Recap, SINCE, Source};

const LINE_WIDTH: usize = 80;
/// Room for the goal and where it stands, which a recap leads with.
const HEADLINE_WIDTH: usize = 240;

pub(super) struct Preview<'a> {
    pub headline: String,
    pub items: Vec<(&'a str, String)>,
    pub more: bool,
}

impl<'a> Preview<'a> {
    pub fn new(recap: &'a Recap, limit: usize) -> Self {
        if recap.source == Source::Digest {
            return Self::digest(recap, limit);
        }
        let headline = single_line(&recap.headline);
        let mut items = Vec::new();
        let mut sections: Vec<_> = recap.sections.iter().collect();
        sections.sort_by_key(|section| match section.title.as_str() {
            NEEDS_YOU => 0,
            RUNNING => 1,
            _ => 2,
        });
        for section in sections {
            let title = section.title.as_str();
            for item in &section.items {
                let text = single_line(item);
                if text.is_empty() || (title == DONE && text == headline) {
                    continue;
                }
                let row = (title, text);
                if !items.contains(&row) {
                    items.push(row);
                }
            }
        }
        Self::fit(headline, items, limit, false)
    }

    // A digest's stored headline counts updates. Show the newest update and one line of context instead.
    fn digest(recap: &'a Recap, limit: usize) -> Self {
        let section = |name| recap.sections.iter().find(|s| s.title == name);
        let updates = section(SINCE);
        let latest = updates.and_then(|s| s.items.last());
        let report = section(REPORT);
        let context = report.and_then(|s| {
            let first = s.items.first()?;
            match first.trim_end_matches(':').to_lowercase().as_str() {
                "summary" | "report" | "update" => s.items.get(1).or(Some(first)),
                _ => Some(first),
            }
        });
        let headline = latest
            .or(context)
            .map_or_else(|| "No report yet.".into(), |s| single_line(s));
        let mut items = Vec::new();
        if let Some(line) = context.filter(|_| latest.is_some()) {
            items.push((REPORT, single_line(line)));
        }
        let more = recap.sections.iter().any(|s| s.items.len() > 1);
        Self::fit(headline, items, limit, more)
    }

    fn fit(
        mut headline: String,
        mut items: Vec<(&'a str, String)>,
        limit: usize,
        mut more: bool,
    ) -> Self {
        more |= items.len() > limit;
        items.truncate(limit);
        let texts = items.iter_mut().map(|(_, s)| (s, LINE_WIDTH));
        for (text, width) in std::iter::once((&mut headline, HEADLINE_WIDTH)).chain(texts) {
            if visible_width(text) > width {
                more = true;
                *text = excerpt(text, width);
            }
        }
        Self {
            headline,
            items,
            more,
        }
    }
}

fn excerpt(text: &str, width: usize) -> String {
    let short = truncate(text, width);
    if let Some((sentence, _)) = short.rsplit_once(". ") {
        return format!("{sentence}.");
    }
    if let Some((clause, _)) = short.rsplit_once(", ")
        && visible_width(clause) >= width / 2
    {
        return format!("{clause}…");
    }
    match short.rsplit_once(' ') {
        Some((prefix, _)) if visible_width(prefix) >= width / 2 => format!("{prefix}…"),
        _ => short,
    }
}

fn single_line(text: &str) -> String {
    text.trim_start_matches("• ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}
