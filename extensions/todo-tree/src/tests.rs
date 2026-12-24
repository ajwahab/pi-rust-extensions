use pi_ext_e2e::TempDir;
use pi_ext_sdk::test_util::TestHost;
use pi_ext_todo::model::{TaskStatus, TodoState};
use serde_json::{Value, json};

use crate::board::{Board, Scope};
use crate::delegate::assignments;
use crate::{Config, Notify, disk, extension, tree};

fn board() -> Board {
    let mut board = Board::new(TodoState::default());
    board
        .apply(
            &Scope::default(),
            &json!({"action":"create","tasks":[
                {"subject":"Separate"},{"subject":"Parent"},{"subject":"Child","parentId":2},
                {"subject":"Grandchild","parentId":3},{"subject":"Sibling","parentId":2}
            ]}),
            "agent",
        )
        .unwrap();
    board
}

fn scope(board: &Board, roots: &[u64]) -> Scope {
    Scope {
        run: Some(format!("run-{}", roots.len())),
        roots: roots.to_vec(),
        epoch: board.epoch.clone(),
    }
}

#[test]
fn projection_is_enforced_on_reads_writes_and_descendant_launches() {
    let mut board = board();
    let child = scope(&board, &[2]);
    let grandchild = scope(&board, &[2, 3]);
    let delegate = |ids: &[Option<u64>]| assignments(&child, "parent", "todo_tree", &board, ids);
    let assigned = delegate(&[Some(3)]).unwrap().pop().unwrap().unwrap();
    assert_eq!(assigned.env[1].1, "2,3");
    for id in [None, Some(1), Some(2), Some(99)] {
        assert!(delegate(&[Some(3), id]).is_err());
    }
    let view = grandchild.view(&board).unwrap();
    assert_eq!(view.tasks.len(), 2);
    assert_eq!(view.task(3).unwrap().parent_id, None);
    let before = serde_json::to_value(&board).unwrap();
    for args in [
        json!({"action":"get","id":5}),
        json!({"action":"comment","id":1,"text":"no"}),
        json!({"action":"create","tasks":[{"subject":"good"},{"subject":"no","parentId":1}]}),
        json!({"action":"create","tasks":[{"subject":"no","blockedBy":[1]}]}),
        json!({"action":"update","id":3,"parentId":4}),
        json!({"action":"update","id":4,"parentId":0}),
        json!({"action":"update","id":4,"addBlockedBy":[5]}),
        json!({"action":"update","id":4,"phase":1}),
        json!({"action":"delete","id":3}),
        json!({"action":"move","id":4,"position":1}),
        json!({"action":"clear"}),
    ] {
        assert!(board.apply(&grandchild, &args, "test").is_err(), "{args}");
    }
    assert_eq!(serde_json::to_value(&board).unwrap(), before);
    board
        .apply(
            &grandchild,
            &json!({"action":"create","subject":"New"}),
            "test",
        )
        .unwrap();
    assert_eq!(board.state.task(6).unwrap().parent_id, Some(3));
    board
        .apply(
            &Scope::default(),
            &json!({"action":"update","id":3,"parentId":1}),
            "agent",
        )
        .unwrap();
    assert!(grandchild.view(&board).is_err());
    board
        .apply(&Scope::default(), &json!({"action":"clear"}), "agent")
        .unwrap();
    assert!(child.view(&board).is_err());
}

