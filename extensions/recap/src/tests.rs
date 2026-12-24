use pi_ext_sdk::Theme;
use pi_ext_sdk::style::{strip, visible_width};
use serde_json::{Value, json};

use crate::config::{self, Config, Writer};
use crate::episode::{Episode, Item, Trigger};
use crate::recap::{DONE, NEEDS_YOU, REPORT, Recap, SINCE, Source, ToolArgs, parse_reply};
use crate::render;

mod context;

fn at(minute: u32) -> String {
    format!(
        "2026-12-22T{:02}:{:02}:00.000Z",
        10 + minute / 60,
        minute % 60
    )
}

fn user(minute: u32, text: &str) -> Value {
    json!({ "type": "message", "timestamp": at(minute),
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] } })
}

fn assistant(minute: u32, text: &str, stop: &str, calls: &[(&str, Value)]) -> Value {
    let mut content = vec![json!({ "type": "text", "text": text })];
    for (name, arguments) in calls {
        content
            .push(json!({ "type": "toolCall", "id": "c", "name": name, "arguments": arguments }));
    }
    json!({ "type": "message", "timestamp": at(minute),
        "message": { "role": "assistant", "content": content, "stopReason": stop } })
}

fn tool_result(minute: u32, name: &str, error: bool) -> Value {
    json!({ "type": "message", "timestamp": at(minute),
        "message": { "role": "toolResult", "toolName": name, "isError": error,
            "content": [{ "type": "text", "text": "exit 1: tests failed" }] } })
}

fn notice(minute: u32, text: &str) -> Value {
    json!({ "type": "custom_message", "timestamp": at(minute), "customType": "background-task-notification",
        "display": true, "content": text })
}

fn recap_entry(minute: u32, headline: &str) -> Value {
    json!({ "type": "custom", "timestamp": at(minute), "customType": "recap",
        "data": { "source": "model", "headline": headline, "createdAt": 0 } })
}

const REPORT_TEXT: &str = "## Summary\n\nThe login fix is in and **all tests pass**. I changed `auth.rs` to refresh the token before it expires, and I added a test for the race that caused the logout. The migration is written but not applied, because it drops a column that the billing service still reads on startup. I opened PR #42 with both changes and started CI in the background; it takes about ten minutes.\n- Fixed the token refresh race\n- Added a regression test";

/// An earlier exchange, then a prompt, an answer, a background result, and a second run.
fn buried_branch() -> Vec<Value> {
    vec![
        user(0, "old question"),
        assistant(1, "old answer", "stop", &[]),
        user(2, "Fix the random logouts"),
        assistant(
            3,
            "",
            "toolUse",
            &[
                ("bash", json!({ "command": "cargo test" })),
                ("edit", json!({ "path": "src/auth.rs" })),
            ],
        ),
        tool_result(4, "bash", true),
        assistant(
            5,
            "",
            "toolUse",
            &[
                ("edit", json!({ "path": "src/auth.rs" })),
                ("write", json!({ "path": "tests/race.rs" })),
            ],
        ),
        tool_result(5, "edit", false),
        assistant(6, REPORT_TEXT, "stop", &[]),
        notice(
            16,
            "<background-task-notification>\n[bg completed] CI for PR 42\nExit code: 0",
        ),
        assistant(17, "CI passed on PR #42.", "stop", &[]),
    ]
}

#[test]
fn episode_starts_at_the_last_user_message() {
    let episode = Episode::from_branch(&buried_branch()).unwrap();
    assert!(
        matches!(&episode.items[0], Item::User { text, .. } if text == "Fix the random logouts")
    );
    assert_eq!(
        (episode.answers, episode.tools, episode.minutes()),
        (2, 4, 15)
    );
    let tools = episode
        .items
        .iter()
        .filter(|i| matches!(i, Item::Tools { .. }))
        .count();
    assert_eq!(
        tools, 2,
        "tool calls in a row share one item: {:?}",
        episode.items
    );
    assert!(Episode::from_branch(&[assistant(0, "hi", "stop", &[])]).is_none());
}

#[test]
fn triggers_after_follow_ups_or_long_work() {
    let config = Config::default();
    let branch = buried_branch();
    let episode = Episode::from_branch(&branch).unwrap();
    assert_eq!(episode.trigger(&config), Some(Trigger::FollowUps));

    let first_run = Episode::from_branch(&branch[..8]).unwrap();
    assert_eq!(
        first_run.trigger(&config),
        None,
        "one short run needs no recap"
    );
    let quick = Config {
        after_minutes: 4,
        ..Config::default()
    };
    assert_eq!(first_run.trigger(&quick), Some(Trigger::Long));
    let off = Config {
        after_follow_ups: false,
        after_minutes: 0,
        ..Config::default()
    };
    assert_eq!(episode.trigger(&off), None);
}

