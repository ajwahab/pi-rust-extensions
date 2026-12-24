//! A recap and its three writers: the agent (`recap` tool), a model (`llm.complete`), and the
//! digest, which needs no model call.

use std::path::Path;

use pi_ext_sdk::{Host, LlmRequest};
use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::episode::{Episode, Item, cut};

pub const DONE: &str = "Done";
pub const NEEDS_YOU: &str = "Needs you";
pub const RUNNING: &str = "Still running";
pub const REPORT: &str = "Last report";
pub const SINCE: &str = "Since then";

const MAX_ITEMS: usize = 8;
const ITEM_LIMIT: usize = 400;
/// An agent message at least this long counts as a full report in a digest.
const REPORT_MIN_CHARS: usize = 400;
const REPORT_MAX_LINES: usize = 40;
const SINCE_LIMIT: usize = 160;
const TRANSCRIPT_BUDGET: usize = 24_000;
const EARLIER_BUDGET: usize = 6_000;

pub const BRIEF: &str = "Lead with the overall goal and the current task, named so the user \
    recognizes them after hours in other projects (the feature, bug, file, or PR), then where it \
    stands. Write 1 or 2 plain sentences under 40 words. Never write a bare status such as \
    \"waiting for you\" or \"all done\": say what is done or what the user must decide. Add at most \
    3 items, up to 12 words each, actions only the user can take first, then running work. When a \
    question to the user is open, its item states the question. Skip root-cause narrative, fix \
    internals, process details and internal IDs.";

const SYSTEM: &str = "You write the recap a user reads when they return to a coding session, \
    often after hours of work in other projects. It must tell them what the session is about and \
    what happens next without scrolling. <earlier_conversation> holds the conversation before \
    their last message and gives the goal. <transcript> holds everything since; recap that work. \
    Use only what these show, in plain sentences without a title. Reply in this format, omitting \
    empty sections:

<goal and current task, then where it stands>

Needs you:
- <decision or action only the user can take>

Still running:
- <unfinished job>

Done:
- <important result not in the headline>";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    Agent,
    Model,
    Digest,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Section {
    pub title: String,
    pub items: Vec<String>,
    /// Lines of text as written, without bullets.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub plain: bool,
}

impl Section {
    fn new(title: &str, items: Vec<String>) -> Self {
        Self {
            title: title.to_owned(),
            items,
            plain: false,
        }
    }
}

/// The data of a `recap` session entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Recap {
    pub source: Source,
    pub headline: String,
    #[serde(default)]
    pub sections: Vec<Section>,
    /// Unix time in milliseconds.
    pub created_at: i64,
    /// Runs since the last user message.
    #[serde(default)]
    pub runs: usize,
    #[serde(default)]
    pub minutes: u64,
    /// `provider/id` of a model recap.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// Arguments of the `recap` tool.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct ToolArgs {
    pub headline: String,
    #[serde(default)]
    pub done: Vec<String>,
    #[serde(default)]
    pub needs_you: Vec<String>,
    #[serde(default)]
    pub running: Vec<String>,
}

impl Recap {
    fn new(source: Source, headline: String, sections: Vec<Section>, episode: &Episode) -> Self {
        Self {
            source,
            headline,
            sections: sections
                .into_iter()
                .filter(|s| !s.items.is_empty())
                .collect(),
            created_at: chrono::Utc::now().timestamp_millis(),
            runs: episode.answers,
            minutes: episode.minutes(),
            model: None,
        }
    }

    pub fn from_tool(args: ToolArgs, episode: &Episode) -> Self {
        let items = |list: Vec<String>| {
            let list = list.iter().map(|item| strip_bullet(&clean(item)));
            let list = list.filter(|i| !i.is_empty());
            list.take(MAX_ITEMS).map(|i| cut(&i, ITEM_LIMIT)).collect()
        };
        let sections = vec![
            Section::new(DONE, items(args.done)),
            Section::new(NEEDS_YOU, items(args.needs_you)),
            Section::new(RUNNING, items(args.running)),
        ];
        // The tool call ends this run, but its result is not in the session yet.
        let mut recap = Recap::new(Source::Agent, clean(&args.headline), sections, episode);
        recap.runs = episode.answers + 1;
        recap
    }

