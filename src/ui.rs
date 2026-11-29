//! The window: a JetBrains-style kanban (Inbox → Now → Waiting → Done) with a detail tool window.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Axis, BoxShadow, ClipboardItem, DragMoveEvent, Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    MouseButton, SharedString, Subscription, Window, actions, div, ease_out_quint, prelude::*, pulsating_between, px, relative, rgb,
    point, svg,
};
use gpui::{Action, AnyWindowHandle, Bounds, Menu, MenuItem, OsAction, PromptLevel, SystemMenuType, TitlebarOptions, WindowBackgroundAppearance, WindowBounds, WindowOptions, size};
use gpui_component::Root;
use gpui_component::{
    ActiveTheme, Disableable, Icon, IconName, Sizable, Theme, TitleBar,
    button::{Button, ButtonVariants},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    h_flex,
    input::{self, Input, InputEvent, InputState},
    resizable::{HandleEdge, h_resizable, resizable_panel, resize_handle},
    spinner::Spinner,
    v_flex,
};

use crate::claude;
use crate::related::{self, Index};
use std::sync::{Arc, OnceLock};
use crate::i18n::{Lang, Tr};
use crate::store::{self, Board, BoardDef, Error, Patch, Status, Task};
use crate::triage;

actions!(
    backboard,
    [
        Quit, FocusCapture, FocusSearch, ToggleLang, Escape, Up, Down, Left, Right, MoveNow, MoveDone, MoveWait, MoveInbox,
        ToggleFire, Eta5, Eta15, Eta60, Eta240, EtaClear, Triage, OpenSettings, Delete, Undo, ToggleSidebar, ToggleInspector,
        ToggleOnlyFire, About, Hide, HideOthers, ShowAll, Minimize, Zoom, FullScreen, RevealData, ConnectClaude, ShowShortcuts,
        MoveWontDo, CopyTitle, CopySource
    ]
);

/// ⌘1…⌘9: show the nth board.
#[derive(Clone, PartialEq, Action)]
#[action(namespace = backboard, no_json)]
pub struct SwitchBoard(pub usize);

pub(crate) fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

/// macOS system palette. `chrome` is translucent so the window's blur shows through the sidebar and toolbar.
#[derive(Clone, Copy)]
pub struct Pal {
    pub(crate) chrome: Hsla,
    pub(crate) content: Hsla,
    pub(crate) inspector: Hsla,
    pub(crate) card: Hsla,
    pub(crate) hover: Hsla,
    pub(crate) fill: Hsla,
    pub(crate) sidebar_sel: Hsla,
    pub(crate) border: Hsla,
    pub(crate) line: Hsla,
    pub(crate) text: Hsla,
    pub(crate) muted: Hsla,
    pub(crate) subtle: Hsla,
    pub(crate) acc: Hsla,
    pub(crate) red: Hsla,
    pub(crate) amber: Hsla,
    pub(crate) green: Hsla,
    pub(crate) input: Hsla,
    pub(crate) wip_bg: Hsla,
    pub(crate) drop_bg: Hsla,
    pub(crate) shadow: Hsla,
    pub(crate) dark: bool,
}

impl Pal {
    fn new(dark: bool) -> Self {
        if dark {
            let acc = c(0x0A84FF);
            Pal {
                chrome: c(0x1E1E20).opacity(0.62), content: c(0x1C1C1E).opacity(0.96), inspector: c(0x232325).opacity(0.96),
                card: c(0x2C2C2E), hover: c(0xFFFFFF).opacity(0.06), fill: c(0xFFFFFF).opacity(0.08), sidebar_sel: c(0xFFFFFF).opacity(0.10),
                border: c(0xFFFFFF).opacity(0.10), line: c(0xFFFFFF).opacity(0.08), text: c(0xF2F2F7), muted: c(0xEBEBF5).opacity(0.62),
                subtle: c(0xEBEBF5).opacity(0.38), acc, red: c(0xFF453A), amber: c(0xFF9F0A), green: c(0x32D74B),
                input: c(0xFFFFFF).opacity(0.07), wip_bg: acc.opacity(0.07), drop_bg: acc.opacity(0.16), shadow: c(0x000000).opacity(0.35), dark,
            }
        } else {
            let acc = c(0x007AFF);
            Pal {
                chrome: c(0xECECEE).opacity(0.58), content: c(0xFFFFFF).opacity(0.97), inspector: c(0xF7F7F9).opacity(0.97),
                card: c(0xFFFFFF), hover: c(0x000000).opacity(0.04), fill: c(0x000000).opacity(0.05), sidebar_sel: c(0x000000).opacity(0.08),
                border: c(0x000000).opacity(0.10), line: c(0x000000).opacity(0.08), text: c(0x1D1D1F), muted: c(0x3C3C43).opacity(0.72),
                subtle: c(0x3C3C43).opacity(0.45), acc, red: c(0xFF3B30), amber: c(0xC77700), green: c(0x248A3D),
                input: c(0x000000).opacity(0.04), wip_bg: acc.opacity(0.05), drop_bg: acc.opacity(0.12), shadow: c(0x000000).opacity(0.10), dark,
            }
        }
    }

    pub(crate) fn of(cx: &App) -> Self {
        Self::new(cx.theme().mode.is_dark())
    }

    /// Soft macOS card shadow: offset and blur, no colored halo.
    fn card_shadow(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow { color: self.shadow, offset: point(px(0.), px(1.)), blur_radius: px(3.), spread_radius: px(0.), inset: false },
            BoxShadow { color: self.shadow.opacity(0.5), offset: point(px(0.), px(4.)), blur_radius: px(12.), spread_radius: px(-4.), inset: false },
        ]
    }
}

/// Follows the macOS appearance and maps the palette onto gpui-component's tokens.
pub fn apply_theme(window: Option<&mut Window>, cx: &mut App) {
    Theme::sync_system_appearance(window, cx);
    let dark = cx.theme().mode.is_dark();
    let p = Pal::new(dark);
    let fonts = cx.text_system().all_font_names();
    let mono = ["SF Mono", "JetBrains Mono", "Menlo"].into_iter().find(|m| fonts.iter().any(|f| f == m));
    // Theme::update (not global_mut) so derived hover/pressed tokens follow.
    Theme::update(cx, |t| {
        t.font_family = "Atkinson Hyperlegible Next".into();
        if let Some(m) = mono {
            t.mono_font_family = m.into();
        }
        t.font_size = px(14.);
        t.radius = px(7.);
        t.radius_lg = px(12.);
        let k = &mut t.colors;
        // Transparent so the window blur reaches the sidebar; surfaces paint their own fill.
        k.background = gpui::transparent_black();
        k.foreground = p.text;
        k.border = p.border;
        k.input = p.border;
        k.muted = p.hover;
        k.muted_foreground = p.muted;
        k.secondary = p.card;
        k.secondary_hover = p.hover;
        k.secondary_foreground = p.text;
        k.accent = p.fill;
        k.accent_foreground = p.text;
        k.primary = p.acc;
        k.primary_hover = p.acc.opacity(0.88);
        k.primary_foreground = c(0xFFFFFF);
        k.button_primary = p.acc;
        k.button_primary_hover = p.acc.opacity(0.88);
        k.button_primary_active = p.acc.opacity(0.78);
        k.button_primary_foreground = c(0xFFFFFF);
        k.title_bar = gpui::transparent_black();
        k.title_bar_border = gpui::transparent_black();
        k.status_bar = gpui::transparent_black();
        k.status_bar_border = gpui::transparent_black();
        k.popover = p.card;
        k.popover_foreground = p.text;
        k.success = p.green;
        k.danger = p.red;
        k.warning = p.amber;
        k.info = p.acc;
        k.list_hover = p.hover;
        k.selection = p.acc.opacity(0.35);
        k.ring = p.acc;
    });
}

