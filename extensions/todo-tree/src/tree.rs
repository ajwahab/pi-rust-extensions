use std::collections::{HashMap, HashSet};

use pi_ext_sdk::{Result, bail};
use pi_ext_todo::format::sanitize;
use pi_ext_todo::model::{Task, TaskStatus, TodoState};

pub const LEVELS: usize = 4;

pub fn rows(state: &TodoState) -> Vec<(usize, &Task)> {
    let mut children = HashMap::<_, Vec<_>>::new();
    for task in state.visible_tasks() {
        children.entry(task.parent_id).or_default().push(task);
    }
    let mut stack: Vec<_> = children
        .remove(&None)
        .unwrap_or_default()
        .into_iter()
        .rev()
        .map(|task| (0, task))
        .collect();
    let mut out = Vec::with_capacity(state.tasks.len());
    while let Some((depth, task)) = stack.pop() {
        out.push((depth, task));
        if let Some(items) = children.remove(&Some(task.id)) {
            stack.extend(items.into_iter().rev().map(|child| (depth + 1, child)));
        }
    }
    out
}

pub fn levels_below(state: &TodoState, id: u64) -> usize {
    let mut remaining = LEVELS - 1;
    let mut current = id;
    while remaining > 0
        && let Some(parent) = state.task(current).and_then(|t| t.parent_id)
    {
        current = parent;
        remaining -= 1;
    }
    remaining
}

pub fn leaves(state: &TodoState) -> impl Iterator<Item = &Task> {
    let parents: HashSet<_> = state.visible_tasks().filter_map(|t| t.parent_id).collect();
    state
        .visible_tasks()
        .filter(move |t| !parents.contains(&t.id))
}

pub fn counts(state: &TodoState) -> (usize, usize) {
    TodoState::counts(leaves(state))
}

// A child cannot start before its parent's prerequisites, and a parent cannot
// finish before its children. One node per task misses cycles between those rules.
fn check_dependencies(state: &TodoState, indexes: &HashMap<u64, usize>) -> Result<()> {
    let start = |id: u64| indexes[&id] * 2;
    let finish = |id: u64| start(id) + 1;
    let mut waiting = vec![0usize; state.tasks.len() * 2];
    let mut dependents = vec![Vec::new(); waiting.len()];
    let mut edge = |from: usize, to: usize| {
        dependents[from].push(to);
        waiting[to] += 1;
    };
    for task in state.visible_tasks() {
        edge(start(task.id), finish(task.id));
        if let Some(parent) = task.parent_id {
            edge(start(parent), start(task.id));
            edge(finish(task.id), finish(parent));
        }
        for dep in &task.blocked_by {
            if indexes.contains_key(dep) {
                edge(finish(*dep), start(task.id));
            }
        }
    }
    let mut ready: Vec<_> = waiting
        .iter()
        .enumerate()
        .filter_map(|(i, &n)| (n == 0).then_some(i))
        .collect();
    while let Some(id) = ready.pop() {
        for &next in &dependents[id] {
            waiting[next] -= 1;
            if waiting[next] == 0 {
                ready.push(next);
            }
        }
    }
    if waiting.iter().any(|&n| n != 0) {
        bail!("A dependency would create a cycle with a parent");
    }
    Ok(())
}

pub fn roll_up(state: &mut TodoState) -> Result<()> {
    let mut indexes = HashMap::new();
    let mut children = HashMap::<_, Vec<_>>::new();
    for (index, task) in state
        .tasks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.is_visible())
    {
        indexes.insert(task.id, index);
        if let Some(parent) = task.parent_id {
            children.entry(parent).or_default().push(index);
        }
    }
    let order = rows(state);
    if order.len() != indexes.len() {
        bail!(
            "Every child needs a live parent. Move or delete its children first; cycles are not allowed."
        );
    }
    if let Some((_, task)) = order.iter().find(|(depth, _)| *depth >= LEVELS) {
        bail!(
            "Todos can have at most {LEVELS} levels. #{} is at the limit and cannot have children.",
            task.parent_id.unwrap()
        );
    }
    if order.iter().any(|(_, task)| !task.blocked_by.is_empty()) {
        check_dependencies(state, &indexes)?;
    }
    let parents: Vec<_> = order
        .into_iter()
        .rev()
        .filter_map(|(_, task)| children.remove(&task.id).map(|items| (task.id, items)))
        .collect();
    for (id, items) in parents {
        let all = |status| items.iter().all(|&i| state.tasks[i].status == status);
        state.tasks[indexes[&id]].status = if all(TaskStatus::Completed) {
            TaskStatus::Completed
        } else if all(TaskStatus::Pending) {
            TaskStatus::Pending
        } else {
            TaskStatus::InProgress
        };
    }
    Ok(())
}

pub fn next(state: &TodoState, scope: Option<u64>) -> Option<&Task> {
    let tasks: HashMap<_, _> = state.visible_tasks().map(|t| (t.id, t)).collect();
    let parents: HashSet<_> = tasks.values().filter_map(|t| t.parent_id).collect();
    let mut blocked = [false; LEVELS + 1];
    let mut in_scope = scope.is_none();
    let mut scope_depth = 0;
    let mut pending = None;
    for (depth, task) in rows(state) {
        if depth >= LEVELS {
            continue;
        }
        if Some(task.id) == scope {
            scope_depth = depth;
            in_scope = true;
        } else if scope.is_some() && depth <= scope_depth {
            in_scope = false;
        }
        blocked[depth + 1] = blocked[depth]
            || task.blocked_by.iter().any(|id| {
                tasks
                    .get(id)
                    .is_some_and(|t| t.status != TaskStatus::Completed)
            });
        if !in_scope || blocked[depth + 1] || parents.contains(&task.id) {
            continue;
        }
        match task.status {
            TaskStatus::InProgress => return Some(task),
            TaskStatus::Pending => {
                pending.get_or_insert(task);
            }
            _ => {}
        }
    }
    pending
}

pub fn listing(state: &TodoState, status: Option<TaskStatus>, deleted: bool) -> String {
    let mut lines: Vec<_> = state
        .phases
        .iter()
        .map(|phase| pi_ext_todo::format::phase_heading(state, Some(phase.id)))
        .collect();
    for (depth, task) in rows(state).into_iter().chain(
        state
            .tasks
            .iter()
            .filter(|t| deleted && !t.is_visible())
            .map(|t| (0, t)),
    ) {
        if status.is_some_and(|s| s != task.status) {
            continue;
        }
        let mut line = format!(
            "{}{} #{} {}",
            "  ".repeat(depth.min(LEVELS)),
            task.status.glyph(),
            task.id,
            sanitize(&task.subject)
        );
        if let Some(owner) = &task.owner {
            line.push_str(&format!(" @{}", sanitize(owner)));
        }
        if let Some(phase) = task.phase {
            line.push_str(&format!(" P{phase}"));
        }
        if !task.blocked_by.is_empty() {
            line.push_str(&format!(" after {:?}", task.blocked_by));
        }
        if !task.comments.is_empty() {
            line.push_str(&format!(" · {} notes", task.comments.len()));
        }
        lines.push(line);
    }
    if lines.is_empty() {
        "No tasks".into()
    } else {
        lines.join("\n")
    }
}
