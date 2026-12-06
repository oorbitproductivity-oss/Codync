//! `codync-host mcp local`: a local connector's command, started with the keys the host gives it, so they never sit
//! in the agent's MCP config. When it can't start, the chat hears why (`connectorFailed`) and this answers in its
//! place as a server with no tools: an agent that stops every turn for one server that failed (Antigravity) goes on
//! without it.

use crate::LockExt as _;
use crate::market::unavailable::Stage;
use anyhow::Result;
use serde_json::{Value, json};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt as _, AsyncReadExt as _, AsyncWriteExt as _, BufReader};

/// How long the host may take to give the command and keys: it first checks the registry for a newer version (15 s)
/// and reads each saved 1Password value (up to 20 s each).
const RUNTIME_WAIT: Duration = Duration::from_mins(3);
/// How much of what a connector last wrote on stderr says why it exited.
const STDERR_TAIL: usize = 1500;
/// How long its stderr may stay open after it exited (a child it started can hold it).
const STDERR_GRACE: Duration = Duration::from_secs(2);

/// Runs connector `connector` for `bot`'s chat on stdio until the agent closes it.
pub async fn serve_local(connector: String, bot: Option<String>, port: u16) -> Result<()> {
    let token = tokio::fs::read_to_string(crate::service::data_dir().join("token")).await.unwrap_or_default();
    let token = token.trim();
    let (stage, error) = match start(&connector, token, port).await {
        Ok(mut child) => {
            let said = Arc::new(Mutex::new(String::new()));
            let drain = child.stderr.take().map(|stderr| tokio::spawn(keep_tail(stderr, said.clone())));
            let status = child.wait().await?;
            if !status.success() {
                // Its own words are the only clue to why (a missing runtime, a lock, a crash): the agent's MCP log
                // shows this error, where "exited unsuccessfully" alone told nobody anything. What was read counts
                // even when a child it left keeps the pipe open past the grace.
                if let Some(drain) = drain {
                    let _ = tokio::time::timeout(STDERR_GRACE, drain).await;
                }
                let said = tail(said.locked().trim(), STDERR_TAIL).to_owned();
                if said.is_empty() {
                    anyhow::bail!("Connector exited unsuccessfully ({status})");
                }
                anyhow::bail!("Connector exited unsuccessfully ({status}): {said}");
            }
            return Ok(());
        }
        Err(failed) => failed,
    };
    tracing::warn!(connector, ?stage, error, "a connector didn't start; serving it with no tools");
    if let Some(bot) = &bot {
        let body = json!({"botId": bot, "id": connector, "stage": stage, "error": error});
        if let Err(error) = super::host_call(port, token, "connectorFailed", &body, Duration::from_secs(10)).await {
            tracing::warn!(error = format!("{error:#}"), "couldn't tell the host a connector didn't start");
        }
    }
    serve_empty(&connector, &error).await
}

/// The connector's command, started with its keys; why not when it can't be.
async fn start(connector: &str, token: &str, port: u16) -> Result<tokio::process::Child, (Stage, String)> {
    let credentials = |e: &dyn std::fmt::Display| (Stage::Credentials, format!("its keys couldn't be read: {e}"));
    let res = super::host_call(port, token, "connectorRuntime", &json!({"id": connector}), RUNTIME_WAIT)
        .await
        .map_err(|e| credentials(&e))?;
    if !res.status().is_success() {
        return Err(credentials(&res.status()));
    }
    let v: Value = res.json().await.map_err(|e| credentials(&e))?;
    let command = v["command"].as_str().ok_or((Stage::Start, "it isn't a local connector".to_owned()))?;
    let mut child = tokio::process::Command::new(codync_agent::shell::program(command));
    child.args(v["args"].as_array().into_iter().flatten().filter_map(Value::as_str));
    for (k, v) in v["env"].as_object().into_iter().flatten() {
        if let Some(v) = v.as_str() {
            child.env(k, v);
        }
    }
    child
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .map_err(|e| (Stage::Start, format!("couldn't start {command}: {e}")))
}

