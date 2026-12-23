use std::collections::HashSet;
use std::time::Duration;

use pi_ext_sdk::{Host, InputOptions, Key, PanelEvent, Result};
use pi_ext_todo::format::sanitize;
use pi_ext_todo::model::{TaskStatus, TodoState};
use serde_json::{Value, json};

use crate::{Config, Store, tree};

mod render;
mod settings;
#[cfg(test)]
mod tests;

pub(crate) use render::widget;
use render::{Row, rows};

#[derive(Default)]
enum Page {
    #[default]
    Tree,
    Details {
        scroll: usize,
    },
    Settings {
        index: usize,
        direct: bool,
    },
}

#[derive(Default)]
struct View {
    page: Page,
    selected: Option<u64>,
    folded: HashSet<u64>,
    message: String,
}

enum Action {
    None,
    Close,
    Save(Config),
    Apply(Value),
    Delete(u64),
    Input(Edit),
}

enum Edit {
    New(Option<u64>),
    Subject(u64),
    Owner(u64),
    Note(u64),
}

impl Edit {
    async fn ask(&self, host: &Host, state: &TodoState) -> Result<Option<String>> {
        let (title, prefill) = match *self {
            Self::New(None) => ("New task".to_owned(), None),
            Self::New(Some(id)) => (format!("New child of #{id}"), None),
            Self::Subject(id) => (
                format!("Rename #{id}"),
                state.task(id).map(|t| sanitize(&t.subject)),
            ),
            Self::Owner(id) => (
                format!("Owner of #{id} (empty clears)"),
                state
                    .task(id)
                    .and_then(|t| t.owner.as_deref())
                    .map(sanitize),
            ),
            Self::Note(id) => (format!("Add a note to #{id}"), None),
        };
        host.input_with(
            &title,
            InputOptions {
                prefill,
                ..Default::default()
            },
        )
        .await
    }

    fn submit(&self, text: &str) -> Option<Value> {
        let text = text.trim();
        Some(match *self {
            Self::Owner(id) => json!({"action":"update", "id":id, "owner":text}),
            _ if text.is_empty() => return None,
            Self::New(None) => json!({"action":"create", "subject":text}),
            Self::New(Some(id)) => json!({"action":"create", "subject":text, "parentId":id}),
            Self::Subject(id) => json!({"action":"update", "id":id, "subject":text}),
            Self::Note(id) => json!({"action":"comment", "id":id, "text":text}),
        })
    }
}

fn navigate(key: &Key, index: usize, last: usize) -> Option<usize> {
    Some(match key {
        Key::Up | Key::Char('k') => index.saturating_sub(1),
        Key::Down | Key::Char('j') => index.saturating_add(1).min(last),
        Key::Home => 0,
        Key::End => last,
        _ => return None,
    })
}

impl View {
    fn index(&self, rows: &[Row]) -> usize {
        rows.iter()
            .position(|row| Some(row.task.id) == self.selected)
            .unwrap_or(0)
    }

