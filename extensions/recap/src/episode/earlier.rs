//! The conversation before the episode. It gives the recap model the goal of the session when
//! the last user message is only a reply such as "yes, go ahead".

use serde_json::Value;

use super::{ENTRY, Item, content_text, timestamp_ms};

/// The items of `before` (the branch up to the episode) from the latest compaction on: its
/// summary, then the user's messages, the agent's answers, branch summaries, and recaps.
pub(super) fn items(before: &[Value]) -> Vec<Item> {
    let compaction = before.iter().rposition(|e| e["type"] == "compaction");
    let mut items = Vec::new();
    let from = match compaction {
        Some(index) => {
            push_summary(&mut items, &before[index]);
            kept_start(before, index)
        }
        None => 0,
    };
    for entry in &before[from..] {
        let at = timestamp_ms(entry);
        match entry["type"].as_str() {
            Some("message") => push_message(&mut items, &entry["message"], at),
            Some("branch_summary") => push_summary(&mut items, entry),
            Some("custom") if entry["customType"] == ENTRY => {
                let headline = entry["data"]["headline"].as_str().unwrap_or_default();
                items.push(Item::Recap {
                    at,
                    headline: headline.to_owned(),
                });
            }
            _ => {}
        }
    }
    items
}

/// The first entry the compaction at `index` kept, or the entry after it.
fn kept_start(before: &[Value], index: usize) -> usize {
    let kept = before[index]["firstKeptEntryId"]
        .as_str()
        .unwrap_or_default();
    let position = before[..index]
        .iter()
        .position(|e| !kept.is_empty() && e["id"] == kept);
    position.unwrap_or(index + 1)
}

fn push_summary(items: &mut Vec<Item>, entry: &Value) {
    let text = entry["summary"].as_str().unwrap_or_default().trim();
    if !text.is_empty() {
        items.push(Item::Summary {
            at: timestamp_ms(entry),
            text: text.to_owned(),
        });
    }
}

fn push_message(items: &mut Vec<Item>, message: &Value, at: Option<i64>) {
    let text = content_text(&message["content"]);
    if text.is_empty() {
        return;
    }
    match message["role"].as_str() {
        Some("user") => items.push(Item::User { at, text }),
        Some("assistant") if matches!(message["stopReason"].as_str(), Some("stop" | "length")) => {
            items.push(Item::Agent {
                at,
                text,
                answer: true,
            });
        }
        _ => {}
    }
}
