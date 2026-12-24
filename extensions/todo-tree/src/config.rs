use std::path::{Path, PathBuf};

use pi_ext_sdk::{Error, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::disk;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Notify {
    NextTurn,
    NextItem,
    Off,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub widget: bool,
    pub collapsed: bool,
    pub max_lines: usize,
    pub notify: Notify,
    pub warn: bool,
    pub stale_percent: u8,
    pub override_todo: bool,
    pub guide: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            widget: true,
            collapsed: false,
            max_lines: 8,
            notify: Notify::NextTurn,
            warn: false,
            stale_percent: 60,
            override_todo: false,
            guide: false,
        }
    }
}

impl Config {
    pub fn path(dir: &Path) -> PathBuf {
        dir.join("ext/todo-tree.json")
    }

    pub fn load(dir: &Path) -> Self {
        disk::read::<Self>(&Self::path(dir))
            .unwrap_or_else(|e| {
                pi_ext_sdk::warn!("Ignoring unreadable Todo Tree settings: {}", e.message());
                None
            })
            .unwrap_or_default()
            .clamped()
    }

    fn clamped(mut self) -> Self {
        self.max_lines = self.max_lines.clamp(3, 20);
        self.stale_percent = self.stale_percent.clamp(1, 100);
        self
    }

    fn fields(&self) -> serde_json::Map<String, Value> {
        match serde_json::to_value(self) {
            Ok(Value::Object(fields)) => fields,
            _ => unreachable!("Config serializes to an object"),
        }
    }

    /// One `key: value` line per setting, keyed as in the settings file.
    pub fn summary(&self) -> String {
        self.fields()
            .into_iter()
            .map(|(key, value)| match value {
                Value::Bool(on) => format!("{key}: {}", if on { "on" } else { "off" }),
                Value::String(text) => format!("{key}: {text}"),
                other => format!("{key}: {other}"),
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The settings with `key` changed to `value`, within the same limits as the file.
    pub fn set(&self, key: &str, value: &str) -> Result<Self> {
        let mut fields = self.fields();
        let parsed = match fields.get(key) {
            None => bail!(
                "Unknown setting {key}. Use one of: {}",
                fields.keys().cloned().collect::<Vec<_>>().join(", ")
            ),
            Some(Value::Bool(_)) => match value {
                "on" | "true" => json!(true),
                "off" | "false" => json!(false),
                _ => bail!("Use on or off for {key}"),
            },
            Some(Value::Number(_)) => json!(
                value
                    .parse::<u8>()
                    .map_err(|_| Error::msg(format!("Use a number for {key}")))?
            ),
            Some(_) => json!(value),
        };
        fields.insert(key.to_owned(), parsed);
        serde_json::from_value::<Self>(Value::Object(fields))
            .map(Self::clamped)
            .map_err(|_| Error::msg(format!("{value} is not a value for {key}")))
    }
}