/// The macOS menu bar, in the current language. Single-key board shortcuts get ⌘ twins
/// (bound first in main.rs) so the menu never shows a bare letter.
pub fn app_menus(t: &Tr) -> Vec<Menu> {
    let m = |name: &str, items: Vec<MenuItem>| Menu { name: name.to_string().into(), items, disabled: false };
    vec![
        m("Backboard", vec![
            MenuItem::action(t.m_about, About),
            MenuItem::separator(),
            MenuItem::action(t.m_settings, OpenSettings),
            MenuItem::separator(),
            MenuItem::os_submenu(t.m_services, SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(t.m_hide, Hide),
            MenuItem::action(t.m_hide_others, HideOthers),
            MenuItem::action(t.m_show_all, ShowAll),
            MenuItem::separator(),
            MenuItem::action(t.m_quit, Quit),
        ]),
        m(t.m_file, vec![
            MenuItem::action(t.m_new, FocusCapture),
            MenuItem::action(t.m_search, FocusSearch),
            MenuItem::separator(),
            MenuItem::action(t.connect_claude, ConnectClaude),
            MenuItem::action(t.m_reveal, RevealData),
        ]),
        m(t.m_edit, vec![
            MenuItem::os_action(t.m_undo, input::Undo, OsAction::Undo),
            MenuItem::os_action(t.m_redo, input::Redo, OsAction::Redo),
            MenuItem::separator(),
            MenuItem::os_action(t.m_cut, input::Cut, OsAction::Cut),
            MenuItem::os_action(t.m_copy, input::Copy, OsAction::Copy),
            MenuItem::os_action(t.m_paste, input::Paste, OsAction::Paste),
            MenuItem::os_action(t.m_select_all, input::SelectAll, OsAction::SelectAll),
            MenuItem::separator(),
            MenuItem::action(t.m_restore, Undo),
        ]),
        m(t.m_view, vec![
            MenuItem::action(t.m_sidebar, ToggleSidebar),
            MenuItem::action(t.m_inspector, ToggleInspector),
            MenuItem::separator(),
            MenuItem::action(t.only_fire, ToggleOnlyFire),
            MenuItem::action(t.m_language, ToggleLang),
            MenuItem::separator(),
            MenuItem::action(t.m_fullscreen, FullScreen),
        ]),
        m(t.m_task, vec![
            MenuItem::action(t.start, MoveNow),
            MenuItem::action(t.complete, MoveDone),
            MenuItem::action(t.wait, MoveWait),
            MenuItem::action(t.back, MoveInbox),
            MenuItem::action(t.wont_do, MoveWontDo),
            MenuItem::separator(),
            MenuItem::action(t.m_mark_fire, ToggleFire),
            MenuItem::submenu(m(t.eta, vec![
                MenuItem::action("5 min", Eta5),
                MenuItem::action("15 min", Eta15),
                MenuItem::action("1 h", Eta60),
                MenuItem::action("4 h", Eta240),
                MenuItem::separator(),
                MenuItem::action(t.m_eta_clear, EtaClear),
            ])),
            MenuItem::separator(),
            MenuItem::action(t.triage, Triage),
            MenuItem::separator(),
            MenuItem::action(t.delete, Delete),
        ]),
        m(t.m_window, vec![MenuItem::action(t.m_minimize, Minimize), MenuItem::action(t.m_zoom, Zoom)]),
        m(t.m_help, vec![MenuItem::action(t.m_shortcuts, ShowShortcuts)]),
    ]
}

/// The card's right-click menu. Actions go to the board, which acts on the selected card.
fn card_menu(
    menu: PopupMenu,
    t: &'static Tr,
    status: Status,
    has_source: bool,
    focus: FocusHandle,
    project: (Entity<Backboard>, u64, Vec<String>, Option<String>),
    window: &mut Window,
    cx: &mut Context<PopupMenu>,
) -> PopupMenu {
    let mut m = menu.action_context(focus);
    if status != Status::Now && !status.is_closed() {
        m = m.menu(t.start, Box::new(MoveNow));
    }
    if status != Status::Done {
        m = m.menu(t.complete, Box::new(MoveDone));
    }
    if status != Status::Waiting && !status.is_closed() {
        m = m.menu(t.wait, Box::new(MoveWait));
    }
    if status != Status::WontDo {
        m = m.menu(t.wont_do, Box::new(MoveWontDo));
    }
    if status != Status::Inbox {
        m = m.menu(t.back, Box::new(MoveInbox));
    }
    m = m
        .separator()
        .menu(t.m_mark_fire, Box::new(ToggleFire))
        .menu(format!("{} · 5 min", t.eta), Box::new(Eta5))
        .menu(format!("{} · 1 h", t.eta), Box::new(Eta60))
        .menu(t.m_eta_clear, Box::new(EtaClear))
        .submenu(t.project, window, cx, move |menu, _, _| {
            let (main, id, names, current) = &project;
            project_menu(menu, t, main.clone(), *id, names, current.as_deref())
        })
        .separator()
        .menu(t.triage, Box::new(Triage))
        .separator()
        .menu(t.m_copy_title, Box::new(CopyTitle));
    if has_source {
        m = m.menu(t.m_copy_source, Box::new(CopySource));
    }
    m.separator().menu(t.delete, Box::new(Delete))
}

/// Project choices for a task: the board's projects, none, or a new one.
fn project_menu(mut m: PopupMenu, t: &'static Tr, main: Entity<Backboard>, id: u64, names: &[String], current: Option<&str>) -> PopupMenu {
    for name in names {
        let (main, value) = (main.clone(), name.clone());
        m = m.item(
            PopupMenuItem::new(name.clone())
                .checked(current == Some(name.as_str()))
                .on_click(move |_, _, cx| main.update(cx, |m, cx| m.set_project(id, Some(value.clone()), cx))),
        );
    }
    let none = main.clone();
    m.separator()
        .item(PopupMenuItem::new(t.no_project).checked(current.is_none()).on_click(move |_, _, cx| none.update(cx, |m, cx| m.set_project(id, None, cx))))
        .item(PopupMenuItem::new(t.new_project_menu).on_click(move |_, window, cx| {
            main.update(cx, |m, cx| {
                m.select(id, window, cx);
                m.start_new_project(window, cx);
            })
        }))
}

#[derive(Clone)]
struct DragCard {
    id: u64,
    title: SharedString,
}

impl Render for DragCard {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::of(cx);
        div()
            .w(px(240.))
            .px(px(11.))
            .py(px(9.))
            .rounded(px(8.))
            .bg(p.card)
            .border_1()
            .border_color(p.acc)
            .shadow(p.card_shadow())
            .text_size(px(14.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(p.text)
            .line_clamp(2)
            .child(self.title.clone())
    }
}

/// Which side panel a resize handle is dragging.
#[derive(Clone, Copy)]
enum PanelDrag {
    Sidebar,
    Inspector,
}

impl Render for PanelDrag {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// Side-panel edges draw nothing at rest (the content's own border is the divider)
/// and a pill while hovered or dragged, so the edge never shows two lines.
fn quiet_handle() -> gpui_base::ResizeHandleRenderer {
    std::rc::Rc::new(|handle: &gpui_base::ResizeHandleContext, _: &mut Window, cx: &mut App| {
        use gpui_base::ResizeHandleState as S;
        let (len, alpha) = match handle.state() {
            S::Idle => return Some(div().into_any_element()),
            S::Hovered => (20., 0.35),
            S::Pressed => (28., 0.6),
            S::Dragging => (44., 0.9),
        };
        let color = Pal::of(cx).acc.opacity(alpha);
        Some(div().size_full().flex().items_center().justify_center().child(div().w(px(3.)).h(px(len)).rounded_full().bg(color)).into_any_element())
    })
}

/// A card that just left a column: drawn in its old place while it fades and collapses.
struct Ghost {
    task: Task,
    index: usize,
    dir: f32,
    n: u64,
}

const PANEL_MS: u64 = 260;

pub struct Backboard {
    path: PathBuf,
    pub(crate) board: Board,
    mtime: Option<SystemTime>,
    load_error: Option<String>,
    pub(crate) lang: Lang,
    selected: Option<u64>,
    project_filter: Option<String>,
    only_fire: bool,
    capture: Entity<InputState>,
    search: Entity<InputState>,
    title_input: Entity<InputState>,
    board_focus: FocusHandle,
    pub(crate) claude: Option<PathBuf>,
    triaging: HashSet<u64>,
    settings: Option<AnyWindowHandle>,
    project_input: Entity<InputState>,
    naming_project: bool,
    fresh: HashMap<u64, Instant>,
    flash: Option<(SharedString, bool, Instant)>,
    flash_n: u32,
    shake: u32,
    undo: Option<Task>,
    sidebar_open: bool,
    inspector_open: bool,
    sidebar_w: f32,
    inspector_w: f32,
    /// Bumped on every toggle so the width animation replays.
    panel_anim: u64,
    leaving: Vec<Ghost>,
    leave_n: u64,
    flash_out: bool,
    related: Option<Arc<Index>>,
    _subs: Vec<Subscription>,
}

const STATUS_NAMES: [fn(&Tr) -> &'static str; 4] = [|t| t.inbox, |t| t.now, |t| t.waiting, |t| t.done];

pub(crate) fn project_color(name: &str) -> Hsla {
    const PALETTE: [u32; 12] = [
        0x3574F0, 0xE5704B, 0x4DAA5F, 0xD4A72C, 0xA571E6, 0x2FA9B8,
        0xE0669B, 0x5C8DF6, 0x8E9B5A, 0xD9622B, 0x6C8EBF, 0x9A7B66,
    ];
    let hash = name.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(usize::from(b)));
    c(PALETTE[hash % PALETTE.len()])
}

fn initials(name: &str) -> String {
    name.split_whitespace().filter_map(|w| w.chars().find(|c| c.is_alphabetic())).take(2).flat_map(char::to_uppercase).collect()
}

fn ago(secs: u64, t: &Tr) -> String {
    match secs {
        s if s < 60 => t.ago_now.to_string(),
        s if s < 3600 => format!("{} min", s / 60),
        s if s < 86400 => format!("{} h", s / 3600),
        s => format!("{} d", s / 86400),
    }
}

/// "45m", "2h05", "3d 4h".
fn dur(secs: u64) -> String {
    match secs / 60 {
        m if m < 60 => format!("{m}m"),
        m if m < 1440 => format!("{}h{:02}", m / 60, m % 60),
        m if m / 60 % 24 == 0 => format!("{}d", m / 1440),
        m => format!("{}d {}h", m / 1440, m / 60 % 24),
    }
}

/// Seconds east of UTC.
/// shortcut: read once at launch, so a DST switch while the app runs shifts day boundaries by an hour until restart.
fn utc_offset() -> i64 {
    static OFF: OnceLock<i64> = OnceLock::new();
    *OFF.get_or_init(|| {
        let z = std::process::Command::new("date").arg("+%z").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
        parse_offset(&z)
    })
}

/// "-0300" → -10800 seconds.
fn parse_offset(z: &str) -> i64 {
    let z = z.trim();
    let digits = z.trim_start_matches(['+', '-']);
    let num = |r: std::ops::Range<usize>| digits.get(r).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    (if z.starts_with('-') { -1 } else { 1 }) * (num(0..2) * 3600 + num(2..4) * 60)
}

/// Unix start of each local day of this week (Monday first), and today's index.
fn week_days(now: u64, off: i64) -> ([u64; 8], usize) {
    let day = (now as i64 + off).div_euclid(86400);
    let today = (day + 3).rem_euclid(7) as usize; // 1970-01-01 was a Thursday
    let mut out = [0; 8];
    for (i, d) in out.iter_mut().enumerate() {
        *d = ((day - today as i64 + i as i64) * 86400 - off).max(0) as u64;
    }
    (out, today)
}

/// "4:12", "1:02:00", "+3:05" when late.
fn clock(secs: i64) -> String {
    let a = secs.unsigned_abs();
    let s = if a >= 3600 { format!("{}:{:02}:{:02}", a / 3600, a / 60 % 60, a % 60) } else { format!("{}:{:02}", a / 60, a % 60) };
    if secs < 0 { format!("+{s}") } else { s }
}

fn icon(path: &'static str, size: f32, color: Hsla) -> impl IntoElement {
    svg().path(path).size(px(size)).flex_none().text_color(color)
}

fn kbd(label: &'static str, p: &Pal, mono: SharedString) -> Div {
    div()
        .flex_none()
        .h(px(17.))
        .px(px(5.))
        .flex()
        .items_center()
        .rounded(px(4.))
        .border_1()
        .border_color(p.border)
        .font_family(mono)
        .text_size(px(11.5))
        .text_color(p.muted)
        .child(label)
}

impl Backboard {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let path = store::default_path();
        let (board, load_error) = match store::load(&path) {
            // Start the clock on tasks from before time tracking.
            Ok(b) if b.tasks.iter().any(|t| t.history.is_empty() && !t.status.is_closed()) => {
                (store::mutate(&path, |_| Ok(())).map(|(b, _)| b).unwrap_or(b), None)
            }
            Ok(b) => (b, None),
            Err(e) => (Board::default(), Some(e.to_string())),
        };
        let lang = board.lang.as_deref().and_then(Lang::from_code).unwrap_or_else(Lang::detect);
        gpui_component::set_locale(lang.component_locale());
        let t = lang.t();
        let capture = cx.new(|cx| InputState::new(window, cx).placeholder(t.capture));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(t.search));
        let title_input = cx.new(|cx| InputState::new(window, cx));
        let project_input = cx.new(|cx| InputState::new(window, cx).placeholder(t.new_project));
        let subs = vec![
            cx.subscribe_in(&project_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => this.finish_new_project(window, cx),
                InputEvent::Blur => {
                    this.naming_project = false;
                    cx.notify();
                }
                _ => {}
            }),
            cx.subscribe_in(&capture, window, |this, _, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { secondary, .. } = ev {
                    this.create(*secondary, window, cx);
                }
            }),
            cx.subscribe_in(&search, window, |_, _, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            }),
            cx.subscribe_in(&title_input, window, |this, _, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    this.save_title(cx);
                    this.board_focus.focus(window, cx);
                }
                InputEvent::Blur => this.save_title(cx),
                _ => {}
            }),
            cx.observe_window_appearance(window, |_, window, cx| apply_theme(Some(window), cx)),
        ];

        // One loop drives the countdowns and picks up changes Claude makes through MCP.
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(500)).await;
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // Index Claude sessions and git branches off the main thread; refresh every 10 minutes.
        cx.spawn(async move |this, cx| {
            loop {
                let index = cx.background_executor().spawn(async { related::build() }).await;
                if this
                    .update(cx, |this, cx| {
                        this.related = Some(Arc::new(index));
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                cx.background_executor().timer(Duration::from_secs(600)).await;
            }
        })
        .detach();

        // Focus after the first frame; focusing during construction does not stick.
        cx.defer_in(window, |this, window, cx| this.capture.update(cx, |s, cx| s.focus(window, cx)));
        Self {
            mtime: store::mtime(&path),
            path,
            board,
            load_error,
            lang,
            selected: None,
            project_filter: None,
            only_fire: false,
            capture,
            search,
            title_input,
            board_focus: cx.focus_handle(),
            claude: claude::find(),
            triaging: HashSet::new(),
            settings: None,
            project_input,
            naming_project: false,
            fresh: HashMap::new(),
            flash: None,
            flash_n: 0,
            shake: 0,
            undo: None,
            sidebar_open: true,
            inspector_open: true,
            sidebar_w: 220.,
            inspector_w: 340.,
            panel_anim: 0,
            leaving: Vec::new(),
            leave_n: 0,
            flash_out: false,
            related: None,
            _subs: subs,
        }
    }

    pub(crate) fn t(&self) -> &'static Tr {
        self.lang.t()
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if store::mtime(&self.path) != self.mtime {
            self.reload(window, cx);
        }
        self.fresh.retain(|_, at| at.elapsed() < Duration::from_millis(900));
        if !self.flash_out && self.flash.as_ref().is_some_and(|f| f.2.elapsed() > Duration::from_secs(6)) {
            self.flash_out = true;
            self.flash_n += 1;
            cx.notify();
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_millis(280)).await;
                this.update(cx, |this, cx| {
                    if this.flash_out {
                        this.flash = None;
                        this.flash_out = false;
                        cx.notify();
                    }
                })
                .ok();
            })
            .detach();
        }
        // ETA clocks tick every second; worked time moves by minutes, so a refresh every 30 s is plenty.
        if self.board.tasks.iter().any(|t| t.eta.is_some() && !t.status.is_closed()) || (self.board.count(Status::Now) > 0 && store::now() % 30 == 0) {
            cx.notify();
        }
    }

    fn reload(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.mtime = store::mtime(&self.path);
        match store::load(&self.path) {
            Ok(b) => {
                self.board = b;
                self.load_error = None;
                if self.selected.is_some_and(|id| self.board.get(id).is_none()) {
                    self.selected = None;
                }
                self.sync_title(window, cx);
            }
            Err(e) => self.load_error = Some(e.to_string()),
        }
        cx.notify();
    }

    fn sync_title(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.selected.and_then(|id| self.board.get(id)) else { return };
        let editing = self.title_input.read(cx).focus_handle(cx).is_focused(window);
        if !editing && self.title_input.read(cx).value().as_ref() != task.title {
            let title = task.title.clone();
            self.title_input.update(cx, |s, cx| s.set_value(title, window, cx));
        }
    }

    fn say(&mut self, msg: impl Into<SharedString>, error: bool) {
        self.flash_n += 1;
        self.flash_out = false;
        self.flash = Some((msg.into(), error, Instant::now()));
    }

    /// Locked read-modify-write; a full "Now" shakes the column instead of failing silently.
    pub(crate) fn change<R>(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Board) -> Result<R, Error>) -> Option<R> {
        let out = match store::mutate(&self.path, f) {
            Ok((board, r)) => {
                self.board = board;
                // Reload on the next tick: another process may have written right after us.
                self.mtime = None;
                Some(r)
            }
            Err(Error::WipFull) => {
                self.shake += 1;
                self.say(self.t().wip_full, true);
                None
            }
            Err(Error::ProjectTaken(_)) => {
                self.say(self.t().project_taken, true);
                None
            }
            Err(e) => {
                self.say(e.to_string(), true);
                None
            }
        };
        cx.notify();
        out
    }

    fn create(&mut self, with_claude: bool, window: &mut Window, cx: &mut Context<Self>) {
        let raw = self.capture.read(cx).value().to_string();
        let text = raw.trim();
        if text.is_empty() {
            return;
        }
        let t = self.t();
        let p = triage::parse(text, &self.project_names());
        let title = if p.ping_only { t.ping_title.to_string() } else { p.title.clone() };
        let task = Task {
            board: self.cur().to_string(),
            source: (text != title).then(|| text.to_string()),
            title,
            project: p.project,
            requester: p.requester,
            urgent: p.urgent,
            eta: p.eta_minutes.map(|m| store::now() + m.max(0) as u64 * 60),
            status: if p.ping_only { Status::Waiting } else { Status::Inbox },
            note: p.ping_only.then(|| t.ask_context.to_string()),
            ..Default::default()
        };
        if let Some(id) = self.change(cx, |b| b.add(task)) {
            self.fresh.insert(id, Instant::now());
            self.capture.update(cx, |s, cx| s.set_value("", window, cx));
            self.select(id, window, cx);
            if with_claude {
                self.triage(id, cx);
            }
        }
    }

    fn select(&mut self, id: u64, window: &mut Window, cx: &mut Context<Self>) {
        if self.selected != Some(id) {
            self.naming_project = false;
        }
        self.selected = Some(id);
        if self.board.get(id).is_some_and(|t| t.claude_touched) {
            self.change(cx, |b| {
                b.mark_seen(id);
                Ok(())
            });
        }
        if let Some(title) = self.board.get(id).map(|t| t.title.clone()) {
            self.title_input.update(cx, |s, cx| s.set_value(title, window, cx));
        }
        cx.notify();
    }

    fn save_title(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let value = self.title_input.read(cx).value().trim().to_string();
        if value.is_empty() || self.board.get(id).is_none_or(|t| t.title == value) {
            return;
        }
        self.change(cx, |b| b.apply(id, Patch { title: Some(value), ..Default::default() }));
    }

    fn visible(&self, status: Status, cx: &App) -> Vec<&Task> {
        let q = self.search.read(cx).value().trim().to_lowercase();
        let now = store::now();
        let mut v: Vec<&Task> = self
            .here()
            .filter(|t| t.status.column() == status.column())
            .filter(|t| self.project_filter.is_none() || t.project == self.project_filter)
            .filter(|t| !self.only_fire || t.urgent)
            .filter(|t| status != Status::Done || now.saturating_sub(t.done_at.unwrap_or(0)) < self.board.done_days * 86400)
            .filter(|t| {
                q.is_empty()
                    || [Some(&t.title), t.project.as_ref(), t.requester.as_ref(), t.source.as_ref()]
                        .into_iter()
                        .flatten()
                        .any(|s| s.to_lowercase().contains(&q))
            })
            .collect();
        match status {
            Status::Inbox => v.sort_by_key(|t| (!t.urgent, std::cmp::Reverse(t.created))),
            Status::Now => v.sort_by_key(|t| (t.eta.unwrap_or(u64::MAX), t.created)),
            Status::Waiting => v.sort_by_key(|t| std::cmp::Reverse(t.updated)),
            Status::Done | Status::WontDo => v.sort_by_key(|t| std::cmp::Reverse(t.done_at)),
        }
        v
    }

    fn nav(&mut self, dx: i32, dy: i32, window: &mut Window, cx: &mut Context<Self>) {
        let cols: Vec<Vec<u64>> = Status::COLUMNS.iter().map(|s| self.visible(*s, cx).iter().map(|t| t.id).collect()).collect();
        let pos = self.selected.and_then(|id| cols.iter().enumerate().find_map(|(c, ids)| ids.iter().position(|x| *x == id).map(|r| (c, r))));
        let next = match pos {
            None => cols.iter().find_map(|ids| ids.first().copied()),
            Some((c, r)) if dx == 0 => {
                let ids = &cols[c];
                ids.get((r as i32 + dy).clamp(0, ids.len() as i32 - 1) as usize).copied()
            }
            Some((c, r)) => {
                let mut c2 = c as i32 + dx;
                while (0..4).contains(&c2) && cols[c2 as usize].is_empty() {
                    c2 += dx;
                }
                (0..4).contains(&c2).then(|| &cols[c2 as usize]).and_then(|ids| ids.get(r.min(ids.len() - 1)).copied())
            }
        };
        if let Some(id) = next {
            self.select(id, window, cx);
        }
    }

    fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.sidebar_open = !self.sidebar_open;
        self.panel_anim += 1;
        cx.notify();
    }

    fn toggle_inspector(&mut self, cx: &mut Context<Self>) {
        self.inspector_open = !self.inspector_open;
        self.panel_anim += 1;
        cx.notify();
    }

    /// Keeps a snapshot of a card that left its column so it can animate out.
    fn leave(&mut self, task: Task, index: usize, dir: f32, cx: &mut Context<Self>) {
        self.leave_n += 1;
        let n = self.leave_n;
        self.leaving.push(Ghost { task, index, dir, n });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(380)).await;
            this.update(cx, |this, cx| {
                this.leaving.retain(|g| g.n != n);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn move_task(&mut self, id: u64, status: Status, cx: &mut Context<Self>) {
        let Some(before) = self.board.get(id).cloned() else { return };
        if before.status == status {
            return;
        }
        let index = self.visible(before.status, cx).iter().position(|t| t.id == id).unwrap_or(0);
        if self.change(cx, |b| b.apply(id, Patch { status: Some(status), ..Default::default() })).is_some() {
            let dir = (status.column() as f32 - before.status.column() as f32).signum();
            self.leave(before, index, dir, cx);
            self.fresh.insert(id, Instant::now());
        }
    }

    fn move_selected(&mut self, status: Status, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            self.move_task(id, status, cx);
        }
    }

    fn set_eta(&mut self, minutes: Option<i64>, cx: &mut Context<Self>) {
        if let Some(id) = self.selected {
            self.change(cx, |b| b.apply(id, Patch { eta_minutes: Some(minutes), ..Default::default() }));
        }
    }

    fn toggle_fire(&mut self, cx: &mut Context<Self>) {
        let Some(task) = self.selected.and_then(|id| self.board.get(id)) else { return };
        let (id, urgent) = (task.id, !task.urgent);
        self.change(cx, |b| b.apply(id, Patch { urgent: Some(urgent), ..Default::default() }));
    }

    fn delete(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.selected else { return };
        let index = self.board.get(id).map(|t| self.visible(t.status, cx).iter().position(|x| x.id == id).unwrap_or(0)).unwrap_or(0);
        if let Some(task) = self.change(cx, |b| b.remove(id).ok_or(Error::NotFound(id))) {
            self.leave(task.clone(), index, 0., cx);
            self.undo = Some(task);
            self.selected = None;
            self.say(self.t().deleted, false);
        }
    }

    fn undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mut task) = self.undo.take() else { return };
        let id = task.id;
        self.change(cx, |b| {
            if task.status == Status::Now && b.count_in(&task.board, Status::Now) >= b.wip(&task.board) {
                task.status = Status::Inbox;
                task.history.push((store::now(), Status::Inbox));
            }
            b.tasks.push(task);
            Ok(())
        });
        self.fresh.insert(id, Instant::now());
        self.select(id, window, cx);
    }

    fn triage(&mut self, id: u64, cx: &mut Context<Self>) {
        let Some(bin) = self.claude.clone() else {
            self.say(self.t().claude_missing, true);
            return cx.notify();
        };
        let Some(task) = self.board.get(id).cloned() else { return };
        if !self.triaging.insert(id) {
            return;
        }
        cx.notify();
        let (path, lang) = (self.path.clone(), self.lang);
        let projects: Vec<String> =
            self.board.boards.iter().find(|b| b.id == task.board).map(|b| b.projects.iter().map(|p| p.name.clone()).collect()).unwrap_or_default();
        cx.spawn(async move |this, cx| {
            let res = cx.background_executor().spawn(async move { claude::triage(&bin, &path, &task, &projects, lang) }).await;
            this.update(cx, |this, cx| {
                this.triaging.remove(&id);
                if let Err(e) = res {
                    this.say(format!("Claude: {e}"), true);
                }
                this.mtime = None; // reload on the next tick, which has the window
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn toggle_lang(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.lang = self.lang.toggle();
        gpui_component::set_locale(self.lang.component_locale());
        let t = self.t();
        self.capture.update(cx, |s, cx| s.set_placeholder(t.capture, window, cx));
        self.search.update(cx, |s, cx| s.set_placeholder(t.search, window, cx));
        cx.set_menus(app_menus(t));
        let code = self.lang.code().to_string();
        self.change(cx, |b| {
            b.lang = Some(code);
            Ok(())
        });
    }

    /// The board on screen: the saved one while it exists, else the first.
    fn cur(&self) -> &str {
        let b = &self.board;
        b.current.as_deref().filter(|id| b.boards.iter().any(|d| d.id == *id)).or(b.boards.first().map(|d| d.id.as_str())).unwrap_or("")
    }

    /// Tasks on the board on screen.
    fn here(&self) -> impl Iterator<Item = &Task> + '_ {
        let cur = self.cur();
        self.board.tasks.iter().filter(move |t| t.board == cur)
    }

    fn cur_def(&self) -> Option<&BoardDef> {
        let cur = self.cur();
        self.board.boards.iter().find(|b| b.id == cur)
    }

    /// A project's color on the board on screen: its own, or one picked from its name.
    fn pcolor(&self, name: &str) -> Hsla {
        self.cur_def().and_then(|b| b.project(name)).and_then(|p| p.color).map(c).unwrap_or_else(|| project_color(name))
    }

    fn project_names(&self) -> Vec<String> {
        self.cur_def().map(|b| b.projects.iter().map(|p| p.name.clone()).collect()).unwrap_or_default()
    }

    fn set_project(&mut self, id: u64, project: Option<String>, cx: &mut Context<Self>) {
        self.change(cx, |b| b.apply(id, Patch { project: Some(project), ..Default::default() }));
    }

    fn start_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.inspector_open {
            self.toggle_inspector(cx);
        }
        self.naming_project = true;
        self.project_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn finish_new_project(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.project_input.read(cx).value().trim().to_string();
        self.naming_project = false;
        if let (Some(id), false) = (self.selected, name.is_empty()) {
            self.set_project(id, Some(name), cx);
        }
        self.board_focus.focus(window, cx);
        cx.notify();
    }

    fn switch_board(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(id) = self.board.boards.get(i).map(|b| b.id.clone()) else { return };
        if id != self.cur() {
            self.selected = None;
            self.project_filter = None;
            self.change(cx, |b| {
                b.current = Some(id);
                Ok(())
            });
        }
    }

    fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.settings
            && h.update(cx, |_, window, _| window.activate_window()).is_ok()
        {
            return;
        }
        let (main, main_window) = (cx.entity(), window.window_handle());
        let title: SharedString = self.t().settings.into();
        // Opened after this update ends: the new window reads the board while it renders.
        App::defer(&mut **cx, move |cx| {
            let options = WindowOptions {
                titlebar: Some(TitlebarOptions { title: Some(title), ..Default::default() }),
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(760.), px(540.)), cx))),
                window_min_size: Some(size(px(600.), px(420.))),
                window_background: WindowBackgroundAppearance::Blurred,
                ..Default::default()
            };
            let view_main = main.clone();
            if let Ok(handle) = cx.open_window(options, |window, cx| {
                let view = cx.new(|cx| crate::settings::SettingsWindow::new(view_main, main_window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            }) {
                main.update(cx, |m, _| m.settings = Some(handle.into()));
            }
        });
    }

    pub(crate) fn copy_mcp(&mut self, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(claude::install_command()));
        self.say(self.t().mcp_copied, false);
        cx.notify();
    }
}

