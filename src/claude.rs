//! Runs the Claude Code CLI headless. Triage goes through this app's own MCP server,
//! so Claude edits the board with the same tools it gets in a normal Claude Code session.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::i18n::Lang;
use crate::store::Task;

/// Apps opened from Finder get a minimal PATH, so look in the usual install places too.
pub fn find() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    dirs.extend([home.join(".local/bin"), home.join(".claude/local"), "/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    dirs.into_iter().map(|d| d.join("claude")).find(|p| p.is_file())
}

/// The one-liner that registers this board with Claude Code.
pub fn install_command() -> String {
    let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_else(|_| "backboard".into());
    format!("claude mcp add backboard --scope user -- '{exe}' mcp")
}

/// Runs one prompt whose only tool is `update_task` on task `id`: the prompt carries text from other people,
/// so whatever it says, Claude can't touch the rest of the board.
fn run(bin: &Path, board: &Path, prompt: &str, id: u64) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let env = serde_json::json!({"BACKBOARD_FILE": board, crate::mcp::ONLY_ID: id.to_string()});
    let config = serde_json::json!({"mcpServers": {"backboard": {"command": exe, "args": ["mcp"], "env": env}}});
    let mut cmd = Command::new(bin);
    cmd.args(["-p", prompt, "--model", "haiku", "--output-format", "text"]);
    cmd.args(["--mcp-config", &config.to_string(), "--strict-mcp-config", "--allowedTools", "mcp__backboard__update_task"]);
    // Run from the data folder so no project's CLAUDE.md leaks into these prompts.
    if let Some(dir) = board.parent() {
        cmd.current_dir(dir);
    }
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| e.to_string())?;
    // Read while it runs: a full pipe would block Claude until the timeout.
    let drain = |pipe: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut s = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut s);
            }
            s
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn Read + Send>));
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child.try_wait().map_err(|e| e.to_string())? {
            break s;
        }
        if started.elapsed() > Duration::from_secs(180) {
            let _ = child.kill();
            return Err("Claude took longer than 3 minutes".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let (out, err) = (out.join().unwrap_or_default(), err.join().unwrap_or_default());
    if status.success() {
        Ok(out.trim().to_string())
    } else {
        let msg = if err.trim().is_empty() { out } else { err };
        Err(msg.lines().last().unwrap_or("claude failed").trim().to_string())
    }
}

/// `projects`: the projects of the task's board, the only ones Claude may pick.
pub fn triage(bin: &Path, board: &Path, task: &Task, projects: &[String], lang: Lang) -> Result<String, String> {
    let language = match lang {
        Lang::Pt => "Brazilian Portuguese",
        Lang::En => "English",
    };
    let raw = task.source.as_deref().unwrap_or(&task.title);
    let prompt = format!(
        "You triage one incoming request on a developer's personal task board.\n\
         Known projects: {known}.\n\
         Task id: {id}\nRaw message:\n<<<\n{raw}\n>>>\n\
         Call the backboard update_task tool exactly once for id {id} with: title (short imperative, at most 70 characters, in {language}), \
         project (one of the known names; omit if unclear), requester (the person's name if visible), \
         urgent (true only if production is down, clients are affected, or someone is blocked right now), \
         eta_minutes (only if a deadline was explicitly promised). Then reply with just: ok",
        id = task.id,
        known = if projects.is_empty() { "none".to_string() } else { projects.join(", ") },
    );
    run(bin, board, &prompt, task.id)
}