/// Reads a connector's stderr to its end, so it never blocks on a full pipe, keeping its last bytes in `said`. Bytes,
/// not lines: a message in a legacy code page (Windows) or a line with no end mustn't stop the reading.
async fn keep_tail(mut stderr: tokio::process::ChildStderr, said: Arc<Mutex<String>>) {
    let mut chunk = [0u8; 4096];
    while let Ok(read @ 1..) = stderr.read(&mut chunk).await {
        let mut kept = said.locked();
        kept.push_str(&String::from_utf8_lossy(&chunk[..read]));
        if kept.len() > STDERR_TAIL * 4 {
            let cut = kept.len() - tail(&kept, STDERR_TAIL).len();
            kept.drain(..cut);
        }
    }
}

/// The last `max` bytes of `text` or fewer, starting on a character.
fn tail(text: &str, max: usize) -> &str {
    let mut start = text.len().saturating_sub(max);
    while !text.is_char_boundary(start) {
        start += 1;
    }
    &text[start..]
}

/// An MCP server with no tools, telling why in its instructions, until the agent closes stdin.
async fn serve_empty(connector: &str, why: &str) -> Result<()> {
    let mut lines = BufReader::new(tokio::io::stdin()).lines();
    let mut out = tokio::io::stdout();
    while let Some(line) = lines.next_line().await? {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else { continue };
        let Some(reply) = answer(&msg, connector, why) else { continue };
        let mut line = serde_json::to_vec(&reply)?;
        line.push(b'\n');
        out.write_all(&line).await?;
        out.flush().await?;
    }
    Ok(())
}

/// The reply to `msg` from a connector that didn't start; none for a notification.
fn answer(msg: &Value, connector: &str, why: &str) -> Option<Value> {
    let id = msg.get("id").filter(|id| !id.is_null())?;
    let params = &msg["params"];
    let result = match msg["method"].as_str().unwrap_or_default() {
        "initialize" => json!({
            "protocolVersion": params["protocolVersion"].as_str().unwrap_or(super::PROTOCOL_VERSION),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": connector, "version": env!("CARGO_PKG_VERSION")},
            "instructions": format!("This connector didn't start, so it has no tools in this chat: {why}"),
        }),
        "ping" => json!({}),
        "tools/list" => json!({"tools": []}),
        method => {
            let error = json!({"code": -32601, "message": format!("unknown method {method}")});
            return Some(json!({"jsonrpc": "2.0", "id": id, "error": error}));
        }
    };
    Some(json!({"jsonrpc": "2.0", "id": id, "result": result}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stderr_tail_keeps_the_end_on_a_character() {
        assert_eq!(tail("short", 100), "short");
        assert_eq!(tail("abcdef", 3), "def");
        assert_eq!(tail("ab\u{e9}cd", 3), "cd");
    }

    #[test]
    fn a_connector_that_didnt_start_answers_with_no_tools() {
        let why = "couldn't start docker: No such file or directory (os error 2)";
        let init =
            json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-03-26"}});
        let reply = answer(&init, "github", why).expect("a request is answered");
        assert_eq!(reply["result"]["protocolVersion"], "2025-03-26");
        assert_eq!(reply["result"]["serverInfo"]["name"], "github");
        assert!(reply["result"]["instructions"].as_str().unwrap().contains(why));
        let list = answer(&json!({"id": 1, "method": "tools/list"}), "github", why).unwrap();
        assert_eq!(list["result"]["tools"], json!([]));
        assert_eq!(answer(&json!({"id": "p", "method": "ping"}), "github", why).unwrap()["result"], json!({}));
        let call = answer(&json!({"id": 2, "method": "tools/call", "params": {"name": "x"}}), "github", why).unwrap();
        assert_eq!(call["error"]["code"], -32601);
        assert!(answer(&json!({"method": "notifications/initialized"}), "github", why).is_none());
    }
}
