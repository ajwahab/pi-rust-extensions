//! The `/statusline` editor as a key-driven state machine; `panel.rs` draws it in `ui.custom`.

use std::path::{Path, PathBuf};

use pi_ext_sdk::Key;
use pi_ext_sdk::style::{self, truncate};
use serde_json::{Value, json};

use crate::badge_colors::badge_lines;
use crate::badge_editor::{BadgeEditor, BadgeOutput};
use crate::colors::ThemeColor;
use crate::config::{PRESET_OVERRIDES, status_line_choice};
use crate::editor_items::build_items;
use crate::layout::{change_layout, layout_items, layout_key};
use crate::list::{ListOutput, SettingsList};
use crate::segments::{Item, ItemKind, Segment};

pub type Save = Box<dyn FnMut(Value) -> Result<(), String> + Send>;

pub fn is_context(segment: Segment) -> bool {
    matches!(
        segment,
        Segment::Context
            | Segment::ContextUsed
            | Segment::ContextRemaining
            | Segment::ContextWindow
            | Segment::ContextBar
            | Segment::ContextTokens
            | Segment::ContextHeadroom
    )
}

pub fn edit_value(current: &Value, id: &str, selected: &str, home: &Path) -> Result<Value, String> {
    if id == "preset" {
        return status_line_choice(Some(current.clone()), selected);
    }
    if id == "source" && selected != "builtin" {
        crate::external::validate_source(selected, home)?;
        return status_line_choice(Some(current.clone()), selected);
    }
    let mut value = current.clone();
    if id != "fastModeDisplay" {
        value["type"] = json!("builtin");
    }
    match id {
        "source" => {}
        "segments" => {
            value[id] = serde_json::from_str(selected).map_err(|error| error.to_string())?
        }
        "padding" => value[id] = json!(selected.parse::<u8>().map_err(|error| error.to_string())?),
        "context" => {
            let mut lines = badge_lines(&value);
            let mut replaced = false;
            for line in &mut lines {
                line.retain_mut(|item| {
                    let context = Item::parse(item)
                        .is_some_and(|item| matches!(item.kind, ItemKind::Segment(segment) if is_context(segment)));
                    if !context {
                        return true;
                    }
                    if selected == "hidden" || replaced {
                        return false;
                    }
                    if item.is_string() {
                        *item = json!(selected);
                    } else {
                        item["segment"] = json!(selected);
                    }
                    replaced = true;
                    true
                });
            }
            if selected != "hidden" && !replaced {
                if lines.is_empty() {
                    lines.push(Vec::new());
                }
                lines[0].push(json!(selected));
            }
            value["segments"] = json!(lines);
        }
        _ if selected == "preset" => {
            let object = value.as_object_mut().expect("settings object");
            object.remove(id);
            if id == "chip" {
                object.remove("style");
            }
        }
        _ => value[id] = json!(selected),
    }
    Ok(value)
}

pub struct StatusLineEditor {
    pub value: Value,
    list: SettingsList,
    layout: Option<(Vec<Vec<Value>>, SettingsList)>,
    badges: Option<BadgeEditor>,
    defaults: Value,
    scope: String,
    save: Save,
    home: PathBuf,
    config_path: PathBuf,
    pub error: Option<String>,
    pub closed: bool,
}

impl StatusLineEditor {
    pub fn new(value: Option<Value>, home: PathBuf, save: Save) -> Self {
        let value = value.filter(Value::is_object).unwrap_or_else(|| json!({}));
        let list = SettingsList::new(build_items(&value));
        Self {
            value,
            list,
            layout: None,
            badges: None,
            defaults: json!({}),
            scope: "Global".into(),
            save,
            home,
            config_path: PathBuf::from("~/.pi/agent/ext/statusline.json"),
            error: None,
            closed: false,
        }
    }

    pub fn select_item(&mut self, id: &str) {
        self.list.select_item(id);
    }

    pub fn with_scope(mut self, scope: String, path: PathBuf) -> Self {
        self.scope = scope;
        self.config_path = path;
        self
    }

    /// Show inherited values without writing them to the project file.
    pub fn with_badge_defaults(mut self, defaults: Value) -> Self {
        self.defaults = defaults;
        self.list = SettingsList::new(build_items(&self.over_defaults(&self.value)));
        self
    }

    fn over_defaults(&self, value: &Value) -> Value {
        let mut merged = self.defaults.as_object().cloned().unwrap_or_default();
        merged.extend(value.as_object().cloned().unwrap_or_default());
        Value::Object(merged)
    }

    fn edited(&self, id: &str, selected: &str) -> Result<Value, String> {
        if id == "context" {
            let effective = self.over_defaults(&self.value);
            let mut layout = edit_value(&effective, id, selected, &self.home)?;
            let mut value = self.value.clone();
            value["type"] = json!("builtin");
            value["segments"] = layout["segments"].take();
            return Ok(value);
        }
        let mut value = edit_value(&self.value, id, selected, &self.home)?;
        if id == "preset" {
            // A removed project key inherits the global override; null restores the preset.
            for key in PRESET_OVERRIDES {
                if self.defaults.get(key).is_some() {
                    value[key] = Value::Null;
                }
            }
        }
        Ok(value)
    }

