//! `backboard mcp`: a stdio MCP server over the same board file the app shows.
//! Claude Code (or the app itself, through `claude -p`) uses it to read and change tasks.

use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::Path;

use crate::store::{self, Board, Patch, Status, Task};

/// Env var that limits a server to `update_task` on one task (the app's triage runs).
pub const ONLY_ID: &str = "BACKBOARD_ONLY_ID";

pub fn run() {
    let path = store::default_path();
    let only = std::env::var(ONLY_ID).ok().and_then(|v| v.parse().ok());
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        if line.trim().is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Value>(&line) {
            Ok(msg) => handle(&path, only, &msg),
            Err(e) => Some(json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
        };
        if let Some(reply) = reply {
            let _ = writeln!(out, "{reply}");
            let _ = out.flush();
        }
    }
}

fn handle(path: &Path, only: Option<u64>, msg: &Value) -> Option<Value> {
    let id = msg.get("id")?.clone(); // notifications get no reply
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "backboard", "version": env!("CARGO_PKG_VERSION")},
            "instructions": format!("Personal task board split into boards: {}. Statuses: inbox, now (limited per board), waiting, done, wontdo (dropped on purpose). Reuse a board's existing project names; a new name creates the project. When you start real work, first find or add its task and set it to now; set done (or waiting) when you stop.", boards(path))
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools()})),
        "tools/call" => {
            let name = msg["params"]["name"].as_str().unwrap_or("");
            let args = &msg["params"]["arguments"];
            let allowed = only.is_none_or(|id| name == "update_task" && args.get("id").and_then(Value::as_u64) == Some(id));
            let result = if allowed { call(path, name, args) } else { Err(format!("this session may only update task {}", only.unwrap_or(0))) };
            let (text, is_error) = match result {
                Ok(v) => (v, false),
                Err(e) => (e, true),
            };
            Ok(json!({"content": [{"type": "text", "text": text}], "isError": is_error}))
        }
        _ => Err(json!({"code": -32601, "message": format!("unknown method {method}")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

fn boards(path: &Path) -> String {
    let line = |d: &store::BoardDef| {
        let projects: Vec<&str> = d.projects.iter().map(|p| p.name.as_str()).collect();
        format!("{} ({}; projects: {})", d.id, d.name, if projects.is_empty() { "none yet".to_string() } else { projects.join(", ") })
    };
    store::load(path).map(|b| b.boards.iter().map(line).collect::<Vec<_>>().join("; ")).unwrap_or_default()
}

fn fields() -> Value {
    json!({
        "board": {"type": "string", "description": "Board id or name (see the server instructions); defaults to the first board"},
        "title": {"type": "string", "description": "Short imperative title, at most 70 characters"},
        "project": {"type": "string", "description": "Project on the task's board (see the server instructions); a new name creates it; empty string clears"},
        "requester": {"type": "string", "description": "Who asked; empty string clears"},
        "status": {"type": "string", "enum": ["inbox", "now", "waiting", "done", "wontdo"]},
        "urgent": {"type": "boolean", "description": "Production down, clients affected, or someone blocked right now"},
        "eta_minutes": {"type": "integer", "description": "Promised deadline in minutes from now; 0 clears"},
        "note": {"type": "string", "description": "What it is waiting on, or any short note"},
        "branch": {"type": "string", "description": "Linked git branch as repo:branch; empty string clears"},
        "session": {"type": "string", "description": "Linked Claude Code session id; empty string clears"}
    })
}

fn tools() -> Value {
    let mut add = fields();
    add["source"] = json!({"type": "string", "description": "Raw message the task came from"});
    let mut update = fields();
    update["id"] = json!({"type": "integer"});
    json!([
        {"name": "list_tasks", "description": "List tasks on the board, optionally by status.",
         "inputSchema": {"type": "object", "properties": {"status": {"type": "string", "enum": ["inbox", "now", "waiting", "done", "wontdo"]}, "board": {"type": "string"}}}},
        {"name": "add_task", "description": "Add a task. Status defaults to inbox; now is limited to 3 tasks.",
         "inputSchema": {"type": "object", "properties": add, "required": ["title"]}},
        {"name": "update_task", "description": "Change fields of a task. Only the fields given change.",
         "inputSchema": {"type": "object", "properties": update, "required": ["id"]}}
    ])
}

fn opt_str(args: &Value, key: &str) -> Option<Option<String>> {
    args.get(key).map(|v| v.as_str().map(str::to_string))
}

fn patch(args: &Value) -> Result<Patch, String> {
    let status = match args.get("status").and_then(Value::as_str) {
        Some(s) => Some(Status::parse(s).ok_or(format!("unknown status {s}"))?),
        None => None,
    };
    Ok(Patch {
        title: args.get("title").and_then(Value::as_str).map(str::to_string),
        project: opt_str(args, "project"),
        requester: opt_str(args, "requester"),
        note: opt_str(args, "note"),
        branch: opt_str(args, "branch"),
        session: opt_str(args, "session"),
        board: args.get("board").and_then(Value::as_str).map(str::to_string),
        status,
        urgent: args.get("urgent").and_then(Value::as_bool),
        eta_minutes: args.get("eta_minutes").map(Value::as_i64),
        by_claude: true,
    })
}

pub fn task_json(t: &Task, now: u64) -> Value {
    json!({
        "id": t.id, "board": t.board, "title": t.title, "status": t.status.as_str(), "project": t.project, "requester": t.requester,
        "urgent": t.urgent, "eta_minutes_left": t.eta_left(now).map(|s| s / 60), "note": t.note, "source": t.source, "branch": t.branch, "session": t.session, "worked_minutes": t.worked(now).map(|s| s / 60),
        "age_minutes": now.saturating_sub(t.created) / 60,
    })
}

fn listing(board: &Board, status: Option<Status>, on: Option<String>) -> String {
    let now = store::now();
    let tasks: Vec<Value> = board
        .tasks
        .iter()
        .filter(|t| status.is_none_or(|s| t.status == s) && on.as_ref().is_none_or(|b| &t.board == b))
        .map(|t| task_json(t, now))
        .collect();
    serde_json::to_string_pretty(&tasks).unwrap_or_default()
}

fn call(path: &Path, name: &str, args: &Value) -> Result<String, String> {
    match name {
        "list_tasks" => {
            let status = args.get("status").and_then(Value::as_str).and_then(Status::parse);
            let board = store::load(path).map_err(|e| e.to_string())?;
            let on = match args.get("board").and_then(Value::as_str) {
                Some(key) => Some(board.board_id(key).ok_or(format!("no board named {key}"))?),
                None => None,
            };
            Ok(listing(&board, status, on))
        }
        "add_task" => {
            let p = patch(args)?;
            let title = p.title.clone().filter(|t| !t.trim().is_empty()).ok_or("title is required")?;
            let task = Task {
                board: p.board.clone().unwrap_or_default(),
                title,
                status: p.status.unwrap_or_default(),
                source: args.get("source").and_then(Value::as_str).map(str::to_string),
                claude_touched: true,
                ..Default::default()
            };
            let (board, id) = store::mutate(path, |b| {
                let id = b.add(task)?;
                b.apply(id, Patch { title: None, status: None, board: None, ..p })?;
                Ok(id)
            })
            .map_err(|e| e.to_string())?;
            Ok(format!("added task {id}\n{}", serde_json::to_string_pretty(&task_json(board.get(id).unwrap(), store::now())).unwrap_or_default()))
        }
        "update_task" => {
            let id = args.get("id").and_then(Value::as_u64).ok_or("id is required")?;
            let p = patch(args)?;
            let (board, _) = store::mutate(path, |b| b.apply(id, p)).map_err(|e| e.to_string())?;
            Ok(serde_json::to_string_pretty(&task_json(board.get(id).unwrap(), store::now())).unwrap_or_default())
        }
        _ => Err(format!("unknown tool {name}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_round_trip_through_the_file() {
        let dir = std::env::temp_dir().join(format!("backboard-mcp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("board.json");
        let rpc = |method: &str, params: Value| handle(&path, None, &json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params})).unwrap();
        let only = |params: Value| handle(&path, Some(1), &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})).unwrap();

        assert_eq!(rpc("tools/list", json!({}))["result"]["tools"].as_array().unwrap().len(), 3);
        let r = rpc("tools/call", json!({"name": "add_task", "arguments": {"title": "Fix webhook retries", "project": "API", "eta_minutes": 5}}));
        assert_eq!(r["result"]["isError"], false);
        let r = rpc("tools/call", json!({"name": "update_task", "arguments": {"id": 1, "status": "now", "urgent": true}}));
        assert_eq!(r["result"]["isError"], false);
        let b = store::load(&path).unwrap();
        let t = b.get(1).unwrap();
        assert_eq!((t.status, t.urgent, t.project.as_deref(), t.claude_touched), (Status::Now, true, Some("API"), true));
        assert!(t.eta.is_some());
        let r = rpc("tools/call", json!({"name": "update_task", "arguments": {"id": 99}}));
        assert_eq!(r["result"]["isError"], true);
        assert!(handle(&path, None, &json!({"jsonrpc": "2.0", "method": "notifications/initialized"})).is_none());
        // A triage run may only update its own task.
        assert_eq!(only(json!({"name": "update_task", "arguments": {"id": 1, "note": "ok"}}))["result"]["isError"], false);
        assert_eq!(only(json!({"name": "update_task", "arguments": {"id": 2, "status": "done"}}))["result"]["isError"], true);
        assert_eq!(only(json!({"name": "list_tasks", "arguments": {}}))["result"]["isError"], true);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
