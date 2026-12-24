use pi_ext_e2e::{Run, Turn, cargo_bin, json, pi_bin_or_skip};

#[test]
fn native_tree_rolls_up_and_replaces_todo_only_on_request() {
    if pi_bin_or_skip().is_none() {
        return;
    }
    for (name, replace) in [("todo_tree", false), ("todo", true)] {
        let binary = cargo_bin("pi-rust-ext", "pi-rust-ext");
        let pkg = pi_ext_e2e::TempDir::new().unwrap();
        let manifest = json!({"name":"todos-test","pi":{"native":[
            {"command":binary, "args":["todo"]},
            {"command":binary, "args":["todo-tree"]}
        ]}});
        std::fs::write(pkg.path().join("package.json"), manifest.to_string()).unwrap();
        let output = Run::new(binary)
            .settings(json!({"packages":[pkg.path()]}))
            .file(
                "agent/marketplace/packages/todo-tree/package.json",
                manifest.to_string(),
            )
            .file(
                "agent/ext/todo-tree.json",
                json!({"overrideTodo": replace, "guide": true}).to_string(),
            )
            .turns([
                Turn::tool_call(name, json!({"action":"create","subject":"Ship"})),
                Turn::tool_call(
                    name,
                    json!({"action":"create","parentId":1,"subject":"Test"}),
                ),
                Turn::tool_call(name, json!({"action":"comment","id":2,"text":"Ready"})),
                Turn::tool_call(name, json!({"action":"update","id":2,"status":"completed"})),
                Turn::tool_call(name, json!({"action":"get","id":2})),
                Turn::text("Done."),
            ])
            .prompt("Plan the release")
            .run()
            .unwrap();
        assert!(output.status.success(), "{}", output.stderr);
        let tools = output.tool_names(0);
        assert!(tools.contains(&"todo".to_owned()), "{tools:?}");
        assert_eq!(
            tools.contains(&"todo_tree".to_owned()),
            !replace,
            "{tools:?}"
        );
        let prompt = output.system_prompt(0);
        assert!(
            prompt.contains("<todo_tree>") && prompt.contains(&format!("on `{name}` as a tree")),
            "{prompt}"
        );
        let results = output.tool_results(name);
        assert_eq!(results.len(), 5, "{}", output.stdout);
        let result = &results[4]["result"];
        assert_eq!(
            result["details"]["tasks"][0]["status"], "completed",
            "{result}"
        );
        assert_eq!(result["details"]["tasks"][1]["parentId"], 1);
        assert!(
            result["content"][0]["text"]
                .as_str()
                .unwrap()
                .contains("agent: Ready")
        );
        assert_eq!(output.final_text(), "Done.");
    }
}

#[test]
fn disabled_replacement_keeps_the_stock_tool() {
    if pi_bin_or_skip().is_none() {
        return;
    }
    let binary = cargo_bin("pi-rust-ext", "pi-rust-ext");
    let output = Run::new(&binary)
        .args(["todo"])
        .file("agent/marketplace/packages/todo-tree/package.json", "{}")
        .file("agent/ext/todo-tree.json", r#"{"overrideTodo":true}"#)
        .turns([
            Turn::tool_call("todo", json!({"action":"create","subject":"Stock task"})),
            Turn::text("Done."),
        ])
        .prompt("Plan")
        .run()
        .unwrap();
    assert!(output.status.success(), "{}", output.stderr);
    assert!(
        output.tool_names(0).contains(&"todo".to_owned()),
        "{}",
        output.stderr
    );
    assert!(
        output
            .tool_result_text("todo")
            .unwrap()
            .contains("Created #1"),
        "{}",
        output.stdout
    );
}

#[test]
fn three_pi_processes_share_only_the_assigned_branches() {
    let Some(pi) = pi_bin_or_skip() else { return };
    for name in ["todo_tree", "todo"] {
        let binary = cargo_bin("pi-rust-ext", "pi-rust-ext");
        let pkg = pi_ext_e2e::TempDir::new().unwrap();
        let manifest = json!({"name":"tree-test","pi":{"native":[
            {"command":binary, "args":["todo-tree"]},
            {"command":binary, "args":["todo"]},
            {"command":binary, "args":["subagents"],"env":{"PI_BIN":pi}}
        ]}});
        std::fs::write(pkg.path().join("package.json"), manifest.to_string()).unwrap();
        let tree = |args| Turn::tool_call(name, args);
        let child = |id| {
            Turn::tool_call(
                "subagent",
                json!({"task":"Handle assigned work","agent":"build","todoId":id}),
            )
        };
        let output = Run::new(binary)
        .settings(json!({"packages":[pkg.path()]}))
        .file("agent/ext/todo-tree.json",json!({"overrideTodo":name=="todo"}).to_string())
        .timeout(std::time::Duration::from_secs(60))
        .turns([
            tree(json!({"action":"create","tasks":[{"subject":"Outer only"},{"subject":"Compile"},{"subject":"Build library","parentId":2}]})),
            child(2),
            tree(json!({"action":"list"})),
            child(3),
            tree(json!({"action":"list"})),
            tree(json!({"action":"comment","id":3,"text":"Built successfully"})),
            tree(json!({"action":"update","id":3,"status":"completed"})),
            Turn::text("Grandchild finished."),
            Turn::text("Child finished."),
            tree(json!({"action":"get","id":3})),
            Turn::text("Parent finished."),
        ]).prompt("Work in a tree").run().unwrap();
        assert!(output.status.success(), "{}", output.stderr);
        assert_eq!(output.final_text(), "Parent finished.", "{}", output.stderr);
        let requests = &output.requests;
        let child = requests[3]["messages"].to_string();
        assert!(
            child.contains("Build library") && !child.contains("Outer only"),
            "{child}"
        );
        let grandchild = requests[5]["messages"].to_string();
        assert!(
            grandchild.contains("Build library")
                && !grandchild.contains("Compile")
                && !grandchild.contains("Outer only"),
            "{grandchild}"
        );
        let results = output.tool_results(name);
        let board = &results.last().unwrap()["result"]["details"];
        assert_eq!(board["tasks"][1]["status"], "completed", "{board}");
        let leaf = &board["tasks"][2];
        assert!(leaf["owner"].is_string());
        assert_eq!(leaf["comments"][0]["author"], leaf["owner"]);
        assert_ne!(leaf["owner"], board["tasks"][1]["owner"]);
    }
}