#[test]
fn depth_cycles_and_parent_status_are_checked_before_commit() {
    let mut board = board();
    let root = Scope::default();
    board
        .apply(
            &root,
            &json!({"action":"create","parentId":4,"subject":"Level four"}),
            "agent",
        )
        .unwrap();
    for args in [
        json!({"action":"create","parentId":6,"subject":"Too deep"}),
        json!({"action":"update","id":2,"parentId":4}),
        json!({"action":"update","id":6,"addBlockedBy":[2]}),
        json!({"action":"update","id":2,"addBlockedBy":[6]}),
        json!({"action":"update","id":2,"status":"completed"}),
        json!({"action":"delete","id":3}),
    ] {
        assert!(board.apply(&root, &args, "agent").is_err(), "{args}");
    }
    assert_eq!(board.state.next_id, 7);
    for id in [5, 6] {
        board
            .apply(
                &root,
                &json!({"action":"update","id":id,"status":"completed"}),
                "agent",
            )
            .unwrap();
    }
    assert_eq!(board.state.task(2).unwrap().status, TaskStatus::Completed);
    assert_eq!(tree::counts(&board.state), (2, 3));
    board
        .apply(
            &root,
            &json!({"action":"update","id":6,"status":"pending"}),
            "user",
        )
        .unwrap();
    assert_eq!(board.state.task(2).unwrap().status, TaskStatus::InProgress);
    board
        .apply(
            &root,
            &json!({"action":"update","id":2,"addBlockedBy":[1]}),
            "agent",
        )
        .unwrap();
    assert!(tree::next(&board.state, Some(2)).is_none());
    assert_eq!(tree::next(&board.state, None).unwrap().id, 1);
    assert!(
        board
            .apply(
                &root,
                &json!({"action":"update","id":1,"addBlockedBy":[5]}),
                "agent"
            )
            .is_err()
    );
}

#[test]
fn phase_goals_are_listed_only_on_the_parent_board() {
    let mut board = board();
    board
        .apply(
            &Scope::default(),
            &json!({"action":"add_phase","title":"Release","goal":"Publish artifacts"}),
            "agent",
        )
        .unwrap();
    let list = json!({"action":"list"});
    let message = board
        .apply(&Scope::default(), &list, "agent")
        .unwrap()
        .message;
    assert!(message.contains("Release") && message.contains("Publish artifacts"));
    let child = scope(&board, &[2]);
    let message = board.apply(&child, &list, "child").unwrap().message;
    assert!(!message.contains("Release") && !message.contains("Publish artifacts"));
}

#[test]
fn concurrent_paseo_edits_do_not_lose_notes_or_reuse_a_cleared_id() {
    let tmp = TempDir::new().unwrap();
    let path = disk::board_path(tmp.path(), "session").unwrap();
    let board = board();
    disk::save(&path, &board).unwrap();
    std::thread::scope(|s| {
        for i in 0..12 {
            let epoch = &board.epoch;
            let dir = tmp.path();
            s.spawn(move || {
                disk::user(
                    dir,
                    "session",
                    json!({"epoch":epoch,"action":"comment","id":2,"text":format!("note {i}")}),
                )
                .unwrap();
            });
        }
    });
    let updated: Board = disk::read(&path).unwrap().unwrap();
    let notes = &updated.state.task(2).unwrap().comments;
    assert_eq!(notes.len(), 12);
    assert!(notes.windows(2).all(|pair| pair[0].id < pair[1].id));
    assert!(
        disk::user(
            tmp.path(),
            "session",
            json!({"action":"comment","id":2,"text":"old","epoch":"expired"})
        )
        .is_err()
    );
    assert!(disk::board_path(tmp.path(), "..").is_err());
}

async fn request(host: &mut TestHost, method: &str, mut params: Value) -> Value {
    params["ctx"] = json!({"mode":"json","sessionId":"s1","sessionFile":"s1.jsonl","hasUI":false});
    let reply = host
        .drive(12, method, params, |method, _| match method {
            "session.getBranch" => json!([]),
            "session.appendEntry" | "ui.notify" => Value::Null,
            name => panic!("unexpected {name}"),
        })
        .await;
    assert!(reply.get("error").is_none(), "{reply}");
    reply["result"].clone()
}

async fn event(host: &mut TestHost, name: &str, fields: Value) -> Value {
    request(host, "event", json!({"name":name,"event":fields})).await["result"].clone()
}

async fn call(host: &mut TestHost, args: Value) -> Value {
    request(
        host,
        "tool.execute",
        json!({"name":"todo_tree","toolCallId":"test","params":args}),
    )
    .await
}

