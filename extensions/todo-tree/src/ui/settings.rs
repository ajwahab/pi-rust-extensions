use crate::{Config, Notify};

#[derive(Clone, Copy)]
pub(super) enum Setting {
    Widget,
    Collapsed,
    Lines,
    Notifications,
    Warn,
    Stale,
    Guide,
    Override,
}

use Setting::*;

pub(super) const ITEMS: &[Setting] = &[
    Widget,
    Collapsed,
    Lines,
    Notifications,
    Warn,
    Stale,
    Guide,
    Override,
];

impl Setting {
    pub(super) fn field(self, config: &Config) -> (&'static str, String) {
        let toggle = |on| String::from(if on { "on" } else { "off" });
        match self {
            Widget => ("Show widget", toggle(config.widget)),
            Collapsed => ("Collapse widget", toggle(config.collapsed)),
            Lines => ("Widget lines", config.max_lines.to_string()),
            Notifications => (
                "Notify agent",
                match config.notify {
                    Notify::NextTurn => "next turn",
                    Notify::NextItem => "next item",
                    Notify::Off => "off",
                }
                .into(),
            ),
            Warn => ("Stale task warning", toggle(config.warn)),
            Stale => ("Stale threshold", format!("{}%", config.stale_percent)),
            Guide => ("Agent guide", toggle(config.guide)),
            Override => ("Override todo", toggle(config.override_todo)),
        }
    }

    pub(super) fn adjust(self, mut config: Config, back: bool) -> Config {
        let step = if back { -1 } else { 1 };
        match self {
            Widget => config.widget = !config.widget,
            Collapsed => config.collapsed = !config.collapsed,
            Lines => config.max_lines = config.max_lines.saturating_add_signed(step).clamp(3, 20),
            Notifications => {
                config.notify = match (config.notify, back) {
                    (Notify::NextTurn, false) | (Notify::Off, true) => Notify::NextItem,
                    (Notify::NextItem, false) | (Notify::NextTurn, true) => Notify::Off,
                    (Notify::Off, false) | (Notify::NextItem, true) => Notify::NextTurn,
                }
            }
            Warn => config.warn = !config.warn,
            Stale => {
                config.stale_percent = config
                    .stale_percent
                    .saturating_add_signed(step as i8)
                    .clamp(1, 100)
            }
            Guide => config.guide = !config.guide,
            Override => config.override_todo = !config.override_todo,
        }
        config
    }
}
