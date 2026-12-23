use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use pi_ext_sdk::Result;
use pi_ext_todo::format::sanitize;
use pi_ext_todo::model::{TaskStatus, TodoState};
use serde_json::Value;

use crate::board::{Board, Scope};
use crate::{Config, Notify, tree};

pub fn take_notes(board: &mut Board, scope: &Scope, notify: Notify) -> Result<Option<String>> {
    let seen = board.seen.get(scope.author()).copied().unwrap_or(0);
    let ids = scope.ids(board)?;
    let mut pending: Vec<_> = board
        .state
        .visible_tasks()
        .filter(|t| ids.as_ref().is_none_or(|ids| ids.contains(&t.id)))
        .flat_map(|t| t.comments.iter().map(move |c| (t.id, c)))
        .filter(|(_, c)| c.id > seen && c.author != scope.author())
        .collect();
    if pending.is_empty() {
        return Ok(None);
    }
    pending.sort_unstable_by_key(|(_, c)| c.id);
    let mut text = String::new();
    if notify != Notify::Off {
        pending.truncate(4);
        text.push_str("\nTodo notes (get the item for the full thread):");
        for (id, c) in &pending {
            let mut preview: String = sanitize(&c.text).chars().take(240).collect();
            if c.text.chars().count() > 240 {
                preview.push('…');
            }
            text.push_str(&format!("\n#{id} {}: {preview}", sanitize(&c.author)));
        }
    }
    board
        .seen
        .insert(scope.author().into(), pending.last().unwrap().1.id);
    Ok(Some(text))
}

#[derive(Default)]
pub struct Progress {
    started: Option<Instant>,
    calls: usize,
    waiting: bool,
    final_answer: bool,
    warned: bool,
    initial: HashMap<u64, TaskStatus>,
    updated: HashSet<u64>,
}

impl Progress {
    pub fn start(state: &TodoState) -> Self {
        let mut run = Self::default();
        run.reset_board(state);
        run
    }

    fn reset_board(&mut self, state: &TodoState) {
        self.started = (!state.tasks.is_empty()).then(Instant::now);
        self.initial = state.visible_tasks().map(|t| (t.id, t.status)).collect();
        self.updated.clear();
    }

    pub fn update(&mut self, args: &Value, state: &TodoState) {
        if args["action"] == "clear" || self.started.is_none() {
            self.reset_board(state);
        }
        if args["action"] == "update"
            && let Some(id) = args["id"].as_u64()
        {
            self.updated.insert(id);
        }
    }