#[tokio::test]
async fn override_imports_stock_tasks_and_restoring_a_branch_expires_assignments() {
    let tmp = TempDir::new().unwrap();
    let path = disk::board_path(tmp.path(), "s1").unwrap();
    disk::save(&path, &Board::new(TodoState::default())).unwrap();
    let mut host = TestHost::start(extension(
        Config {
            override_todo: true,
            ..Config::default()
        },
        Scope::default(),
    ))
    .agent_dir(tmp.path().display().to_string());
    host.initialize().await;
    let branch = json!([{"type":"custom","customType":"rpiv-todo-state","data":{
        "action":"create","params":{},"nextId":2,
        "tasks":[{"id":1,"subject":"Stock task","status":"pending"}]
    }}]);
    let reply = host.drive(1,"event",json!({
        "name":"session_start","event":{},"ctx":{"mode":"json","sessionId":"s1","sessionFile":"s1.jsonl"}
    }),|method,_| {
        assert_eq!(method,"session.getBranch");
        branch.clone()
    }).await;
    assert!(reply.get("error").is_none(), "{reply}");
    let original: Board = disk::read(&path).unwrap().unwrap();
    assert_eq!(original.state.task(1).unwrap().subject, "Stock task");
    let child = scope(&original, &[1]);
    event(&mut host, "session_tree", json!({})).await;
    let restored: Board = disk::read(&path).unwrap().unwrap();
    assert!(restored.state.tasks.is_empty());
    assert_ne!(restored.epoch, original.epoch);
    assert!(child.view(&restored).is_err());
    host.finish().await.unwrap();
}

#[tokio::test]
async fn resume_skips_duplicate_entries_and_recovers_damaged_boards() {
    let tmp = TempDir::new().unwrap();
    let path = disk::board_path(tmp.path(), "s1").unwrap();
    let original = board();
    disk::save(&path, &original).unwrap();
    let branch = json!([{"type":"custom","customType":"todo-tree-state","data":original}]);
    for damaged in [false, true] {
        if damaged {
            std::fs::write(&path, "{").unwrap();
        }
        let mut host = TestHost::start(extension(Config::default(), Scope::default()))
            .agent_dir(tmp.path().display().to_string());
        host.initialize().await;
        let reply = host.drive(1,"event",json!({
            "name":"session_start","event":{},"ctx":{"mode":"json","sessionId":"s1","sessionFile":"s1.jsonl"}
        }),|method,_| {
            assert_eq!(method,"session.getBranch");
            branch.clone()
        }).await;
        assert!(reply.get("error").is_none(), "{reply}");
        let actual: Board = disk::read(&path).unwrap().unwrap();
        assert_eq!(actual.state, original.state);
        assert_eq!(actual.epoch != original.epoch, damaged);
        host.finish().await.unwrap();
    }
}

#[tokio::test]
async fn empty_override_keeps_its_epoch_and_unassigned_children_wait_for_first_edit() {
    for private in [true, false] {
        let tmp = TempDir::new().unwrap();
        let path = disk::board_path(tmp.path(), "s1").unwrap();
        let original = Board::new(TodoState::default());
        let mut scope = Scope::default();
        if private {
            scope.run = Some("worker".into());
        } else {
            disk::save(&path, &original).unwrap();
        }
        let mut host = TestHost::start(extension(
            Config {
                override_todo: !private,
                ..Config::default()
            },
            scope,
        ))
        .agent_dir(tmp.path().display().to_string());
        host.initialize().await;
        event(&mut host, "session_start", json!({})).await;
        event(&mut host, "before_agent_start", json!({})).await;
        if private {
            assert!(!path.parent().unwrap().exists());
            call(&mut host, json!({"action":"create","subject":"Private"})).await;
            let state: Board = disk::read(&path).unwrap().unwrap();
            assert_eq!(state.state.tasks.len(), 1);
        } else {
            let state: Board = disk::read(&path).unwrap().unwrap();
            assert_eq!(state.epoch, original.epoch);
        }
        host.finish().await.unwrap();
    }
}

