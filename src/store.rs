//! The board on disk: one JSON file shared by the app and the MCP server.
//! Every write takes a file lock and re-reads, so the two processes never clobber each other.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// At most this many tasks may sit in "Now" at once.
pub const WIP_LIMIT: usize = 3;

/// Colors offered for boards; new boards take the next one.
pub const BOARD_COLORS: [u32; 7] = [0x0A84FF, 0x30B07A, 0xFF9F0A, 0xBF5AF2, 0xFF375F, 0x40C8E0, 0xAC8E68];

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct BoardDef {
    pub id: String,
    pub name: String,
    pub color: u32,
    /// How many tasks may sit in Now at once.
    pub wip: usize,
    pub projects: Vec<ProjectDef>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Default)]
#[serde(default)]
pub struct ProjectDef {
    /// Stable within its board, so a rename keeps pointing at the same project.
    pub id: u32,
    pub name: String,
    /// None: the app picks a color from the name.
    pub color: Option<u32>,
}

impl BoardDef {
    /// The project with this name, ignoring case.
    pub fn project(&self, name: &str) -> Option<&ProjectDef> {
        let name = name.to_lowercase();
        self.projects.iter().find(|p| p.name.to_lowercase() == name)
    }

    fn push_project(&mut self, name: &str) {
        let id = self.projects.iter().map(|p| p.id).max().unwrap_or(0) + 1;
        self.projects.push(ProjectDef { id, name: name.to_string(), color: None });
    }
}

impl Default for BoardDef {
    fn default() -> Self {
        Self { id: String::new(), name: String::new(), color: BOARD_COLORS[0], wip: WIP_LIMIT, projects: Vec::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default, Hash)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    #[default]
    Inbox,
    Now,
    Waiting,
    Done,
    /// Dropped on purpose: closed without doing it.
    #[serde(rename = "wontdo")]
    WontDo,
}

impl Status {
    pub const ALL: [Status; 5] = [Status::Inbox, Status::Now, Status::Waiting, Status::Done, Status::WontDo];
    /// The board's columns; won't-do cards live in the Done column.
    pub const COLUMNS: [Status; 4] = [Status::Inbox, Status::Now, Status::Waiting, Status::Done];

    pub fn is_closed(self) -> bool {
        matches!(self, Status::Done | Status::WontDo)
    }

