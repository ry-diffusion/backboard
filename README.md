<div align="center">

<img src="assets/icon.png" alt="Backboard app icon" width="112" height="112" />

# Backboard

**A native, local-first personal kanban board for macOS — built for chaotic engineering days.**

*Capture any request in one line. Cap your focus at 3 active tasks. Track promised ETAs. Let Claude Code read and update your board over MCP.*

<p>
  <a href="#build--install"><img src="https://img.shields.io/badge/macOS-13%2B-000000?style=flat-square&logo=apple&logoColor=white" alt="macOS 13+" /></a>
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Rust-GPUI-CE422B?style=flat-square&logo=rust&logoColor=white" alt="Rust + GPUI" /></a>
  <a href="#claude-code--mcp"><img src="https://img.shields.io/badge/MCP-stdio%20server-0A84FF?style=flat-square" alt="Built-in MCP Server" /></a>
  <a href="#i18n"><img src="https://img.shields.io/badge/i18n-EN%20%7C%20PT--BR-30B07A?style=flat-square" alt="English and Portuguese" /></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-6E7681?style=flat-square" alt="MIT License" /></a>
</p>

[Why Backboard](#why-backboard) · [Features](#features) · [Architecture](#architecture) · [Claude Code & MCP](#claude-code--mcp) · [Keyboard Shortcuts](#keyboard-shortcuts) · [Build & Install](#build--install)

</div>

---

## Why Backboard

Team issue trackers are great for roadmaps, sprints, and planning. They are terrible when ten chat pings, two production incidents, and a Slack thread hit you at once.

**Backboard** is a fast, quiet personal intake buffer that sits between incoming chaos and real work:

1. **Never interrupt** — no popups, notification badges, or sounds. The board only speaks when you look at it.
2. **One line in, task out** — paste a chat message or type a sentence; zero required fields.
3. **Three things now, everything else waits** — a hard per-board WIP limit protects your focus (with physical shake feedback when full).
4. **Every action has a key** — navigate, triage, set ETAs, and move cards without lifting your hands.
5. **Local-first by design** — one human-readable, file-locked JSON file on disk. No server, no cloud, no account.

---

## Features

### Focused Kanban & Hard WIP Limits
- **Four columns**: `Inbox` → `Now` → `Waiting` → `Done` (plus a `Won't do` closed state for intentionally dropped requests).
- **Per-board WIP guard**: `Now` defaults to **3 active tasks** (configurable 1–9 per board in Settings) with a visual slot meter, a dashed free-slot prompt, and a subtle shake animation if you try to overload it.
- **Drag-and-drop & full keyboard control**: Drag cards between columns, right-click for a native context menu, or fly through the board with Vim/arrow keys.

### Instant Offline Triage
Paste a raw message straight from Slack, WhatsApp, or Discord into the top capture bar (`⌘N`) and press `⏎`:
- Extracts **`Requester`** from `[timestamp] Name: message` or `Name: message` prefixes (while ignoring labels like `Todo:`, `Bug:`, `ETA:`).
- Matches **`Project`** automatically against the current board's project list (longest/multi-word match wins).
- Flags **`Fire` (urgent)** when outage/blocker signals appear (`down`, `outage`, `error 500`, `caiu`, `urgente`, `fora do ar`, etc.).
- Parses **promised ETAs** like `ETA <= 5 min`, `eta 10min`, `in 2 hours`, or `em 30 min`.
- Detects **bare `@pings`** with no context and parks them straight into `Waiting` with a reminder to ask what it is about.

### Live Promised ETA Countdowns
- Set quick deadlines with a single key (`1` = 5m, `2` = 15m, `3` = 1h, `4` = 4h, `0` = clear).
- Cards and the bottom status bar tick down live; overdue promises flip red (`+3:05`) with a gentle pulse so nothing quietly slips.

### Related Work Discovery
Backboard quietly indexes your local **Claude Code sessions** (`~/.claude/projects`) and **local Git branches** (`~/git`) in the background and matches them against the selected task using accent-folded word stems:
- **One click** copies `cd '<cwd>' && claude --resume <id>` or `git -C '<repo>' switch '<branch>'`.
- **Pin** any session or branch directly onto a task card so you can jump back into context hours later.

### Automatic Time Tracking & Weekly Rhythm
- Every status transition is recorded in the task's `history`, counting active work strictly while a task sits in `Now`.
- Inspect **"Where the time went"** as a proportional stint bar (`Inbox` / `Now` / `Waiting`) in the detail inspector.
- Track your week at a glance in the sidebar: total hours worked, tasks completed, per-project average duration, and a 7-day local-timezone bar chart.

### Multi-Board & Native macOS Craft
- **Multiple boards** (`Work`, `Personal`, or anything you add) with instant `⌘1`–`⌘9` switching, custom colors, independent WIP limits, and per-board project lists.
- Built natively on **[GPUI](https://www.gpui.rs/)** + **`gpui-component`**: translucent blurred chrome, automatic macOS Light/Dark appearance sync, resizable collapsible sidebar & detail inspector, **Atkinson Hyperlegible Next** typography, full macOS menu bar, and a compiled macOS Liquid Glass `.icon` bundle.
- <a id="i18n"></a>**Live English & Português (pt-BR)** switching (`⌘L`) across the entire UI and native menu bar, auto-detected from macOS system language on first launch.

---

## Architecture

A single Rust binary powers both the native macOS desktop app and the stdio MCP server. Every mutation takes an OS file lock (`board.lock`), re-reads `board.json`, applies the change, `fsync`s to a temporary file, and atomically renames it — so the GUI and Claude Code never clobber each other or leave a truncated file on crash.

```mermaid
flowchart LR
    subgraph App["backboard (Native GPUI App)"]
        UI["Kanban UI & Inspector<br/>(500ms tick + mtime watch)"]
        Triage["Offline Parser<br/>(triage.rs)"]
        Indexer["Background Indexer<br/>(related.rs)"]
    end

    subgraph Disk["Local Storage"]
        JSON[("board.json<br/>(atomic rename + board.lock)")]
    end

    subgraph AI["Claude Code Integration"]
        CLI["Claude Code CLI<br/>(Interactive or Headless Haiku)"]
        MCP["backboard mcp<br/>(JSON-RPC 2.0 over stdio)"]
    end

    Sessions[("~/.claude/projects/*.jsonl")]
    GitRepos[("~/git/**/refs/heads")]

    UI -->|"locked mutate()"| JSON
    UI -.->|"auto-reload on mtime"| JSON
    Triage --> UI
    Indexer --> UI
    Sessions --> Indexer
    GitRepos --> Indexer

    UI -->|"⌘⏎ / C (BACKBOARD_ONLY_ID)"| CLI
    CLI <-->|"MCP stdio"| MCP
    MCP -->|"locked mutate()"| JSON
```

---

## Claude Code & MCP

Backboard ships with a built-in **Model Context Protocol (MCP)** stdio server in the same binary (`backboard mcp`).

### Connect Claude Code

Either click **File → Connect Claude Code** (or **Settings → Claude → Copy install command**) inside the app, or run:

```bash
claude mcp add backboard --scope user -- /Applications/Backboard.app/Contents/MacOS/Backboard mcp
```

*(If running from a Cargo build, point to `target/release/backboard` instead.)*

Once connected, Claude Code sees your boards, projects, and WIP limits automatically, and changes it makes appear live in the Backboard window with an `updated by Claude` badge until you view them.

### Exposed MCP Tools

| Tool | Description | Key Parameters |
| :--- | :--- | :--- |
| `list_tasks` | List tasks, optionally filtered by status or board | `status`, `board` |
| `add_task` | Create a task (defaults to `inbox`; enforces WIP limit on `now`) | `title` *(required)*, `board`, `project`, `requester`, `status`, `urgent`, `eta_minutes`, `note`, `source`, `branch`, `session` |
| `update_task` | Partially update any fields of an existing task | `id` *(required)*, plus any task fields (`""` clears strings, `0` clears ETA) |

### Scoped In-App AI Triage (`⌘⏎` / `C`)

When you trigger AI triage inside the app, Backboard invokes `claude -p` (Haiku) with `--strict-mcp-config`, `--allowedTools mcp__backboard__update_task`, and `BACKBOARD_ONLY_ID=<task_id>`. Because pasted messages come from other people, the MCP server rejects any call targeting another task ID or another tool — prompt injection in a pasted message cannot read or modify the rest of your board.

---

## Keyboard Shortcuts

### Board Navigation & Task Actions

| Key | Menu Twin | Action |
| :--- | :--- | :--- |
| `⌘N` | `File → New Request` | Focus capture bar (`⏎` create · `⌘⏎` create & triage with Claude) |
| `⌘K` | `File → Search` | Search tasks by title, project, requester, or original message |
| `↑` `↓` `←` `→` or `k` `j` `h` `l` | — | Navigate between cards and columns |
| `⏎` | `⇧⌘⏎` | Start task (**Now**) |
| `D` | `⌘D` | Mark **Done** |
| `W` | `⌥⌘W` | Park in **Waiting** |
| `X` | `⌥⌘X` | Mark **Won't do** |
| `⌫` or `I` | `⌥⌘⌫` | Send back to **Inbox** |
| `F` | `⇧⌘F` | Toggle **Fire** (urgent) |
| `1` `2` `3` `4` / `0` | `⌃1`–`⌃4` / `⌃0` | Set ETA (`5m`, `15m`, `1h`, `4h`) / Clear ETA |
| `C` | `⌥⌘C` | Triage selected task with Claude |
| `⌘⌫` / `⌘Z` | `⌥⌘Z` | Delete task / Undo last deletion |

### Window, Boards & Views

| Key | Action |
| :--- | :--- |
| `⌘1` … `⌘9` | Switch to board 1–9 |
| `⌃⌘S` | Toggle sidebar |
| `⌥⌘I` | Toggle detail inspector |
| `⌥⌘F` | Toggle **Fire only** filter |
| `⌘L` | Switch language (`EN` ↔ `PT-BR`) |
| `⌘,` | Open Settings |
| `Esc` | Return focus from any text field to the board |

---

## Build & Install

### Requirements

- **macOS 13+** (Ventura or newer)
- **Rust** toolchain with **Edition 2024** support (`rustup update stable`)
- **Xcode Command Line Tools** (`xcrun actool`, `codesign`) — only needed to build the `.app` bundle with the Liquid Glass icon
- **Optional**: [Claude Code CLI](https://docs.anthropic.com/en/docs/claude-code) (`claude`) for in-app AI triage and MCP integration

### Run in Development

```bash
git clone https://github.com/ry-diffusion/backboard.git
cd backboard
cargo run
```

### Build the Native macOS `.app` Bundle

`bundle.sh` builds the release binary, compiles `assets/Backboard.icon` into `Assets.car` (light, dark, tinted, clear) plus a legacy `.icns`, generates `Info.plist`, and ad-hoc signs the bundle:

```bash
./bundle.sh
cp -R dist/Backboard.app /Applications/
```

*(For a quick debug bundle, run `PROFILE=debug ./bundle.sh`.)*

### Data Storage & Environment Variables

| Variable | Default | Purpose |
| :--- | :--- | :--- |
| `BACKBOARD_FILE` | `~/Library/Application Support/Backboard/board.json` *(Linux: `$XDG_DATA_HOME/backboard/board.json`)* | Path to the board JSON file (shared by the GUI and `backboard mcp`) |
| `BACKBOARD_ONLY_ID` | *(unset)* | Restricts `backboard mcp` to `update_task` on a single task ID (used internally for triage) |

> **Tip:** Open **File → Show Data File in Finder** anytime to inspect or back up your `board.json`.

---

## Project Structure

```text
backboard/
├── src/
│   ├── main.rs        # GPUI entrypoint, keybindings, bundled assets & fonts, `mcp` dispatch
│   ├── ui.rs          # Kanban board, drag & drop, animations, inspector, weekly chart, status bar
│   ├── settings.rs    # Native Settings window (⌘,) for boards, projects, retention & Claude MCP
│   ├── store.rs       # Board/Task data model, WIP rules, time history, locked atomic JSON persistence
│   ├── mcp.rs         # JSON-RPC 2.0 stdio MCP server (`list_tasks`, `add_task`, `update_task`)
│   ├── claude.rs      # Headless Claude Code CLI runner & scoped triage prompt
│   ├── triage.rs      # Instant offline parser (requester, project, urgency, ETA, bare @pings)
│   ├── related.rs     # Background indexer for local Claude Code sessions & Git branches
│   └── i18n.rs        # Compile-time checked EN / PT-BR localization tables
├── assets/
│   ├── Backboard.icon # macOS Liquid Glass Icon Composer bundle
│   ├── fonts/         # Atkinson Hyperlegible Next (OFL)
│   └── icons/         # Bundled SVG icons (Lucide, ISC)
└── bundle.sh          # macOS .app packager + actool Liquid Glass icon compiler
```

### Running Tests

```bash
cargo test
```

---

## Credits & License

- Built with [GPUI](https://www.gpui.rs/) and [gpui-component](https://github.com/longbridge/gpui-component).
- Typography: [Atkinson Hyperlegible Next](assets/fonts/AtkinsonHyperlegibleNext-OFL.txt) (SIL Open Font License).
- Icons: [Lucide](assets/icons/LICENSE-LUCIDE.txt) (ISC License).
- Licensed under the [MIT License](LICENSE).
