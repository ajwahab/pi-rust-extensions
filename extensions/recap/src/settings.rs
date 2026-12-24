//! `/recap settings`: a menu that writes `<agentDir>/ext/recap.json`. It uses only `ui.select`,
//! which the TUI, Paseo, and ACP clients all show.

use pi_ext_sdk::prelude::*;

use crate::app::{App, set_tool_active};
use crate::config::{self, Config, Writer};

const DIGEST: &str = "Digest: built from the session, no model call";
const SESSION_MODEL: &str = "Session model";
const MINUTES: [u64; 7] = [0, 1, 5, 10, 15, 30, 60];

#[derive(Clone, Copy)]
enum Choice {
    Auto,
    Writer,
    FollowUps,
    Minutes,
    Idle,
    Widget,
    Tool,
}

fn on_off(value: bool) -> &'static str {
    if value { "on" } else { "off" }
}

fn writer_label(config: &Config) -> String {
    match (config.writer, &config.model) {
        (Writer::Digest, _) => "digest (no model call)".into(),
        (Writer::Model, Some(model)) => model.clone(),
        (Writer::Model, None) => "session model".into(),
    }
}

fn minutes_label(minutes: u64) -> String {
    match minutes {
        0 => "off".into(),
        m => format!("{m} min or more"),
    }
}

fn idle_label(minutes: u64) -> String {
    match minutes {
        0 => "Immediately".into(),
        m => format!("{m} min"),
    }
}

pub async fn run(app: &App, host: &Host) -> Result<()> {
    if !host.has_ui() {
        let path = config::global_path(&host.agent_dir());
        return host
            .notify_info(format!("Recap settings are in {}.", path.display()))
            .await;
    }
    let tui = host.snapshot().and_then(|s| s.mode.clone()).as_deref() == Some("tui");
    loop {
        let config = app.config(host);
        let mut choices = vec![
            (
                format!("Automatic recaps: {}", on_off(config.auto)),
                Choice::Auto,
            ),
            (
                format!("Written by: {}", writer_label(&config)),
                Choice::Writer,
            ),
            (
                format!(
                    "After the agent runs again: {}",
                    on_off(config.after_follow_ups)
                ),
                Choice::FollowUps,
            ),
            (
                format!("After long work: {}", minutes_label(config.after_minutes)),
                Choice::Minutes,
            ),
            (
                format!("Quiet period: {}", idle_label(config.idle_minutes)),
                Choice::Idle,
            ),
        ];
        if tui {
            let label = format!("Recap above the editor: {}", on_off(config.widget));
            choices.push((label, Choice::Widget));
        }
        choices.push((
            format!("Agent recap tool: {}", on_off(config.tool)),
            Choice::Tool,
        ));
        let mut options: Vec<&str> = choices.iter().map(|(label, _)| label.as_str()).collect();
        options.push("Done");
        let Some(answer) = host.select("Recap settings", &options).await? else {
            return Ok(());
        };
        let Some(choice) = choices
            .iter()
            .find(|(label, _)| *label == answer)
            .map(|c| c.1)
        else {
            return Ok(());
        };
        let saved = match choice {
            Choice::Auto => save(host, "auto", json!(!config.auto)),
            Choice::Writer => pick_writer(host, &config, tui).await?,
            Choice::FollowUps => save(host, "afterFollowUps", json!(!config.after_follow_ups)),
            Choice::Minutes => {
                pick_minutes(
                    host,
                    "afterMinutes",
                    "Write a recap after work of how long?",
                    minutes_label,
                )
                .await?
            }
            Choice::Idle => {
                pick_minutes(
                    host,
                    "idleMinutes",
                    "How long to wait after work stops?",
                    idle_label,
                )
                .await?
            }
            Choice::Widget => {
                let saved = save(host, "widget", json!(!config.widget));
                if saved.is_ok() {
                    app.refresh_widget(host).await?;
                }
                saved
            }
            Choice::Tool => {
                let saved = save(host, "tool", json!(!config.tool));
                if saved.is_ok() {
                    set_tool_active(host, !config.tool).await?;
                }
                saved
            }
        };
        if let Err(err) = saved {
            host.notify_error(format!("Could not save the recap settings: {err}"))
                .await?;
        }
    }
}

fn save(host: &Host, key: &str, value: Value) -> std::result::Result<(), String> {
    config::save_global(&host.agent_dir(), key, value)
}

/// The models to pick from: every available model in the TUI, whose list scrolls; elsewhere,
/// where each option is a button, the configured model and the `--models` scope.
async fn models(host: &Host, config: &Config, tui: bool) -> Vec<String> {
    let mut models: Vec<String> = config.model.iter().cloned().collect();
    if tui {
        let available = host
            .pi_call("ctx.modelRegistry", "getAvailable", Vec::new())
            .await
            .unwrap_or_default();
        let available = available.as_array().into_iter().flatten();
        models
            .extend(available.filter_map(|m| {
                Some(format!("{}/{}", m["provider"].as_str()?, m["id"].as_str()?))
            }));
    } else if let Some(snapshot) = host.snapshot() {
        let scoped = snapshot.scoped_models.iter();
        models.extend(scoped.map(|m| format!("{}/{}", m.provider, m.id)));
    }
    let mut seen = std::collections::HashSet::new();
    models.retain(|model| seen.insert(model.clone()));
    models
}

async fn pick_writer(
    host: &Host,
    config: &Config,
    tui: bool,
) -> Result<std::result::Result<(), String>> {
    let mut options = vec![DIGEST.to_owned(), SESSION_MODEL.to_owned()];
    options.extend(models(host, config, tui).await);
    let Some(choice) = host.select("Who writes the recaps?", &options).await? else {
        return Ok(Ok(()));
    };
    let (writer, model) = match choice.as_str() {
        DIGEST => ("digest", Value::Null),
        SESSION_MODEL => ("model", Value::Null),
        model => ("model", json!(model)),
    };
    Ok(save(host, "writer", json!(writer)).and_then(|()| save(host, "model", model)))
}

async fn pick_minutes(
    host: &Host,
    key: &str,
    title: &str,
    label: fn(u64) -> String,
) -> Result<std::result::Result<(), String>> {
    let options: Vec<String> = MINUTES.iter().map(|m| label(*m)).collect();
    let Some(choice) = host.select(title, &options).await? else {
        return Ok(Ok(()));
    };
    let minutes = MINUTES.iter().find(|m| label(**m) == choice);
    Ok(minutes.map_or(Ok(()), |m| save(host, key, json!(m))))
}