    /// Index of the column a status is shown in.
    pub fn column(self) -> usize {
        match self {
            Status::Inbox => 0,
            Status::Now => 1,
            Status::Waiting => 2,
            Status::Done | Status::WontDo => 3,
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.as_str() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Status::Inbox => "inbox",
            Status::Now => "now",
            Status::Waiting => "waiting",
            Status::Done => "done",
            Status::WontDo => "wontdo",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
#[serde(default)]
pub struct Task {
    pub id: u64,
    pub title: String,
    pub project: Option<String>,
    pub requester: Option<String>,
    pub status: Status,
    pub urgent: bool,
    /// Promised deadline, unix seconds.
    pub eta: Option<u64>,
    pub note: Option<String>,
    /// The raw message the task was created from.
    pub source: Option<String>,
    pub created: u64,
    pub updated: u64,
    pub done_at: Option<u64>,
    /// Claude changed this task and the user has not looked at it yet.
    pub claude_touched: bool,
    /// Linked git branch, as "repo:branch".
    pub branch: Option<String>,
    /// Linked Claude Code session id.
    pub session: Option<String>,
    /// Id of the board the task lives on.
    pub board: String,
    /// Status changes as (unix secs, status entered). Empty for tasks from before time tracking.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<(u64, Status)>,
}

impl Task {
    /// Seconds until the promised ETA; negative when late.
    pub fn eta_left(&self, now: u64) -> Option<i64> {
        self.eta.map(|e| e as i64 - now as i64)
    }

    /// Seconds spent in `status` within [from, to); the last stint runs until `now`.
    pub fn time_in(&self, status: Status, from: u64, to: u64, now: u64) -> u64 {
        let h = &self.history;
        (0..h.len()).filter(|&i| h[i].1 == status).map(|i| h.get(i + 1).map_or(now, |n| n.0).min(to).saturating_sub(h[i].0.max(from))).sum()
    }

    /// Time worked, i.e. spent in Now; None for tasks from before time tracking.
    pub fn worked(&self, now: u64) -> Option<u64> {
        (!self.history.is_empty()).then(|| self.time_in(Status::Now, 0, u64::MAX, now))
    }

    /// Open-column stints in order as (status, secs), repeats merged.
    pub fn stints(&self, now: u64) -> Vec<(Status, u64)> {
        let mut out: Vec<(Status, u64)> = Vec::new();
        for (i, &(at, s)) in self.history.iter().enumerate() {
            let secs = self.history.get(i + 1).map_or(now, |n| n.0).saturating_sub(at);
            if s.is_closed() || secs == 0 {
                continue;
            }
            match out.last_mut() {
                Some((last, d)) if *last == s => *d += secs,
                _ => out.push((s, secs)),
            }
        }
        out
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Board {
    pub version: u32,
    pub next_id: u64,
    pub lang: Option<String>,
    pub tasks: Vec<Task>,
    pub boards: Vec<BoardDef>,
    /// Board the app shows.
    pub current: Option<String>,
    /// Days a finished task stays in the Done column.
    pub done_days: u64,
}

impl Default for Board {
    fn default() -> Self {
        Self { version: 1, next_id: 1, lang: None, tasks: Vec::new(), boards: Vec::new(), current: None, done_days: 7 }
    }
}

/// A partial update. Outer `None` leaves a field alone; for optional fields `Some(None)` clears it.
#[derive(Default, Clone, Debug)]
pub struct Patch {
    pub title: Option<String>,
    pub project: Option<Option<String>>,
    pub requester: Option<Option<String>>,
    pub status: Option<Status>,
    pub urgent: Option<bool>,
    /// Minutes from now.
    pub eta_minutes: Option<Option<i64>>,
    pub note: Option<Option<String>>,
    pub branch: Option<Option<String>>,
    pub session: Option<Option<String>>,
    /// Board id or name.
    pub board: Option<String>,
    pub by_claude: bool,
}

#[derive(Debug, PartialEq)]
pub enum Error {
    WipFull,
    NotFound(u64),
    UnknownBoard(String),
    /// Only empty boards can be removed, and the last one stays.
    BoardInUse,
    /// Another project on the board already has this name (or it is empty).
    ProjectTaken(String),
    Corrupt(String),
    Io(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::WipFull => write!(f, "\"now\" is full on this board; finish or park a task first"),
            Error::UnknownBoard(b) => write!(f, "no board named {b}"),
            Error::BoardInUse => write!(f, "only an empty board can be removed, and one board must remain"),
            Error::ProjectTaken(n) => write!(f, "a project named \"{n}\" already exists on this board"),
            Error::NotFound(id) => write!(f, "task {id} not found"),
            Error::Corrupt(e) => write!(f, "board file is not valid JSON, refusing to overwrite it: {e}"),
            Error::Io(e) => write!(f, "{e}"),
        }
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error::Io(e.to_string())
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn clean(s: Option<String>) -> Option<String> {
    s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

impl Board {
    pub fn get(&self, id: u64) -> Option<&Task> {
        self.tasks.iter().find(|t| t.id == id)
    }

    pub fn count(&self, status: Status) -> usize {
        self.tasks.iter().filter(|t| t.status == status).count()
    }

    pub fn count_in(&self, board: &str, status: Status) -> usize {
        self.tasks.iter().filter(|t| t.board == board && t.status == status).count()
    }

    pub fn wip(&self, board: &str) -> usize {
        self.boards.iter().find(|b| b.id == board).map_or(WIP_LIMIT, |b| b.wip)
    }

    fn now_full(&self, board: &str) -> bool {
        self.count_in(board, Status::Now) >= self.wip(board)
    }

    /// Board id for an id or a name, ignoring case.
    pub fn board_id(&self, key: &str) -> Option<String> {
        let key = key.trim().to_lowercase();
        self.boards.iter().find(|b| b.id == key || b.name.to_lowercase() == key).map(|b| b.id.clone())
    }

    fn resolve_board(&self, key: &str) -> Result<String, Error> {
        if key.trim().is_empty() {
            return Ok(self.boards.first().map(|b| b.id.clone()).unwrap_or_default());
        }
        self.board_id(key).ok_or_else(|| Error::UnknownBoard(key.to_string()))
    }

    /// Boards came after tasks: a fresh or pre-boards file gets Work and Personal, and stray tasks go to the first board.
    pub fn ensure_boards(&mut self) {
        let migrating = self.boards.is_empty();
        if migrating {
            self.boards = vec![
                BoardDef { id: "work".into(), name: "Work".into(), ..Default::default() },
                BoardDef { id: "personal".into(), name: "Personal".into(), color: BOARD_COLORS[1], ..Default::default() },
            ];
        }
        let ids: Vec<String> = self.boards.iter().map(|b| b.id.clone()).collect();
        for t in self.tasks.iter_mut().filter(|t| !ids.contains(&t.board)) {
            t.board = if migrating && matches!(t.requester.as_deref(), Some("Personal" | "Pessoal")) { "personal" } else { ids[0].as_str() }.to_string();
        }
        // Every project a task names exists on its board, spelled the board's way.
        for t in &mut self.tasks {
            let (Some(name), Some(b)) = (t.project.clone(), self.boards.iter_mut().find(|b| b.id == t.board)) else { continue };
            match b.project(&name) {
                Some(p) => t.project = Some(p.name.clone()),
                None => b.push_project(&name),
            }
        }
    }

    fn board_mut(&mut self, id: &str) -> Result<&mut BoardDef, Error> {
        self.boards.iter_mut().find(|b| b.id == id).ok_or_else(|| Error::UnknownBoard(id.to_string()))
    }

    /// Adds an empty project, numbering the name if it is taken, and returns the name.
    pub fn add_project(&mut self, board: &str, name: &str) -> Result<String, Error> {
        let b = self.board_mut(board)?;
        let base = name.trim();
        let mut name = base.to_string();
        for n in 2.. {
            if b.project(&name).is_none() {
                break;
            }
            name = format!("{base} {n}");
        }
        b.push_project(&name);
        Ok(name)
    }

    /// Renames a project and every task that uses it; an empty or taken name is refused.
    pub fn rename_project(&mut self, board: &str, id: u32, name: &str) -> Result<(), Error> {
        let name = name.trim().to_string();
        let b = self.board_mut(board)?;
        if name.is_empty() || b.project(&name).is_some_and(|p| p.id != id) {
            return Err(Error::ProjectTaken(name));
        }
        let Some(p) = b.projects.iter_mut().find(|p| p.id == id) else { return Ok(()) };
        let old = std::mem::replace(&mut p.name, name.clone());
        for t in self.tasks.iter_mut().filter(|t| t.board == board && t.project.as_deref() == Some(old.as_str())) {
            t.project = Some(name.clone());
        }
        Ok(())
    }

    /// Removes a project; its tasks stay, without a project.
    pub fn remove_project(&mut self, board: &str, id: u32) -> Result<(), Error> {
        let b = self.board_mut(board)?;
        let Some(i) = b.projects.iter().position(|p| p.id == id) else { return Ok(()) };
        let old = b.projects.remove(i).name;
        for t in self.tasks.iter_mut().filter(|t| t.board == board && t.project.as_deref() == Some(old.as_str())) {
            t.project = None;
        }
        Ok(())
    }

    /// Adds a board and returns its id.
    pub fn add_board(&mut self, name: &str) -> String {
        let slug: String = name.trim().to_lowercase().chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).collect();
        let base = if slug.is_empty() { "board".to_string() } else { slug };
        let mut id = base.clone();
        for n in 2.. {
            if !self.boards.iter().any(|b| b.id == id) {
                break;
            }
            id = format!("{base}-{n}");
        }
        let color = BOARD_COLORS[self.boards.len() % BOARD_COLORS.len()];
        self.boards.push(BoardDef { id: id.clone(), name: name.trim().to_string(), color, ..Default::default() });
        id
    }

    pub fn remove_board(&mut self, id: &str) -> Result<(), Error> {
        if self.boards.len() <= 1 || self.tasks.iter().any(|t| t.board == id) {
            return Err(Error::BoardInUse);
        }
        self.boards.retain(|b| b.id != id);
        Ok(())
    }

    pub fn add(&mut self, mut task: Task) -> Result<u64, Error> {
        task.board = self.resolve_board(&task.board)?;
        if task.status == Status::Now && self.now_full(&task.board) {
            return Err(Error::WipFull);
        }
        let ts = now();
        task.id = self.next_id;
        self.next_id += 1;
        task.created = ts;
        task.updated = ts;
        task.done_at = task.status.is_closed().then_some(ts);
        task.history = vec![(ts, task.status)];
        task.project = clean(task.project);
        task.requester = clean(task.requester);
        self.tasks.push(task);
        Ok(self.next_id - 1)
    }

    pub fn apply(&mut self, id: u64, p: Patch) -> Result<(), Error> {
        let (cur_status, cur_board) = self.get(id).map(|t| (t.status, t.board.clone())).ok_or(Error::NotFound(id))?;
        let board = match &p.board {
            Some(key) => self.resolve_board(key)?,
            None => cur_board.clone(),
        };
        let status = p.status.unwrap_or(cur_status);
        if status == Status::Now && (cur_status != Status::Now || board != cur_board) && self.now_full(&board) {
            return Err(Error::WipFull);
        }
        let ts = now();
        let t = self.tasks.iter_mut().find(|t| t.id == id).ok_or(Error::NotFound(id))?;
        if let Some(title) = p.title.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
            t.title = title;
        }
        if let Some(v) = p.project {
            t.project = clean(v);
        }
        if let Some(v) = p.requester {
            t.requester = clean(v);
        }
        if let Some(v) = p.note {
            t.note = clean(v);
        }
        if let Some(v) = p.branch {
            t.branch = clean(v);
        }
        if let Some(v) = p.session {
            t.session = clean(v);
        }
        if let Some(v) = p.urgent {
            t.urgent = v;
        }
        if let Some(v) = p.eta_minutes {
            t.eta = v.filter(|m| *m > 0).map(|m| ts + m as u64 * 60);
        }
        if let Some(s) = p.status {
            if s != t.status {
                t.done_at = s.is_closed().then_some(ts);
                t.status = s;
                t.history.push((ts, s));
            }
        }
        t.board = board;
        if p.by_claude {
            t.claude_touched = true;
        }
        t.updated = ts;
        Ok(())
    }

    /// Starts the clock on open tasks from before time tracking: Now counts from `ts`, other columns from creation.
    pub fn track(&mut self, ts: u64) {
        for t in self.tasks.iter_mut().filter(|t| t.history.is_empty() && !t.status.is_closed()) {
            t.history.push((if t.status == Status::Now { ts } else { t.created }, t.status));
        }
    }

    pub fn mark_seen(&mut self, id: u64) {
        if let Some(t) = self.tasks.iter_mut().find(|t| t.id == id) {
            t.claude_touched = false;
        }
    }

    pub fn remove(&mut self, id: u64) -> Option<Task> {
        let i = self.tasks.iter().position(|t| t.id == id)?;
        Some(self.tasks.remove(i))
    }
}

/// `BACKBOARD_FILE` wins; otherwise the platform's app-data folder.
pub fn default_path() -> PathBuf {
    if let Some(p) = std::env::var_os("BACKBOARD_FILE") {
        return PathBuf::from(p);
    }
    let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support/Backboard/board.json")
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home.join(".local/share")).join("backboard/board.json")
    }
}

pub fn load(path: &Path) -> Result<Board, Error> {
    let mut board: Board = match fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Board::default(),
        Err(e) => return Err(e.into()),
        // An empty file is a cut-off write, not a new board: saving over it would lose everything.
        Ok(s) if s.trim().is_empty() => return Err(Error::Corrupt("the file is empty".into())),
        Ok(s) => serde_json::from_str(&s).map_err(|e| Error::Corrupt(e.to_string()))?,
    };
    board.ensure_boards();
    Ok(board)
}

/// Locks the board, re-reads it, applies `f` and writes it back atomically.
pub fn mutate<R>(path: &Path, f: impl FnOnce(&mut Board) -> Result<R, Error>) -> Result<(Board, R), Error> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let lock = OpenOptions::new().create(true).truncate(false).write(true).open(path.with_extension("lock"))?;
    lock.lock()?;
    let mut board = load(path)?;
    board.track(now());
    let out = f(&mut board)?;
    board.ensure_boards();
    let tmp = path.with_extension("json.tmp");
    let mut file = fs::File::create(&tmp)?;
    file.write_all(&serde_json::to_vec_pretty(&board).map_err(|e| Error::Io(e.to_string()))?)?;
    file.sync_all()?; // on disk before the rename, so a crash can't leave an empty board.json
    fs::rename(&tmp, path)?;
    Ok((board, out))
}

pub fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn task(title: &str, status: Status) -> Task {
        Task { title: title.into(), status, ..Default::default() }
    }

