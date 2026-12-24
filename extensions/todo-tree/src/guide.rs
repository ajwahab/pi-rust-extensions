//! The optional system prompt section that shows agents how to plan on the board.

use pi_ext_sdk::prelude::Value;

use crate::tree::LEVELS;

/// pi wraps the text in `<todo_tree>` tags.
pub const SECTION: &str = "todo_tree";

/// The guide for `tool`, or `None` while `tool` is not active. A missing `selected` list means
/// every tool is active. The text depends only on the tool loadout so the prompt cache holds.
pub fn section(tool: &str, selected: Option<&Vec<Value>>) -> Option<String> {
    let active = |name: &str| selected.is_none_or(|tools| tools.iter().any(|t| t == name));
    if !active(tool) {
        return None;
    }
    let mut text = format!(
        "Plan work with 3 or more steps on `{tool}` as a tree. Skip it for shorter work.
- Create the plan in one `create` batch: a parent per goal, a child per step and subtasks under any step with parts of its own. Trees have at most {LEVELS} levels. New tasks take the next IDs in order, so a later item can use an earlier item's ID as `parentId`.
- A task is a result you can check, not a single tool call. Keep subjects short.
- Set status on leaves only: `in_progress` when you start one and `completed` when its check passes. Parents follow their children.
- When a step turns out bigger than planned, add subtasks under it. Add a task when new work appears, such as a failing check.
- Record findings, decisions and blockers with `comment` on the task they affect. Use `next` to pick work and `get` to read a task's notes. Call `list` only to re-orient."
    );
    if active("subagent") {
        text.push_str(
            "\n- Hand an independent branch to a subagent by passing its ID as `todoId`.",
        );
    }
    Some(text)
}
