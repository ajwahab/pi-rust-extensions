use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime};

use pi_ext_sdk::prelude::*;
use pi_ext_todo::model::{TaskDetails, TodoState};
use pi_ext_todo::{format, params, replay};

use crate::board::{Board, Change, Scope};
use crate::notices::{Progress, take_notes};
use crate::{Config, Notify, disk, guide, tool_name, tree, ui};

const ENTRY: &str = "todo-tree-state";
const WIDGET: &str = "todo-tree";

struct Runtime {
    config: Config,
    config_stamp: Option<SystemTime>,
    board: Board,
    path: Option<PathBuf>,
    stamp: Option<SystemTime>,
    journaled: Option<(String, u64)>,
    mounted: bool,
    panel: bool,
    progress: Progress,
}

#[derive(Clone)]
pub struct Store {
    inner: Arc<Mutex<Runtime>>,
    serial: Arc<tokio::sync::Mutex<()>>,
    pub scope: Scope,
    replace: bool,
}

impl Store {
    pub fn new(config: Config, scope: Scope) -> Self {
        Self {
            scope,
            replace: config.override_todo,
            serial: Arc::default(),
            inner: Arc::new(Mutex::new(Runtime {
                config,
                config_stamp: None,
                board: Board::new(TodoState::default()),
                path: None,
                stamp: None,
                mounted: false,
                panel: false,
                journaled: None,
                progress: Progress::default(),
            })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, Runtime> {
        self.inner.lock().expect("todo tree lock")
    }

    pub fn state(&self) -> TodoState {
        self.scope.view(&self.lock().board).unwrap_or_default()
    }

    pub fn config(&self) -> Config {
        self.lock().config.clone()
    }

    pub async fn save(&self, host: &Host, config: Config) -> Result<()> {
        disk::save(&Config::path(&host.agent_dir()), &config)?;
        self.lock().config = config;
        self.refresh(host).await
    }

    /// Settings saved by another agent or by hand apply from the next prompt.
    fn reload_config(&self, host: &Host) {
        let dir = host.agent_dir();
        let Ok(stamp) = Config::path(&dir).metadata().and_then(|m| m.modified()) else {
            return;
        };
        if self.lock().config_stamp == Some(stamp) {
            return;
        }
        let config = Config::load(&dir);
        let mut rt = self.lock();
        rt.config = config;
        rt.config_stamp = Some(stamp);
    }

    pub async fn open(&self, ev: &EventCtx) -> Result<()> {
        let host = ev.host();
        let _serial = self.serial.lock().await;
        let snap = ev.snapshot();
        let path = if self.scope.root().is_some() {
            Some(disk::board_path(
                &host.agent_dir(),
                &std::env::var("PI_TODO_TREE_SESSION")?,
            )?)
        } else if snap.session_file.is_some() {
            snap.session_id
                .as_deref()
                .map(|id| disk::board_path(&host.agent_dir(), id))
                .transpose()?
        } else {
            None
        };
        let switching = ev.name() == "session_tree";
        let assigned = self.scope.root();
        let branch = if assigned.is_none() {
            host.branch(None).await?
        } else {
            Vec::new()
        };
        let entry_type = if self.replace {
            replay::STATE_ENTRY_TYPE
        } else {
            ENTRY
        };
        let latest = branch.iter().rev().find(|e| e["customType"] == entry_type);
        let private = self.scope.run.is_some() && assigned.is_none();
        {
            let _guard = path
                .as_deref()
                .filter(|p| !private || p.exists())
                .map(disk::lock)
                .transpose()?;
            let current = if let Some(path) = &path {
                if assigned.is_some() {
                    Some(
                        disk::read::<Board>(path)?
                            .ok_or_else(|| Error::msg("Todo assignment expired"))?,
                    )
                } else {
                    disk::open_board(path)?
                }
            } else {
                None
            };
            let import = self.replace
                && assigned.is_none()
                && !switching
                && current
                    .as_ref()
                    .is_some_and(|b| b.revision == 0 && b.state.tasks.is_empty())
                && latest.is_some_and(|entry| {
                    entry["data"]["tasks"]
                        .as_array()
                        .is_some_and(|tasks| !tasks.is_empty())
                });
            let restore = assigned.is_none() && (switching || current.is_none() || import);
            let mut board = if restore {
                let snapshot = branch.iter().rev().find_map(|entry| {
                    let ty = entry["customType"].as_str()?;
                    if ty != ENTRY && ty != entry_type {
                        return None;
                    }
                    serde_json::from_value::<Board>(entry["data"].clone()).ok()
                });
                match snapshot {
                    Some(board) => Board {
                        epoch: Board::new_epoch(),
                        ..board
                    },
                    None if self.replace => Board::new(replay::replay(&branch).0),
                    None => Board::new(TodoState::default()),
                }
            } else {
                current.unwrap()
            };
            let mut dirty = restore && (!private || !board.state.tasks.is_empty() || switching);
            if let Some(root) = assigned {
                self.scope.ids(&board)?;
                let task = board.state.tasks.iter_mut().find(|t| t.id == root).unwrap();
                if task.owner.as_deref() != Some(self.scope.author()) {
                    task.owner = Some(self.scope.author().into());
                    board.revision += 1;
                    dirty = true;
                }
            }
            if dirty && let Some(path) = &path {
                disk::save(path, &board)?;
            }
            let mut rt = self.lock();
            rt.stamp = path
                .as_ref()
                .and_then(|p| p.metadata().ok()?.modified().ok());
            rt.path = path;
            let recorded = latest.is_some_and(|entry| {
                entry["data"]["epoch"] == board.epoch && entry["data"]["revision"] == board.revision
            });
            rt.journaled = (restore || recorded || board.revision == 0)
                .then(|| (board.epoch.clone(), board.revision));
            rt.board = board;
            rt.progress = Progress::default();
        }
        self.publish(host, true).await
    }

    // No file lock spans a host request. All writers reload under the same lock.
    fn transact(
        &self,
        edit: Option<(&Value, &str)>,
        delivery: Option<Notify>,
    ) -> Result<(Option<Change>, String)> {
        let mut rt = self.lock();
        let path = rt.path.clone();
        let private_empty =
            self.scope.run.is_some() && self.scope.root().is_none() && rt.stamp.is_none();
        let _guard = path
            .as_deref()
            .filter(|_| !private_empty || edit.is_some())
            .map(disk::lock)
            .transpose()?;
        if let Some(path) = &path {
            if let Some(board) = disk::read(path)? {
                rt.stamp = path.metadata()?.modified().ok();
                rt.board = board;
            } else if !private_empty {
                return Err(Error::msg("Todo Tree board disappeared"));
            }
        }
        let change = edit
            .map(|(args, author)| rt.board.apply(&self.scope, args, author))
            .transpose()?;
        let mut dirty = change.as_ref().is_some_and(|c| c.changed);
        let mut notes = String::new();
        if delivery.is_some()
            && (delivery == Some(rt.config.notify) || rt.config.notify == Notify::Off)
        {
            let config = rt.config.notify;
            if let Some(text) = take_notes(&mut rt.board, &self.scope, config)? {
                dirty = true;
                notes = text;
            }
        }
        if dirty && let Some(path) = &path {
            disk::save(path, &rt.board)?;
            rt.stamp = path.metadata()?.modified().ok();
        }
        Ok((change, notes))
    }

    async fn publish(&self, host: &Host, force: bool) -> Result<()> {
        let (version, data) = {
            let rt = self.lock();
            let version = (rt.board.epoch.clone(), rt.board.revision);
            let data = if rt.journaled.as_ref() == Some(&version) {
                None
            } else {
                let mut data = if self.scope.root().is_some() {
                    serde_json::to_value(self.scope.view(&rt.board)?)?
                } else {
                    serde_json::to_value(&rt.board)?
                };
                data["action"] = json!("update");
                data["params"] = json!({});
                Some(data)
            };
            (version, data)
        };
        if let Some(data) = data {
            let entry = if self.replace {
                replay::STATE_ENTRY_TYPE
            } else {
                ENTRY
            };
            host.append_entry(entry, &data).await?;
            self.lock().journaled = Some(version);
        } else if !force {
            return Ok(());
        }
        self.refresh(host).await
    }

    pub async fn refresh(&self, host: &Host) -> Result<()> {
        if self.scope.run.is_some()
            || !host.has_ui()
            || host
                .snapshot()
                .is_some_and(|s| s.mode.as_deref().is_some_and(|m| m != "tui"))
        {
            return Ok(());
        }
        let width = host.surface_width("widget:todo-tree").unwrap_or_else(|| {
            host.snapshot().and_then(|s| s.terminal_width).unwrap_or(80) as usize
        });
        let (lines, mounted) = {
            let mut rt = self.lock();
            let lines = if rt.panel || !rt.config.widget {
                Vec::new()
            } else {
                ui::widget(&rt.board.state, &rt.config, width)
            };
            let mounted = rt.mounted;
            rt.mounted = !lines.is_empty();
            (lines, mounted)
        };
        if !lines.is_empty() {
            host.set_widget(WIDGET, lines, Placement::AboveEditor)
                .await?;
        } else if mounted {
            host.clear_widget(WIDGET).await?;
        }
        Ok(())
    }

    pub async fn watch(&self, host: Host) -> Result<()> {
        if self.scope.run.is_some()
            || !host
                .snapshot()
                .is_some_and(|s| s.mode.as_deref() == Some("tui"))
        {
            return Ok(());
        }
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let _serial = self.serial.lock().await;
            let changed = {
                let rt = self.lock();
                rt.path
                    .as_ref()
                    .is_some_and(|p| p.metadata().and_then(|m| m.modified()).ok() != rt.stamp)
            };
            if changed {
                self.transact(None, None)?;
                self.publish(&host, false).await?;
            }
        }
    }

    async fn execute(&self, host: &Host, args: Value, user: bool) -> Result<(String, TaskDetails)> {
        let _serial = self.serial.lock().await;
        let args = params::prepare(args);
        let author = if user { "user" } else { self.scope.author() };
        let item = !user
            && (matches!(args["action"].as_str(), Some("get" | "next"))
                || (args["action"] == "update" && args["status"] == "in_progress"));
        let (change, notes) =
            self.transact(Some((&args, author)), item.then_some(Notify::NextItem))?;
        let change = change.unwrap();
        let state = self.state();
        if !user && change.changed {
            self.lock().progress.update(&args, &state);
        }
        let details = TaskDetails {
            action: format::details_action(change.action).into(),
            params: args,
            state,
            error: None,
            scope: self.scope.run.clone(),
        };
        self.publish(host, false).await?;
        Ok((format!("{}{notes}", change.message), details))
    }

    pub async fn tool(&self, host: &Host, args: Value) -> Result<ToolResult> {
        Ok(match self.execute(host, args, false).await {
            Ok((message, details)) => ToolResult::text(message).details(details),
            Err(err) => ToolResult::error(err.message()),
        })
    }

    pub async fn user(&self, host: &Host, args: Value) -> Result<String> {
        self.execute(host, args, true)
            .await
            .map(|(message, _)| message)
    }

    pub async fn event(&self, ev: EventCtx) -> Result<EventReply> {
        let host = ev.host();
        let event = ev.event();
        let none = EventReply::none();
        if matches!(ev.name(), "session_start" | "session_tree") {
            self.open(&ev).await?;
            return Ok(none);
        }
        let _serial = self.serial.lock().await;
        let start = ev.name() == "before_agent_start";
        if start {
            self.reload_config(host);
        }
        let config = self.config();
        let turn = ev.name() == "turn_end";
        if turn {
            if config.warn {
                self.lock().progress.turn(event);
            }
            if config.notify != Notify::NextTurn
                || !event["toolResults"]
                    .as_array()
                    .is_some_and(|r| !r.is_empty())
            {
                return Ok(none);
            }
        }
        let delivery = (start || turn).then_some(Notify::NextTurn);
        let (_, mut notes) = self.transact(None, delivery)?;
        self.publish(host, false).await?;
        if start {
            if config.warn {
                let progress = Progress::start(&self.state());
                self.lock().progress = progress;
            }
            if let Some(id) = self.scope.root() {
                let state = self.state();
                if let Some(root) = state.task(id) {
                    let remaining = tree::levels_below(&self.lock().board.state, id);
                    notes.insert_str(
                        0,
                        &format!(
                            "Assigned todo #{id}: {}. Only this subtree is visible. Child levels available: {remaining}.",
                            format::sanitize(&root.subject)
                        ),
                    );
                }
            }
            let reply = if notes.is_empty() {
                none
            } else {
                EventReply::result(
                    json!({"message":{"customType":"todo-tree-notes","content":notes.trim(),"display":false}}),
                )
            };
            let selected = event
                .pointer("/systemPromptOptions/selectedTools")
                .and_then(Value::as_array);
            let section = if config.guide {
                guide::section(tool_name(self.replace), selected)
            } else {
                None
            };
            return Ok(match section {
                Some(text) => reply.with_section(guide::SECTION, Some(text)),
                None => reply,
            });
        }
        let mut entries = event["entries"].as_array().cloned().unwrap_or_default();
        if turn && !notes.is_empty() {
            entries.push(pi_ext_sdk::entry::custom_message(
                "todo-tree-notes",
                vec![content::text(notes.trim())],
                false,
            ));
            return Ok(EventReply::entries(entries, event["continue"] == true));
        }
        if ev.name() == "agent_before_settle" && config.warn {
            let state = self.state();
            let warning = self.lock().progress.warning(&config, &state, event);
            if let Some(text) = warning {
                if ev.context().await?.is_some_and(|c| {
                    c["pendingMessages"]
                        .as_array()
                        .is_some_and(|m| !m.is_empty())
                }) {
                    return Ok(none);
                }
                self.lock().progress.mark_warned();
                entries.push(pi_ext_sdk::entry::custom_message(
                    "todo-tree-warning",
                    vec![content::text(text)],
                    true,
                ));
                return Ok(EventReply::entries(entries, true));
            }
        }
        Ok(none)
    }

    pub async fn command(&self, host: Host, args: String) -> Result<()> {
        {
            let _serial = self.serial.lock().await;
            self.transact(None, None)?;
            self.publish(&host, false).await?;
        }
        let args = args.trim();
        if let Some(setting) = args.strip_prefix("settings ") {
            let (key, value) = setting
                .trim()
                .split_once(' ')
                .ok_or_else(|| Error::msg("Use /todo-tree settings KEY VALUE"))?;
            let value = value.trim();
            self.save(&host, self.config().set(key, value)?).await?;
            let reload = if key == "overrideTodo" {
                " Run /reload to apply it."
            } else {
                ""
            };
            return host
                .notify_info(format!("Set {key} to {value}.{reload}"))
                .await;
        }
        if let Some(note) = args.strip_prefix("comment ") {
            let (id, text) = note
                .split_once(' ')
                .ok_or_else(|| Error::msg("Use /todo-tree comment ID TEXT"))?;
            let id = id
                .parse::<u64>()
                .map_err(|_| Error::msg("Use /todo-tree comment ID TEXT"))?;
            let message = self
                .user(&host, json!({"action":"comment","id":id,"text":text}))
                .await?;
            return host.notify_info(message).await;
        }
        let panel = host.has_ui()
            && !host
                .snapshot()
                .is_some_and(|s| s.mode.as_deref() != Some("tui"));
        if !panel && args == "settings" {
            return host.notify_info(self.config().summary()).await;
        }
        if !panel || args == "list" {
            return host
                .notify_info(tree::listing(&self.state(), None, false))
                .await;
        }
        self.lock().panel = true;
        self.refresh(&host).await?;
        let result = ui::run(self.clone(), host.clone(), args == "settings").await;
        self.lock().panel = false;
        self.refresh(&host).await?;
        result
    }
}