#[tokio::test]
async fn user_notes_reach_the_selected_boundary_once_and_survive_reload() {
    for notify in [Notify::NextTurn, Notify::NextItem, Notify::Off] {
        let tmp = TempDir::new().unwrap();
        let start = || {
            TestHost::start(extension(
                Config {
                    notify,
                    ..Config::default()
                },
                Scope::default(),
            ))
            .agent_dir(tmp.path().display().to_string())
        };
        let mut host = start();
        let init = host.initialize().await;
        assert!(init["tools"][0].to_string().len() < 3400);
        event(&mut host, "session_start", json!({})).await;
        call(
            &mut host,
            json!({"action":"create","subject":"Check behavior"}),
        )
        .await;
        request(
            &mut host,
            "command.run",
            json!({"name":"todo-tree","args":"comment 1 Please check offline"}),
        )
        .await;
        host.finish().await.unwrap();
        let mut host = start();
        host.initialize().await;
        event(&mut host, "session_start", json!({})).await;
        let start = event(&mut host, "before_agent_start", json!({})).await;
        assert_eq!(
            start.to_string().contains("Please check offline"),
            notify == Notify::NextTurn
        );
        let next = call(&mut host, json!({"action":"next"})).await;
        assert_eq!(
            next["content"].to_string().contains("Please check offline"),
            notify == Notify::NextItem
        );
        let again = call(&mut host, json!({"action":"next"})).await;
        assert!(
            !again["content"]
                .to_string()
                .contains("Please check offline")
        );
        let read = call(&mut host, json!({"action":"get","id":1})).await;
        assert!(
            read["content"]
                .to_string()
                .contains("user: Please check offline")
        );
        let note = call(
            &mut host,
            json!({"action":"comment","id":1,"text":"Checked","author":"user"}),
        )
        .await;
        assert_eq!(
            note["details"]["tasks"][0]["comments"][1]["author"],
            "agent"
        );
        assert!(
            event(&mut host, "before_agent_start", json!({}))
                .await
                .is_null()
        );
        host.finish().await.unwrap();
    }
}

fn guide(reply: &Value) -> Option<&str> {
    reply["patch"]["systemPromptOptions"]["sections"]["todo_tree"].as_str()
}

async fn start_reply(config: Config, fields: Value) -> Value {
    let tmp = TempDir::new().unwrap();
    let mut host = TestHost::start(extension(config, Scope::default()))
        .agent_dir(tmp.path().display().to_string());
    host.initialize().await;
    event(&mut host, "session_start", json!({})).await;
    let fields = json!({"name":"before_agent_start","event":fields});
    let reply = request(&mut host, "event", fields).await;
    host.finish().await.unwrap();
    reply
}

#[tokio::test]
async fn guide_follows_the_setting_and_the_active_tools() {
    let on = Config {
        guide: true,
        ..Config::default()
    };
    let tools = |names: Value| json!({"systemPromptOptions":{"selectedTools":names}});
    assert!(guide(&start_reply(Config::default(), json!({})).await).is_none());
    let every = start_reply(on.clone(), json!({})).await;
    let every = guide(&every).unwrap();
    assert!(
        every.contains("`todo_tree`") && every.contains("todoId"),
        "{every}"
    );
    let alone = start_reply(on.clone(), tools(json!(["todo_tree"]))).await;
    assert!(!guide(&alone).unwrap().contains("todoId"));
    let inactive = start_reply(on.clone(), tools(json!(["read", "subagent"]))).await;
    assert!(inactive["patch"].is_null(), "{inactive}");
    let replaced = Config {
        override_todo: true,
        ..on
    };
    let stock = start_reply(replaced, tools(json!(["todo", "subagent"]))).await;
    assert!(guide(&stock).unwrap().contains("`todo`"));
}

