mod config;
mod decide;
mod dispatch;
mod events;
mod exec;
mod limit;
mod manage;
mod matcher;
mod model;
mod output;
mod panel;
mod paths;
mod policy;
mod runtime;
mod tools;
mod trust;
mod ui;

use std::future::Future;
use std::process::ExitCode;
use std::sync::Arc;

use pi_ext_sdk::CompletionItem;
use pi_ext_sdk::prelude::*;

pub use paths::Paths;
use runtime::{Runtime, TRUST_ALL_FLAG};

type Handler<F> = fn(Arc<Runtime>, EventCtx) -> F;

fn on<F>(ext: Extension, rt: &Arc<Runtime>, event: &str, handler: Handler<F>) -> Extension
where
    F: Future<Output = Result<EventReply>> + Send + 'static,
{
    let rt = rt.clone();
    ext.on(event, move |ev: EventCtx| handler(rt.clone(), ev))
}

type HostFuture = std::pin::Pin<Box<dyn Future<Output = Result<EventReply>> + Send>>;

macro_rules! boxed {
    ($f:path) => {
        |rt, ev| -> HostFuture { Box::pin($f(rt, ev)) }
    };
}

/// Events that only matter once a hook is configured. pi sends each subscribed event with its
/// payload and a context snapshot, so without hooks the extension subscribes to none of them.
const HOOK_EVENTS: [(&str, Handler<HostFuture>); 20] = [
    (
        "before_agent_start",
        boxed!(events::session::before_agent_start),
    ),
    (
        "session_before_compact",
        boxed!(events::session::session_before_compact),
    ),
    ("session_compact", boxed!(events::session::session_compact)),
    ("model_select", boxed!(events::session::model_select)),
    ("input", boxed!(events::agent::input)),
    ("agent_end", boxed!(events::agent::agent_end)),
    ("agent_settled", boxed!(events::agent::agent_settled)),
    ("tool_call", boxed!(events::tool::tool_call)),
    ("tool_result", boxed!(events::tool::tool_result)),
    ("turn_end", boxed!(events::tool::turn_end)),
    // pi-rust-only events (see `events::host`).
    (
        "instructions_loaded",
        boxed!(events::host::instructions_loaded),
    ),
    ("prompt_expansion", boxed!(events::host::prompt_expansion)),
    ("notification", boxed!(events::host::notification)),
    ("tool_call_blocked", boxed!(events::host::tool_call_blocked)),
    ("cwd_changed", boxed!(events::host::cwd_changed)),
    ("message_display", boxed!(events::host::message_display)),
    ("mcp_elicitation", boxed!(events::host::mcp_elicitation)),
    (
        "mcp_elicitation_result",
        boxed!(events::host::mcp_elicitation_result),
    ),
    (
        "before_provider_request",
        boxed!(events::agent::before_provider_request),
    ),
    (
        "after_provider_response",
        boxed!(events::agent::after_provider_response),
    ),
];

/// Asks pi to send [`HOOK_EVENTS`], in one request.
pub(crate) async fn subscribe_hook_events(host: &Host) -> Result<()> {
    host.subscribe_events(&HOOK_EVENTS.map(|(event, _)| event))
        .await
}

pub fn extension(paths: Paths) -> Extension {
    let rt = Runtime::new(paths);
    let mut ext = Extension::new("hooks").flag(
        FlagSpec::boolean(TRUST_ALL_FLAG)
            .default(false)
            .description("Run all hooks without asking for trust"),
    );
    ext = ext.flag(
        FlagSpec::string(events::worktree::WORKTREE_FLAG)
            .description("Start in a new worktree (WorktreeCreate hooks or git worktree add)"),
    );
    for (name, description) in events::session::SETUP_FLAGS {
        ext = ext.flag(
            FlagSpec::boolean(name)
                .default(false)
                .description(description),
        );
    }
    ext = on(ext, &rt, "session_start", events::session::session_start);
    ext = on(
        ext,
        &rt,
        "session_shutdown",
        events::session::session_shutdown,
    );
    for (event, handler) in HOOK_EVENTS {
        let rt = rt.clone();
        ext = ext.on_later(event, move |ev: EventCtx| handler(rt.clone(), ev));
    }
    let worktree_rt = rt.clone();
    ext = ext.command(
        "worktree",
        "Enter a new worktree (WorktreeCreate hooks), or `exit` to remove it (WorktreeRemove)",
        move |args, ctx: CommandCtx| events::worktree::command(worktree_rt.clone(), args, ctx),
    );
    let add_dir_rt = rt.clone();
    ext = ext.command(
        "add-dir",
        "Add a working directory and run DirectoryAdded hooks",
        move |args, ctx: CommandCtx| events::watch::add_dir(add_dir_rt.clone(), args, ctx),
    );
    let command_rt = rt.clone();
    let start_rt = rt.clone();
    ext.command(
        "hooks",
        "List and manage Claude Code, Codex, and pi hooks",
        move |args, ctx: CommandCtx| ui::hooks_command(command_rt.clone(), args, ctx),
    )
    .completions("hooks", |prefix: String, _host: Host| async move {
        Ok(Some(
            ["list"]
                .iter()
                .filter(|c| c.starts_with(&prefix))
                .map(|c| CompletionItem::new(*c))
                .collect(),
        ))
    })
    .on_start(move |host: Host| {
        events::watch::start(start_rt.clone(), host.clone());
        events::agent::watch_subagents(start_rt.clone(), host)
    })
}

pub fn main() -> ExitCode {
    extension(Paths::from_env()).run()
}