// Rendering
impl Backboard {
    fn mono(cx: &App) -> SharedString {
        cx.theme().mono_font_family.clone()
    }

    fn title_bar(&self, p: &Pal, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t();
        let cur = self.cur().to_string();
        let p = *p;
        let boards = h_flex().p(px(2.)).gap(px(2.)).rounded(px(8.)).bg(p.fill).children(self.board.boards.iter().enumerate().map(|(i, d)| {
            let on = d.id == cur;
            let open = self.board.tasks.iter().filter(|x| x.board == d.id && !x.status.is_closed()).count();
            h_flex()
                .id(("board", i))
                .h(px(24.))
                .px(px(10.))
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .when(on, |el| el.bg(p.card).shadow(p.card_shadow()))
                .when(!on, |el| el.text_color(p.muted).hover(move |s| s.text_color(p.text)))
                .child(div().size(px(8.)).rounded_full().bg(c(d.color)))
                .child(d.name.clone())
                .child(div().text_size(px(12.)).text_color(p.subtle).child(open.to_string()))
                .when(i < 9, |el| el.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(format!("⌘{}", i + 1)).build(window, cx)))
                .on_click(cx.listener(move |this, _, _, cx| this.switch_board(i, cx)))
        }));
        TitleBar::new().child(
            h_flex()
                .w_full()
                .pr(px(10.))
                .gap(px(8.))
                .child(
                    Button::new("toggle-sidebar")
                        .ghost()
                        .small()
                        .icon(IconName::PanelLeft)
                        .tooltip(format!("{} (⌃⌘S)", t.m_sidebar))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_sidebar(cx))),
                )
                .child(div().flex_none().font_weight(FontWeight::BOLD).child("Backboard"))
                .child(
                    div().flex_1().flex().justify_center().child(
                        div().w(px(380.)).rounded(px(7.)).bg(p.fill).key_context("Field").child(
                            Input::new(&self.search).small().cleanable(true).prefix(Icon::new(IconName::Search).small().text_color(p.subtle)),
                        ),
                    ),
                )
                .child(
                    Button::new("toggle-inspector")
                        .ghost()
                        .small()
                        .icon(IconName::PanelRight)
                        .tooltip(format!("{} (⌥⌘I)", t.m_inspector))
                        .on_click(cx.listener(|this, _, _, cx| this.toggle_inspector(cx))),
                )
                .child(
                    Button::new("lang")
                        .ghost()
                        .small()
                        .icon(IconName::Globe)
                        .label(self.lang.code().to_uppercase())
                        .tooltip(t.lang_tooltip)
                        .on_click(cx.listener(|this, _, window, cx| this.toggle_lang(window, cx))),
                )
                .child(boards)
                .child(
                    Button::new("settings")
                        .ghost()
                        .small()
                        .icon(Icon::empty().path("bb/settings.svg"))
                        .tooltip(format!("{} (⌘,)", t.settings))
                        .on_click(cx.listener(|this, _, window, cx| this.open_settings(window, cx))),
                ),
        )
    }

    /// A side panel whose width slides open and shut, with a drag handle on its inner edge.
    fn side_panel(&self, which: PanelDrag, content: AnyElement) -> impl IntoElement {
        let (open, w, edge, id) = match which {
            PanelDrag::Sidebar => (self.sidebar_open, self.sidebar_w, HandleEdge::Trailing, "sidebar-edge"),
            PanelDrag::Inspector => (self.inspector_open, self.inspector_w, HandleEdge::Leading, "inspector-edge"),
        };
        let inner = div().relative().w(px(w)).h_full().child(content).child(
            resize_handle::<PanelDrag, PanelDrag>(id, Axis::Horizontal)
                .inside(edge)
                .with_appearance(quiet_handle())
                .on_drag(which, |d, _, _, cx| cx.new(|_| *d)),
        );
        div()
            .flex_none()
            .h_full()
            .overflow_hidden()
            .when(matches!(which, PanelDrag::Inspector), |d| d.flex().justify_end())
            .child(inner)
            .with_animation(
                (id, self.panel_anim),
                Animation::new(Duration::from_millis(PANEL_MS)).with_easing(ease_out_quint()),
                move |el, v| {
                    let t = if open { v } else { 1. - v };
                    el.w(px(w * t)).opacity(t)
                },
            )
    }

    fn sidebar(&self, p: &Pal, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t();
        let open: Vec<&Task> = self.here().filter(|t| !t.status.is_closed()).collect();
        let fires = open.iter().filter(|t| t.urgent).count();
        let mut projects: Vec<(String, usize)> = self.project_names().into_iter().map(|n| (n, 0)).collect();
        for task in &open {
            if let Some(name) = &task.project {
                match projects.iter_mut().find(|(n, _)| n == name) {
                    Some((_, n)) => *n += 1,
                    None => projects.push((name.clone(), 1)),
                }
            }
        }
        projects.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));

        let p = *p;
        let now = store::now();
        let mut avgs: HashMap<&str, (u64, u64)> = HashMap::new();
        for task in self.here().filter(|t| t.status == Status::Done) {
            if let (Some(name), Some(w)) = (task.project.as_deref(), task.worked(now).filter(|w| *w >= 60)) {
                let e = avgs.entry(name).or_default();
                *e = (e.0 + w, e.1 + 1);
            }
        }
        let avg_of = |name: &str| avgs.get(name).map(|(sum, n)| dur(sum / n));
        let any_avg = projects.iter().any(|(n, _)| avgs.contains_key(n.as_str()));
        let item = move |id: ElementId, lead: AnyElement, label: String, extra: Option<String>, count: usize, on: bool| {
            let hover = p.hover;
            h_flex()
                .id(id)
                .h(px(28.))
                .px(px(8.))
                .gap(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(on, |d| d.bg(p.sidebar_sel))
                .when(!on, |d| d.hover(move |s| s.bg(hover)))
                .child(div().w(px(16.)).flex().justify_center().child(lead))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .when_some(extra, |d, e| d.child(div().text_size(px(12.5)).text_color(p.subtle).child(e)))
                .child(div().min_w(px(14.)).flex().justify_end().text_size(px(13.)).text_color(p.subtle).child(count.to_string()))
        };
        let section = |s: &'static str| div().px(px(8.)).pt(px(14.)).pb(px(4.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(p.subtle).child(s);
        let all_on = self.project_filter.is_none() && !self.only_fire;

        v_flex()
            .size_full()
            .px(px(10.))
            .pb(px(10.))
            .text_size(px(14.))
            .child(section(t.board))
            .child(item("side-all".into(), icon("bb/kanban.svg", 15., p.acc).into_any_element(), t.all.into(), None, open.len(), all_on).on_click(cx.listener(
                |this, _, _, cx| {
                    this.project_filter = None;
                    this.only_fire = false;
                    cx.notify();
                },
            )))
            .child(item("side-fire".into(), icon("bb/flame.svg", 15., p.red).into_any_element(), t.only_fire.into(), None, fires, self.only_fire).on_click(
                cx.listener(|this, _, _, cx| {
                    this.only_fire = !this.only_fire;
                    cx.notify();
                }),
            ))
            .when(!projects.is_empty(), |d| {
                d.child(h_flex().justify_between().child(section(t.projects)).when(any_avg, |d| {
                    d.child(div().px(px(8.)).pt(px(14.)).pb(px(4.)).text_size(px(12.)).text_color(p.subtle).child(t.avg))
                }))
            })
            .children(projects.into_iter().enumerate().map(|(i, (name, n))| {
                let on = self.project_filter.as_deref() == Some(name.as_str());
                let dot = div().size(px(9.)).rounded_full().bg(self.pcolor(&name)).into_any_element();
                let avg = any_avg.then(|| avg_of(&name).unwrap_or_else(|| "—".into()));
                item(("side-p", i).into(), dot, name.clone(), avg, n, on).on_click(cx.listener(move |this, _, _, cx| {
                    this.project_filter = if on { None } else { Some(name.clone()) };
                    cx.notify();
                }))
            }))
            .child(div().flex_1())
            .child(self.week(&p, now))
    }

    /// "This week": hours in Now per day, and how long finished tasks took.
    fn week(&self, p: &Pal, now: u64) -> impl IntoElement {
        let t = self.t();
        let (days, today) = week_days(now, utc_offset());
        let per_day: Vec<u64> = (0..7).map(|i| self.here().map(|task| task.time_in(Status::Now, days[i], days[i + 1], now)).sum()).collect();
        let total: u64 = per_day.iter().sum();
        let finished: Vec<&Task> = self.here().filter(|task| task.status == Status::Done && task.done_at.is_some_and(|d| d >= days[0])).collect();
        let timed: Vec<u64> = finished.iter().filter_map(|task| task.worked(now)).filter(|w| *w >= 60).collect();
        let mut line = format!("{} {}", finished.len(), if finished.len() == 1 { t.done_word.0 } else { t.done_word.1 });
        if !timed.is_empty() {
            line += &format!(" · {} {}", t.avg, dur(timed.iter().sum::<u64>() / timed.len() as u64));
        }
        let tracked = self.here().any(|task| !task.history.is_empty());
        let max = per_day.iter().copied().max().unwrap_or(0).max(1);
        let p = *p;

        v_flex()
            .mb(px(8.))
            .p(px(12.))
            .rounded(px(10.))
            .bg(p.fill)
            .gap(px(2.))
            .child(div().text_size(px(12.5)).text_color(p.muted).child(t.this_week))
            .when(!tracked, |d| d.child(div().text_size(px(12.5)).text_color(p.subtle).child(t.track_hint)))
            .when(tracked, |d| {
                d.child(
                    h_flex()
                        .items_baseline()
                        .gap(px(6.))
                        .child(div().text_size(px(22.)).font_weight(FontWeight::SEMIBOLD).child(dur(total)))
                        .child(div().text_size(px(12.5)).text_color(p.muted).child(t.worked_hours)),
                )
                .child(div().text_size(px(12.5)).text_color(p.muted).child(line))
                .child(h_flex().mt(px(8.)).h(px(34.)).items_end().gap(px(4.)).children(per_day.iter().enumerate().map(|(i, &v)| {
                    let frac = (v as f32 / max as f32).max(0.08);
                    div().flex_1().h(relative(frac)).rounded(px(2.)).bg(if v > 0 { p.acc } else { p.line }).when(i > today, |d| d.opacity(0.5))
                })))
                .child(h_flex().gap(px(4.)).text_size(px(10.5)).text_color(p.subtle).children(
                    t.week_days.iter().enumerate().map(|(i, d)| div().flex_1().flex().justify_center().when(i == today, |el| el.text_color(p.text)).child(*d)),
                ))
            })
    }

    fn board_island(&self, p: &Pal, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t();
        let mono = Self::mono(cx);
        let capture = div().key_context("Field").flex_none().mx(px(16.)).mt(px(14.)).rounded(px(8.)).bg(p.input).child(
            Input::new(&self.capture)
                .prefix(Icon::new(IconName::Plus).small().text_color(p.subtle))
                .suffix(
                    h_flex()
                        .gap(px(10.))
                        .text_size(px(12.))
                        .text_color(p.subtle)
                        .child(h_flex().gap(px(4.)).child(kbd("⏎", p, mono.clone())).child(t.create))
                        .child(h_flex().gap(px(4.)).child(kbd("⌘⏎", p, mono.clone())).child(t.create_claude)),
                ),
        );

        let columns = div()
            .id("columns")
            .key_context("Board")
            .track_focus(&self.board_focus)
            .flex_1()
            .min_h_0()
            .w_full()
            .px(px(10.))
            .pt(px(12.))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| this.board_focus.focus(window, cx)))
            .child(h_resizable("columns-split").children(Status::COLUMNS.into_iter().enumerate().map(|(i, s)| {
                resizable_panel().size_range(px(180.)..px(900.)).child(div().size_full().px(px(6.)).child(self.column(i, s, p, cx)))
            })));

        v_flex().size_full().child(capture).child(columns)
    }

    fn column(&self, index: usize, status: Status, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let mono = Self::mono(cx);
        let tasks = self.visible(status, cx);
        let is_now = status == Status::Now;
        let in_now = self.board.count_in(self.cur(), Status::Now);
        let wip = self.board.wip(self.cur());

        let mut header = h_flex()
            .h(px(32.))
            .flex_none()
            .gap(px(8.))
            .px(px(4.))
            .text_size(px(15.))
            .font_weight(FontWeight::BOLD)
            .child(STATUS_NAMES[index](t))
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(px(13.))
                    .text_color(p.subtle)
                    .child(if is_now { format!("{in_now} / {wip}") } else { tasks.len().to_string() }),
            );
        if is_now {
            header = header.child(div().flex_1()).child(h_flex().gap(px(3.)).children(
                (0..wip).map(|i| div().w(px(16.)).h(px(4.)).rounded(px(2.)).bg(if i < in_now { p.acc } else { p.border })),
            ));
        }
        let header: AnyElement = if is_now && self.shake > 0 {
            header
                .with_animation(("shake", self.shake), Animation::new(Duration::from_millis(420)), |el, v| {
                    el.relative().left(px((v * std::f32::consts::TAU * 3.).sin() * (1. - v) * 7.))
                })
                .into_any_element()
        } else {
            header.into_any_element()
        };

        let free = (is_now && in_now < wip).then(|| {
            let slot = 
            h_flex()
                .h(px(84.))
                .justify_center()
                .gap(px(6.))
                .rounded(px(10.))
                .border_1()
                .border_dashed()
                .border_color(p.border)
                .text_size(px(13.))
                .text_color(p.subtle)
                .child(t.free_slot)
                .child(kbd("⏎", p, mono.clone()));
            slot.with_animation(("free", in_now), Animation::new(Duration::from_millis(320)).with_easing(ease_out_quint()), |el, v| el.opacity(v))
        });
        let mut cards: Vec<AnyElement> = tasks.iter().map(|task| self.card(task, p, false, cx)).collect();
        for g in self.leaving.iter().filter(|g| g.task.status.column() == status.column()) {
            let dir = g.dir;
            let ghost = div().w_full().overflow_hidden().child(self.card(&g.task, p, true, cx)).with_animations(
                ("out", g.n),
                vec![
                    Animation::new(Duration::from_millis(170)).with_easing(ease_out_quint()),
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                ],
                move |el, phase, v| match phase {
                    0 => el.opacity(1. - v).relative().left(px(dir * 18. * v)),
                    _ => el.opacity(0.).max_h(px(190. * (1. - v))),
                },
            );
            cards.insert(g.index.min(cards.len()), ghost.into_any_element());
        }

        let list = div().id(("list", index)).flex_1().min_h_0().overflow_y_scroll().child(
            v_flex()
                .w_full()
                .gap(px(8.))
                .pt(px(2.))
                .pb(px(14.))
                .children(cards)
                .children(free),
        );

        let drop_bg = p.drop_bg;
        v_flex()
            .id(("col", index))
            .flex_1()
            .min_w_0()
            .h_full()
            .gap(px(6.))
            .rounded(px(8.))
            .when(is_now, |d| d.bg(p.wip_bg).px(px(6.)))
            .drag_over::<DragCard>(move |s, _, _, _| s.bg(drop_bg))
            .on_drop(cx.listener(move |this, d: &DragCard, window, cx| {
                this.move_task(d.id, status, cx);
                this.select(d.id, window, cx);
            }))
            .child(header)
            .child(list)
            .into_any_element()
    }

    fn card(&self, task: &Task, p: &Pal, ghost: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let mono = Self::mono(cx);
        let id = task.id;
        let now = store::now();
        let selected = self.selected == Some(id);
        let done = task.status.is_closed();

        let mut head = h_flex()
            .min_w_0()
            .overflow_hidden()
            .gap(px(8.))
            .text_size(px(12.))
            .child(div().font_family(mono.clone()).text_color(p.muted).child(format!("BB-{id}")));
        if task.urgent {
            head = head.child(
                h_flex()
                    .gap(px(3.))
                    .text_color(p.red)
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(icon("bb/flame.svg", 12., p.red))
                    .child(t.fire),
            );
        }
        if task.status == Status::WontDo {
            head = head.child(div().px(px(6.)).rounded(px(4.)).bg(p.fill).text_color(p.muted).child(t.wont_do));
        }
        if self.triaging.contains(&id) {
            head = head.child(h_flex().min_w_0().gap(px(4.)).text_color(p.acc).child(Spinner::new().xsmall().color(p.acc)).child(div().truncate().child(t.triaging)));
        } else if task.claude_touched {
            head = head.child(h_flex().min_w_0().gap(px(3.)).text_color(p.acc).child(icon("bb/sparkles.svg", 12., p.acc)).child(div().truncate().child(t.updated_by_claude)));
        }

        let meta: AnyElement = match task.eta_left(now).filter(|_| !done) {
            Some(left) => {
                let color = if left < 0 { p.red } else { p.amber };
                let chip = h_flex()
                    .gap(px(4.))
                    .font_family(mono.clone())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(color)
                    .child(icon("bb/clock.svg", 12., color))
                    .child(clock(left));
                if left < 0 {
                    chip.with_animation(
                        ("late", id),
                        Animation::new(Duration::from_millis(1400)).repeat().with_easing(pulsating_between(0.45, 1.)),
                        |el, v| el.opacity(v),
                    )
                    .into_any_element()
                } else {
                    chip.into_any_element()
                }
            }
            None if done && task.worked(now).is_some_and(|w| w >= 60) => h_flex()
                .gap(px(4.))
                .child(icon("bb/timer.svg", 12., p.muted))
                .child(dur(task.worked(now).unwrap_or(0)))
                .into_any_element(),
            None => match (&task.note, task.status) {
                (Some(note), Status::Waiting) => {
                    h_flex().gap(px(4.)).min_w_0().child(icon("bb/hourglass.svg", 12., p.muted)).child(div().truncate().child(note.clone())).into_any_element()
                }
                (Some(note), _) => div().truncate().child(note.clone()).into_any_element(),
                _ => {
                    let since = if done { task.done_at.unwrap_or(task.updated) } else { task.created };
                    div().child(ago(now.saturating_sub(since), t)).into_any_element()
                }
            },
        };

        let project = task.project.clone();
        let footer = h_flex()
            .gap(px(8.))
            .text_size(px(12.5))
            .text_color(p.muted)
            .child(
                h_flex()
                    .flex_none()
                    .gap(px(5.))
                    .child(div().size(px(8.)).rounded_full().bg(project.as_deref().map(|n| self.pcolor(n)).unwrap_or(p.subtle)))
                    .child(project.unwrap_or_else(|| t.no_project.into())),
            )
            .child(meta)
            .child(div().flex_1())
            .when(task.branch.is_some(), |d| d.child(icon("bb/git-branch.svg", 13., p.muted)))
            .when(task.session.is_some(), |d| d.child(icon("bb/sparkles.svg", 13., p.acc)))
            .when_some(task.requester.as_deref(), |d, who| {
                d.child(
                    div()
                        .flex_none()
                        .size(px(20.))
                        .rounded_full()
                        .bg(p.hover)
                        .text_color(p.muted)
                        .text_size(px(10.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(initials(who)),
                )
            });

        let border_hover = p.acc.opacity(0.45);
        let card = v_flex()
            .id(("card", id))
            .w_full()
            .min_w_0()
            .gap(px(7.))
            .px(px(12.))
            .py(px(10.))
            .rounded(px(10.))
            .bg(p.card)
            .shadow(p.card_shadow())
            .border_1()
            .border_color(if selected { p.acc } else if p.dark { p.border } else { gpui::transparent_black() })
            .cursor_pointer()
            .when(!selected, |d| d.hover(move |s| s.border_color(border_hover)))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.board_focus.focus(window, cx);
                this.select(id, window, cx);
            }))
            .on_drag(DragCard { id, title: task.title.clone().into() }, |d, _, _, cx| cx.new(|_| d.clone()))
            .child(head)
            .child(
                div()
                    .w_full()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .line_clamp(3)
                    .text_ellipsis()
                    .when(done, |d| d.text_color(p.muted))
                    .when(task.status == Status::WontDo, |d| d.line_through())
                    .child(task.title.clone()),
            )
            .child(footer);

        if ghost {
            return card.into_any_element();
        }
        // Right click selects the card, then offers everything the Task menu does.
        let focus = self.board_focus.clone();
        let project_ctx = (cx.entity(), task.id, self.project_names(), task.project.clone());
        let status = task.status;
        let has_source = task.source.is_some();
        let card = card
            .on_mouse_down(MouseButton::Right, cx.listener(move |this, _, window, cx| {
                this.board_focus.focus(window, cx);
                this.select(id, window, cx);
            }))
            .context_menu(move |menu, window, cx| card_menu(menu, t, status, has_source, focus.clone(), project_ctx.clone(), window, cx));
        if self.fresh.contains_key(&id) {
            div()
                .w_full()
                .child(card)
                .with_animation(("in", id), Animation::new(Duration::from_millis(280)).with_easing(ease_out_quint()), |el, v| {
                    el.opacity(v).relative().top(px((1. - v) * -10.))
                })
                .into_any_element()
        } else {
            card.into_any_element()
        }
    }

    fn detail(&self, p: &Pal, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t();
        let mono = Self::mono(cx);
        let task = self.selected.and_then(|id| self.board.get(id)).cloned();
        let header = h_flex()
            .h(px(44.))
            .flex_none()
            .px(px(14.))
            .gap(px(8.))
            .border_b_1()
            .border_color(p.line)
            .font_weight(FontWeight::SEMIBOLD)
            .when_some(task.as_ref(), |d, task| {
                d.child(div().font_family(mono.clone()).text_size(px(12.)).font_weight(FontWeight::NORMAL).text_color(p.muted).child(format!("BB-{}", task.id)))
            })
            .child(t.detail);

        let body: AnyElement = match task {
            None => v_flex()
                .p(px(14.))
                .gap(px(10.))
                .child(div().text_color(p.muted).mb(px(6.)).child(t.select_hint))
                .children(t.keys.iter().map(|(k, label)| {
                    h_flex().gap(px(10.)).text_size(px(13.)).child(h_flex().w(px(96.)).flex_none().child(kbd(k, p, mono.clone()))).child(div().text_color(p.muted).child(*label))
                }))
                .into_any_element(),
            Some(task) => self.detail_body(&task, p, mono, cx).into_any_element(),
        };
        let body = div()
            .w_full()
            .child(body)
            .with_animation(("detail-in", self.selected.unwrap_or(0)), Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()), |el, v| {
                el.opacity(v).relative().left(px((1. - v) * 10.))
            });

        v_flex()
            .size_full()
            .bg(p.inspector)
            .border_l_1()
            .border_color(p.line)
            .child(header)
            .child(div().id("detail").flex_1().min_h_0().overflow_y_scroll().child(body))
    }

    fn detail_body(&self, task: &Task, p: &Pal, mono: SharedString, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.t();
        let now = store::now();
        let label = |s: &'static str| div().text_size(px(12.)).text_color(p.muted).mb(px(6.)).child(s);
        let row = |k: &'static str, v: AnyElement| {
            h_flex().gap(px(8.)).text_size(px(13.5)).child(div().w(px(96.)).flex_none().text_color(p.muted).child(k)).child(div().min_w_0().child(v))
        };

        let eta_line = match task.eta_left(now).filter(|_| !task.status.is_closed()) {
            Some(left) => h_flex()
                .gap(px(4.))
                .child(t.eta)
                .child("·")
                .child(if left < 0 { t.eta_late } else { t.eta_left })
                .child(div().font_family(mono.clone()).font_weight(FontWeight::SEMIBOLD).text_color(if left < 0 { p.red } else { p.amber }).child(clock(left))),
            None => h_flex().child(t.eta),
        };
        let presets: [(&str, Option<i64>); 5] = [("5 min", Some(5)), ("15 min", Some(15)), ("1 h", Some(60)), ("4 h", Some(240)), ("—", None)];
        let segmented = h_flex().rounded(px(7.)).bg(p.fill).p(px(2.)).gap(px(2.)).children(presets.into_iter().enumerate().map(
            |(i, (name, minutes))| {
                let hover = p.hover;
                div()
                    .id(("eta", i))
                    .flex_1()
                    .py(px(4.))
                    .flex()
                    .justify_center()
                    .rounded(px(5.))
                    .text_size(px(13.))
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| this.set_eta(minutes, cx)))
            },
        ));

        let id = task.id;
        let actions = h_flex()
            .flex_wrap()
            .gap(px(8.))
            .when(!task.status.is_closed(), |d| {
                d.child(Button::new("done").primary().small().icon(IconName::Check).label(t.complete).tooltip("D").on_click(cx.listener(
                    move |this, _, _, cx| this.move_task(id, Status::Done, cx),
                )))
            })
            .when(task.status != Status::Now && !task.status.is_closed(), |d| {
                d.child(Button::new("start").small().label(t.start).tooltip("⏎").on_click(cx.listener(move |this, _, _, cx| this.move_task(id, Status::Now, cx))))
            })
            .when(task.status != Status::Waiting && !task.status.is_closed(), |d| {
                d.child(Button::new("wait").small().label(t.wait).tooltip("W").on_click(cx.listener(move |this, _, _, cx| this.move_task(id, Status::Waiting, cx))))
            })
            .when(!task.status.is_closed(), |d| {
                d.child(Button::new("wontdo").small().ghost().label(t.wont_do).tooltip("X").on_click(cx.listener(move |this, _, _, cx| this.move_task(id, Status::WontDo, cx))))
            })
            .when(task.status != Status::Inbox, |d| {
                d.child(Button::new("back").small().label(t.back).tooltip("⌫").on_click(cx.listener(move |this, _, _, cx| this.move_task(id, Status::Inbox, cx))))
            })
            .child(Button::new("delete").ghost().small().icon(IconName::Delete).tooltip(format!("{} (⌘⌫)", t.delete)).on_click(cx.listener(|this, _, _, cx| this.delete(cx))));

        v_flex()
            .p(px(14.))
            .gap(px(16.))
            .child(
                v_flex()
                    .gap(px(6.))
                    .when(task.urgent, |d| {
                        d.child(h_flex().gap(px(3.)).text_size(px(12.)).font_weight(FontWeight::SEMIBOLD).text_color(p.red).child(icon("bb/flame.svg", 12., p.red)).child(t.fire))
                    })
                    .child(div().key_context("Field").child(Input::new(&self.title_input))),
            )
            .child(
                v_flex()
                    .gap(px(7.))
                    .child(row(t.project, self.project_picker(task, p, cx)))
                    .when_some(task.requester.clone(), |d, who| d.child(row(t.requested_by, div().child(who).into_any_element())))
                    .child(row(t.created, div().child(ago(now.saturating_sub(task.created), t)).into_any_element()))
                    .when_some(task.worked(now).filter(|w| *w >= 60 || task.status == Status::Now), |d, w| {
                        let stints = task.stints(now).iter().filter(|s| s.0 == Status::Now).count();
                        let value = h_flex()
                            .gap(px(8.))
                            .when(task.status == Status::Now, |d| {
                                d.child(div().size(px(8.)).rounded_full().bg(p.green).with_animation(
                                    ("working", id),
                                    Animation::new(Duration::from_millis(1600)).repeat().with_easing(pulsating_between(0.35, 1.)),
                                    |el, v| el.opacity(v),
                                ))
                            })
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(dur(w)))
                            .when(task.status == Status::Now, |d| {
                                let more = if stints > 1 { format!(" · {stints}{}", t.stint) } else { String::new() };
                                d.child(div().text_color(p.muted).child(format!("{}{more}", t.counting)))
                            });
                        d.child(row(t.worked, value.into_any_element()))
                    }),
            )
            .child(self.timeline(task, p, now))
            // Notes run long, so they get the full width under their label.
            .when_some(task.note.clone(), |d, note| d.child(v_flex().child(label(t.note)).child(div().text_size(px(13.5)).child(note))))
            .when_some(task.source.clone(), |d, src| {
                d.child(
                    v_flex().child(label(t.original)).child(
                        div().rounded(px(8.)).bg(p.fill).px(px(10.)).py(px(9.)).text_size(px(13.5)).child(src),
                    ),
                )
            })
            .child(self.related_section(task, p, mono.clone(), cx))
            .child(v_flex().child(div().text_size(px(12.)).text_color(p.muted).mb(px(6.)).child(eta_line)).child(segmented))
            .child(
                Button::new("triage")
                    .small()
                    .icon(Icon::empty().path("bb/sparkles.svg"))
                    .label(t.triage)
                    .tooltip("C")
                    .loading(self.triaging.contains(&id))
                    .disabled(self.claude.is_none())
                    .on_click(cx.listener(move |this, _, _, cx| this.triage(id, cx))),
            )
            .child(actions)
    }

    /// Claude sessions and branches that look like this task, with copy-to-resume and link.
    fn related_section(&self, task: &Task, p: &Pal, mono: SharedString, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        let id = task.id;
        let now = store::now();
        let header = h_flex()
            .gap(px(6.))
            .mb(px(6.))
            .text_size(px(12.))
            .text_color(p.muted)
            .child(icon("bb/git-branch.svg", 13., p.muted))
            .child(t.related);
        let Some(index) = self.related.clone() else {
            return v_flex()
                .child(header)
                .child(h_flex().gap(px(6.)).text_size(px(13.)).text_color(p.subtle).child(Spinner::new().xsmall()).child(t.searching))
                .into_any_element();
        };
        let (mut sessions, mut branches) = related::matches(&index, task);
        // A linked session or branch always shows, first, even if the words drifted apart.
        if let Some(s) = task.session.as_deref().and_then(|sid| index.sessions.iter().find(|x| x.id == sid)) {
            sessions.retain(|x| x.id != s.id);
            sessions.insert(0, s);
        }
        if let Some(b) = task.branch.as_deref().and_then(|l| index.branches.iter().find(|x| x.label() == l)) {
            branches.retain(|x| x.label() != b.label());
            branches.insert(0, b);
        }
        if sessions.is_empty() && branches.is_empty() {
            return v_flex().child(header).child(div().text_size(px(13.)).text_color(p.subtle).child(t.related_none)).into_any_element();
        }

        let hover = p.hover;
        let row = |rid: ElementId, lead: AnyElement, title: AnyElement, sub: AnyElement, pin: AnyElement| {
            h_flex()
                .id(rid)
                .items_start()
                .gap(px(8.))
                .px(px(8.))
                .py(px(7.))
                .rounded(px(8.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .child(div().pt(px(2.)).child(lead))
                .child(v_flex().flex_1().min_w_0().gap(px(2.)).child(title).child(sub))
                .child(pin)
        };
        let pin_btn = |pid: ElementId, linked: bool| {
            div()
                .id(pid)
                .flex_none()
                .p(px(3.))
                .rounded(px(5.))
                .hover(move |s| s.bg(hover))
                .child(icon("bb/pin.svg", 13., if linked { p.acc } else { p.subtle }))
                .tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(if linked { t.unpin } else { t.pin }).build(window, cx))
        };

        let mut list = v_flex().gap(px(2.));
        if !sessions.is_empty() {
            list = list.child(div().px(px(8.)).pt(px(2.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.subtle).child(t.sessions));
        }
        for (i, s) in sessions.into_iter().enumerate() {
            let linked = task.session.as_deref() == Some(s.id.as_str());
            let folder = s.cwd.rsplit('/').next().unwrap_or("").to_string();
            let resume = format!("cd '{}' && claude --resume {}", s.cwd, s.id);
            let (sid, sbranch) = (s.id.clone(), s.branch.clone().map(|b| format!("{folder}:{b}")));
            let sub = h_flex()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(p.muted)
                .child(div().flex_none().child(folder))
                .when_some(s.branch.clone(), |d, b| {
                    d.child(icon("bb/git-branch.svg", 11., p.subtle)).child(div().min_w_0().truncate().font_family(mono.clone()).child(b))
                })
                .child(div().flex_none().child(ago(now.saturating_sub(s.modified), t)))
                .into_any_element();
            let has_branch = task.branch.is_some();
            let pin = pin_btn(("pin-s", i).into(), linked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let branch = if linked { None } else if has_branch { None } else { sbranch.clone().map(Some) };
                    let session = Some(if linked { None } else { Some(sid.clone()) });
                    this.change(cx, |b| b.apply(id, Patch { session, branch, ..Default::default() }));
                }))
                .into_any_element();
            list = list.child(
                row(
                    ("rel-s", i).into(),
                    icon("bb/sparkles.svg", 13., p.acc).into_any_element(),
                    div().text_size(px(13.5)).line_clamp(2).text_ellipsis().child(s.title.clone()).into_any_element(),
                    sub,
                    pin,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(resume.clone()));
                    this.say(this.t().copied_resume, false);
                    cx.notify();
                })),
            );
        }
        if !branches.is_empty() {
            list = list.child(div().px(px(8.)).pt(px(6.)).text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(p.subtle).child(t.branches));
        }
        for (i, b) in branches.into_iter().enumerate() {
            let label = b.label();
            let linked = task.branch.as_deref() == Some(label.as_str());
            let switch = format!("git -C '{}' switch '{}'", b.repo.display(), b.name);
            let sub = h_flex()
                .gap(px(6.))
                .text_size(px(12.))
                .text_color(p.muted)
                .child(b.repo_name())
                .child(ago(now.saturating_sub(b.modified), t))
                .into_any_element();
            let pin = pin_btn(("pin-b", i).into(), linked)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let branch = Some(if linked { None } else { Some(label.clone()) });
                    this.change(cx, |b| b.apply(id, Patch { branch, ..Default::default() }));
                }))
                .into_any_element();
            list = list.child(
                row(
                    ("rel-b", i).into(),
                    icon("bb/git-branch.svg", 13., p.muted).into_any_element(),
                    div().text_size(px(13.5)).font_family(mono.clone()).truncate().child(b.name.clone()).into_any_element(),
                    sub,
                    pin,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(switch.clone()));
                    this.say(this.t().copied_switch, false);
                    cx.notify();
                })),
            );
        }
        v_flex().child(header).child(div().mx(px(-8.)).child(list)).into_any_element()
    }

    /// The task's project: a menu of the board's projects, or a field while naming a new one.
    fn project_picker(&self, task: &Task, p: &Pal, cx: &mut Context<Self>) -> AnyElement {
        let t = self.t();
        if self.naming_project {
            return div().key_context("Field").w_full().child(Input::new(&self.project_input).small()).into_any_element();
        }
        let (main, id, names, current) = (cx.entity(), task.id, self.project_names(), task.project.clone());
        let label: SharedString = current.clone().unwrap_or_else(|| t.no_project.into()).into();
        h_flex()
            .gap(px(4.))
            .child(div().size(px(8.)).rounded_full().bg(current.as_deref().map(|n| self.pcolor(n)).unwrap_or(p.subtle)))
            .child(
                Button::new("project")
                    .ghost()
                    .xsmall()
                    .label(label)
                    .dropdown_caret(true)
                    .dropdown_menu(move |menu, _, _| project_menu(menu, t, main.clone(), id, &names, current.as_deref())),
            )
            .into_any_element()
    }

    /// "Where the time went": one bar of the open-column stints, then totals per column.
    fn timeline(&self, task: &Task, p: &Pal, now: u64) -> impl IntoElement {
        let t = self.t();
        let stints = task.stints(now);
        let total: u64 = stints.iter().map(|s| s.1).sum();
        let color = |s: Status| match s {
            Status::Now => p.acc,
            Status::Waiting => p.amber,
            _ => p.subtle,
        };
        let legend: Vec<(Status, &str, u64)> = [(Status::Inbox, t.inbox), (Status::Now, t.now), (Status::Waiting, t.waiting)]
            .into_iter()
            .map(|(s, name)| (s, name, stints.iter().filter(|x| x.0 == s).map(|x| x.1).sum::<u64>()))
            .filter(|x| x.2 > 0)
            .collect();
        v_flex().when(total >= 60 && stints.len() > 1, |d| {
            d.gap(px(8.))
                .child(div().text_size(px(12.)).text_color(p.muted).child(t.where_time))
                .child(h_flex().h(px(8.)).w_full().gap(px(2.)).rounded(px(4.)).overflow_hidden().children(
                    stints.iter().map(|&(s, secs)| div().h_full().min_w(px(3.)).w(relative(secs as f32 / total as f32)).bg(color(s))),
                ))
                .child(h_flex().flex_wrap().gap_x(px(14.)).gap_y(px(4.)).text_size(px(12.5)).text_color(p.muted).children(legend.into_iter().map(|(s, name, secs)| {
                    h_flex().gap(px(6.)).child(div().size(px(8.)).rounded(px(2.)).bg(color(s))).child(format!("{name} {}", dur(secs)))
                })))
        })
    }

    fn status_bar(&self, p: &Pal, cx: &App) -> impl IntoElement {
        let t = self.t();
        let now = store::now();
        let open = self.here().filter(|t| !t.status.is_closed());
        let lefts: Vec<i64> = open.filter_map(|t| t.eta_left(now)).collect();
        let late = lefts.iter().filter(|s| **s < 0).count();
        let nearest = lefts.iter().copied().filter(|s| *s >= 0).min();
        let file = self.path.file_name().map(|f| f.to_string_lossy().to_string()).unwrap_or_default();
        let leaving = self.flash_out;
        let flash = self.flash.clone().map(|(msg, err, _)| {
            div()
                .text_color(if err { p.red } else { p.acc })
                .child(msg)
                .with_animation(("flash", self.flash_n), Animation::new(Duration::from_millis(240)).with_easing(ease_out_quint()), move |el, v| {
                    el.opacity(if leaving { 1. - v } else { v }).relative().top(px(if leaving { v * 4. } else { (1. - v) * 4. }))
                })
        });
        h_flex()
            .h(px(26.))
            .flex_none()
            .px(px(14.))
            .gap(px(16.))
            .border_t_1()
            .border_color(p.line)
            .text_size(px(12.5))
            .text_color(p.muted)
            .child(
                h_flex()
                    .gap(px(6.))
                    .child(div().size(px(7.)).rounded_full().bg(if self.claude.is_some() { p.green } else { p.red }))
                    .child(if self.claude.is_some() { t.claude_found } else { t.claude_missing }),
            )
            .child(format!("{} {}/{}", t.now, self.board.count_in(self.cur(), Status::Now), self.board.wip(self.cur())))
            .when_some(nearest, |d, s| d.child(h_flex().gap(px(4.)).child(t.nearest_eta).child(div().font_family(Self::mono(cx)).child(clock(s)))))
            .when(late > 0, |d| d.child(div().text_color(p.red).child(format!("{late} {}", t.late))))
            .children(flash)
            .child(div().flex_1())
            .child(match &self.load_error {
                Some(e) => div().text_color(p.red).child(e.clone()),
                None => div().child(format!("{file} · {}", t.saved)),
            })
    }
}

