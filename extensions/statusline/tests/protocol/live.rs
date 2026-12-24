use super::*;

#[tokio::test]
async fn footer_data_changes_render_the_new_run_state() {
    let dirs = Dirs::new("settle");
    let config = json!({"chip": "plain", "icons": "none", "segments": ["runState"]});
    dirs.write(&dirs.agent().join("ext/statusline.json"), config);
    let mut host = TestHost::start(extension(PathBuf::from("/nonexistent-home")));
    let init = host
        .initialize_in(dirs.cwd().to_str().unwrap(), dirs.agent().to_str().unwrap())
        .await;
    assert!(
        init["events"]
            .as_array()
            .unwrap()
            .contains(&json!("footer_changed")),
        "{init}"
    );
    let event = json!({ "name": "session_start", "event": { "type": "session_start" }, "ctx": ctx(&dirs.cwd(), false) });
    host.request(1, "event", event).await;
    let mut seen = Seen::default();
    pump(&mut host, &mut seen, 1, |seen| {
        seen.responded && !seen.footers.is_empty()
    })
    .await;
    assert!(
        strip(&seen.footers.last().unwrap()[0]).contains("working"),
        "{seen:?}"
    );

    let footer = json!({ "gitBranch": "main", "runState": "done" });
    host.notify("footer.changed", json!({ "footer": footer }))
        .await;
    let count = seen.footers.len();
    pump(&mut host, &mut seen, 1, |seen| seen.footers.len() > count).await;
    let line = strip(&seen.footers.last().unwrap()[0]);
    assert!(
        !line.contains("working") && line.contains("done"),
        "{line:?}"
    );
    host.finish().await.unwrap();
}

#[tokio::test]
async fn thinking_and_session_name_change_before_the_next_turn() {
    let dirs = Dirs::new("live");
    dirs.write(
        &dirs.agent().join("ext/statusline.json"),
        json!({"segments": ["modelWithReasoning", "session"]}),
    );
    let mut host = TestHost::start(extension(PathBuf::from("/nonexistent-home")));
    let init = host
        .initialize_in(dirs.cwd().to_str().unwrap(), dirs.agent().to_str().unwrap())
        .await;
    let mut ctx = ctx(&dirs.cwd(), false);
    let mut seen = Seen::default();
    for (id, name, level, title, expected) in [
        (1, "session_start", "high", "", "gpt-5 high"),
        (
            2,
            "thinking_level_select",
            "persistent",
            "",
            "gpt-5 persistent",
        ),
        (
            3,
            "session_info_changed",
            "persistent",
            "Review",
            "gpt-5 persistent • Review",
        ),
    ] {
        let declared = init["events"].as_array().unwrap().contains(&json!(name));
        assert!(
            declared || host.subscribed.iter().any(|e| e == name),
            "{name}"
        );
        ctx["thinkingLevel"] = json!(level);
        ctx["sessionName"] = json!(title);
        seen.responded = false;
        host.request(
            id,
            "event",
            json!({"name":name,"event":{"type":name},"ctx":ctx}),
        )
        .await;
        pump(&mut host, &mut seen, id, |s| s.responded).await;
        assert_eq!(strip(&seen.footers.last().unwrap()[0]), expected);
    }
    host.finish().await.unwrap();
}

#[tokio::test]
async fn footer_notifications_update_speed_and_context_without_a_turn() {
    let dirs = Dirs::new("speed");
    dirs.write(
        &dirs.agent().join("ext/statusline.json"),
        json!({"segments":["modelWithReasoning","contextUsed"]}),
    );
    let mut host = TestHost::start(extension(PathBuf::from("/nonexistent-home")));
    host.initialize_in(dirs.cwd().to_str().unwrap(), dirs.agent().to_str().unwrap())
        .await;
    let mut ctx = ctx(&dirs.cwd(), false);
    ctx["contextUsage"] = json!({"percent":10.0});
    host.request(
        1,
        "event",
        json!({"name":"session_start","event":{"type":"session_start"},"ctx":ctx}),
    )
    .await;
    let mut seen = Seen::default();
    pump(&mut host, &mut seen, 1, |s| {
        s.responded && !s.footers.is_empty()
    })
    .await;
    assert_eq!(
        strip(&seen.footers.last().unwrap()[0]),
        "gpt-5 high • 10% used"
    );
    for (active, expected) in [
        (true, "gpt-5 high • ⚡ FAST • 20% used"),
        (false, "gpt-5 high • 20% used"),
    ] {
        let count = seen.footers.len();
        host.notify("footer.changed",json!({"footer":{"sessionStats":{
            "fastMode":active,"fastModeAvailable":true,"contextPercent":20.0,"contextTokens":80000
        }}})).await;
        pump(&mut host, &mut seen, 1, |s| s.footers.len() > count).await;
        assert_eq!(strip(&seen.footers.last().unwrap()[0]), expected);
    }
    host.finish().await.unwrap();
}

#[tokio::test]
async fn usage_redraws_when_the_reply_arrives_without_a_turn() {
    let dirs = Dirs::new("usage");
    dirs.write(
        &dirs.agent().join("ext/statusline.json"),
        json!({"segments":["model","usageReset"]}),
    );
    let mut host = TestHost::start(extension(PathBuf::from("/nonexistent-home")));
    host.initialize_in(dirs.cwd().to_str().unwrap(), dirs.agent().to_str().unwrap())
        .await;
    let mut ctx = ctx(&dirs.cwd(), false);
    ctx["model"]["provider"] = json!("openai-codex");
    host.request(
        1,
        "event",
        json!({"name":"session_start","event":{"type":"session_start"},"ctx":ctx}),
    )
    .await;
    let mut seen = Seen::default();
    pump(&mut host, &mut seen, 1, |s| {
        s.footers
            .iter()
            .flatten()
            .any(|line| line.contains("wk 36%"))
    })
    .await;
    assert_eq!(strip(&seen.footers[0][0]), "gpt-5");
    host.finish().await.unwrap();
}

#[test]
fn command_payload_distinguishes_missing_host_data_from_disabled_fast_mode() {
    use pi_ext_statusline::model::{Extras, StatusSnapshot, status_payload};
    let mut snapshot: pi_ext_sdk::Snapshot =
        serde_json::from_value(ctx(Path::new("/work"), false)).unwrap();
    let payload = |ctx: &pi_ext_sdk::Snapshot| {
        status_payload(&StatusSnapshot::from_ctx(ctx, &Extras::default()))
    };
    assert!(payload(&snapshot)["fast_mode"].is_null());
    snapshot.footer = Some(json!({"sessionStats": {
        "fastModeAvailable": true, "fastMode": false, "subscription": true,
        "routedModel": {"id":"physical", "thinkingLevel":"low"},
        "cacheHitRate": 87.5, "autoCompact": true
    }}));
    let data = payload(&snapshot);
    assert_eq!(data["fast_mode"], json!({"active":false,"available":true}));
    assert_eq!(data["cost"]["subscription"], true);
    assert_eq!(
        data["routed_model"],
        json!({"id":"physical","thinking_level":"low"})
    );
    assert_eq!(data["tokens"]["cache_hit_percentage"], 87.5);
    assert_eq!(data["context_window"]["auto_compact"], true);
}
