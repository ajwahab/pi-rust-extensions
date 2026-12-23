//! `<agentDir>/ext/recap.json`, then `<cwd>/.pi/ext/recap.json`; project keys win.

use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

pub const DEFAULT_AFTER_MINUTES: u64 = 10;
pub const DEFAULT_IDLE_MINUTES: u64 = 5;
pub const DEFAULT_WIDGET_LINES: usize = 3;
const MAX_WIDGET_LINES: usize = 10;

/// Who writes the recaps of the extension (the agent writes its own with the `recap` tool).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Writer {
    /// One `llm.complete` call over the recent session.
    Model,
    /// Built from the session without a model call.
    Digest,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Write a recap on its own when a run settles and a trigger matches.
    pub auto: bool,
    pub writer: Writer,
    /// Trigger: the agent ran again after it had answered, for example for a background result.
    pub after_follow_ups: bool,
    /// Trigger: the work since the last prompt took at least this long; 0 turns it off.
    pub after_minutes: u64,
    /// Wait this long after the latest run before writing an automatic recap.
    pub idle_minutes: u64,
    /// `provider/id` of model recaps; the session model when unset.
    pub model: Option<String>,
    pub thinking: Option<String>,
    /// Text added to the model prompt.
    pub instructions: Option<String>,
    /// The `recap` tool, so the agent can leave its own recap.
    pub tool: bool,
    /// Pin the newest recap above the editor in the TUI.
    pub widget: bool,
    pub widget_lines: usize,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            auto: true,
            writer: Writer::Model,
            after_follow_ups: true,
            after_minutes: DEFAULT_AFTER_MINUTES,
            idle_minutes: DEFAULT_IDLE_MINUTES,
            model: None,
            thinking: None,
            instructions: None,
            tool: true,
            widget: false,
            widget_lines: DEFAULT_WIDGET_LINES,
        }
    }
}

/// Keys that pick the model or change its prompt; the project file sets them only in a trusted
/// project.
pub const TRUSTED_KEYS: [&str; 3] = ["model", "thinking", "instructions"];

pub struct Loaded {
    pub config: Config,
    /// Project keys skipped because the project is not trusted.
    pub ignored: Vec<String>,
}

pub fn global_path(agent_dir: &Path) -> PathBuf {
    agent_dir.join("ext").join("recap.json")
}

pub fn load(agent_dir: &Path, cwd: &Path, trusted: bool) -> Loaded {
    let mut merged = read(&global_path(agent_dir));
    let mut ignored = Vec::new();
    for (key, value) in read(&pi_ext_sdk::paths::project_ext_config(cwd, "recap")) {
        if !trusted && TRUSTED_KEYS.contains(&key.as_str()) {
            ignored.push(key);
            continue;
        }
        merged.insert(key, value);
    }
    Loaded {
        config: from_map(&merged),
        ignored,
    }
}

fn read(path: &Path) -> Map<String, Value> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => map,
        _ => {
            pi_ext_sdk::warn!("ignoring {}: not a JSON object", path.display());
            Map::new()
        }
    }
}

/// Sets `key` in the global file and keeps its other keys; `Value::Null` removes the key.
pub fn save_global(agent_dir: &Path, key: &str, value: Value) -> Result<(), String> {
    let path = global_path(agent_dir);
    let mut map = read(&path);
    if value.is_null() {
        map.remove(key);
    } else {
        map.insert(key.to_owned(), value);
    }
    let text = serde_json::to_string_pretty(&Value::Object(map)).map_err(|e| e.to_string())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    std::fs::write(&path, text + "\n").map_err(|e| format!("{}: {e}", path.display()))
}

pub fn from_map(map: &Map<String, Value>) -> Config {
    let defaults = Config::default();
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
    };
    let flag = |key: &str, default: bool| map.get(key).and_then(Value::as_bool).unwrap_or(default);
    Config {
        auto: flag("auto", defaults.auto),
        writer: match text("writer").as_deref() {
            Some("digest") => Writer::Digest,
            _ => Writer::Model,
        },
        after_follow_ups: flag("afterFollowUps", defaults.after_follow_ups),
        after_minutes: map
            .get("afterMinutes")
            .and_then(Value::as_u64)
            .unwrap_or(defaults.after_minutes),
        idle_minutes: map
            .get("idleMinutes")
            .and_then(Value::as_u64)
            .unwrap_or(defaults.idle_minutes),
        model: text("model"),
        thinking: text("thinking"),
        instructions: text("instructions"),
        tool: flag("tool", defaults.tool),
        widget: flag("widget", defaults.widget),
        widget_lines: map
            .get("widgetLines")
            .and_then(Value::as_u64)
            .map_or(defaults.widget_lines, |n| {
                (n as usize).clamp(1, MAX_WIDGET_LINES)
            }),
    }
}
