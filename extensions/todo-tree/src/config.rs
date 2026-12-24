use std::path::Path;

use serde::{Deserialize, Serialize};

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
    pub fn load(dir: &Path) -> Self {
        let mut cfg: Self = disk::read(&dir.join("ext/todo-tree.json"))
            .unwrap_or_else(|e| {
                pi_ext_sdk::warn!("Ignoring unreadable Todo Tree settings: {}", e.message());
                None
            })
            .unwrap_or_default();
        cfg.max_lines = cfg.max_lines.clamp(3, 20);
        cfg.stale_percent = cfg.stale_percent.clamp(1, 100);
        cfg
    }
}
