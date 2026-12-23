//! Shared state and the flows: the automatic recap after a run, the `recap` tool, `/recap`, and
//! the widget above the editor.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError, RwLock};
use std::time::Duration;

use pi_ext_sdk::prelude::*;
use pi_ext_sdk::{CancellationToken, CompletionItem};

use crate::config::{self, Config, Writer};
use crate::episode::{ENTRY, Episode, TOOL};
use crate::recap::{self, Recap, ToolArgs};
use crate::render;

const WIDGET: &str = "recap";
const STATUS: &str = "recap";
/// How long `agent_settled` waits for a model recap outside the TUI, so it reaches the client
/// before the turn ends.
const INLINE_LIMIT: Duration = Duration::from_secs(90);

pub const COMMAND: &str = "recap";
pub const COMMAND_HELP: &str =
    "Recap the work since your last message (digest: no model call, clear, settings)";
const SUBCOMMANDS: [(&str, &str); 3] = [
    ("digest", "Recap from the session without a model call"),
    ("clear", "Remove the recap above the editor"),
    ("settings", "Change when and how recaps are written"),
];

pub struct App {
    theme: RwLock<Theme>,
    expand_key: RwLock<String>,
    /// Cancels the automatic recap being written when the user or the agent moves on.
    pending: Mutex<Option<CancellationToken>>,
    warned_untrusted: AtomicBool,
}

impl Default for App {
    fn default() -> Self {
        Self {
            theme: RwLock::default(),
            expand_key: RwLock::new("ctrl+o".into()),
            pending: Mutex::default(),
            warned_untrusted: AtomicBool::new(false),
        }
    }
}

fn mode(host: &Host) -> String {
    host.snapshot()
        .and_then(|s| s.mode.clone())
        .unwrap_or_default()
}

fn is_tui(host: &Host) -> bool {
    mode(host) == "tui"
}

/// The newest recap of the current episode, for the widget after a reload or resume.
pub fn current_recap(branch: &[Value]) -> Option<Recap> {
    let start = branch
        .iter()
        .rposition(|e| e["type"] == "message" && e["message"]["role"] == "user")?;
    let entry = branch[start..]
        .iter()
        .rev()
        .find(|e| e["type"] == "custom" && e["customType"] == ENTRY)?;
    serde_json::from_value(entry["data"].clone()).ok()
}

