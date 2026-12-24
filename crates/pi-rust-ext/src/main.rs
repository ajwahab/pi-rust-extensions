mod dispatch;

use std::process::ExitCode;

const EXTENSIONS: &[dispatch::Extension] = &[
    ("lens", pi_ext_lens::main),
    ("background-tasks", pi_ext_background_tasks::main),
    ("goal", pi_ext_goal::main),
    ("rewind", pi_ext_rewind::main),
    ("ssh", pi_ext_ssh::main),
    ("iterm2", pi_ext_iterm2::main),
    ("hybrid-router", pi_ext_hybrid_router::main),
    ("statusline", pi_ext_statusline::main),
    ("ask-user-question", pi_ext_ask_user_question::main),
    ("subagents", pi_ext_subagents::main),
    ("todo", pi_ext_todo_tree::stock_main),
    ("todo-tree", pi_ext_todo_tree::main),
    ("claude-marketplace", pi_ext_claude_marketplace::main),
    ("context-include", pi_ext_context_include::main),
    ("deferred", pi_ext_deferred::main),
    ("compact-tui", pi_ext_compact_tui::main),
    ("workflows", pi_ext_workflows::main),
    ("simple-goal", pi_ext_simple_goal::main),
    ("plan-mode", pi_ext_plan_mode::main),
];

fn main() -> ExitCode {
    dispatch::run(EXTENSIONS)
}
