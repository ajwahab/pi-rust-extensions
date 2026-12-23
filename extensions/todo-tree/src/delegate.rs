use std::path::Path;

use pi_ext_sdk::{Error, Result, bail};

use crate::board::{Board, Scope};
use crate::{Config, disk};

#[derive(Clone, Debug)]
pub struct Assignment {
    pub tool: &'static str,
    pub env: [(String, String); 3],
}

// Validate a parallel launch against one snapshot. Each child checks again on open and on edit.
pub fn delegate(
    dir: &Path,
    session: &str,
    active: &[String],
    ids: &[Option<u64>],
) -> Result<Vec<Option<Assignment>>> {
    let scope = Scope::from_env()?;
    let session = std::env::var("PI_TODO_TREE_SESSION").unwrap_or_else(|_| session.to_owned());
    let path = disk::board_path(dir, &session)?;
    let replace = Config::load(dir).override_todo;
    let tool = if replace { "todo" } else { "todo_tree" };
    if !active.iter().any(|n| n == tool) || (replace && active.iter().any(|n| n == "todo_tree")) {
        bail!(
            "todoId needs the active {tool} tool. Run /reload after changing Todo Tree settings."
        );
    }
    let board: Board =
        disk::read(&path)?.ok_or_else(|| Error::msg("No saved Todo Tree for this session"))?;
    assignments(&scope, &session, tool, &board, ids)
}

pub(crate) fn assignments(
    scope: &Scope,
    session: &str,
    tool: &'static str,
    board: &Board,
    ids: &[Option<u64>],
) -> Result<Vec<Option<Assignment>>> {
    let allowed = scope.ids(board)?;
    ids.iter()
        .map(|&id| {
            let Some(id) = id else {
                if allowed.is_some() {
                    bail!("Delegate a strict descendant of your assignment");
                }
                return Ok(None);
            };
            if allowed.as_ref().is_some_and(|set| !set.contains(&id)) || Some(id) == scope.root() {
                bail!("Delegate a strict descendant of your assignment");
            }
            if id == 0 || !board.state.task(id).is_some_and(|t| t.is_visible()) {
                bail!("No live Todo Tree task #{id}");
            }
            let roots = scope
                .roots
                .iter()
                .chain([&id])
                .map(u64::to_string)
                .collect::<Vec<_>>()
                .join(",");
            Ok(Some(Assignment {
                tool,
                env: [
                    ("PI_TODO_TREE_SESSION".into(), session.to_owned()),
                    ("PI_TODO_TREE_ROOTS".into(), roots),
                    ("PI_TODO_TREE_EPOCH".into(), board.epoch.clone()),
                ],
            }))
        })
        .collect()
}
