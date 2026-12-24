//! The context a model recap gets beyond the work since the last user message.

use std::path::Path;

use serde_json::json;

use super::{assistant, tool_result, user};
use crate::config::Config;
use crate::episode::{Episode, Item};
use crate::recap::build_prompt;

const QUESTION: &str = "Should the export include archived reports too?";

/// A request, an answer that ends in a question, a one-word reply, and the work after it.
fn reply_branch() -> Vec<serde_json::Value> {
    let plan = format!(
        "{}\n\n{QUESTION}",
        "I read the report queries. ".repeat(120)
    );
    vec![
        user(0, "Add CSV export to the reports page"),
        assistant(2, &plan, "stop", &[]),
        user(30, "yes"),
        assistant(
            31,
            "",
            "toolUse",
            &[("edit", json!({ "path": "src/export.rs" }))],
        ),
        tool_result(32, "edit", false),
        assistant(
            33,
            "CSV export works for active and archived reports.",
            "stop",
            &[],
        ),
    ]
}

#[test]
fn earlier_conversation_gives_the_goal_of_a_short_reply() {
    let episode = Episode::from_branch(&reply_branch()).unwrap();
    assert!(matches!(&episode.items[0], Item::User { text, .. } if text == "yes"));
    assert_eq!(episode.earlier.len(), 2, "{:?}", episode.earlier);

    let earlier = episode.earlier_transcript(6_000);
    assert!(
        earlier.contains("User: Add CSV export to the reports page"),
        "{earlier}"
    );
    assert!(
        earlier.contains(QUESTION),
        "the end of a long answer: {earlier}"
    );
    assert!(earlier.contains("characters left out"), "{earlier}");

    let prompt = build_prompt(
        &episode,
        &Config::default(),
        Path::new("/work/reports"),
        Some("CSV export"),
    );
    assert!(
        prompt.starts_with(
            "<session>\nProject directory: /work/reports\nSession name: CSV export\n</session>"
        ),
        "{prompt}"
    );
    let (before, after) = prompt.split_once("<transcript>").unwrap();
    assert!(before.contains("<earlier_conversation>\n[") && before.contains("Add CSV export"));
    assert!(after.contains("User: yes") && after.contains("archived reports."));
    assert!(prompt.ends_with("Write the recap."));
}

#[test]
fn first_request_has_no_earlier_conversation() {
    let branch = vec![
        user(0, "Fix the parser"),
        assistant(1, "Fixed.", "stop", &[]),
    ];
    let episode = Episode::from_branch(&branch).unwrap();
    assert!(episode.earlier.is_empty());
    let prompt = build_prompt(&episode, &Config::default(), Path::new("/w"), None);
    assert!(!prompt.contains("<earlier_conversation>"));
    assert!(!prompt.contains("Session name"));
}

#[test]
fn earlier_conversation_starts_at_the_latest_compaction() {
    let mut kept = user(20, "Keep the old CSV columns");
    kept["id"] = json!("kept");
    let branch = vec![
        user(0, "Old goal that the summary covers"),
        assistant(1, "Old answer", "stop", &[]),
        kept,
        assistant(21, "Kept them.", "stop", &[]),
        json!({ "type": "compaction", "id": "c", "summary": "Goal: CSV export for reports.",
            "firstKeptEntryId": "kept" }),
        json!({ "type": "custom", "customType": "recap",
            "data": { "source": "model", "headline": "CSV export half done", "createdAt": 0 } }),
        user(40, "continue"),
        assistant(41, "Finished the export.", "stop", &[]),
    ];
    let episode = Episode::from_branch(&branch).unwrap();
    let earlier = episode.earlier_transcript(6_000);
    let lines: Vec<&str> = earlier.lines().collect();
    assert_eq!(
        lines[0],
        "Summary of earlier work: Goal: CSV export for reports."
    );
    assert!(
        lines[1].ends_with("User: Keep the old CSV columns"),
        "{earlier}"
    );
    assert!(lines[2].ends_with("Agent: Kept them."), "{earlier}");
    assert_eq!(lines[3], "Recap shown to the user: CSV export half done");
    assert!(!earlier.contains("Old goal"), "{earlier}");
}

#[test]
fn earlier_conversation_keeps_the_first_request_within_its_budget() {
    let mut branch = vec![user(0, "Port the importer to Rust")];
    for minute in 1..40 {
        branch.push(user(minute, &format!("step {minute} {}", "x".repeat(200))));
    }
    branch.push(user(50, "go on"));
    let episode = Episode::from_branch(&branch).unwrap();
    let earlier = episode.earlier_transcript(2_000);
    assert!(
        earlier
            .lines()
            .next()
            .unwrap()
            .ends_with("User: Port the importer to Rust")
    );
    assert!(earlier.contains("earlier items left out"), "{earlier}");
    assert!(earlier.contains("step 39"), "{earlier}");
    assert!(earlier.chars().count() < 2_500);
}