    /// The recap in a model reply; `None` when the reply has no text.
    pub fn from_model_text(text: &str, model: Option<String>, episode: &Episode) -> Option<Self> {
        let (headline, sections) = parse_reply(text);
        if headline.is_empty() && sections.is_empty() {
            return None;
        }
        let mut recap = Recap::new(Source::Model, headline, sections, episode);
        recap.model = model;
        Some(recap)
    }

    /// The agent's last full report and what came after it, without a model call.
    pub fn digest(episode: &Episode) -> Self {
        let agent: Vec<(usize, &str, bool)> = episode
            .items
            .iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                Item::Agent { text, answer, .. } => Some((index, text.as_str(), *answer)),
                _ => None,
            })
            .collect();
        let report = agent
            .iter()
            .rev()
            .find(|(_, text, _)| text.chars().count() >= REPORT_MIN_CHARS)
            .or_else(|| agent.iter().find(|(_, _, answer)| *answer))
            .or(agent.last());
        let mut sections = Vec::new();
        let mut after = 0;
        if let Some((index, text, _)) = report {
            let lines = text.lines().map(clean).filter(|l| !l.is_empty());
            let mut section = Section::new(REPORT, lines.take(REPORT_MAX_LINES).collect());
            section.plain = true;
            sections.push(section);
            after = index + 1;
        }
        let since: Vec<String> = episode.items[after.min(episode.items.len())..]
            .iter()
            .filter_map(|item| match item {
                Item::Agent { text, .. } | Item::Message { text, .. } => first_line(text),
                Item::ToolError { tool, text, .. } => Some(format!("{tool} failed: {text}")),
                _ => None,
            })
            .map(|line| cut(&line, SINCE_LIMIT))
            .collect();
        let updates = since.len();
        sections.push(Section::new(SINCE, since));
        let headline = match (report, updates) {
            (Some(_), 0) => "The agent's last full report.".to_owned(),
            (Some(_), 1) => "1 update came after the agent's last full report.".to_owned(),
            (Some(_), n) => format!("{n} updates came after the agent's last full report."),
            (None, _) => "What happened since your last message.".to_owned(),
        };
        Recap::new(Source::Digest, headline, sections, episode)
    }
}

/// `under a minute`, `14 min`, or `2 h 5 min`.
pub fn span(minutes: u64) -> String {
    match minutes {
        0 => "under a minute".into(),
        m if m < 60 => format!("{m} min"),
        m if m % 60 == 0 => format!("{} h", m / 60),
        m => format!("{} h {} min", m / 60, m % 60),
    }
}

/// The headline and sections of a model reply in the format of [`SYSTEM`]. Text before the
/// first section is the headline; lines in a section are its items.
pub fn parse_reply(text: &str) -> (String, Vec<Section>) {
    let mut headline: Vec<String> = Vec::new();
    let mut sections: Vec<Section> = Vec::new();
    for raw in text.lines() {
        let line = clean(raw);
        if line.is_empty() {
            continue;
        }
        let rest = match split_title(&line) {
            Some((title, rest)) => {
                sections.push(Section::new(title, Vec::new()));
                rest
            }
            // An unknown heading after the sections starts a part that the recap leaves out.
            None if !sections.is_empty() && line.ends_with(':') => {
                sections.push(Section::default());
                continue;
            }
            None => line.as_str(),
        };
        let item = strip_bullet(rest);
        if item.is_empty() {
            continue;
        }
        match sections.last_mut() {
            Some(section) if section.items.len() < MAX_ITEMS => {
                section.items.push(cut(&item, ITEM_LIMIT));
            }
            Some(_) => {}
            None => headline.push(item),
        }
    }
    sections.retain(|s| !s.title.is_empty() && !s.items.is_empty());
    (cut(&sentences(&headline), ITEM_LIMIT), sections)
}

/// Headline lines as one text. A line without end punctuation, such as a title, gets a period.
fn sentences(lines: &[String]) -> String {
    let mut text = String::new();
    for line in lines {
        if !text.is_empty() {
            if !text.ends_with(['.', '!', '?', ':', ';']) {
                text.push('.');
            }
            text.push(' ');
        }
        text.push_str(line);
    }
    text
}