impl Render for Backboard {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::of(cx);
        v_flex()
            .size_full()
            .bg(p.chrome)
            .text_color(p.text)
            .text_size(px(14.))
            .key_context("Backboard")
            .on_action(cx.listener(|this, _: &FocusCapture, window, cx| this.capture.update(cx, |s, cx| s.focus(window, cx))))
            .on_action(cx.listener(|this, _: &FocusSearch, window, cx| this.search.update(cx, |s, cx| s.focus(window, cx))))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.board_focus.focus(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleLang, window, cx| this.toggle_lang(window, cx)))
            .on_action(cx.listener(|this, _: &Up, window, cx| this.nav(0, -1, window, cx)))
            .on_action(cx.listener(|this, _: &Down, window, cx| this.nav(0, 1, window, cx)))
            .on_action(cx.listener(|this, _: &Left, window, cx| this.nav(-1, 0, window, cx)))
            .on_action(cx.listener(|this, _: &Right, window, cx| this.nav(1, 0, window, cx)))
            .on_action(cx.listener(|this, _: &MoveNow, _, cx| this.move_selected(Status::Now, cx)))
            .on_action(cx.listener(|this, _: &MoveDone, _, cx| this.move_selected(Status::Done, cx)))
            .on_action(cx.listener(|this, _: &MoveWait, _, cx| this.move_selected(Status::Waiting, cx)))
            .on_action(cx.listener(|this, _: &MoveInbox, _, cx| this.move_selected(Status::Inbox, cx)))
            .on_action(cx.listener(|this, _: &MoveWontDo, _, cx| this.move_selected(Status::WontDo, cx)))
            .on_action(cx.listener(|this, _: &CopyTitle, _, cx| {
                if let Some(text) = this.selected.and_then(|id| this.board.get(id)).map(|t| t.title.clone()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.say(this.t().copied, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &CopySource, _, cx| {
                if let Some(text) = this.selected.and_then(|id| this.board.get(id)).and_then(|t| t.source.clone()) {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                    this.say(this.t().copied, false);
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &ToggleFire, _, cx| this.toggle_fire(cx)))
            .on_action(cx.listener(|this, _: &Eta5, _, cx| this.set_eta(Some(5), cx)))
            .on_action(cx.listener(|this, _: &Eta15, _, cx| this.set_eta(Some(15), cx)))
            .on_action(cx.listener(|this, _: &Eta60, _, cx| this.set_eta(Some(60), cx)))
            .on_action(cx.listener(|this, _: &Eta240, _, cx| this.set_eta(Some(240), cx)))
            .on_action(cx.listener(|this, _: &EtaClear, _, cx| this.set_eta(None, cx)))
            .on_action(cx.listener(|this, _: &Triage, _, cx| {
                if let Some(id) = this.selected {
                    this.triage(id, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| this.open_settings(window, cx)))
            .on_action(cx.listener(|this, a: &SwitchBoard, _, cx| this.switch_board(a.0, cx)))
            .on_action(cx.listener(|this, _: &Delete, _, cx| this.delete(cx)))
            .on_action(cx.listener(|this, _: &Undo, window, cx| this.undo(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| this.toggle_sidebar(cx)))
            .on_action(cx.listener(|this, _: &ToggleInspector, _, cx| this.toggle_inspector(cx)))
            .on_drag_move(cx.listener(|this, e: &DragMoveEvent<PanelDrag>, window, cx| {
                let x = e.event.position.x / px(1.);
                match e.drag(cx) {
                    PanelDrag::Sidebar => this.sidebar_w = x.clamp(170., 380.),
                    PanelDrag::Inspector => this.inspector_w = (window.viewport_size().width / px(1.) - x).clamp(280., 620.),
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ToggleOnlyFire, _, cx| {
                this.only_fire = !this.only_fire;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ShowShortcuts, _, cx| {
                this.selected = None;
                if !this.inspector_open {
                    this.toggle_inspector(cx);
                }
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &ConnectClaude, _, cx| this.copy_mcp(cx)))
            .on_action(cx.listener(|this, _: &RevealData, _, _| {
                let _ = std::process::Command::new("open").arg("-R").arg(&this.path).spawn();
            }))
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &FullScreen, window, _| window.toggle_fullscreen())
            .on_action(|_: &About, window, cx| {
                let detail = format!("v{}
Local-first · Claude via MCP", env!("CARGO_PKG_VERSION"));
                let _ = window.prompt(PromptLevel::Info, "Backboard", Some(&detail), &["OK"], cx);
            })
            .child(self.title_bar(&p, cx))
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .items_start()
                    .child(self.side_panel(PanelDrag::Sidebar, self.sidebar(&p, cx).into_any_element()))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .bg(p.content)
                            .when(self.sidebar_open, |d| d.rounded_tl(px(12.)).border_l_1())
                            .border_t_1()
                            .border_color(p.line)
                            .overflow_hidden()
                            .child(
                                h_flex()
                                    .flex_1()
                                    .min_h_0()
                                    .w_full()
                                    .items_start()
                                    .child(div().flex_1().min_w_0().h_full().child(self.board_island(&p, cx)))
                                    .child(self.side_panel(PanelDrag::Inspector, self.detail(&p, cx).into_any_element())),
                            )
                            .child(self.status_bar(&p, cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn week_starts_on_local_monday() {
        assert_eq!((parse_offset("-0300\n"), parse_offset("+0530"), parse_offset("")), (-10800, 19800, 0));
        // Saturday 2026-11-28 23:00 in São Paulo is already Sunday in UTC.
        let (days, today) = week_days(1795917600, -10800);
        assert_eq!(today, 5);
        assert_eq!(days[0], 1795402800); // Monday 2026-11-23 00:00 -03:00
        assert_eq!(days[7] - days[0], 7 * 86400);
    }
}
