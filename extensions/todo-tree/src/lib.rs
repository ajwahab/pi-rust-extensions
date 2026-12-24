//! Nested tasks on a session board shared by scoped pi agents and Paseo.

mod board;
mod config;
mod delegate;
pub use delegate::{Assignment, delegate};
mod disk;
mod guide;
mod notices;
mod store;
mod tree;
mod ui;

#[cfg(test)]
mod tests;

use std::process::ExitCode;

use pi_ext_sdk::prelude::*;
use pi_ext_todo::params;

use board::Scope;
use config::{Config, Notify};
use store::Store;

fn tool_name(replace: bool) -> &'static str {
    if replace { "todo" } else { "todo_tree" }
}

fn tool(name: &str) -> ToolSpec {
    let mut schema = params::schema();
    let fields = &mut schema["properties"];
    fields["action"]["enum"]
        .as_array_mut()
        .unwrap()
        .extend([json!("comment"), json!("next")]);
    fields["text"] = json!({"type":"string","description":"comment on id"});
    fields["parentId"] =
        json!({"type":"integer","description":"create under or move to parent; 0 detaches"});
    fields["tasks"]["items"]["properties"]["parentId"] = json!({"type":"integer"});
    ToolSpec::new(name,"Track nested tasks. next finds ready work; get reads notes.")
        .label("Todo Tree").parameters(schema).execution_mode("sequential")
        .prompt_snippet("Track multi-step work and delegation")
        .guideline("Batch create tasks. Update leaves as work starts and finishes; parents roll up. Delegate a subtree with subagent.todoId.")
}

fn extension(config: Config, scope: Scope) -> Extension {
    let replace = config.override_todo;
    let name = tool_name(replace);
    let store = Store::new(config, scope);
    let worker = store.clone();
    let mut ext = Extension::new("todo-tree")
        .tool(tool(name), move |args: Value, ctx: ToolCtx| {
            let store = worker.clone();
            async move { store.tool(ctx.host(), args).await }
        })
        .prepare_arguments(name, |args, _| async move { Ok(params::prepare(args)) });
    for command in ["todo-tree"].into_iter().chain(replace.then_some("todos")) {
        let manager = store.clone();
        ext = ext.command(
            command,
            "Manage nested todos, notes and settings",
            move |args, ctx: CommandCtx| {
                let store = manager.clone();
                async move { store.command(ctx.host().clone(), args).await }
            },
        );
    }
    for event in [
        "session_start",
        "session_tree",
        "session_compact",
        "before_agent_start",
        "turn_end",
        "agent_before_settle",
    ] {
        let listener = store.clone();
        ext = ext.on(event, move |ev: EventCtx| {
            let store = listener.clone();
            async move { store.event(ev).await }
        });
    }
    let watcher = store.clone();
    ext.on_start(move |host| {
        let store = watcher.clone();
        async move { store.watch(host).await }
    })
    .on_surface(move |event: SurfaceEvent, host: Host| {
        let store = store.clone();
        async move {
            if matches!(event, SurfaceEvent::Resize { .. })
                && event.widget_key() == Some("todo-tree")
            {
                store.refresh(&host).await?;
            }
            Ok(())
        }
    })
}

fn start() -> Result<ExitCode> {
    let dir = pi_ext_sdk::paths::agent_dir();
    let mut args = std::env::args().skip(2);
    if args.next().as_deref() == Some("--user") {
        let session = args
            .next()
            .ok_or_else(|| Error::msg("Missing session id"))?;
        let args = serde_json::from_reader(std::io::stdin().lock())?;
        return match disk::user(&dir, &session, args) {
            Ok(reply) => {
                println!("{reply}");
                Ok(ExitCode::SUCCESS)
            }
            Err(error) => {
                eprintln!("{}", error.message());
                Ok(ExitCode::FAILURE)
            }
        };
    }
    Ok(extension(Config::load(&dir), Scope::from_env()?).run())
}

/// A scoped child never needs an independent stock list.
pub fn stock_main() -> ExitCode {
    let dir = pi_ext_sdk::paths::agent_dir();
    if std::env::var_os("PI_TODO_TREE_SESSION").is_some() {
        Extension::new("todo").run()
    } else {
        pi_ext_todo::run(Config::load(&dir).override_todo)
    }
}

pub fn main() -> ExitCode {
    start().unwrap_or_else(|err| {
        eprintln!("todo-tree: {}", err.message());
        ExitCode::FAILURE
    })
}