/// `Done:`, `Needs you`, or `Still running: text` as the section title and the rest.
fn split_title(line: &str) -> Option<(&'static str, &str)> {
    let (head, rest) = match line.split_once(':') {
        Some((head, rest)) => (head, rest.trim()),
        None => (line, ""),
    };
    let title = match head.trim().to_lowercase().as_str() {
        "done" => DONE,
        "needs you" => NEEDS_YOU,
        "still running" | "running" => RUNNING,
        _ => return None,
    };
    Some((title, rest))
}

fn strip_bullet(line: &str) -> String {
    let line = line.trim();
    let line = ["- ", "* ", "• ", "· "]
        .iter()
        .find_map(|bullet| line.strip_prefix(bullet))
        .unwrap_or(line);
    let numbered = line
        .split_once(". ")
        .filter(|(n, _)| n.parse::<u32>().is_ok());
    numbered.map_or(line, |(_, rest)| rest).trim().to_owned()
}

/// One line without Markdown headings, emphasis markers, and code ticks.
pub fn clean(line: &str) -> String {
    let line = line.trim();
    let hashes = line.chars().take_while(|c| *c == '#').count();
    let line = match line[hashes..].strip_prefix(' ') {
        Some(heading) if (1..=6).contains(&hashes) => heading,
        _ => line,
    };
    let line = line.replace("**", "").replace("__", "").replace('`', "");
    match line.strip_prefix("- ").or_else(|| line.strip_prefix("* ")) {
        Some(rest) => format!("• {}", rest.trim()),
        None => line.trim().to_owned(),
    }
}

/// The first line of `text` that is not an XML-like tag, such as `<background-task-notification>`.
fn first_line(text: &str) -> Option<String> {
    text.lines()
        .map(clean)
        .find(|line| !line.is_empty() && !(line.starts_with('<') && line.ends_with('>')))
}

/// The prompt of a model recap: where the session runs, the conversation before the last user
/// message, and the work since.
pub fn build_prompt(
    episode: &Episode,
    config: &Config,
    cwd: &Path,
    session_name: Option<&str>,
) -> String {
    let mut session = vec![format!("Project directory: {}", cwd.display())];
    if let Some(name) = session_name.map(str::trim).filter(|n| !n.is_empty()) {
        session.push(format!("Session name: {name}"));
    }
    let mut parts = vec![format!("<session>\n{}\n</session>", session.join("\n"))];
    let earlier = episode.earlier_transcript(EARLIER_BUDGET);
    if !earlier.is_empty() {
        parts.push(format!(
            "<earlier_conversation>\n{earlier}\n</earlier_conversation>"
        ));
    }
    parts.push(format!(
        "<transcript>\n{}\n</transcript>",
        episode.transcript(TRANSCRIPT_BUDGET)
    ));
    if let Some(instructions) = &config.instructions {
        parts.push(instructions.clone());
    }
    parts.push("Write the recap.".into());
    parts.join("\n\n")
}

/// One `llm.complete` call with the configured model, else the session model.
pub async fn ask_model(host: &Host, episode: &Episode, config: &Config) -> Result<Recap, String> {
    let snapshot = host.snapshot();
    let session_name = snapshot.as_ref().and_then(|s| s.session_name.as_deref());
    let prompt = build_prompt(episode, config, &host.cwd(), session_name);
    let mut request = LlmRequest::prompt(prompt)
        .system(format!("{SYSTEM}\n\n{BRIEF}"))
        .max_tokens(4_000);
    if let Some(model) = &config.model {
        request = request.model(model.clone());
    }
    if let Some(level) = &config.thinking {
        request = request.reasoning(level.clone());
    }
    let response = host
        .complete(request)
        .await
        .map_err(|err| err.message().to_owned())?;
    let model = config
        .model
        .clone()
        .or_else(|| snapshot.and_then(|s| s.model_ref()));
    Recap::from_model_text(&response.text, model, episode)
        .ok_or_else(|| "the model returned no recap".to_owned())
}