impl App {
    pub fn theme(&self) -> Theme {
        self.theme
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn expand_key(&self) -> String {
        self.expand_key
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    pub fn set_theme(&self, theme: Theme) {
        *self.theme.write().unwrap_or_else(PoisonError::into_inner) = theme;
    }

    /// Reads the theme and the expand key once pi has the session.
    pub async fn start(&self, host: &Host) -> Result<()> {
        if host
            .init()
            .is_some_and(|init| init.has_feature("ui.getTheme"))
            && let Ok(theme) = host.theme().await
        {
            self.set_theme(theme);
        }
        let id = "app.tools.expand";
        if let Ok(keys) = host.keybindings(&[id]).await
            && let Some(key) = keys.get(id).filter(|key| !key.is_empty())
        {
            let first = key.split('/').next().unwrap_or(key).to_owned();
            *self
                .expand_key
                .write()
                .unwrap_or_else(PoisonError::into_inner) = first;
        }
        Ok(())
    }

    /// Loads the config and logs once the project keys skipped in an untrusted project.
    pub fn config(&self, host: &Host) -> Config {
        let trusted = host.snapshot().is_some_and(|s| s.is_project_trusted);
        let loaded = config::load(&host.agent_dir(), &host.cwd(), trusted);
        if !loaded.ignored.is_empty() && !self.warned_untrusted.swap(true, Ordering::Relaxed) {
            pi_ext_sdk::warn!(
                "recap: the project is not trusted; ignoring project recap.json keys {}",
                loaded.ignored.join(", ")
            );
        }
        loaded.config
    }

    fn cancel_pending(&self) {
        let pending = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take();
        if let Some(token) = pending {
            token.cancel();
        }
    }

    /// `session_start` and `session_tree`: turns the tool off when the config says so, and shows
    /// the widget for the newest recap of the current episode.
    pub async fn restore(&self, host: &Host) -> Result<()> {
        self.cancel_pending();
        let config = self.config(host);
        if !config.tool {
            set_tool_active(host, false).await?;
        }
        if is_tui(host) && config.widget {
            self.refresh_widget(host).await?;
        }
        Ok(())
    }

    /// `input`: a prompt of the user ends the episode, so its recap leaves the editor.
    pub async fn on_input(&self, host: &Host, source: &str) -> Result<()> {
        if source == "extension" {
            return Ok(());
        }
        self.cancel_pending();
        if is_tui(host) {
            host.clear_widget(WIDGET).await?;
        }
        Ok(())
    }

    /// `agent_start`: the recap being written would miss the new run.
    pub fn on_agent_start(&self) {
        self.cancel_pending();
    }

    /// `agent_settled`: writes a recap when a trigger matches. In the TUI it is written in the
    /// background; in `rpc` mode (also ACP) the handler waits, so the recap is part of the turn.
    pub async fn on_settled(self: &Arc<Self>, host: &Host, aborted: bool) -> Result<()> {
        let mode = mode(host);
        if aborted || !matches!(mode.as_str(), "tui" | "rpc") {
            return Ok(());
        }
        let config = self.config(host);
        if !config.auto {
            return Ok(());
        }
        let branch = host.branch(None).await?;
        let Some(episode) = Episode::from_branch(&branch) else {
            return Ok(());
        };
        let Some(trigger) = episode.trigger(&config) else {
            return Ok(());
        };
        pi_ext_sdk::debug!("recap: writing a recap ({trigger:?})");
        let writer = config.writer;
        if mode != "tui" {
            let write = self.write_and_show(host, episode, &config, writer);
            if tokio::time::timeout(INLINE_LIMIT, write).await.is_err() {
                pi_ext_sdk::warn!("recap: no recap after {}s", INLINE_LIMIT.as_secs());
            }
            return Ok(());
        }
        let token = CancellationToken::new();
        let previous = self
            .pending
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace(token.clone());
        if let Some(previous) = previous {
            previous.cancel();
        }
        let (app, host) = (self.clone(), host.clone());
        tokio::spawn(async move {
            tokio::select! {
                () = token.cancelled() => {
                    let _ = host.set_status(STATUS, None).await;
                }
                result = app.write_and_show(&host, episode, &config, writer) => {
                    if let Err(err) = result {
                        pi_ext_sdk::warn!("recap: {}", err.message());
                    }
                }
            }
        });
        Ok(())
    }

    /// Writes a recap with `writer`; a failed model recap falls back to the digest.
    async fn write(
        &self,
        host: &Host,
        episode: &Episode,
        config: &Config,
        writer: Writer,
    ) -> Recap {
        if writer == Writer::Digest {
            return Recap::digest(episode);
        }
        match recap::ask_model(host, episode, config).await {
            Ok(recap) => recap,
            Err(err) => {
                pi_ext_sdk::warn!("recap: the model recap failed ({err}); showing a digest");
                Recap::digest(episode)
            }
        }
    }

    async fn write_and_show(
        &self,
        host: &Host,
        episode: Episode,
        config: &Config,
        writer: Writer,
    ) -> Result<()> {
        let tui = is_tui(host);
        if tui && writer == Writer::Model {
            host.set_status(STATUS, Some("✻ writing a recap…")).await?;
        }
        let recap = self.write(host, &episode, config, writer).await;
        if tui {
            host.set_status(STATUS, None).await?;
        }
        self.show(host, &recap, config).await
    }

    /// Saves the recap as a session entry and shows it: the card (entry renderer) and the
    /// widget in the TUI, an agent message in other modes.
    pub async fn show(&self, host: &Host, recap: &Recap, config: &Config) -> Result<()> {
        host.append_entry(ENTRY, recap).await?;
        if !is_tui(host) {
            return host.notify_info(render::message(recap)).await;
        }
        if config.widget {
            self.set_widget(host, recap, config).await?;
        }
        Ok(())
    }

    async fn set_widget(&self, host: &Host, recap: &Recap, config: &Config) -> Result<()> {
        let width = host
            .snapshot()
            .and_then(|s| s.terminal_width)
            .map(|w| w as usize);
        let lines = render::widget(recap, width, &self.theme(), config.widget_lines);
        host.set_widget(WIDGET, lines, Placement::AboveEditor).await
    }

    pub async fn run_tool(&self, args: ToolArgs, ctx: ToolCtx) -> Result<ToolResult> {
        let host = ctx.host();
        if args.headline.trim().is_empty() {
            return Ok(ToolResult::error("`headline` must not be empty."));
        }
        let branch = host.branch(None).await.unwrap_or_default();
        let episode = Episode::from_branch(&branch).unwrap_or_default();
        let recap = Recap::from_tool(args, &episode);
        self.show(host, &recap, &self.config(host)).await?;
        Ok(
            ToolResult::text("The user sees the recap. End your turn without repeating it.")
                .terminate(),
        )
    }

    pub async fn run_command(&self, args: &str, host: &Host) -> Result<()> {
        match args.trim() {
            "" => self.recap_now(host, None).await,
            "digest" => self.recap_now(host, Some(Writer::Digest)).await,
            "clear" => host.clear_widget(WIDGET).await,
            "settings" => crate::settings::run(self, host).await,
            other => {
                let text = format!(
                    "Unknown /recap argument `{other}`. Use /recap, /recap digest, /recap clear, or /recap settings."
                );
                host.notify_warning(text).await
            }
        }
    }

    async fn recap_now(&self, host: &Host, writer: Option<Writer>) -> Result<()> {
        self.cancel_pending();
        let config = self.config(host);
        let branch = host.branch(None).await?;
        let episode = Episode::from_branch(&branch).unwrap_or_default();
        if !episode.has_agent_output() {
            let text = if episode.recap_current {
                "The recap above is current: the agent has done nothing since."
            } else {
                "Nothing to recap yet: the agent has not worked since your last message."
            };
            return host.notify_info(text).await;
        }
        let writer = writer.unwrap_or(config.writer);
        self.write_and_show(host, episode, &config, writer).await
    }

    /// Shows the newest recap since the last user message above the editor, or removes the
    /// widget when there is none or the setting is off.
    pub async fn refresh_widget(&self, host: &Host) -> Result<()> {
        let config = self.config(host);
        let branch = host.branch(None).await?;
        match current_recap(&branch).filter(|_| config.widget) {
            Some(recap) => self.set_widget(host, &recap, &config).await,
            None => host.clear_widget(WIDGET).await,
        }
    }
}

pub fn completions(prefix: &str) -> Option<Vec<CompletionItem>> {
    let items: Vec<CompletionItem> = SUBCOMMANDS
        .iter()
        .filter(|(name, _)| name.starts_with(prefix.trim()))
        .map(|(name, description)| CompletionItem::new(*name).description(*description))
        .collect();
    (!items.is_empty()).then_some(items)
}

/// Adds or removes the `recap` tool from the active tools.
pub async fn set_tool_active(host: &Host, active: bool) -> Result<()> {
    let mut names = host.active_tools().await?;
    if names.iter().any(|name| name == TOOL) == active {
        return Ok(());
    }
    if active {
        names.push(TOOL.to_owned());
    } else {
        names.retain(|name| name != TOOL);
    }
    host.set_active_tools(&names).await
}

pub fn tool_spec() -> ToolSpec {
    ToolSpec::new(
        TOOL,
        "Leave a short recap for the user: where things stand, what got done, what needs them, \
         and what still runs. The user sees it as a card that stays easy to find. Calling it \
         ends your turn.",
    )
    .label("Recap")
    .parameters(json!({
        "type": "object",
        "properties": {
            "headline": {
                "type": "string",
                "description": "One plain sentence on where things stand."
            },
            "done": {
                "type": "array", "items": { "type": "string" },
                "description": "Results and changes that are finished, one short item each."
            },
            "needs_you": {
                "type": "array", "items": { "type": "string" },
                "description": "Decisions, approvals, or answers only the user can give."
            },
            "running": {
                "type": "array", "items": { "type": "string" },
                "description": "Work that has not finished, such as background jobs."
            }
        },
        "required": ["headline"]
    }))
    .prompt_snippet("Leave a short recap for the user at the end of your work")
    .guideline(
        "Call `recap` as your last action when you finish work that took several steps, and \
         after you handle a background result, timer, or subagent message. Put your final \
         summary there instead of repeating it as text.",
    )
    .guideline(
        "Write the recap for someone who comes back after a break: plain words, short items, no \
         internal IDs or process details unless the user needs them. `needs_you` lists only \
         what the user must decide or do.",
    )
}
