mod common;

use common::{Host, TestDir, answer, follow_up_branch, user};
use serde_json::json;
use std::time::Duration;
use tokio::time::advance;

#[tokio::test]
async fn registers_the_tool_command_renderers_and_events() {
    let host = Host::start("reg", "tui", Vec::new()).await;
    let init = host.init_result();
    let tool = init["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "recap")
        .unwrap();
    assert_eq!(tool["parameters"]["required"], json!(["headline"]));
    assert_eq!(
        (tool["renderCall"].clone(), tool["renderShell"].clone()),
        (json!(true), json!("self"))
    );
    assert!(
        init["commands"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "recap" && c["completions"] == true)
    );
    assert_eq!(init["entryRenderers"], json!(["recap"]));
    for event in ["session_start", "input", "agent_start", "agent_settled"] {
        assert!(
            init["events"].as_array().unwrap().contains(&json!(event)),
            "{event}"
        );
    }
}

#[tokio::test(start_paused = true)]
async fn follow_up_run_gets_a_model_recap_in_the_tui() {
    let mut host = Host::start("tui", "tui", follow_up_branch()).await;
    host.settle().await;
    advance(Duration::from_secs(300)).await;
    let request = host.wait_for("llm.complete").await;
    let prompt = request["prompt"].as_str().unwrap();
    assert!(
        prompt.contains("User: Fix the random logouts") && prompt.contains("CI passed on PR #42."),
        "{prompt}"
    );
    let cwd = host._dirs.0.path().display().to_string();
    assert!(
        prompt.starts_with(&format!("<session>\nProject directory: {cwd}\n</session>")),
        "{prompt}"
    );
    let system = request["systemPrompt"].as_str().unwrap();
    assert!(
        system.contains("Needs you:") && system.contains("overall goal"),
        "{system}"
    );
    assert!(
        request.get("model").is_none(),
        "the session model by default"
    );

    let entry = host.wait_for("session.appendEntry").await;
    assert_eq!(entry["customType"], "recap");
    let recap = &entry["data"];
    assert_eq!(
        (recap["source"].clone(), recap["model"].clone()),
        (json!("model"), json!("mock/m1"))
    );
    assert_eq!(recap["headline"], "The login fix is merged and CI passed.");
    assert_eq!(
        recap["sections"][1],
        json!({ "title": "Needs you", "items": ["Approve the migration"] })
    );
    assert!(
        host.called("ui.notify").is_empty(),
        "the TUI shows the card, not a notice"
    );
    assert!(
        host.called("ui.setWidget").is_empty(),
        "the widget is off by default"
    );

    let lines = host
        .render_entry(host.branch.last().unwrap().clone(), 60)
        .await;
    let text: Vec<String> = lines["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l.as_str().unwrap().to_owned())
        .collect();
    assert!(
        text[0].contains("Recap") && text.iter().any(|l| l.contains("Approve the migration")),
        "{text:#?}"
    );

    host.settle().await;
    advance(Duration::from_secs(300)).await;
    host.wait_for("session.getBranch").await;
    host.expect_quiet(Duration::from_secs(1)).await;
    assert_eq!(
        host.called("llm.complete").len(),
        1,
        "the newest recap is current"
    );
}

#[tokio::test]
async fn immediate_rpc_mode_sends_the_recap_before_the_turn_ends() {
    let mut host = Host::start("rpc", "rpc", follow_up_branch()).await;
    host._dirs
        .1
        .write("ext/recap.json", json!({ "idleMinutes": 0 }));
    host.settle().await;
    // The handler waited, so the recap went out before pi got the `agent_settled` answer.
    assert_eq!(host.recaps().len(), 1);
    let notice = host.called("ui.notify")[0];
    let message = notice["message"].as_str().unwrap();
    assert_eq!(
        message,
        "The login fix is merged and CI passed.\n\n- Needs you: Approve the migration\n- Done: Fixed the token refresh race"
    );
}

#[tokio::test]
async fn short_single_run_gets_no_recap() {
    let branch = vec![user(0, "What is 2 + 2?"), answer(1, "4")];
    let mut host = Host::start("none", "rpc", branch).await;
    host._dirs
        .1
        .write("ext/recap.json", json!({ "idleMinutes": 0 }));
    host.settle().await;
    host.command("recap", "digest").await;
    assert!(host.called("llm.complete").is_empty());
    assert_eq!(host.recaps().len(), 1, "only the digest the user asked for");
    assert_eq!(host.recaps()[0]["source"], "digest");
}

#[tokio::test]
async fn failed_model_recap_falls_back_to_the_digest() {
    let mut host = Host::start("fail", "tui", follow_up_branch()).await;
    host.reply = None;
    host.command("recap", "").await;
    let recaps = host.recaps();
    assert_eq!(recaps[0]["source"], "digest");
    assert_eq!(
        recaps[0]["sections"][1]["items"],
        json!(["[bg completed] CI for PR 42", "CI passed on PR #42."])
    );
}

#[tokio::test]
async fn agent_tool_shows_the_recap_and_ends_the_run() {
    let mut host = Host::start("tool", "rpc", follow_up_branch()).await;
    let args = json!({ "headline": "CI passed; one thing needs you.", "needs_you": ["Approve the migration"] });
    let result = host.tool("recap", args).await;
    assert_eq!(result["terminate"], true);
    let recaps = host.recaps();
    assert_eq!(
        (recaps[0]["source"].clone(), recaps[0]["runs"].clone()),
        (json!("agent"), json!(3))
    );
    assert_eq!(
        host.called("ui.notify")[0]["message"],
        "CI passed; one thing needs you.\n\n- Needs you: Approve the migration"
    );

    let empty = host.tool("recap", json!({ "headline": " " })).await;
    assert_eq!(empty["isError"], true);
}

#[tokio::test]
async fn preview_prioritizes_actions_and_full_reads_the_saved_recap() {
    let mut host = Host::start("full", "rpc", follow_up_branch()).await;
    let args = json!({
        "headline": "Login fixed.",
        "done": ["Login fixed.", "Tests passed", "Tests passed", "Updated docs"],
        "needs_you": ["Approve\nthe migration"],
        "running": ["Staging deploy"]
    });
    host.tool("recap", args).await;
    assert_eq!(
        host.called("ui.notify")[0]["message"],
        "Login fixed.\n\n- Needs you: Approve the migration\n- Running: Staging deploy\n- Done: Tests passed\n\nMore: /recap full"
    );

    host.command("recap", "full").await;
    let full = host.called("ui.notify")[1]["message"].as_str().unwrap();
    assert!(full.contains("Updated docs") && full.contains("by the agent"));
    assert_eq!(host.recaps().len(), 1);
    assert!(host.called("llm.complete").is_empty());

    host.branch.push(user(17, "Another request"));
    host.command("recap", "full").await;
    assert_eq!(host.called("ui.notify")[2]["message"], "No recap yet.");
}

#[tokio::test(start_paused = true)]
async fn a_new_run_cancels_the_recap_being_written() {
    let mut host = Host::start("cancel", "tui", follow_up_branch()).await;
    host.hold_llm = true;
    host.settle().await;
    advance(Duration::from_secs(300)).await;
    host.wait_for("llm.complete").await;
    let held = host.held[0].clone();
    host.event("agent_start", json!({ "type": "agent_start" }))
        .await;
    let cancel = match host.called("$/cancelRequest").first() {
        Some(cancel) => (*cancel).clone(),
        None => host.wait_for("$/cancelRequest").await,
    };
    assert_eq!(cancel["id"], held);
    assert!(host.recaps().is_empty());
}

#[tokio::test(start_paused = true)]
async fn widget_shows_the_recap_and_a_prompt_removes_it() {
    let (work, agent) = (TestDir::new("widget-work"), TestDir::new("widget-agent"));
    agent.write(
        "ext/recap.json",
        json!({ "widget": true, "writer": "digest" }),
    );
    let mut host = Host::start_in("tui", follow_up_branch(), work, agent).await;
    host.settle().await;
    advance(Duration::from_secs(300)).await;
    let widget = host.wait_for("ui.setWidget").await;
    assert_eq!(
        (widget["key"].clone(), widget["placement"].clone()),
        (json!("recap"), json!("aboveEditor"))
    );
    assert!(widget["lines"][0].as_str().unwrap().contains("✻ Recap"));

    host.event(
        "input",
        json!({ "type": "input", "text": "next", "source": "interactive" }),
    )
    .await;
    let cleared = host
        .called("ui.setWidget")
        .last()
        .cloned()
        .cloned()
        .unwrap();
    assert_eq!(cleared["lines"], json!(null));
}

#[tokio::test]
async fn tool_off_leaves_the_active_tools() {
    let (work, agent) = (TestDir::new("off-work"), TestDir::new("off-agent"));
    agent.write("ext/recap.json", json!({ "tool": false }));
    let host = Host::start_in("tui", Vec::new(), work, agent).await;
    let set = host.called("tools.setActive");
    assert_eq!(set[0]["names"], json!(["read", "bash"]));
}

#[tokio::test]
async fn settings_work_through_select_dialogs_outside_the_tui() {
    let mut host = Host::start("settings", "rpc", Vec::new()).await;
    host.selections = vec![
        "After long work: 10 min or more".into(),
        "30 min or more".into(),
        "Quiet period: 5 min".into(),
        "15 min".into(),
        "Automatic recaps: on".into(),
        "Done".into(),
    ];
    host.command("recap", "settings").await;
    let menus = host.called("ui.select");
    let first: Vec<&str> = menus[0]["options"]
        .as_array()
        .unwrap()
        .iter()
        .map(|o| o.as_str().unwrap())
        .collect();
    assert!(
        !first
            .iter()
            .any(|o| o.starts_with("Recap above the editor")),
        "{first:?}"
    );
    assert!(host.called("ui.input").is_empty());
    let saved = std::fs::read_to_string(host._dirs.1.path().join("ext/recap.json")).unwrap();
    let saved: serde_json::Value = serde_json::from_str(&saved).unwrap();
    assert_eq!(
        saved,
        json!({ "afterMinutes": 30, "idleMinutes": 15, "auto": false })
    );
}
