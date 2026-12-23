use std::collections::{HashMap, HashSet};
use std::time::{SystemTime, UNIX_EPOCH};

use pi_ext_sdk::{Error, Result, bail};
use pi_ext_todo::format::{self, sanitize};
use pi_ext_todo::model::{Comment, TodoState};
use pi_ext_todo::params::{self, Action, Params};
use pi_ext_todo::reducer::{self, Op};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::tree;

#[derive(Clone, Serialize, Deserialize)]
pub struct Board {
    pub epoch: String,
    pub revision: u64,
    #[serde(flatten)]
    pub state: TodoState,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub seen: HashMap<String, u64>,
}

#[derive(Clone, Default)]
pub struct Scope {
    pub roots: Vec<u64>,
    pub epoch: String,
    pub run: Option<String>,
}

impl Scope {
    pub fn from_env() -> Result<Self> {
        let run = std::env::var("PI_TODO_SCOPE")
            .ok()
            .filter(|s| !s.is_empty());
        if std::env::var_os("PI_TODO_TREE_SESSION").is_none() {
            return Ok(Self {
                run,
                ..Self::default()
            });
        }
        let roots: Vec<u64> = std::env::var("PI_TODO_TREE_ROOTS")?
            .split(',')
            .map(str::parse)
            .collect::<Result<_, _>>()?;
        if roots.is_empty() || roots.len() > tree::LEVELS || run.is_none() {
            bail!("Invalid Todo Tree assignment");
        }
        Ok(Self {
            roots,
            epoch: std::env::var("PI_TODO_TREE_EPOCH")?,
            run,
        })
    }

    pub fn root(&self) -> Option<u64> {
        self.roots.last().copied()
    }

    pub fn author(&self) -> &str {
        self.run.as_deref().unwrap_or("agent")
    }

    // Recheck every link: a parent may have moved this branch since the child launched.
    pub fn ids(&self, board: &Board) -> Result<Option<HashSet<u64>>> {
        let Some(root) = self.root() else {
            return Ok(None);
        };
        if board.epoch != self.epoch {
            bail!("Todo assignment expired");
        }
        let mut path = Vec::new();
        let mut allowed = HashSet::new();
        for (depth, task) in tree::rows(&board.state) {
            path.truncate(depth);
            path.push(task.id);
            if task.id == root {
                let mut ancestors = path.iter();
                if !self.roots.iter().all(|id| ancestors.any(|v| v == id)) {
                    bail!("Todo assignment moved outside its parent scope");
                }
            }
            if path.contains(&root) {
                allowed.insert(task.id);
            }
        }
        if allowed.is_empty() {
            bail!("Todo assignment is no longer available");
        }
        Ok(Some(allowed))
    }

    pub fn view(&self, board: &Board) -> Result<TodoState> {
        let Some(ids) = self.ids(board)? else {
            return Ok(board.state.clone());
        };
        let tasks = board
            .state
            .tasks
            .iter()
            .filter(|t| ids.contains(&t.id))
            .cloned()
            .map(|mut t| {
                t.parent_id = t.parent_id.filter(|id| ids.contains(id));
                t.blocked_by.retain(|id| ids.contains(id));
                t.phase = None;
                t
            })
            .collect();
        Ok(TodoState {
            tasks,
            next_id: board.state.next_id,
            ..TodoState::default()
        })
    }
}

fn now() -> std::time::Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn parent(args: &Value) -> Result<Option<u64>> {
    match args.get("parentId") {
        Some(v) if !v.is_null() => v
            .as_u64()
            .map(Some)
            .ok_or_else(|| Error::msg("parentId must be an integer")),
        _ => Ok(None),
    }
}

fn check_ids(ids: &HashSet<u64>, spec: &Params) -> Result<()> {
    let deps = [
        &spec.blocked_by,
        &spec.add_blocked_by,
        &spec.remove_blocked_by,
    ];
    if spec.phase.is_some()
        || deps
            .into_iter()
            .flatten()
            .flatten()
            .any(|id| !ids.contains(id))
    {
        bail!("Only prerequisites in this subtree are available");
    }
    Ok(())
}

pub struct Change {
    pub action: Action,
    pub message: String,
    pub changed: bool,
}

impl Board {
    pub fn new_epoch() -> String {
        format!("{:x}-{:x}", now().as_nanos(), std::process::id())
    }

    pub fn new(state: TodoState) -> Self {
        Self {
            epoch: Self::new_epoch(),
            revision: state
                .tasks
                .iter()
                .flat_map(|t| t.comments.iter())
                .map(|c| c.id)
                .max()
                .unwrap_or(0),
            state,
            seen: HashMap::new(),
        }
    }

