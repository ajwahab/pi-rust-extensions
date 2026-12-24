mod common;

use std::time::Duration;

use common::{Host, answer, follow_up_branch, user};
use serde_json::json;

#[tokio::test(start_paused = true)]
async fn successive_runs_get_one_recap_after_five_quiet_minutes() {
    let mut host = Host::start("burst", "rpc", follow_up_branch()).await;
    host.settle().await;
    assert!(host.called("llm.complete").is_empty());
    host.expect_quiet(Duration::from_secs(60)).await;
    host.event("agent_start", json!({ "type": "agent_start" }))
        .await;
    host.branch.push(answer(17, "The review passed too."));
    host.settle().await;
    host.expect_quiet(Duration::from_secs(299)).await;

    let request = host.wait_for("llm.complete").await;
    assert!(
        request["prompt"]
            .as_str()
            .unwrap()
            .contains("The review passed too.")
    );
    host.wait_for("ui.notify").await;
    assert_eq!(host.recaps().len(), 1);
    assert_eq!(host.called("llm.complete").len(), 1);
}

#[tokio::test(start_paused = true)]
async fn long_work_waits_for_the_configured_quiet_period() {
    let branch = vec![user(0, "Check the build"), answer(15, "The build passed.")];
    let mut host = Host::start("long", "rpc", branch).await;
    host._dirs.1.write(
        "ext/recap.json",
        json!({ "writer": "digest", "idleMinutes": 1 }),
    );
    host.settle().await;
    host.expect_quiet(Duration::from_secs(59)).await;
    let notice = host.wait_for("ui.notify").await;
    assert_eq!(notice["message"], "The build passed.");
}

#[tokio::test(start_paused = true)]
async fn a_new_prompt_or_aborted_run_cancels_the_wait() {
    let mut host = Host::start("cancel-wait", "rpc", follow_up_branch()).await;
    host.settle().await;
    host.event(
        "input",
        json!({ "type": "input", "source": "interactive", "text": "new" }),
    )
    .await;
    host.expect_quiet(Duration::from_secs(301)).await;

    host.settle().await;
    host.event(
        "agent_settled",
        json!({ "type": "agent_settled", "aborted": true }),
    )
    .await;
    host.expect_quiet(Duration::from_secs(301)).await;
    assert!(host.recaps().is_empty());
}

#[tokio::test(start_paused = true)]
async fn explicitly_requested_recaps_replace_the_pending_automatic_one() {
    let mut host = Host::start("manual", "rpc", follow_up_branch()).await;
    host.settle().await;
    host.command("recap", "digest").await;
    assert_eq!(host.recaps().len(), 1);
    host.expect_quiet(Duration::from_secs(301)).await;

    host.branch.push(answer(17, "Review passed."));
    host.settle().await;
    host.tool("recap", json!({ "headline": "Review passed." }))
        .await;
    assert_eq!(host.called("ui.notify")[1]["message"], "Review passed.");
    host.expect_quiet(Duration::from_secs(301)).await;
    assert!(host.called("llm.complete").is_empty());
}
