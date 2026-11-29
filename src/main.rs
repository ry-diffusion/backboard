mod claude;
mod i18n;
mod mcp;
mod related;
mod settings;
mod store;
mod triage;
mod ui;

use std::borrow::Cow;

use gpui::{
    App, AppContext, AssetSource, Bounds, KeyBinding, SharedString, WindowBackgroundAppearance, WindowBounds, WindowOptions, px, size,
};
use gpui_component::{Root, TitleBar};

use ui::*;

/// Bundled icons first, then gpui-kit's set.
struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> anyhow::Result<Option<Cow<'static, [u8]>>> {
        let own: Option<&'static [u8]> = match path {
            "bb/flame.svg" => Some(include_bytes!("../assets/icons/flame.svg")),
            "bb/clock.svg" => Some(include_bytes!("../assets/icons/clock.svg")),
            "bb/sparkles.svg" => Some(include_bytes!("../assets/icons/sparkles.svg")),
            "bb/hourglass.svg" => Some(include_bytes!("../assets/icons/hourglass.svg")),
            "bb/kanban.svg" => Some(include_bytes!("../assets/icons/kanban.svg")),
            "bb/git-branch.svg" => Some(include_bytes!("../assets/icons/git-branch.svg")),
            "bb/pin.svg" => Some(include_bytes!("../assets/icons/pin.svg")),
            "bb/timer.svg" => Some(include_bytes!("../assets/icons/timer.svg")),
            "bb/settings.svg" => Some(include_bytes!("../assets/icons/settings.svg")),
            "bb/plus.svg" => Some(include_bytes!("../assets/icons/plus.svg")),
            "bb/folder.svg" => Some(include_bytes!("../assets/icons/folder.svg")),
            _ => None,
        };
        match own {
            Some(bytes) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit_assets::AllAssets.load(path),
        }
    }

    fn list(&self, path: &str) -> anyhow::Result<Vec<SharedString>> {
        gpui_kit_assets::AllAssets.list(path)
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("mcp") {
        mcp::run();
        return;
    }

    gpui_platform::application().with_assets(Assets).run(|cx: &mut App| {
        gpui_component::init(cx);
        load_fonts(cx);
        cx.bind_keys([
            // Menu bar shortcuts first: the menu shows the earliest binding of each action.
            KeyBinding::new("shift-cmd-enter", MoveNow, None),
            KeyBinding::new("cmd-d", MoveDone, None),
            KeyBinding::new("alt-cmd-w", MoveWait, None),
            KeyBinding::new("alt-cmd-backspace", MoveInbox, None),
            KeyBinding::new("alt-cmd-x", MoveWontDo, None),
            KeyBinding::new("shift-cmd-f", ToggleFire, None),
            KeyBinding::new("ctrl-1", Eta5, None),
            KeyBinding::new("ctrl-2", Eta15, None),
            KeyBinding::new("ctrl-3", Eta60, None),
            KeyBinding::new("ctrl-4", Eta240, None),
            KeyBinding::new("ctrl-0", EtaClear, None),
            KeyBinding::new("alt-cmd-c", Triage, None),
            KeyBinding::new("alt-cmd-z", Undo, None),
            KeyBinding::new("ctrl-cmd-s", ToggleSidebar, None),
            KeyBinding::new("alt-cmd-i", ToggleInspector, None),
            KeyBinding::new("alt-cmd-f", ToggleOnlyFire, None),
            KeyBinding::new("ctrl-cmd-f", FullScreen, None),
            KeyBinding::new("cmd-m", Minimize, None),
            KeyBinding::new("cmd-h", Hide, None),
            KeyBinding::new("alt-cmd-h", HideOthers, None),
            KeyBinding::new("cmd-q", Quit, None),
            KeyBinding::new("cmd-,", OpenSettings, None),
            KeyBinding::new("cmd-n", FocusCapture, None),
            KeyBinding::new("cmd-k", FocusSearch, None),
            KeyBinding::new("cmd-l", ToggleLang, None),
            KeyBinding::new("escape", Escape, Some("Field > Input")),
            KeyBinding::new("up", Up, Some("Board")),
            KeyBinding::new("k", Up, Some("Board")),
            KeyBinding::new("down", Down, Some("Board")),
            KeyBinding::new("j", Down, Some("Board")),
            KeyBinding::new("left", Left, Some("Board")),
            KeyBinding::new("h", Left, Some("Board")),
            KeyBinding::new("right", Right, Some("Board")),
            KeyBinding::new("l", Right, Some("Board")),
            KeyBinding::new("enter", MoveNow, Some("Board")),
            KeyBinding::new("d", MoveDone, Some("Board")),
            KeyBinding::new("w", MoveWait, Some("Board")),
            KeyBinding::new("backspace", MoveInbox, Some("Board")),
            KeyBinding::new("i", MoveInbox, Some("Board")),
            KeyBinding::new("x", MoveWontDo, Some("Board")),
            KeyBinding::new("f", ToggleFire, Some("Board")),
            KeyBinding::new("1", Eta5, Some("Board")),
            KeyBinding::new("2", Eta15, Some("Board")),
            KeyBinding::new("3", Eta60, Some("Board")),
            KeyBinding::new("4", Eta240, Some("Board")),
            KeyBinding::new("0", EtaClear, Some("Board")),
            KeyBinding::new("c", Triage, Some("Board")),
            KeyBinding::new("cmd-backspace", Delete, Some("Board")),
            KeyBinding::new("cmd-z", Undo, Some("Board")),
        ]);
        const BOARD_KEYS: [&str; 9] = ["cmd-1", "cmd-2", "cmd-3", "cmd-4", "cmd-5", "cmd-6", "cmd-7", "cmd-8", "cmd-9"];
        cx.bind_keys(BOARD_KEYS.iter().enumerate().map(|(i, k)| KeyBinding::new(k, SwitchBoard(i), None)));
        let lang = store::load(&store::default_path()).ok().and_then(|b| b.lang).as_deref().and_then(i18n::Lang::from_code).unwrap_or_else(i18n::Lang::detect);
        cx.set_menus(app_menus(lang.t()));
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());

        let bounds = Bounds::centered(None, size(px(1320.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(980.), px(600.))),
                window_background: WindowBackgroundAppearance::Blurred,
                ..TitleBar::window_options()
            },
            |window, cx| {
                apply_theme(Some(window), cx);
                let view = cx.new(|cx| Backboard::new(window, cx));
                cx.new(|cx| Root::new(view, window, cx))
            },
        )
        .expect("open window");
        cx.activate(true);
    });
}

fn load_fonts(cx: &mut App) {
    // Atkinson Hyperlegible Next (OFL, assets/fonts/AtkinsonHyperlegibleNext-OFL.txt): built for comfortable reading.
    let _ = cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-Regular.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-Medium.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-SemiBold.ttf").as_slice()),
        Cow::Borrowed(include_bytes!("../assets/fonts/AtkinsonHyperlegibleNext-Bold.ttf").as_slice()),
    ]);
}