#[test]
fn a_newer_recap_is_current_until_the_agent_acts_again() {
    let config = Config::default();
    let mut branch = buried_branch();
    branch.push(recap_entry(18, "CI passed"));
    assert_eq!(
        Episode::from_branch(&branch).unwrap().trigger(&config),
        None
    );
    branch.push(notice(30, "[bg completed] deploy"));
    assert_eq!(
        Episode::from_branch(&branch).unwrap().trigger(&config),
        Some(Trigger::FollowUps)
    );

    // The agent's own recap: the tool call, the entry it appends, then the tool result.
    branch.push(assistant(
        31,
        "",
        "toolUse",
        &[("recap", json!({ "headline": "Deployed" }))],
    ));
    branch.push(recap_entry(31, "Deployed"));
    branch.push(tool_result(31, "recap", false));
    let episode = Episode::from_branch(&branch).unwrap();
    assert!(episode.recap_current);
    assert_eq!(episode.answers, 3);
}

#[test]
fn a_failed_recap_call_does_not_end_a_run() {
    let branch = vec![
        user(0, "Fix the parser"),
        assistant(1, "", "toolUse", &[("recap", json!({}))]),
        tool_result(1, "recap", true),
        assistant(2, "Done.", "stop", &[]),
    ];
    let episode = Episode::from_branch(&branch).unwrap();
    assert_eq!((episode.answers, episode.recap_current), (1, false));
    assert_eq!(episode.trigger(&Config::default()), None);
}

#[test]
fn transcript_keeps_the_request_and_the_newest_items() {
    let episode = Episode::from_branch(&buried_branch()).unwrap();
    let full = episode.transcript(100_000);
    assert!(full.contains("User: Fix the random logouts"), "{full}");
    assert!(
        full.contains("Agent used tools: bash, edit (changed src/auth.rs)"),
        "{full}"
    );
    assert!(
        full.contains("Tool error from bash: exit 1: tests failed"),
        "{full}"
    );
    assert!(
        full.contains("Message from background-task-notification:"),
        "{full}"
    );
    assert!(!full.contains("old question"));

    let short = episode.transcript(120);
    assert!(
        short.starts_with("[") && short.contains("User: Fix the random logouts"),
        "{short}"
    );
    assert!(short.contains("earlier items left out"), "{short}");
    assert!(short.ends_with("Agent: CI passed on PR #42."), "{short}");
}

#[test]
fn parses_the_model_reply() {
    let reply = "**The login fix is merged and CI passed.**\n\nDone:\n- Fixed the token refresh race\n* Added a test\n\n## Needs you\n1. Approve the migration\n\nStill running: Nightly benchmark\n\nNotes:\n- ignored";
    let (headline, sections) = parse_reply(reply);
    assert_eq!(headline, "The login fix is merged and CI passed.");
    let titles: Vec<&str> = sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Done", "Needs you", "Still running"]);
    assert_eq!(
        sections[0].items,
        ["Fixed the token refresh race", "Added a test"]
    );
    assert_eq!(sections[1].items, ["Approve the migration"]);
    assert_eq!(sections[2].items, ["Nightly benchmark"]);
    assert!(Recap::from_model_text("  \n", None, &Episode::default()).is_none());

    let (headline, _) =
        parse_reply("**Billing export fix ready**\n\nThe export streams invoices.\nTests pass");
    assert_eq!(
        headline,
        "Billing export fix ready. The export streams invoices. Tests pass"
    );
}

#[test]
fn digest_shows_the_buried_report_and_what_came_after() {
    let episode = Episode::from_branch(&buried_branch()).unwrap();
    let recap = Recap::digest(&episode);
    assert_eq!(recap.source, Source::Digest);
    assert_eq!(
        recap.headline,
        "2 updates came after the agent's last full report."
    );
    assert_eq!((recap.runs, recap.minutes), (2, 15));
    assert_eq!(recap.sections[0].title, REPORT);
    assert!(recap.sections[0].plain);
    assert_eq!(recap.sections[0].items[0], "Summary");
    assert!(
        recap.sections[0].items[1].contains("all tests pass")
            && !recap.sections[0].items[1].contains("**")
    );
    assert_eq!(recap.sections[0].items[2], "• Fixed the token refresh race");
    assert_eq!(recap.sections[1].title, SINCE);
    assert_eq!(
        recap.sections[1].items,
        ["[bg completed] CI for PR 42", "CI passed on PR #42."]
    );
}