    #[test]
    fn wip_limit_holds_on_add_and_move() {
        let mut b = Board::default();
        for i in 0..WIP_LIMIT {
            b.add(task(&format!("t{i}"), Status::Now)).unwrap();
        }
        assert_eq!(b.add(task("extra", Status::Now)), Err(Error::WipFull));
        let id = b.add(task("waiting", Status::Inbox)).unwrap();
        assert_eq!(b.apply(id, Patch { status: Some(Status::Now), ..Default::default() }), Err(Error::WipFull));
        // A task already in Now can still be edited.
        b.apply(1, Patch { status: Some(Status::Now), title: Some("ok".into()), ..Default::default() }).unwrap();
        assert_eq!(b.get(1).unwrap().title, "ok");
    }

    #[test]
    fn done_sets_and_clears_done_at_and_eta_zero_clears() {
        let mut b = Board::default();
        let id = b.add(task("x", Status::Inbox)).unwrap();
        b.apply(id, Patch { status: Some(Status::Done), eta_minutes: Some(Some(5)), ..Default::default() }).unwrap();
        assert!(b.get(id).unwrap().done_at.is_some());
        assert!(b.get(id).unwrap().eta.is_some());
        b.apply(id, Patch { status: Some(Status::Inbox), eta_minutes: Some(Some(0)), ..Default::default() }).unwrap();
        assert!(b.get(id).unwrap().done_at.is_none());
        assert!(b.get(id).unwrap().eta.is_none());
    }

