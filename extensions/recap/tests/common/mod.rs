#![allow(dead_code)]

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use tokio::io::{
    AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, Lines, ReadHalf, WriteHalf,
};

static NEXT_DIR: AtomicU64 = AtomicU64::new(0);

/// A temp directory removed on drop.
pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(label: &str) -> Self {
        let id = NEXT_DIR.fetch_add(1, Ordering::Relaxed);
        let name = format!("pi-recap-{label}-{}-{id}", std::process::id());
        let path = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Self(path.canonicalize().unwrap())
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn write(&self, rel: &str, value: Value) {
        let path = self.0.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, value.to_string()).unwrap();
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An in-memory pi host. `session.appendEntry` adds to `branch`, which `session.getBranch`
/// returns; `llm.complete` answers with `reply`, an error when it is `None`, or nothing while
/// `hold_llm` is set.
pub struct Host {
    writer: WriteHalf<DuplexStream>,
    lines: Lines<BufReader<ReadHalf<DuplexStream>>>,
    next_id: u64,
    pub calls: Vec<(String, Value)>,
    pub reply: Option<String>,
    pub hold_llm: bool,
    pub held: Vec<Value>,
    /// Answers of `ui.select`, in order; `null` once they run out.
    pub selections: Vec<String>,
    pub branch: Vec<Value>,
    pub ctx: Value,
    responses: HashMap<u64, Value>,
    pub _dirs: (TestDir, TestDir),
}

pub const REPLY: &str = "The login fix is merged and CI passed.\n\nDone:\n- Fixed the token refresh race\n\nNeeds you:\n- Approve the migration";

impl Host {
    pub async fn start(label: &str, mode: &str, branch: Vec<Value>) -> Self {
        let (work, agent) = (
            TestDir::new(&format!("{label}-work")),
            TestDir::new(&format!("{label}-agent")),
        );
        Self::start_in(mode, branch, work, agent).await
    }

    pub async fn start_in(mode: &str, branch: Vec<Value>, work: TestDir, agent: TestDir) -> Self {
        let (host_side, ext_side) = tokio::io::duplex(256 * 1024);
        let (read, write) = tokio::io::split(ext_side);
        tokio::spawn(pi_ext_recap::extension().serve(read, write));
        let (read, writer) = tokio::io::split(host_side);
        let ctx = json!({
            "cwd": work.path(), "mode": mode, "hasUI": true, "isIdle": true, "isProjectTrusted": true,
            "sessionId": "s1", "flags": {}, "terminalWidth": 80,
            "model": { "provider": "mock", "id": "m1" }
        });
        let init = json!({
            "protocolVersion": 1, "piVersion": "0.12.78", "cwd": work.path(), "agentDir": agent.path(),
            "extensionPath": "native:test/recap", "platform": "linux", "mode": mode,
            "hasUI": true, "flags": {}, "features": ["toolRenderers", "render.spinner"]
        });
        let mut host = Self {
            writer,
            lines: BufReader::new(read).lines(),
            next_id: 0,
            calls: Vec::new(),
            reply: Some(REPLY.into()),
            hold_llm: false,
            held: Vec::new(),
            selections: Vec::new(),
            branch,
            ctx,
            responses: HashMap::new(),
            _dirs: (work, agent),
        };
        let result = host.request("initialize", init).await;
        host.calls.push(("$initialize".into(), result));
        host.send(json!({ "jsonrpc": "2.0", "method": "initialized", "params": {} }))
            .await;
        host.event(
            "session_start",
            json!({ "type": "session_start", "reason": "startup" }),
        )
        .await;
        host
    }

    pub fn init_result(&self) -> &Value {
        &self.calls[0].1
    }

    pub async fn send(&mut self, message: Value) {
        let line = format!("{message}\n");
        self.writer.write_all(line.as_bytes()).await.unwrap();
    }

    pub async fn expect_quiet(&mut self, duration: Duration) {
        if let Ok(message) = tokio::time::timeout(duration, self.lines.next_line()).await {
            panic!("expected a quiet session, got {message:?}");
        }
    }

    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(10), self.lines.next_line())
            .await
            .expect("extension timed out")
            .unwrap()
            .expect("extension closed stdout");
        serde_json::from_str(&line).unwrap()
    }

    fn answer_for(&mut self, method: &str, params: &Value) -> Option<Result<Value, String>> {
        Some(Ok(match method {
            "session.appendEntry" => {
                self.branch.push(json!({
                    "type": "custom", "customType": params["customType"], "data": params["data"]
                }));
                Value::Null
            }
            "session.getBranch" => Value::Array(self.branch.clone()),
            "tools.getActive" => json!(["read", "bash", "recap"]),
            "keybindings.get" => json!({ "app.tools.expand": "ctrl+o" }),
            "ui.select" if !self.selections.is_empty() => json!(self.selections.remove(0)),
            "llm.complete" if self.hold_llm => return None,
            "llm.complete" => match &self.reply {
                Some(text) => json!({ "message": { "role": "assistant" }, "text": text }),
                None => return Some(Err("model unavailable".into())),
            },
            _ => Value::Null,
        }))
    }

    /// Answers one extension message; returns it when it was a response.
    async fn handle(&mut self, message: Value) -> Option<Value> {
        let Some(method) = message["method"].as_str().map(String::from) else {
            return Some(message);
        };
        self.calls.push((method.clone(), message["params"].clone()));
        // Notifications get no answer.
        message.get("id")?;
        let reply = match self.answer_for(&method, &message["params"]) {
            None => {
                self.held.push(message["id"].clone());
                return None;
            }
            Some(Ok(result)) => json!({ "jsonrpc": "2.0", "id": message["id"], "result": result }),
            Some(Err(err)) => json!({ "jsonrpc": "2.0", "id": message["id"],
                "error": { "code": -32000, "message": err } }),
        };
        self.send(reply).await;
        None
    }

    pub async fn request(&mut self, method: &str, params: Value) -> Value {
        self.next_id += 1;
        let id = self.next_id + 1_000;
        let request = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        self.send(request).await;
        let response = loop {
            if let Some(response) = self.responses.remove(&id) {
                break response;
            }
            let message = self.next().await;
            if let Some(response) = self.handle(message).await {
                let id = response["id"].as_u64().unwrap_or_default();
                self.responses.insert(id, response);
            }
        };
        assert!(response.get("error").is_none(), "error reply: {response}");
        response["result"].clone()
    }

    pub async fn event(&mut self, name: &str, event: Value) -> Value {
        let params = json!({ "name": name, "event": event, "ctx": self.ctx });
        self.request("event", params).await
    }

    pub async fn settle(&mut self) {
        self.event(
            "agent_settled",
            json!({ "type": "agent_settled", "aborted": false }),
        )
        .await;
    }

    pub async fn tool(&mut self, name: &str, params: Value) -> Value {
        let call =
            json!({ "toolCallId": "call-1", "name": name, "params": params, "ctx": self.ctx });
        self.request("tool.execute", call).await
    }

    pub async fn command(&mut self, name: &str, args: &str) {
        let params = json!({ "name": name, "args": args, "ctx": self.ctx });
        self.request("command.run", params).await;
    }

    pub async fn render_entry(&mut self, entry: Value, width: usize) -> Value {
        let params = json!({ "customType": "recap", "entry": entry, "options": { "expanded": false }, "width": width });
        self.request("render.entry", params).await
    }

    /// Reads and answers messages until the extension sends `method`; returns its params.
    pub async fn wait_for(&mut self, method: &str) -> Value {
        loop {
            let message = self.next().await;
            let found = message["method"] == method;
            let params = message["params"].clone();
            if let Some(response) = self.handle(message).await {
                let id = response["id"].as_u64().unwrap_or_default();
                self.responses.insert(id, response);
            }
            if found {
                return params;
            }
        }
    }

    pub fn called(&self, method: &str) -> Vec<&Value> {
        let calls = self.calls.iter().filter(|(name, _)| name == method);
        calls.map(|(_, params)| params).collect()
    }

    pub fn recaps(&self) -> Vec<&Value> {
        let entries = self.called("session.appendEntry").into_iter();
        entries
            .filter(|p| p["customType"] == "recap")
            .map(|p| &p["data"])
            .collect()
    }
}

fn at(minute: u32) -> String {
    format!("2026-12-22T10:{minute:02}:00.000Z")
}

pub fn user(minute: u32, text: &str) -> Value {
    json!({ "type": "message", "timestamp": at(minute),
        "message": { "role": "user", "content": [{ "type": "text", "text": text }] } })
}

pub fn answer(minute: u32, text: &str) -> Value {
    json!({ "type": "message", "timestamp": at(minute),
        "message": { "role": "assistant", "content": [{ "type": "text", "text": text }], "stopReason": "stop" } })
}

pub fn notice(minute: u32, text: &str) -> Value {
    json!({ "type": "custom_message", "timestamp": at(minute), "customType": "background-task-notification",
        "display": true, "content": text })
}

/// A prompt, an answer, a background result, and a second answer.
pub fn follow_up_branch() -> Vec<Value> {
    vec![
        user(0, "Fix the random logouts"),
        answer(
            5,
            "Fixed the token refresh race. CI runs in the background.",
        ),
        notice(15, "[bg completed] CI for PR 42\nExit code: 0"),
        answer(16, "CI passed on PR #42."),
    ]
}