fn sample() -> Recap {
    let args = ToolArgs {
        headline: "The login fix is merged and CI passed; one thing needs you.".into(),
        done: vec![
            "Fixed the token refresh race in auth.rs".into(),
            "- CI passed on PR #42".into(),
        ],
        needs_you: vec!["Approve the migration before the deploy".into()],
        running: Vec::new(),
    };
    Recap::from_tool(args, &Episode::from_branch(&buried_branch()).unwrap())
}

#[test]
fn tool_recap_counts_its_own_run() {
    let recap = sample();
    assert_eq!(
        (recap.source, recap.runs, recap.minutes),
        (Source::Agent, 3, 15)
    );
    let titles: Vec<&str> = recap.sections.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, [DONE, NEEDS_YOU], "empty sections are dropped");
    assert_eq!(recap.sections[0].items[1], "CI passed on PR #42");
}

#[test]
fn card_fits_the_terminal_and_expands_to_the_full_report() {
    let theme = Theme::default();
    for width in [24, 60, 140] {
        let lines = render::card(&sample(), width, &theme, false, "ctrl+o");
        let expected = width.min(100);
        assert!(lines.len() <= 11);
        for line in &lines {
            assert_eq!(visible_width(line), expected, "{width}: {line:?}");
        }
        assert!(strip(&lines[0]).starts_with("╭─ Recap ─"), "{}", lines[0]);
    }
    let digest = Recap::digest(&Episode::from_branch(&buried_branch()).unwrap());
    let collapsed: Vec<String> = render::card(&digest, 50, &theme, false, "ctrl+o")
        .iter()
        .map(|l| strip(l))
        .collect();
    assert!(collapsed[0].contains("ctrl+o to expand"), "{collapsed:#?}");
    assert!(collapsed[1].contains("CI passed on PR #42."));
    assert!(!collapsed.join("\n").contains("regression test"));
    let expanded = render::card(&digest, 50, &theme, true, "ctrl+o");
    assert!(expanded.len() > collapsed.len());
    assert!(expanded.join("\n").contains("Added a regression test"));
    assert_eq!(
        render::card(&sample(), 12, &theme, false, "ctrl+o").len(),
        1
    );
}

#[test]
fn widget_puts_what_needs_the_user_first() {
    let lines = render::widget(&sample(), Some(200), &Theme::default(), 3);
    let lines: Vec<String> = lines.iter().map(|l| strip(l)).collect();
    assert_eq!(lines[0], format!("✻ Recap {}", sample().headline));
    assert_eq!(lines[1], "  ! Approve the migration before the deploy");
    assert_eq!(lines[2], "  ✓ Fixed the token refresh race in auth.rs");
    assert_eq!(lines.len(), 3);
}

#[test]
fn widget_wraps_a_goal_first_headline_before_the_items() {
    let headline = "Adding CSV export to the reports page, including archived reports as you confirmed. The export streams rows from the reports query and its tests pass.";
    let args = ToolArgs {
        headline: headline.into(),
        done: vec!["Added the archived reports filter".into()],
        needs_you: vec!["Review the export columns".into()],
        running: Vec::new(),
    };
    let recap = Recap::from_tool(args, &Episode::default());
    let widget = |width, lines| -> Vec<String> {
        let rows = render::widget(&recap, Some(width), &Theme::default(), lines);
        assert!(
            rows.iter().all(|row| visible_width(row) <= width),
            "{rows:#?}"
        );
        rows.iter().map(|row| strip(row)).collect()
    };

    let rows = widget(100, 3);
    assert_eq!(rows.len(), 3, "{rows:#?}");
    assert!(
        rows[0].starts_with("✻ Recap Adding CSV export"),
        "{rows:#?}"
    );
    assert!(rows[1].starts_with("        ") && rows[1].ends_with("its tests pass."));
    assert_eq!(rows[2], "  ! Review the export columns");

    let rows = widget(60, 3);
    assert!(rows[1].ends_with('…') && rows[2].contains("Review the export"));
    let rows = widget(100, 5);
    assert_eq!(rows.len(), 4, "both items fit: {rows:#?}");
    let rows = widget(100, 1);
    assert_eq!(rows.len(), 1);
    assert!(rows[0].ends_with('…'), "{rows:#?}");
}

