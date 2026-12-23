//! Recaps that keep the state of the work in view after background runs and long work: the
//! agent leaves its own with the `recap` tool, or the extension writes one with a model or
//! from the session. The TUI shows a card in the chat and, when enabled, a widget above the
//! editor; `rpc` and ACP clients get an agent message.

mod app;
mod config;
mod episode;
mod recap;
mod render;
mod settings;

#[cfg(test)]
mod tests;

use std::process::ExitCode;
use std::sync::Arc;

use pi_ext_sdk::prelude::*;
use pi_ext_sdk::{EntryRender, SPINNER, ToolCallRender, ToolResultRender};

use crate::app::App;
use crate::episode::{ENTRY, TOOL};
use crate::recap::{Recap, ToolArgs};

pub fn main() -> ExitCode {
    extension().run()
}

pub fn extension() -> Extension {
    let app = Arc::new(App::default());
    let shared = || app.clone();
    let (tool, results, command, entries, themed, started) =
        (shared(), shared(), shared(), shared(), shared(), shared());
    let mut ext = Extension::new("recap")
        .tool(app::tool_spec(), move |args: ToolArgs, ctx: ToolCtx| {
            let app = tool.clone();
            async move { app.run_tool(args, ctx).await }
        })
        .render_tool_call(TOOL, |req: ToolCallRender, host: Host| async move {
            Ok(Some(call_row(&req, &host)))
        })
        .render_tool_result(TOOL, move |req: ToolResultRender, _| {
            let app = results.clone();
            async move { Ok(Some(result_row(&req, &app.theme()))) }
        })
        .render_shell(TOOL, "self")
        .entry_renderer(ENTRY, move |req: EntryRender, _| {
            let app = entries.clone();
            async move {
                let Some(recap) = req.data::<Recap>() else {
                    return Ok(None);
                };
                let (theme, key) = (app.theme(), app.expand_key());
                let expanded = req.options.expanded;
                Ok(Some(render::card(
                    &recap, req.width, &theme, expanded, &key,
                )))
            }
        })
        .command(
            app::COMMAND,
            app::COMMAND_HELP,
            move |args, ctx: CommandCtx| {
                let app = command.clone();
                async move { app.run_command(&args, ctx.host()).await }
            },
        )
        .completions(app::COMMAND, |prefix, _| async move {
            Ok(app::completions(&prefix))
        });
    for name in ["session_start", "session_tree"] {
        let app = shared();
        ext = ext.on(name, move |ev: EventCtx| {
            let app = app.clone();
            async move { app.restore(ev.host()).await }
        });
    }
    let (input, start, settled) = (shared(), shared(), shared());
    ext.on("input", move |ev: EventCtx| {
        let app = input.clone();
        async move {
            let source = ev.get("source").and_then(Value::as_str).unwrap_or_default();
            app.on_input(ev.host(), source).await
        }
    })
    .on("agent_start", move |_ev: EventCtx| {
        start.on_agent_start();
        async { Ok(()) }
    })
    .on("agent_settled", move |ev: EventCtx| {
        let app = settled.clone();
        async move {
            let aborted = ev.get("aborted").and_then(Value::as_bool).unwrap_or(false);
            app.on_settled(ev.host(), aborted).await
        }
    })
    .on_start(move |host: Host| {
        let app = started.clone();
        async move { app.start(&host).await }
    })
    .on_theme_change(move |theme: Theme, _| {
        themed.set_theme(theme);
        async { Ok(()) }
    })
}

/// The call row of the tool: one line while the agent writes the arguments, then none, since
/// the recap shows as its own card.
fn call_row(req: &ToolCallRender, host: &Host) -> Vec<String> {
    if req.context.execution_started || !req.context.is_partial {
        return Vec::new();
    }
    let spinner = host
        .init()
        .is_some_and(|init| init.has_feature("render.spinner"));
    let lead = if spinner { SPINNER } else { "✻" };
    vec![style::dim(&format!("{lead} Writing a recap…"))]
}

/// The result row: nothing after a recap, which has its card, and the reason of a failed call.
fn result_row(req: &ToolResultRender, theme: &Theme) -> Vec<String> {
    if req.result["isError"] != true {
        return Vec::new();
    }
    let text = req.text();
    let reason = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("failed");
    vec![format!(
        "{} recap: {}",
        theme.fg("error", "✗"),
        reason.trim()
    )]
}
