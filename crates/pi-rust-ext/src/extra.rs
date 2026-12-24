mod dispatch;

use std::process::ExitCode;

const EXTENSIONS: &[dispatch::Extension] = &[
    ("compactor", pi_ext_compactor::main),
    ("observational-memory", pi_ext_observational_memory::main),
    ("subscription-router", pi_ext_subscription_router::main),
    ("typesafe", pi_ext_typesafe::main),
    ("ollama", pi_ext_ollama::main),
    ("hooks", pi_ext_hooks::main),
    ("permissions", pi_ext_permissions::main),
    ("web-search", pi_ext_web_search::main),
    ("chrome", pi_ext_chrome::main),
    ("computer-use", pi_ext_computer_use::main),
    ("tool-results", pi_ext_tool_results::main),
    ("timers", pi_ext_timers::main),
    ("recap", pi_ext_recap::main),
];

fn main() -> ExitCode {
    dispatch::run(EXTENSIONS)
}
