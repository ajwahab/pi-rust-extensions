//! The episode: the session branch from the last user message on, which a recap covers. It
//! holds the first run and every later run that a background result, timer, or subagent started.

mod earlier;

use serde_json::Value;

use crate::config::Config;

/// Session entry type of a recap and name of the agent's tool.
pub const ENTRY: &str = "recap";
pub const TOOL: &str = "recap";

const USER_LIMIT: usize = 3_000;
const AGENT_LIMIT: usize = 2_000;
const MESSAGE_LIMIT: usize = 800;
const SUMMARY_LIMIT: usize = 2_000;
const ERROR_LIMIT: usize = 200;
const FILES_SHOWN: usize = 8;

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    User {
        at: Option<i64>,
        text: String,
    },
    /// Text of an assistant message; `answer` when it ended a run.
    Agent {
        at: Option<i64>,
        text: String,
        answer: bool,
    },
    /// Tool calls in a row, as `(name, count)` in call order, and the files they wrote.
    Tools {
        at: Option<i64>,
        calls: Vec<(String, usize)>,
        files: Vec<String>,
    },
    ToolError {
        at: Option<i64>,
        tool: String,
        text: String,
    },
    /// A displayed custom message, such as a background task notification.
    Message {
        at: Option<i64>,
        source: String,
        text: String,
    },
    Recap {
        at: Option<i64>,
        headline: String,
    },
    /// The summary of a compaction or of an abandoned branch.
    Summary {
        at: Option<i64>,
        text: String,
    },
}

impl Item {
    fn at(&self) -> Option<i64> {
        match self {
            Item::User { at, .. }
            | Item::Agent { at, .. }
            | Item::Tools { at, .. }
            | Item::ToolError { at, .. }
            | Item::Message { at, .. }
            | Item::Recap { at, .. }
            | Item::Summary { at, .. } => *at,
        }
    }
}

/// Why a recap is written on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The agent ran again after it had answered, so its answer is no longer the last message.
    FollowUps,
    /// The work took at least `afterMinutes`.
    Long,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Episode {
    pub items: Vec<Item>,
    /// The conversation before the last user message, for the goal of the session.
    pub earlier: Vec<Item>,
    pub started_ms: Option<i64>,
    pub ended_ms: Option<i64>,
    /// Runs that ended: assistant messages that stopped, and calls of the `recap` tool.
    pub answers: usize,
    pub tools: usize,
    /// The newest recap came after the last activity of the agent.
    pub recap_current: bool,
}

impl Episode {
    /// The episode of `branch` (the entries of `session.getBranch`), or `None` before the first
    /// user message.
    pub fn from_branch(branch: &[Value]) -> Option<Episode> {
        let start = branch.iter().rposition(is_user_message)?;
        let mut episode = Episode {
            earlier: earlier::items(&branch[..start]),
            ..Episode::default()
        };
        let (mut last_activity, mut last_recap) = (0, None);
        for (index, entry) in branch.iter().enumerate().skip(start) {
            let at = timestamp_ms(entry);
            if at.is_some() {
                episode.started_ms = episode.started_ms.or(at);
                episode.ended_ms = at;
            }
            match entry["type"].as_str() {
                Some("message") => {
                    if episode.add_message(&entry["message"], at) {
                        last_activity = index;
                    }
                }
                Some("custom_message") if entry["display"] == true => {
                    let text = content_text(&entry["content"]);
                    let source = entry["customType"].as_str().unwrap_or("extension");
                    episode.items.push(Item::Message {
                        at,
                        source: source.to_owned(),
                        text,
                    });
                    last_activity = index;
                }
                Some("custom") if entry["customType"] == ENTRY => {
                    let headline = entry["data"]["headline"].as_str().unwrap_or_default();
                    episode.items.push(Item::Recap {
                        at,
                        headline: headline.to_owned(),
                    });
                    last_recap = Some(index);
                }
                _ => {}
            }
        }
        episode.recap_current = last_recap.is_some_and(|recap| recap > last_activity);
        Some(episode)
    }

