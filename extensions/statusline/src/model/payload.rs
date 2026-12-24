use serde_json::{Value, json};

use super::StatusSnapshot;

/// The JSON a `command` status line reads on stdin. Field names follow Claude Code's status
/// line input where pi has the same data, so existing scripts keep working.
pub fn status_payload(snapshot: &StatusSnapshot) -> Value {
    let cwd = snapshot.cwd.display().to_string();
    let percent = snapshot.context_percent();
    let model = snapshot.model.as_ref().map(|model| {
        json!({ "id": model.id, "display_name": model.name, "provider": model.provider, "reasoning": model.reasoning })
    });
    let thinking = snapshot
        .model
        .as_ref()
        .is_some_and(|model| model.reasoning)
        .then(|| json!({ "enabled": snapshot.thinking != "off", "level": snapshot.thinking }));
    let routed = snapshot
        .routed
        .as_ref()
        .map(|(id, level)| json!({ "id": id, "thinking_level": level }));
    let totals = &snapshot.totals;
    json!({
        "hook_event_name": "Status",
        "session_id": snapshot.session_id,
        "session_name": snapshot.session_name,
        "transcript_path": snapshot.session_file.as_ref().map(|path| path.display().to_string()),
        "cwd": cwd,
        "workspace": { "current_dir": cwd, "project_dir": cwd },
        "git": { "branch": snapshot.branch, "project": snapshot.project },
        "run_state": snapshot.run_state.as_str(),
        "model": model,
        "routed_model": routed,
        "fast_mode": snapshot.fast_mode,
        "thinking": thinking,
        "version": snapshot.version,
        "cost": { "total_cost_usd": totals.cost, "subscription": snapshot.subscription },
        "tokens": {
            "input": totals.input,
            "output": totals.output,
            "cache_read": totals.cache_read,
            "cache_write": totals.cache_write,
            "cache_hit_percentage": snapshot.cache_hit_rate,
        },
        "context_window": {
            "total_input_tokens": snapshot.context.as_ref().and_then(|usage| usage.tokens),
            "total_output_tokens": totals.output,
            "context_window_size": snapshot.context_window,
            "used_percentage": percent,
            "remaining_percentage": percent.map(|percent| (100.0 - percent).max(0.0)),
            "remaining_tokens": snapshot.context_headroom(),
            "auto_compact": snapshot.auto_compact,
        },
    })
}