    pub fn handle_input(&mut self, data: &str) {
        self.handle_key(&Key::parse(data));
    }

    pub fn handle_key(&mut self, key: &Key) {
        if let Some(mut badges) = self.badges.take() {
            match badges.handle_key(key) {
                BadgeOutput::Cancel => {}
                BadgeOutput::Apply(lines) => {
                    self.apply_change("segments", &json!(lines).to_string());
                    self.list.select_item("badges");
                }
                BadgeOutput::None => self.badges = Some(badges),
            }
            return;
        }
        if let Some((mut lines, mut list)) = self.layout.take() {
            match layout_key(&mut list, &mut lines, key) {
                ListOutput::Cancel => return,
                ListOutput::Change(id, _) if id == "apply" => {
                    return self.apply_change("segments", &json!(lines).to_string());
                }
                ListOutput::Change(id, selected) => {
                    change_layout(&mut lines, &id, &selected);
                    list.replace(layout_items(&lines), &id);
                }
                ListOutput::None | ListOutput::Open(_) => {}
            }
            self.layout = Some((lines, list));
            return;
        }
        match self.list.handle_key(key) {
            ListOutput::Cancel => self.closed = true,
            ListOutput::Change(id, selected) => self.apply_change(&id, &selected),
            ListOutput::Open(id) if id == "badges" => {
                let lines = badge_lines(&self.over_defaults(&self.value));
                self.badges = Some(BadgeEditor::new(lines));
            }
            ListOutput::Open(_) => {
                let mut lines = badge_lines(&self.over_defaults(&self.value));
                for item in lines.iter_mut().flatten() {
                    if let Some(segment) = item.as_str().and_then(Segment::from_name) {
                        *item = json!({"segment":segment.name()});
                    }
                }
                if lines.is_empty() {
                    lines.push(Vec::new());
                }
                let list = SettingsList::new(layout_items(&lines));
                self.layout = Some((lines, list));
            }
            ListOutput::None => {}
        }
    }

    /// The value the footer previews: the highlighted choice of an open value list or the
    /// unapplied layout, else the saved value. Other sources than builtin are not previewed.
    pub fn preview_value(&self) -> Value {
        self.over_defaults(&self.scoped_preview_value())
    }

    fn scoped_preview_value(&self) -> Value {
        if let Some(badges) = &self.badges {
            let lines = json!(badges.preview_lines()).to_string();
            return match edit_value(&self.value, "segments", &lines, &self.home) {
                Ok(value) => value,
                Err(_) => self.value.clone(),
            };
        }
        let highlighted = match &self.layout {
            Some((lines, list)) => match list.highlighted() {
                Some((id, selected)) => {
                    let mut lines = lines.clone();
                    change_layout(&mut lines, &id, &selected);
                    Some(("segments".to_string(), json!(lines).to_string()))
                }
                None => Some(("segments".to_string(), json!(lines).to_string())),
            },
            None => self.list.highlighted(),
        };
        let Some((id, selected)) = highlighted else {
            return self.value.clone();
        };
        match self.edited(&id, &selected) {
            Ok(value)
                if id == "fastModeDisplay"
                    || matches!(value["type"].as_str(), Some("builtin" | "off")) =>
            {
                value
            }
            _ => self.value.clone(),
        }
    }

    pub fn apply_change(&mut self, id: &str, selected: &str) {
        let result = self.edited(id, selected).and_then(|value| {
            (self.save)(value.clone())?;
            Ok(value)
        });
        match result {
            Ok(value) => {
                self.value = value;
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
        self.list
            .replace(build_items(&self.over_defaults(&self.value)), id);
    }

    pub fn render(&self, width: usize, preview: &[String]) -> Vec<String> {
        let mut title = format!("Status line · {}", self.scope);
        let path = crate::model::format_cwd(&self.config_path, Some(&self.home));
        if style::visible_width(&title) + 3 + style::visible_width(&path) <= width {
            title.push_str(&format!(" · {path}"));
        }
        let mut lines = vec![ThemeColor::Accent.paint(&title)];
        if let Some(error) = &self.error {
            lines.push(ThemeColor::Error.paint(error));
        }
        lines.extend(preview.iter().cloned());
        lines.push(style::dim(&"─".repeat(width.min(60))));
        match (&self.badges, &self.layout) {
            (Some(badges), _) => lines.extend(badges.render(width)),
            (None, Some((_, list))) => lines.extend(list.render(width)),
            (None, None) => lines.extend(self.list.render(width)),
        }
        lines
            .into_iter()
            .map(|line| truncate(&line, width))
            .collect()
    }
}