    /// Adds one message; returns whether it is activity that a recap should cover.
    fn add_message(&mut self, message: &Value, at: Option<i64>) -> bool {
        match message["role"].as_str() {
            Some("user") => {
                let text = content_text(&message["content"]);
                self.items.push(Item::User { at, text });
                true
            }
            Some("assistant") => {
                let blocks = message["content"].as_array().map(Vec::as_slice);
                let blocks = blocks.unwrap_or_default();
                let text = blocks
                    .iter()
                    .filter(|b| b["type"] == "text")
                    .filter_map(|b| b["text"].as_str())
                    .collect::<Vec<_>>()
                    .join("\n");
                let answer = matches!(message["stopReason"].as_str(), Some("stop" | "length"));
                if answer {
                    self.answers += 1;
                }
                if !text.trim().is_empty() {
                    let text = text.trim().to_owned();
                    self.items.push(Item::Agent { at, text, answer });
                }
                let calls: Vec<&Value> =
                    blocks.iter().filter(|b| b["type"] == "toolCall").collect();
                self.tools += calls.len();
                for call in calls {
                    self.add_tool_call(call, at);
                }
                true
            }
            // A recap the agent left ends its run; a failed call is a step like any other.
            Some("toolResult") if message["toolName"] == TOOL && message["isError"] != true => {
                self.answers += 1;
                false
            }
            Some("toolResult") => {
                if message["isError"] == true {
                    let text = content_text(&message["content"]);
                    let line = text.lines().find(|l| !l.trim().is_empty()).unwrap_or("");
                    self.items.push(Item::ToolError {
                        at,
                        tool: message["toolName"].as_str().unwrap_or("tool").to_owned(),
                        text: cut(line.trim(), ERROR_LIMIT),
                    });
                }
                true
            }
            _ => false,
        }
    }

    /// Counts the call into the `Tools` item at the end, or starts one.
    fn add_tool_call(&mut self, call: &Value, at: Option<i64>) {
        let name = call["name"].as_str().unwrap_or("tool").to_owned();
        if name == TOOL {
            return;
        }
        let file = matches!(name.as_str(), "edit" | "write")
            .then(|| {
                let args = &call["arguments"];
                args["path"].as_str().or(args["file_path"].as_str())
            })
            .flatten()
            .map(str::to_owned);
        if !matches!(self.items.last(), Some(Item::Tools { .. })) {
            self.items.push(Item::Tools {
                at,
                calls: Vec::new(),
                files: Vec::new(),
            });
        }
        let Some(Item::Tools { calls, files, .. }) = self.items.last_mut() else {
            return;
        };
        match calls.iter_mut().find(|(known, _)| *known == name) {
            Some((_, count)) => *count += 1,
            None => calls.push((name, 1)),
        }
        if let Some(file) = file
            && !files.contains(&file)
        {
            files.push(file);
        }
    }

    pub fn minutes(&self) -> u64 {
        match (self.started_ms, self.ended_ms) {
            (Some(start), Some(end)) if end > start => ((end - start) / 60_000) as u64,
            _ => 0,
        }
    }

    pub fn has_agent_output(&self) -> bool {
        self.items.iter().any(|item| {
            matches!(
                item,
                Item::Agent { .. } | Item::Tools { .. } | Item::ToolError { .. }
            )
        })
    }

    /// The trigger of an automatic recap, or `None` when the newest recap is current.
    pub fn trigger(&self, config: &Config) -> Option<Trigger> {
        if self.recap_current || !self.has_agent_output() {
            return None;
        }
        if config.after_follow_ups && self.answers >= 2 {
            return Some(Trigger::FollowUps);
        }
        if config.after_minutes > 0 && self.minutes() >= config.after_minutes {
            return Some(Trigger::Long);
        }
        None
    }

    /// The episode as text for the model, within about `budget` characters: the user message
    /// first, then the newest items that fit.
    pub fn transcript(&self, budget: usize) -> String {
        fit_lines(&self.items, budget)
    }

    /// The conversation before the episode in the same form: its first item, which is the
    /// session's first request or the latest compaction summary, then the newest items that fit.
    pub fn earlier_transcript(&self, budget: usize) -> String {
        fit_lines(&self.earlier, budget)
    }
}