    #[test]
    fn boards_split_old_files_and_keep_their_own_wip() {
        let mut b = Board::default();
        b.tasks.push(Task { id: 1, requester: Some("Personal".into()), ..Default::default() });
        b.tasks.push(Task { id: 2, requester: Some("Alex".into()), ..Default::default() });
        b.ensure_boards();
        assert_eq!((b.tasks[0].board.as_str(), b.tasks[1].board.as_str()), ("personal", "work"));

        for _ in 0..WIP_LIMIT {
            b.add(Task { title: "w".into(), status: Status::Now, ..Default::default() }).unwrap();
        }
        assert_eq!(b.add(Task { status: Status::Now, ..Default::default() }), Err(Error::WipFull));
        let p = b.add(Task { board: "Personal".into(), status: Status::Now, ..Default::default() }).unwrap();
        assert_eq!(b.get(p).unwrap().board, "personal");
        assert_eq!(b.apply(p, Patch { board: Some("work".into()), ..Default::default() }), Err(Error::WipFull));
        assert_eq!(b.add(Task { board: "nope".into(), ..Default::default() }), Err(Error::UnknownBoard("nope".into())));

        let e = b.add_board("Study");
        assert_eq!((e.as_str(), b.add_board("Study").as_str()), ("study", "study-2"));
        b.apply(p, Patch { board: Some("Study".into()), ..Default::default() }).unwrap();
        assert_eq!(b.remove_board("study"), Err(Error::BoardInUse));
        assert_eq!(b.remove_board("study-2"), Ok(()));
    }