#[tokio::test]
async fn guide_and_pending_notes_share_the_start_reply() {
    let tmp = TempDir::new().unwrap();
    let config = Config {
        guide: true,
        ..Config::default()
    };
    let mut host = TestHost::start(extension(config, Scope::default()))
        .agent_dir(tmp.path().display().to_string());
    host.initialize().await;
    event(&mut host, "session_start", json!({})).await;
    call(&mut host, json!({"action":"create","subject":"Ship"})).await;
    let note = json!({"name":"todo-tree","args":"comment 1 Use staging"});
    request(&mut host, "command.run", note).await;
    let start = json!({"name":"before_agent_start","event":{}});
    let reply = request(&mut host, "event", start).await;
    assert!(guide(&reply).is_some(), "{reply}");
    assert!(
        reply["result"]["message"]["content"]
            .to_string()
            .contains("Use staging")
    );
    host.finish().await.unwrap();
}

#[test]
fn settings_change_by_key_within_file_limits() {
    let config = Config::default();
    assert!(config.set("guide", "on").unwrap().guide);
    assert_eq!(config.set("notify", "off").unwrap().notify, Notify::Off);
    assert_eq!(config.set("maxLines", "50").unwrap().max_lines, 20);
    assert_eq!(config.set("stalePercent", "0").unwrap().stale_percent, 1);
    for (key, value) in [
        ("guide", "yes"),
        ("notify", "later"),
        ("maxLines", "x"),
        ("nope", "on"),
    ] {
        assert!(config.set(key, value).is_err(), "{key} {value}");
    }
    let summary = config.summary();
    assert!(
        summary.contains("guide: off") && summary.contains("notify: nextTurn"),
        "{summary}"
    );
}

#[tokio::test]
async fn settings_command_reaches_other_agents_at_their_next_prompt() {
    let tmp = TempDir::new().unwrap();
    let start = || {
        TestHost::start(extension(Config::default(), Scope::default()))
            .agent_dir(tmp.path().display().to_string())
    };
    let prompt = json!({"name":"before_agent_start","event":{}});
    let mut other = start();
    other.initialize().await;
    assert!(guide(&request(&mut other, "event", prompt.clone()).await).is_none());
    let mut host = start();
    host.initialize().await;
    let mut notes = Vec::new();
    for args in ["settings guide on", "settings"] {
        let params = json!({"name":"todo-tree","args":args,"ctx":{"mode":"json","hasUI":false}});
        let reply = host
            .drive(12, "command.run", params, |method, params| {
                if method == "ui.notify" {
                    notes.push(params["message"].to_string());
                }
                Value::Null
            })
            .await;
        assert!(reply.get("error").is_none(), "{reply}");
    }
    assert!(notes[0].contains("Set guide to on"), "{notes:?}");
    assert!(notes[1].contains("guide: on"), "{notes:?}");
    assert!(Config::load(tmp.path()).guide);
    assert!(guide(&request(&mut other, "event", prompt).await).is_some());
    host.finish().await.unwrap();
    other.finish().await.unwrap();
}

#[tokio::test]
async fn next_turn_preserves_other_extensions_drafts_and_continuation() {
    let tmp = TempDir::new().unwrap();
    let mut host = TestHost::start(extension(Config::default(), Scope::default()))
        .agent_dir(tmp.path().display().to_string());
    host.initialize().await;
    event(&mut host, "session_start", json!({})).await;
    call(&mut host, json!({"action":"create","subject":"Release"})).await;
    event(&mut host, "before_agent_start", json!({})).await;
    let board: Board = disk::read(&disk::board_path(tmp.path(), "s1").unwrap())
        .unwrap()
        .unwrap();
    disk::user(
        tmp.path(),
        "s1",
        json!({"action":"comment","id":1,"text":"Wait for approval","epoch":board.epoch}),
    )
    .unwrap();
    let turn = json!({"entries":[{"type":"custom","customType":"other"}],"continue":true,"toolResults":[{"toolName":"read"}]});
    let reply = event(&mut host, "turn_end", turn.clone()).await;
    assert_eq!(reply["entries"][0], turn["entries"][0]);
    assert_eq!(reply["continue"], true);
    assert!(
        reply["entries"][1]["content"]
            .to_string()
            .contains("Wait for approval")
    );
    assert!(event(&mut host, "turn_end", turn).await.is_null());
    host.finish().await.unwrap();
}