    fn key(&mut self, key: &Key, state: &TodoState, config: &Config) -> Action {
        self.message.clear();
        match &mut self.page {
            Page::Settings { index, direct } => {
                if key.is_cancel() || key.is("s") {
                    if *direct {
                        return Action::Close;
                    }
                    self.page = Page::Tree;
                } else if let Some(next) = navigate(key, *index, settings::ITEMS.len() - 1) {
                    *index = next;
                } else if matches!(key, Key::Left | Key::Right | Key::Enter | Key::Char(' ')) {
                    return Action::Save(
                        settings::ITEMS[*index].adjust(config.clone(), key == &Key::Left),
                    );
                }
                return Action::None;
            }
            Page::Details { scroll } => {
                if key.is_cancel() || key.is("v") || key.is("left") {
                    self.page = Page::Tree;
                } else if let Some(next) = navigate(key, *scroll, usize::MAX) {
                    *scroll = next;
                } else if key.is("n")
                    && let Some(id) = self.selected
                {
                    return Action::Input(Edit::Note(id));
                }
                return Action::None;
            }
            Page::Tree => {}
        }
        if key.is_cancel() {
            return Action::Close;
        }
        if key.is("s") {
            self.page = Page::Settings {
                index: 0,
                direct: false,
            };
            return Action::None;
        }
        if key.is("a") {
            return Action::Input(Edit::New(None));
        }
        let rows = rows(state, &self.folded);
        let index = self.index(&rows);
        let Some(row) = rows.get(index) else {
            return Action::None;
        };
        let id = row.task.id;
        if let Some(next) = navigate(key, index, rows.len() - 1) {
            self.selected = Some(rows[next].task.id);
            return Action::None;
        }
        match key {
            Key::Left if row.branch() && !row.folded => {
                self.folded.insert(id);
            }
            Key::Left => self.selected = row.task.parent_id.or(Some(id)),
            Key::Right if row.folded => {
                self.folded.remove(&id);
            }
            Key::Right if row.branch() => self.selected = Some(rows[index + 1].task.id),
            Key::Enter | Key::Char(' ') if row.branch() => {
                if !self.folded.remove(&id) {
                    self.folded.insert(id);
                }
            }
            Key::Enter | Key::Char(' ') => {
                let status = match row.task.status {
                    TaskStatus::Pending => TaskStatus::InProgress,
                    TaskStatus::InProgress => TaskStatus::Completed,
                    TaskStatus::Completed => TaskStatus::Pending,
                    TaskStatus::Deleted => return Action::None,
                };
                return Action::Apply(json!({"action":"update", "id":id, "status":status}));
            }
            Key::Char('c') if row.depth + 1 >= tree::LEVELS => {
                self.message = format!("Tasks can have at most {} levels.", tree::LEVELS);
            }
            Key::Char('c') => return Action::Input(Edit::New(Some(id))),
            Key::Char('e') => return Action::Input(Edit::Subject(id)),
            Key::Char('o') => return Action::Input(Edit::Owner(id)),
            Key::Char('n') => return Action::Input(Edit::Note(id)),
            Key::Char('v') => self.page = Page::Details { scroll: 0 },
            Key::Char('d') if row.branch() => {
                self.message = "Move or delete the children first.".into()
            }
            Key::Char('d') => return Action::Delete(id),
            _ => {}
        }
        Action::None
    }

    async fn perform(
        &mut self,
        action: Action,
        state: &TodoState,
        store: &Store,
        host: &Host,
    ) -> Result<()> {
        let args = match action {
            Action::None | Action::Close => return Ok(()),
            Action::Save(config) => {
                let reload = config.override_todo != store.config().override_todo;
                store.save(host, config).await?;
                if reload {
                    self.message = "Run /reload to switch todo tools.".into();
                }
                return Ok(());
            }
            Action::Apply(args) => args,
            Action::Input(edit) => {
                let Some(text) = edit.ask(host, state).await? else {
                    return Ok(());
                };
                let Some(args) = edit.submit(&text) else {
                    return Ok(());
                };
                args
            }
            Action::Delete(id) => {
                let subject = state
                    .task(id)
                    .map(|t| sanitize(&t.subject))
                    .unwrap_or_default();
                if !host.confirm(&format!("Delete #{id}?"), &subject).await? {
                    return Ok(());
                }
                json!({"action":"delete", "id":id})
            }
        };
        let parent = args["parentId"].as_u64();
        self.message = store.user(host, args).await?;
        if let Some(id) = parent {
            self.folded.remove(&id);
        }
        if let Page::Details { scroll } = &mut self.page {
            *scroll = usize::MAX;
        }
        Ok(())
    }
}

pub(crate) async fn run(store: Store, host: Host, settings: bool) -> Result<()> {
    let mut view = View::default();
    if settings {
        view.page = Page::Settings {
            index: 0,
            direct: true,
        };
    }
    let snapshot = host.snapshot();
    let mut width = snapshot
        .as_ref()
        .and_then(|s| s.terminal_width)
        .unwrap_or(80) as usize;
    let mut height = snapshot
        .as_ref()
        .and_then(|s| s.terminal_height)
        .unwrap_or(24) as usize;
    let mut state = store.state();
    let mut config = store.config();
    let mut shown = view.render(&state, &config, width, height);
    let mut panel = host.panel(shown.clone()).open().await?;
    loop {
        match tokio::time::timeout(Duration::from_secs(1), panel.next_event()).await {
            Ok(PanelEvent::Closed) => return Ok(()),
            Ok(PanelEvent::Resize(w)) => {
                width = w;
                height = panel.height().unwrap_or(height);
            }
            Ok(PanelEvent::Key(key)) => {
                let action = view.key(&key, &state, &config);
                if matches!(action, Action::Close) {
                    return panel.close(Value::Null).await.map(drop);
                }
                if let Err(error) = view.perform(action, &state, &store, &host).await {
                    view.message = error.message().to_owned();
                }
            }
            Err(_) if state == store.state() => continue,
            Err(_) => {}
        }
        state = store.state();
        config = store.config();
        let lines = view.render(&state, &config, width, height);
        if lines != shown {
            panel.set_lines(&lines)?;
            shown = lines;
        }
    }
}