    #[test]
    fn projects_are_registered_renamed_and_removed_per_board() {
        let mut b = Board::default();
        b.tasks.push(Task { id: 1, project: Some("API".into()), ..Default::default() });
        b.tasks.push(Task { id: 2, project: Some("api".into()), ..Default::default() });
        b.ensure_boards();
        assert_eq!(b.boards[0].projects.len(), 1);
        assert_eq!(b.tasks[1].project.as_deref(), Some("API"));

        assert_eq!(b.add_project("work", "Web").unwrap(), "Web");
        assert_eq!(b.add_project("work", "web").unwrap(), "web 2");
        let api = b.boards[0].project("API").unwrap().id;
        assert_eq!(b.rename_project("work", api, "WEB"), Err(Error::ProjectTaken("WEB".into())));
        assert_eq!(b.rename_project("work", api, " "), Err(Error::ProjectTaken("".into())));
        b.rename_project("work", api, "API Gateway").unwrap();
        assert!(b.tasks.iter().all(|t| t.project.as_deref() == Some("API Gateway")));
        b.remove_project("work", api).unwrap();
        assert!(b.tasks.iter().all(|t| t.project.is_none()));
        assert!(b.boards[1].projects.is_empty());
    }

    #[test]
    fn worked_time_counts_only_now_stints() {
        let t = Task {
            history: vec![(0, Status::Inbox), (100, Status::Now), (160, Status::Waiting), (400, Status::Now), (430, Status::Done)],
            ..Default::default()
        };
        assert_eq!(t.worked(1000), Some(90));
        assert_eq!(t.time_in(Status::Now, 150, 410, 1000), 20);
        assert_eq!(t.stints(1000), vec![(Status::Inbox, 100), (Status::Now, 60), (Status::Waiting, 240), (Status::Now, 30)]);
        assert_eq!(Task::default().worked(1000), None);

        let mut b = Board::default();
        b.tasks.push(Task { status: Status::Now, created: 5, ..Default::default() });
        b.tasks.push(Task { status: Status::Inbox, created: 5, ..Default::default() });
        b.tasks.push(Task { status: Status::Done, created: 5, ..Default::default() });
        b.track(50);
        assert_eq!((b.tasks[0].history.clone(), b.tasks[1].history.clone()), (vec![(50, Status::Now)], vec![(5, Status::Inbox)]));
        assert!(b.tasks[2].history.is_empty());
    }

