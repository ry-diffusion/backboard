//! "Is there already something for this?": Claude Code sessions and git branches whose
//! words look like a task's. Built once in the background and refreshed now and then.

use std::collections::HashSet;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::UNIX_EPOCH;

use serde_json::Value;

use crate::store::Task;

#[derive(Clone, Debug)]
pub struct Session {
    pub id: String,
    pub cwd: String,
    pub branch: Option<String>,
    pub title: String,
    pub modified: u64,
    keys: HashSet<String>,
}

#[derive(Clone, Debug)]
pub struct Branch {
    pub repo: PathBuf,
    pub name: String,
    pub modified: u64,
    keys: HashSet<String>,
}

impl Branch {
    pub fn repo_name(&self) -> String {
        self.repo.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()
    }

    /// How a linked branch is stored on a task.
    pub fn label(&self) -> String {
        format!("{}:{}", self.repo_name(), self.name)
    }
}

#[derive(Default)]
pub struct Index {
    pub sessions: Vec<Session>,
    pub branches: Vec<Branch>,
}

const STOP: [&str; 40] = [
    "para", "pelo", "pela", "pelos", "como", "quando", "mais", "menos", "todos", "todas", "isso", "essa", "esse", "esta", "este",
    "fazer", "novo", "nova", "novos", "sistema", "corrigir", "arrumar", "colocar", "tirar", "sobre", "with", "from", "that", "this",
    "when", "into", "have", "will", "your", "what", "need", "dele", "dela", "aqui", "ainda",
];

fn fold(c: char) -> char {
    match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'ê' | 'è' => 'e',
        'í' | 'î' => 'i',
        'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ü' => 'u',
        'ç' => 'c',
        c => c,
    }
}

/// Words of four letters or more, lowercased, accents folded, cut to a five-letter stem
/// so "recarregar" meets "recarrega" and "migração" meets "migrar".
pub fn keys(text: &str) -> HashSet<String> {
    text.to_lowercase()
        .chars()
        .map(fold)
        .collect::<String>()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4 && !STOP.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(|w| w.chars().take(5).collect())
        .collect()
}

fn mtime(path: &Path) -> u64 {
    fs::metadata(path).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_secs()).unwrap_or(0)
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// The first real prompt of a session file, plus where it ran.
fn read_session(path: &Path) -> Option<Session> {
    // Only the head of the file: sessions can be hundreds of MB.
    let reader = BufReader::new(File::open(path).ok()?.take(512 * 1024));
    for line in reader.lines().map_while(Result::ok) {
        if !line.contains("\"type\":\"user\"") {
            continue;
        }
        let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
        let content = &v["message"]["content"];
        let text = content.as_str().map(str::to_string).or_else(|| {
            content.as_array().and_then(|parts| parts.iter().find_map(|p| (p["type"] == "text").then(|| p["text"].as_str().unwrap_or("").to_string())))
        })?;
        let text = text.trim();
        // Skip empty prompts, command wrappers and notices; this app's own triage runs are dropped by cwd in sessions().
        if text.is_empty()
            || text.starts_with('<')
            || text.starts_with("Caveat:")
        {
            continue;
        }
        let cwd = v["cwd"].as_str().unwrap_or("").to_string();
        let branch = v["gitBranch"].as_str().filter(|b| !b.is_empty() && *b != "HEAD").map(str::to_string);
        let title: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(180).collect();
        let mut k = keys(&title);
        k.extend(keys(branch.as_deref().unwrap_or("")));
        k.extend(keys(&cwd.rsplit('/').next().unwrap_or("").replace(['-', '.', '_'], " ")));
        return Some(Session {
            id: path.file_stem()?.to_string_lossy().to_string(),
            cwd,
            branch,
            title,
            modified: mtime(path),
            keys: k,
        });
    }
    None
}

fn sessions() -> Vec<Session> {
    let mut out = Vec::new();
    let Ok(projects) = fs::read_dir(home().join(".claude/projects")) else { return out };
    for project in projects.flatten() {
        let Ok(files) = fs::read_dir(project.path()) else { continue };
        for f in files.flatten() {
            let p = f.path();
            if p.extension().is_some_and(|e| e == "jsonl") {
                if let Some(s) = read_session(&p) {
                    // Skip this app's own triage runs and Claude's title-generation helpers.
                    if !s.cwd.contains("Application Support/Backboard") && !s.cwd.contains("background-tasks") {
                        out.push(s);
                    }
                }
            }
        }
    }
    out
}