    pub fn turn(&mut self, event: &Value) {
        let message = &event["message"];
        let blocks = message["content"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        let answer = blocks
            .iter()
            .rev()
            .find_map(|b| b["text"].as_str())
            .unwrap_or_default()
            .trim();
        self.final_answer =
            message["stopReason"] == "stop" && !answer.is_empty() && !answer.ends_with(['?', '？']);
        let results = event["toolResults"].as_array().into_iter().flatten();
        for result in results {
            let name = result["toolName"].as_str().unwrap_or_default();
            if matches!(
                name,
                "todo" | "todo_tree" | "deferred_search" | "tool_search"
            ) {
                continue;
            }
            let args = blocks
                .iter()
                .find(|b| b["id"] == result["toolCallId"])
                .map(|b| &b["arguments"]);
            self.waiting |= matches!(
                name,
                "sleep"
                    | "schedule"
                    | "heartbeat"
                    | "bg_run"
                    | "bg_status"
                    | "bg_logs"
                    | "goal_question"
                    | "goal_questionnaire"
                    | "agent_message"
                    | "ask_user_question"
                    | "plan_mode_question"
                    | "wait"
            ) || (name == "workflow"
                && args.is_some_and(|a| {
                    matches!(
                        a["action"].as_str(),
                        Some("run" | "status" | "resume" | "background" | "foreground")
                    )
                }))
                || (name == "subagent"
                    && (args.is_some_and(|a| a["async"] == true || a["action"] == "status")
                        || result["details"]["asyncId"].is_string()));
            if result["isError"] != true && !name.is_empty() {
                self.calls += 1;
            }
        }
    }

    pub fn warning(&self, config: &Config, state: &TodoState, event: &Value) -> Option<String> {
        if !config.warn
            || self.warned
            || self.waiting
            || !self.final_answer
            || self.calls < 5
            || event["outcome"] != "completed"
            || event["continue"] == true
            || self.started?.elapsed() < Duration::from_secs(120)
        {
            return None;
        }
        let mut total = 0;
        let mut stale = 0;
        for task in tree::leaves(state) {
            total += 1;
            if task.status != TaskStatus::Completed
                && !self.updated.contains(&task.id)
                && self
                    .initial
                    .get(&task.id)
                    .copied()
                    .unwrap_or(TaskStatus::Pending)
                    == task.status
            {
                stale += 1;
            }
        }
        if total < 3 || stale * 100 < total * usize::from(config.stale_percent) {
            return None;
        }
        Some(format!(
            "{stale}/{total} todos are still open and unchanged. Check the list, update actual progress and leave unfinished work open."
        ))
    }

    pub fn mark_warned(&mut self) {
        self.warned = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use pi_ext_todo::model::Task;
    use serde_json::json;

    fn work() -> (TodoState, Progress) {
        let state = TodoState {
            tasks: (1..=5).map(|id| Task::new(id, "Check")).collect(),
            next_id: 6,
            ..TodoState::default()
        };
        let mut run = Progress::start(&state);
        run.started = Some(Instant::now() - Duration::from_secs(180));
        for _ in 0..5 {
            run.turn(&json!({"toolResults":[{"toolName":"read"}]}));
        }
        run.turn(&json!({"message":{"stopReason":"stop","content":[{"text":"Done."}]}}));
        (state, run)
    }

    #[test]
    fn warning_is_opt_in_thresholded_and_fires_once() {
        let (mut state, mut run) = work();
        let mut config = Config::default();
        let done = json!({"outcome":"completed"});
        assert!(run.warning(&config, &state, &done).is_none());
        config.warn = true;
        state.tasks[0].status = TaskStatus::Completed;
        run.update(&json!({"action":"update","id":2}), &state);
        config.stale_percent = 61;
        assert!(run.warning(&config, &state, &done).is_none());
        config.stale_percent = 60;
        assert!(run.warning(&config, &state, &done).unwrap().contains("3/5"));
        // A queued continuation can postpone delivery.
        assert!(run.warning(&config, &state, &done).is_some());
        run.mark_warned();
        run.update(&json!({"action":"clear"}), &TodoState::default());
        run.update(&json!({"action":"create"}), &state);
        run.started = Some(Instant::now() - Duration::from_secs(180));
        assert!(run.warning(&config, &state, &done).is_none());
    }

    #[test]
    fn warning_skips_early_interrupted_question_and_waiting_runs() {
        let config = Config {
            warn: true,
            ..Config::default()
        };
        let done = json!({"outcome":"completed"});
        let (state, mut run) = work();
        for event in [
            json!({"outcome":"aborted"}),
            json!({"outcome":"error"}),
            json!({"outcome":"completed","continue":true}),
        ] {
            assert!(run.warning(&config, &state, &event).is_none());
        }
        run.calls = 4;
        assert!(run.warning(&config, &state, &done).is_none());
        run.calls = 6;
        run.started = Some(Instant::now());
        assert!(run.warning(&config, &state, &done).is_none());
        let (_, mut question) = work();
        question
            .turn(&json!({"message":{"stopReason":"stop","content":[{"text":"Which platform?"}]}}));
        assert!(question.warning(&config, &state, &done).is_none());
        for name in [
            "sleep",
            "bg_run",
            "bg_logs",
            "goal_question",
            "goal_questionnaire",
            "agent_message",
            "workflow",
            "ask_user_question",
            "schedule",
            "subagent",
        ] {
            let mut run = Progress::default();
            run.turn(&json!({"message":{"content":[{"id":"c","arguments":{"action":"run"}}]},"toolResults":[{"toolName":name,"toolCallId":"c","details":{"asyncId":"job"}}]}));
            run.update(&json!({"action":"create"}), &state);
            run.started = Some(Instant::now() - Duration::from_secs(180));
            for _ in 0..5 {
                run.turn(&json!({"toolResults":[{"toolName":"read"}]}));
            }
            assert_eq!(run.calls, 6);
            run.turn(&json!({"message":{"stopReason":"stop","content":[{"text":"Waiting."}]}}));
            assert!(run.warning(&config, &state, &done).is_none(), "{name}");
        }
    }
}