#[test]
fn message_reads_as_plain_text_and_as_markdown() {
    let text = render::message(&sample());
    assert_eq!(
        text,
        "The login fix is merged and CI passed; one thing needs you.\n\n\
         - Needs you: Approve the migration before the deploy\n\
         - Done: Fixed the token refresh race in auth.rs\n\
         - Done: CI passed on PR #42"
    );
    let text = render::full_message(&sample());
    assert_eq!(
        text.split_once(" · ").map(|(head, _)| head),
        Some("Recap"),
        "{text}"
    );
    assert!(text.contains("3 runs · 15 min · by the agent"), "{text}");
    assert!(
        text.contains("\n\nNeeds you\n- Approve the migration before the deploy"),
        "{text}"
    );
    assert!(!text.contains('*') && !text.contains('`'), "{text}");

    let digest = Recap::digest(&Episode::from_branch(&buried_branch()).unwrap());
    let preview = render::message(&digest);
    assert!(preview.starts_with("CI passed on PR #42.\n\n- Last report: The login fix is in"));
    assert!(!preview.contains("[bg completed]"));
    assert!(preview.ends_with("More: /recap full"));
    let text = render::full_message(&digest);
    let report = text.split("Last report\n").nth(1).unwrap();
    assert!(
        report.starts_with("\nSummary\n\nThe login fix is in"),
        "{report}"
    );
    assert!(
        report.contains("\n\n- Fixed the token refresh race\n- Added a regression test\n\nSince then\n- [bg completed] CI for PR 42"),
        "{report}"
    );
}

#[test]
fn preview_stops_at_a_sentence_before_cutting_a_word() {
    let first = "Shipping background sync for the mobile app: every check on the branch passed and the release notes are drafted.";
    let reply = format!(
        "{first} It ships as 0.12.0 once the review finishes, then the store build goes to testers on the beta channel overnight with crash reporting on."
    );
    assert!(visible_width(&reply) > 240);
    let recap = Recap::from_model_text(&reply, None, &Episode::default()).unwrap();
    assert_eq!(
        render::message(&recap),
        format!("{first}\n\nMore: /recap full")
    );
    assert!(render::full_message(&recap).contains(&reply));
}

#[test]
fn long_model_replies_stay_short_even_on_narrow_screens() {
    let long = "🧪 新しいテスト ".repeat(20);
    let reply = format!("{long}\nDone: Passed {long}\nNeeds you: {long}\nRunning: {long}");
    let recap = Recap::from_model_text(&reply, None, &Episode::default()).unwrap();
    let message = render::message(&recap);
    assert_eq!(message.matches('…').count(), 4);
    let (headline, items) = message.split_once("\n\n").unwrap();
    assert!(visible_width(headline) <= 240, "{headline}");
    assert!(items.lines().all(|line| visible_width(line) <= 93));
    assert!(message.ends_with("More: /recap full"));

    let lines = render::card(&recap, 36, &Theme::default(), false, "alt+o");
    assert!(lines[0].contains("alt+o"));
    assert!(lines.len() <= 11);
    assert!(lines.iter().all(|line| visible_width(line) == 36));
    assert!(strip(&lines[3]).contains('…'), "{}", strip(&lines[3]));
    assert!(strip(&lines[4]).contains("Needs you:"));
    assert!(render::full_message(&recap).contains(long.trim()));
}

#[test]
fn wrap_breaks_at_spaces_and_splits_long_words() {
    assert_eq!(render::wrap("one two three", 7), ["one two", "three"]);
    assert_eq!(render::wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
    assert!(render::wrap("", 4).is_empty());
}

struct Dirs(std::path::PathBuf);

impl Drop for Dirs {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn project_config_wins_and_model_keys_need_trust() {
    let root = std::env::temp_dir().join(format!("pi-recap-config-{}", std::process::id()));
    let _cleanup = Dirs(root.clone());
    let (agent, work) = (root.join("agent"), root.join("work"));
    std::fs::create_dir_all(work.join(".pi/ext")).unwrap();
    config::save_global(&agent, "widget", json!(true)).unwrap();
    config::save_global(&agent, "writer", json!("digest")).unwrap();
    config::save_global(&agent, "afterMinutes", json!(5)).unwrap();
    let project = json!({ "afterMinutes": 20, "model": "openai/gpt-5-mini", "widgetLines": 99 });
    std::fs::write(work.join(".pi/ext/recap.json"), project.to_string()).unwrap();

    let trusted = config::load(&agent, &work, true);
    assert!(trusted.config.widget && trusted.config.writer == Writer::Digest);
    assert_eq!(trusted.config.after_minutes, 20);
    assert_eq!(trusted.config.model.as_deref(), Some("openai/gpt-5-mini"));
    assert_eq!(trusted.config.widget_lines, 10);

    let untrusted = config::load(&agent, &work, false);
    assert_eq!(untrusted.ignored, ["model"]);
    assert_eq!(untrusted.config.model, None);

    config::save_global(&agent, "widget", Value::Null).unwrap();
    let saved: Value =
        serde_json::from_str(&std::fs::read_to_string(config::global_path(&agent)).unwrap())
            .unwrap();
    assert_eq!(saved, json!({ "writer": "digest", "afterMinutes": 5 }));
}
