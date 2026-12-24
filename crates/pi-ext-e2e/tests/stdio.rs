//! `Extension::run` over real OS pipes, without pi: the stdin reader thread and direct stdout
//! writes. CI also runs this on Windows, where no real-pi test starts an extension.

use std::io::{BufRead, BufReader, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use pi_ext_e2e::{Value, cargo_example, json};

const LIMIT: Duration = Duration::from_secs(10);

fn send(stdin: &mut ChildStdin, method: &str, id: Option<u64>, params: Value) {
    let mut message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
    if let Some(id) = id {
        message["id"] = json!(id);
    }
    writeln!(stdin, "{message}").unwrap();
    stdin.flush().unwrap();
}

#[test]
fn a_request_and_reply_larger_than_one_read_cross_the_pipes() {
    let mut child = Command::new(cargo_example("pi-ext-sdk", "hello"))
        .arg("hello")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("the hello example starts");
    let mut stdin = child.stdin.take().unwrap();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let (lines, received) = mpsc::channel();
    std::thread::spawn(move || {
        for line in stdout.lines() {
            if lines.send(line.expect("stdout reads")).is_err() {
                break;
            }
        }
    });
    let response = |id: u64| loop {
        let line = received
            .recv_timeout(LIMIT)
            .expect("the extension answers in time");
        let message: Value = serde_json::from_str(&line).unwrap();
        if message["id"] == id && message.get("method").is_none() {
            return message;
        }
    };

    let init = json!({ "protocolVersion": 1, "cwd": ".", "platform": std::env::consts::OS,
        "mode": "rpc", "hasUI": false, "flags": {} });
    send(&mut stdin, "initialize", Some(1), init);
    assert_eq!(response(1)["result"]["tools"][0]["name"], "greet");
    send(&mut stdin, "initialized", None, json!({}));

    // 200,000 characters: more than one 64 KiB read in each direction.
    let name = "a".repeat(200_000);
    let ctx = json!({ "cwd": ".", "hasUI": false, "flags": {} });
    let call =
        json!({ "toolCallId": "c1", "name": "greet", "params": { "name": name }, "ctx": ctx });
    send(&mut stdin, "tool.execute", Some(2), call);
    let reply = response(2);
    assert_eq!(
        reply["result"]["content"][0]["text"],
        format!("Hello, {name}")
    );

    send(&mut stdin, "exit", None, json!({}));
    drop(stdin);
    let deadline = std::time::Instant::now() + LIMIT;
    let status = loop {
        if let Some(status) = child.try_wait().unwrap() {
            break status;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the extension did not exit"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(status.success(), "{status}");
}