fn repos(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if dir.join(".git").exists() {
        out.push(dir.to_path_buf());
    }
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().to_string();
        if e.path().is_dir() && !name.starts_with('.') && !["node_modules", "target", "dist", "build", "vendor"].contains(&name.as_str()) {
            repos(&e.path(), depth - 1, out);
        }
    }
}

fn branches() -> Vec<Branch> {
    let mut list = Vec::new();
    repos(&home().join("git"), 3, &mut list);
    let mut out = Vec::new();
    for repo in list {
        let Ok(o) = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["for-each-ref", "--format=%(refname:short)%09%(committerdate:unix)", "refs/heads"])
            .output()
        else {
            continue;
        };
        let repo_keys = keys(&repo.file_name().map(|n| n.to_string_lossy().replace(['-', '.', '_'], " ")).unwrap_or_default());
        for line in String::from_utf8_lossy(&o.stdout).lines() {
            let Some((name, when)) = line.split_once('\t') else { continue };
            if ["main", "master", "develop", "production", "staging"].contains(&name) {
                continue;
            }
            let mut k = keys(&name.replace(['/', '-', '_', '.'], " "));
            k.extend(repo_keys.iter().cloned());
            out.push(Branch { repo: repo.clone(), name: name.to_string(), modified: when.trim().parse().unwrap_or(0), keys: k });
        }
    }
    out
}

pub fn build() -> Index {
    Index { sessions: sessions(), branches: branches() }
}

/// Best matches for a task: at least two shared word stems, most shared first, then most recent.
pub fn matches<'a>(index: &'a Index, task: &Task) -> (Vec<&'a Session>, Vec<&'a Branch>) {
    let mut q = keys(&task.title);
    q.extend(keys(task.project.as_deref().unwrap_or("")));
    let score = |k: &HashSet<String>| q.intersection(k).count();
    let mut s: Vec<(usize, &Session)> = index.sessions.iter().map(|x| (score(&x.keys), x)).filter(|(n, _)| *n >= 2).collect();
    s.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.modified.cmp(&a.1.modified)));
    let mut b: Vec<(usize, &Branch)> = index.branches.iter().map(|x| (score(&x.keys), x)).filter(|(n, _)| *n >= 2).collect();
    b.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.modified.cmp(&a.1.modified)));
    (s.into_iter().take(4).map(|x| x.1).collect(), b.into_iter().take(4).map(|x| x.1).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test real_board -- --ignored --nocapture` prints matches for the real board.
    #[test]
    #[ignore]
    fn real_board() {
        let board = crate::store::load(&crate::store::default_path()).unwrap();
        let index = build();
        println!("{} sessions, {} branches", index.sessions.len(), index.branches.len());
        for task in &board.tasks {
            let (s, b) = matches(&index, task);
            println!("\nBB-{} {}", task.id, task.title);
            for x in s {
                println!("   S {} | {} | {}", &x.id[..8], x.branch.as_deref().unwrap_or("-"), x.title.chars().take(90).collect::<String>());
            }
            for x in b {
                println!("   B {}", x.label());
            }
        }
    }

    #[test]
    fn stems_fold_accents_and_drop_noise() {
        let k = keys("Migração das rotas: recarregar o cache pelo proxy #21");
        assert!(k.contains("migra") && k.contains("rotas") && k.contains("recar") && k.contains("cache") && k.contains("proxy"));
        assert!(!k.contains("pelo"));
    }

    #[test]
    fn a_session_needs_two_shared_stems() {
        let s = |title: &str| Session { id: "x".into(), cwd: String::new(), branch: None, title: title.into(), modified: 0, keys: keys(title) };
        let index = Index { sessions: vec![s("Cache abre em outra sessão ao recarregar a aba"), s("Cache design tokens")], branches: vec![] };
        let task = Task { title: "Cache abre em outra sessão ao recarregar".into(), ..Default::default() };
        let (found, _) = matches(&index, &task);
        assert_eq!(found.len(), 1);
        assert!(found[0].title.contains("recarregar"));
    }
}
