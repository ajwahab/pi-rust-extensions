//! Check assignments and child tool policies before starting any run in a call.

use std::env;

use pi_ext_sdk::{Result, ToolCtx, bail};
use pi_ext_todo_tree::Assignment;

use crate::agent::AgentDef;

pub(crate) async fn assignments(
    ctx: &ToolCtx,
    ids: &[Option<u64>],
) -> Result<Vec<Option<Assignment>>> {
    let scope = [
        "PI_TODO_TREE_SESSION",
        "PI_TODO_TREE_ROOTS",
        "PI_TODO_TREE_EPOCH",
    ];
    if scope.iter().any(|key| env::var_os(key).is_some()) {
        if scope.iter().any(|key| env::var(key).is_err()) {
            bail!("Invalid inherited Todo Tree assignment");
        }
    } else if ids.iter().all(Option::is_none) {
        return Ok(vec![None; ids.len()]);
    }
    let active = ctx.host().active_tools().await?;
    let session = ctx.snapshot().session_id.as_deref().unwrap_or_default();
    let scopes = pi_ext_todo_tree::delegate(&ctx.host().agent_dir(), session, &active, ids)?;
    if scopes
        .iter()
        .flatten()
        .any(|assignment| assignment.tool == "todo")
        && !ctx
            .host()
            .all_commands()
            .await?
            .iter()
            .any(|cmd| cmd["name"] == "todo-tree")
    {
        bail!("Enable Todo Tree and run /reload before assigning a todoId");
    }
    Ok(scopes)
}

pub(crate) fn prepare_tools(agent: &mut AgentDef, tool: &str) -> std::result::Result<(), String> {
    let denied = |name: &str| listed(&agent.disallowed_tools, name);
    if agent.builtin_tools
        && !denied("todo")
        && let Some(tools) = &mut agent.tools
        && let Some(todo) = tools.iter_mut().find(|t| *t == "todo")
    {
        *todo = tool.into();
    }
    if denied(tool)
        || agent
            .tools
            .as_ref()
            .is_some_and(|tools| !listed(tools, tool))
    {
        return Err(format!(
            "Agent \"{}\" must allow `{tool}` to accept a todoId.",
            agent.name
        ));
    }
    Ok(())
}

// pi interprets * in --tools and --exclude-tools as a wildcard.
fn listed(tools: &[String], name: &str) -> bool {
    tools.iter().any(|pattern| {
        let Some((prefix, rest)) = pattern.split_once('*') else {
            return pattern == name;
        };
        let mut parts = rest.split('*');
        let suffix = parts.next_back().unwrap();
        let Some(mut middle) = name
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            return false;
        };
        for part in parts {
            let Some((_, tail)) = middle.split_once(part) else {
                return false;
            };
            middle = tail;
        }
        true
    })
}