    pub fn apply(&mut self, scope: &Scope, args: &Value, author: &str) -> Result<Change> {
        let allowed = scope.ids(self)?;
        let check = |id| {
            if allowed.as_ref().is_some_and(|ids| !ids.contains(&id)) {
                bail!("Task outside assigned subtree");
            }
            Ok(())
        };
        let p = params::parse(args).map_err(Error::invalid_params)?;
        if let Some(id) = p.id {
            check(id)?;
        }
        match args["action"].as_str() {
            Some("next") => {
                let message = tree::next(&self.state, scope.root()).map_or_else(
                    || "No ready tasks".into(),
                    |t| format!("#{} {} ({})", t.id, sanitize(&t.subject), t.status.as_str()),
                );
                return Ok(Change {
                    action: Action::List,
                    message,
                    changed: false,
                });
            }
            Some("comment") => {
                let text = args["text"].as_str().unwrap_or_default().trim();
                if text.is_empty() || text.chars().count() > 2000 {
                    bail!("Use 1 to 2000 characters for a comment");
                }
                let task = self
                    .state
                    .tasks
                    .iter_mut()
                    .find(|t| Some(t.id) == p.id && t.is_visible())
                    .ok_or_else(|| Error::msg("Choose a live task to comment on"))?;
                self.revision += 1;
                task.comments.push(Comment {
                    id: self.revision,
                    author: author.to_owned(),
                    text: text.to_owned(),
                    at: now().as_millis() as u64,
                });
                return Ok(Change {
                    action: Action::Update,
                    message: format!("Commented on #{}", task.id),
                    changed: true,
                });
            }
            _ => {}
        }
        let action = params::parse_action(args).map_err(Error::invalid_params)?;
        if let Some(ids) = &allowed {
            if !matches!(
                action,
                Action::List | Action::Get | Action::Create | Action::Update | Action::Delete
            ) {
                bail!("This action needs the parent board");
            }
            check_ids(ids, &p)?;
            if p.id == scope.root()
                && (action == Action::Delete
                    || p.status.as_deref() == Some("deleted")
                    || parent(args)?.is_some())
            {
                bail!("Cannot move or delete the root of an assignment");
            }
        }
        if action == Action::Clear {
            let count = self.state.tasks.len();
            *self = Self::new(TodoState::default());
            return Ok(Change {
                action,
                message: format!("Cleared {count} tasks"),
                changed: true,
            });
        }
        let mut parents = Vec::new();
        let requested = parent(args)?;
        if action == Action::Create {
            let default_parent = requested.or(scope.root());
            let items = p.tasks.as_deref().unwrap_or(std::slice::from_ref(args));
            for item in items {
                let id = parent(item)?.or(default_parent).unwrap_or_default();
                check(id)?;
                if let Some(ids) = &allowed {
                    check_ids(ids, &params::parse(item).map_err(Error::invalid_params)?)?;
                }
                parents.push((id != 0).then_some(id));
            }
        }
        let (mut next, op) = if action == Action::Update {
            if let Some(id) = requested {
                check(id)?;
            }
            if p.subject.as_ref().is_some_and(|s| s.trim().is_empty()) {
                bail!("Subject cannot be empty");
            }
            if let Some(task) = p.id.and_then(|id| self.state.task(id)) {
                if !task.is_visible() {
                    bail!("Cannot edit a deleted task");
                }
                if p.status.is_some() && self.state.visible_tasks().any(|t| t.parent_id == p.id) {
                    bail!("Parent status follows its children. Update a leaf instead.");
                }
            }
            reducer::update(&self.state, &p, requested, true)
        } else {
            reducer::apply(&self.state, action, &p)
        };
        match &op {
            Op::Error(message) => bail!("{message}"),
            Op::Create(_) => {
                for (task, parent_id) in
                    next.tasks[self.state.tasks.len()..].iter_mut().zip(parents)
                {
                    task.parent_id = parent_id;
                }
            }
            Op::Update { id, .. } if p.owner.as_deref() == Some("") => {
                next.tasks.iter_mut().find(|t| t.id == *id).unwrap().owner = None;
            }
            _ => {}
        }
        let changed = op.changes_state();
        if changed {
            tree::roll_up(&mut next)?;
            self.state = next;
            self.revision += 1;
        }
        let message = match &op {
            Op::List {
                status,
                include_deleted,
            } => tree::listing(&scope.view(self)?, *status, *include_deleted),
            Op::Get(id) => {
                let view = scope.view(self)?;
                let mut text = format::content(&op, &view);
                if let Some(task) = view.task(*id) {
                    if let Some(parent) = task.parent_id {
                        text.push_str(&format!("\n  parent: #{parent}"));
                    }
                    for c in &task.comments {
                        text.push_str(&format!(
                            "\n  {}: {}",
                            sanitize(&c.author),
                            sanitize(&c.text)
                        ));
                    }
                }
                text
            }
            _ => format::content(&op, &self.state),
        };
        Ok(Change {
            action,
            message,
            changed,
        })
    }
}
