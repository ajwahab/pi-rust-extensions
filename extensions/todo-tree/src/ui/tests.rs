use pi_ext_sdk::style::{strip, visible_width};
use pi_ext_todo::model::{Comment, Task};

use super::*;
use crate::Notify;

fn board() -> TodoState {
    let mut done = Task::new(2, "Index documents");
    done.parent_id = Some(1);
    done.status = TaskStatus::Completed;
    let mut active = Task::new(3, "Rank results");
    active.parent_id = Some(1);
    active.status = TaskStatus::InProgress;
    active.owner = Some("Ada".into());
    active.comments.push(Comment {
        id: 1,
        author: "user".into(),
        text: "Include 日本語 in the test corpus.".into(),
        at: 0,
    });
    let mut state = TodoState {
        tasks: vec![
            Task::new(1, "Build search"),
            done,
            active,
            Task::new(4, "Record demo"),
        ],
        next_id: 5,
        ..TodoState::default()
    };
    tree::roll_up(&mut state).unwrap();
    state
}

#[test]
fn widget_counts_leaves_and_keeps_active_work_in_view() {
    let state = board();
    let mut config = Config {
        max_lines: 3,
        ..Config::default()
    };
    let lines = widget(&state, &config, 64);
    assert_eq!(lines.len(), 3);
    assert_eq!(strip(&lines[0]), "Todo tree  1/3 done  +2 more");
    assert!(strip(&lines[1]).ends_with("1/2"));
    assert!(strip(&lines[2]).contains("◐ #3 Rank results"));
    assert!(strip(&lines[2]).ends_with("@Ada 1 note"));
    config.collapsed = true;
    let lines = widget(&state, &config, 64);
    assert_eq!(lines.len(), 1);
    assert!(strip(&lines[0]).contains("Rank results"));
    assert!(widget(&TodoState::default(), &config, 64).is_empty());
    config.widget = false;
    assert!(widget(&state, &config, 64).is_empty());
}

#[test]
fn navigating_and_folding_never_edits_parent_status() {
    let state = board();
    let config = Config::default();
    let mut view = View::default();
    view.render(&state, &config, 80, 24);
    assert!(matches!(
        view.key(&Key::Enter, &state, &config),
        Action::None
    ));
    let folded = strip(&view.render(&state, &config, 80, 24).join("\n"));
    assert!(folded.contains("▸ ◐ #1 Build search"));
    assert!(!folded.contains("Rank results"));
    view.key(&Key::Down, &state, &config);
    assert_eq!(view.selected, Some(4));
    for key in [Key::Up, Key::Right, Key::Right] {
        view.key(&key, &state, &config);
    }
    let Action::Apply(args) = view.key(&Key::Char(' '), &state, &config) else {
        panic!()
    };
    assert_eq!(args, json!({"action":"update", "id":2, "status":"pending"}));
    view.key(&Key::Left, &state, &config);
    assert_eq!(view.selected, Some(1));
}

#[test]
fn edits_target_the_selected_id_without_an_author() {
    let state = board();
    let config = Config::default();
    let mut view = View {
        selected: Some(3),
        ..Default::default()
    };
    let mut input = |key| match view.key(&Key::Char(key), &state, &config) {
        Action::Input(edit) => edit,
        _ => panic!(),
    };
    assert_eq!(
        input('c').submit("one"),
        Some(json!({"action":"create", "parentId":3, "subject":"one"}))
    );
    assert_eq!(
        input('n').submit(" hello "),
        Some(json!({"action":"comment", "id":3, "text":"hello"}))
    );
    assert_eq!(input('e').submit("   "), None);
    assert_eq!(
        input('o').submit(""),
        Some(json!({"action":"update", "id":3, "owner":""}))
    );
}

#[test]
fn compact_views_sanitize_and_scroll_through_full_notes() {
    let mut state = board();
    let task = &mut state.tasks[2];
    task.subject = "検索\x1b[31m\nresults".into();
    task.owner = Some("\x1b[31mAda".into());
    task.comments[0].author = "\x1b[31muser".into();
    task.comments[0].text = format!("{}\x1b[31mend", "日本語 ".repeat(60));
    let config = Config::default();
    let mut view = View {
        selected: Some(3),
        ..Default::default()
    };
    for (width, height) in [(0, 4), (32, 12), (60, 20), (120, 32)] {
        let panel = view.render(&state, &config, width, height);
        assert!(panel.len() <= height - 3);
        for line in panel.into_iter().chain(widget(&state, &config, width)) {
            assert!(visible_width(&line) <= width);
            assert!(!line.contains(['\n', '\r']) && !line.contains("\x1b[31m"));
        }
    }
    view.key(&Key::Char('v'), &state, &config);
    let top = view.render(&state, &config, 32, 16).join("\n");
    assert!(strip(&top).contains("user"));
    assert!(!top.contains("\x1b[31m"));
    view.key(&Key::End, &state, &config);
    assert!(strip(&view.render(&state, &config, 32, 16).join("\n")).contains("end"));
}

#[test]
fn settings_adjust_in_both_directions_and_honor_limits() {
    use settings::Setting::*;
    let config = Config {
        max_lines: 3,
        stale_percent: 100,
        notify: Notify::NextTurn,
        ..Default::default()
    };
    assert_eq!(Lines.adjust(config.clone(), true).max_lines, 3);
    assert_eq!(Stale.adjust(config.clone(), false).stale_percent, 100);
    let next = Notifications.adjust(config.clone(), false);
    assert_eq!(next.notify, Notify::NextItem);
    assert_eq!(Notifications.adjust(next, true), config);
    let guided = Guide.adjust(config.clone(), false);
    assert!(guided.guide);
    assert_eq!(Guide.adjust(guided, true), config);
    let mut view = View::default();
    view.key(&Key::Char('s'), &board(), &config);
    let Action::Save(changed) = view.key(&Key::Enter, &board(), &config) else {
        panic!()
    };
    assert_eq!(changed.widget, !config.widget);
    assert!(matches!(
        view.key(&Key::Escape, &board(), &config),
        Action::None
    ));
    assert!(matches!(
        view.key(&Key::Escape, &board(), &config),
        Action::Close
    ));
}