    #[test]
    fn wont_do_closes_and_round_trips_as_wontdo() {
        let mut b = Board::default();
        let id = b.add(task("x", Status::Inbox)).unwrap();
        b.apply(id, Patch { status: Some(Status::WontDo), ..Default::default() }).unwrap();
        assert!(b.get(id).unwrap().done_at.is_some());
        let json = serde_json::to_string(&b).unwrap();
        assert!(json.contains("\"wontdo\""));
        assert_eq!(Status::parse("wontdo"), Some(Status::WontDo));
    }

    #[test]
    fn mutate_round_trips_and_refuses_corrupt_files() {
        let dir = std::env::temp_dir().join(format!("backboard-test-{}", std::process::id()));
        let path = dir.join("board.json");
        let _ = fs::remove_dir_all(&dir);
        let (_, id) = mutate(&path, |b| b.add(task("hello", Status::Inbox))).unwrap();
        assert_eq!(load(&path).unwrap().get(id).unwrap().title, "hello");
        fs::write(&path, "{ not json").unwrap();
        assert!(matches!(mutate(&path, |b| b.add(task("x", Status::Inbox))), Err(Error::Corrupt(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "{ not json");
        fs::write(&path, "").unwrap();
        assert!(matches!(mutate(&path, |b| b.add(task("x", Status::Inbox))), Err(Error::Corrupt(_))));
        assert_eq!(fs::read_to_string(&path).unwrap(), "");
        let _ = fs::remove_dir_all(&dir);
    }
}
