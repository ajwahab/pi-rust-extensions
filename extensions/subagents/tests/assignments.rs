//! Todo Tree launch checks over the native protocol with a fake child pi.

#![cfg(unix)]

mod common;

use common::{Dirs, TestHost, ctx, dirs, todo_board};
use serde_json::{Value, json};

const SESSION: &str = "root-session_1";

async fn run(host: &mut TestHost, d: &Dirs, session: &str, params: Value) -> Value {
    let mut ctx = ctx(&d.cwd);
    ctx["sessionId"] = json!(session);
    let call = json!({"toolCallId": "c", "name": "subagent", "params": params, "ctx": ctx});
    host.request(1, "tool.execute", call).await;
    host.until_response(1).await["result"].clone()
}

#[tokio::test]
async fn assigned_read_only_agents_use_the_active_tree_tool() {
    let d = dirs(&[], 0);
    todo_board(&d.agent, SESSION);
    let mut host = TestHost::start(pi_ext_subagents::extension());
    let init = host.initialize(&d.agent, &d.cwd).await;
    let props = &init["tools"][0]["parameters"]["properties"];
    let todo = &props["todoId"];
    assert_eq!(todo["type"], "integer");
    assert_eq!(todo["minimum"], 1);
    assert_eq!(props["tasks"]["items"]["properties"]["todoId"], *todo);

    for (agent, tool) in [("explore", "todo_tree"), ("advisor", "todo")] {
        let params = json!({"agent":agent, "task":"review", "todoId":7});
        if tool == "todo" {
            std::fs::write(
                d.agent.join("ext/todo-tree.json"),
                r#"{"overrideTodo":true}"#,
            )
            .unwrap();
            host.answer("tools.getActive", json!(["todo", "todo_tree", "subagent"]));
            let mismatch = run(&mut host, &d, SESSION, params.clone()).await;
            assert!(
                mismatch["content"].to_string().contains("/reload"),
                "{mismatch}"
            );
            host.answer("tools.getActive", json!(["subagent", tool]));
            host.answer("commands.getAll", json!([]));
            let disabled = run(&mut host, &d, SESSION, params.clone()).await;
            assert!(
                disabled["content"].to_string().contains("Enable Todo Tree"),
                "{disabled}"
            );
            host.answer("commands.getAll", json!([{"name":"todo-tree"}]));
        }
        host.answer("tools.getActive", json!(["subagent", tool]));
        let result = run(&mut host, &d, SESSION, params).await;
        assert_ne!(result["isError"], true, "{result}");
        let id = result["details"]["runId"].as_str().unwrap();
        let env = std::fs::read_to_string(d.fake.join("env")).unwrap();
        for expected in [
            format!("PI_TODO_SCOPE={id}"),
            format!("PI_TODO_TREE_SESSION={SESSION}"),
            "PI_TODO_TREE_EPOCH=epoch-a".into(),
            "PI_TODO_TREE_ROOTS=7".into(),
        ] {
            assert!(env.lines().any(|line| line == expected), "{expected}");
        }
        let args = std::fs::read_to_string(d.fake.join("args")).unwrap();
        assert!(
            args.contains(&format!(
                "--tools\nread,grep,find,ls,{tool},agent_message\n"
            )),
            "{args}"
        );
    }
    host.finish().await;
}

#[tokio::test]
async fn explicit_delegation_requires_an_assignment_and_respects_denials() {
    let d = dirs(&[], 0);
    todo_board(&d.agent, SESSION);
    let agents = d.agent.join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    let file = agents.join("helper.md");
    let mut host = TestHost::start(pi_ext_subagents::extension());
    host.initialize(&d.agent, &d.cwd).await;
    for (assigned, denied, allowed) in [
        (false, false, false),
        (true, false, true),
        (true, true, false),
    ] {
        let deny = if denied {
            "disallowedTools: subagent\n"
        } else {
            ""
        };
        std::fs::write(
            &file,
            format!("---\ntools: todo_tree, subagent\n{deny}---\n"),
        )
        .unwrap();
        let mut params = json!({"agent":"helper", "task":"check options"});
        if assigned {
            params["todoId"] = json!(7);
            host.answer("tools.getActive", json!(["todo_tree", "subagent"]));
        }
        let result = run(&mut host, &d, SESSION, params).await;
        assert_eq!(
            result["details"]["runs"][0]["status"], "completed",
            "{result}"
        );
        let args = std::fs::read_to_string(d.fake.join("args")).unwrap();
        let tools = args
            .lines()
            .skip_while(|arg| *arg != "--tools")
            .nth(1)
            .unwrap();
        assert_eq!(
            tools.split(',').any(|tool| tool == "subagent"),
            allowed,
            "{tools}"
        );
    }
    assert_eq!(host.seen_of("tools.getActive").len(), 2);
    host.finish().await;
}

#[tokio::test]
async fn invalid_assignments_reject_the_whole_call_before_launch() {
    let d = dirs(&[], 0);
    let board = todo_board(&d.agent, SESSION);
    let agents = d.agent.join("agents");
    std::fs::create_dir_all(&agents).unwrap();
    std::fs::write(agents.join("explore.md"), "---\ntools: read, todo\n---\n").unwrap();
    std::fs::write(
        agents.join("build.md"),
        "---\ndisallowedTools: todo*\n---\n",
    )
    .unwrap();
    let mut host = TestHost::start(pi_ext_subagents::extension());
    host.initialize(&d.agent, &d.cwd).await;
    let valid = json!({"agent":"advisor", "task":"valid", "todoId":4});
    for (session, params) in [
        ("", valid.clone()),
        ("../root-session_1", valid.clone()),
        (SESSION, json!({"todoId":4, "tasks":[valid]})),
        (SESSION, json!({"task":"bad", "todoId":0})),
    ] {
        let result = run(&mut host, &d, session, params).await;
        assert_eq!(result["isError"], true, "{result}");
    }
    for active in [json!([]), json!(["todo"])] {
        host.answer("tools.getActive", active);
        let result = run(&mut host, &d, SESSION, valid.clone()).await;
        assert_eq!(result["isError"], true, "{result}");
    }
    for (agent, id) in [
        ("advisor", 11),
        ("advisor", 99),
        ("explore", 7),
        ("build", 7),
    ] {
        host.answer("tools.getActive", json!(["todo_tree"]));
        let params = json!({"tasks":[valid, {"agent":agent, "task":"invalid", "todoId":id}]});
        let result = run(&mut host, &d, SESSION, params).await;
        assert_eq!(result["isError"], true, "{result}");
    }
    std::fs::write(board, "{}").unwrap();
    host.answer("tools.getActive", json!(["todo_tree"]));
    let result = run(&mut host, &d, SESSION, valid).await;
    assert_eq!(result["isError"], true, "{result}");
    assert!(!d.fake.join("pid").exists());
    assert!(!d.agent.join("ext/subagents/runs").exists());
    host.finish().await;
}