fn fit_lines(items: &[Item], budget: usize) -> String {
    let lines: Vec<String> = items.iter().map(transcript_line).collect();
    let Some((first, rest)) = lines.split_first() else {
        return String::new();
    };
    let mut used = first.chars().count();
    let mut kept: Vec<&String> = Vec::new();
    for line in rest.iter().rev() {
        let size = line.chars().count() + 1;
        if used + size > budget && !kept.is_empty() {
            break;
        }
        used += size;
        kept.push(line);
    }
    let dropped = rest.len() - kept.len();
    let mut out = vec![first.clone()];
    if dropped > 0 {
        out.push(format!("[{dropped} earlier items left out]"));
    }
    out.extend(kept.into_iter().rev().cloned());
    out.join("\n")
}

fn transcript_line(item: &Item) -> String {
    let time = item
        .at()
        .map(clock)
        .map(|t| format!("[{t}] "))
        .unwrap_or_default();
    match item {
        Item::User { text, .. } => format!("{time}User: {}", cut(text, USER_LIMIT)),
        Item::Agent { text, .. } => format!("{time}Agent: {}", cut_middle(text, AGENT_LIMIT)),
        Item::Tools { calls, files, .. } => {
            let mut line = format!("{time}Agent used tools: {}", tool_counts(calls));
            if !files.is_empty() {
                line.push_str(&format!(" (changed {})", file_list(files)));
            }
            line
        }
        Item::ToolError { tool, text, .. } => format!("{time}Tool error from {tool}: {text}"),
        Item::Message { source, text, .. } => {
            format!("{time}Message from {source}: {}", cut(text, MESSAGE_LIMIT))
        }
        Item::Recap { headline, .. } => format!("{time}Recap shown to the user: {headline}"),
        Item::Summary { text, .. } => {
            format!(
                "{time}Summary of earlier work: {}",
                cut(text, SUMMARY_LIMIT)
            )
        }
    }
}

/// `bash ×3, edit ×2, read`.
pub fn tool_counts(calls: &[(String, usize)]) -> String {
    let parts = calls.iter().map(|(name, count)| match count {
        1 => name.clone(),
        n => format!("{name} ×{n}"),
    });
    parts.collect::<Vec<_>>().join(", ")
}

pub fn file_list(files: &[String]) -> String {
    let mut shown = files.iter().take(FILES_SHOWN).cloned().collect::<Vec<_>>();
    if files.len() > FILES_SHOWN {
        shown.push(format!("{} more", files.len() - FILES_SHOWN));
    }
    shown.join(", ")
}

fn is_user_message(entry: &Value) -> bool {
    entry["type"] == "message" && entry["message"]["role"] == "user"
}

/// The text of a message `content`: a string, or the text blocks of an array.
pub fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.trim().to_owned(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_owned(),
        _ => String::new(),
    }
}

fn timestamp_ms(entry: &Value) -> Option<i64> {
    let text = entry["timestamp"].as_str()?;
    chrono::DateTime::parse_from_rfc3339(text)
        .ok()
        .map(|t| t.timestamp_millis())
}

/// `HH:MM` in local time.
pub fn clock(ms: i64) -> String {
    use chrono::TimeZone;
    match chrono::Local.timestamp_millis_opt(ms) {
        chrono::LocalResult::Single(time) => time.format("%H:%M").to_string(),
        _ => String::new(),
    }
}

/// `text` cut to `limit` characters, with a note of what was cut.
pub fn cut(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    let kept: String = text.chars().take(limit).collect();
    format!("{kept}… ({} more characters)", count - limit)
}

/// `text` cut to `limit` characters from its start and end. An agent message usually ends with
/// the question or next step that the user comes back to.
pub fn cut_middle(text: &str, limit: usize) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    let half = limit / 2;
    let head: String = text.chars().take(half).collect();
    let tail: String = text.chars().skip(count - half).collect();
    format!(
        "{head} … ({} characters left out) … {tail}",
        count - 2 * half
    )
}
