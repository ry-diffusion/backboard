//! The Settings window (⌘,): boards, projects, general, Claude. Every change goes through the main window's locked write.

use gpui::{Focusable as _, AnyElement, AnyWindowHandle, App, AppContext as _, Context, Entity, ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, prelude::*, px};
use gpui_component::{
    Disableable, Icon, IconName, Sizable,
    button::{Button, ButtonVariants},
    h_flex,
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    setting::{NumberFieldOptions, SelectIndex, SettingField, SettingGroup, SettingItem, SettingPage, Settings},
};

use crate::i18n::Tr;
use crate::store::{BOARD_COLORS, BoardDef, ProjectDef, Task};
use crate::ui::{Backboard, Pal, c, project_color};

pub struct SettingsWindow {
    main: Entity<Backboard>,
    main_window: AnyWindowHandle,
    _sub: Subscription,
}

impl SettingsWindow {
    pub fn new(main: Entity<Backboard>, main_window: AnyWindowHandle, cx: &mut Context<Self>) -> Self {
        let _sub = cx.observe(&main, |_, _, cx| cx.notify());
        Self { main, main_window, _sub }
    }
}

/// Runs `f` on board `id` through the main window's locked write.
fn edit_board(main: &Entity<Backboard>, id: &str, cx: &mut App, f: impl FnOnce(&mut BoardDef)) {
    main.update(cx, |m, cx| {
        m.change(cx, |b| {
            if let Some(d) = b.boards.iter_mut().find(|d| d.id == id) {
                f(d);
            }
            Ok(())
        });
    });
}

fn read_board<T: Default>(main: &Entity<Backboard>, id: &str, cx: &App, f: impl Fn(&BoardDef) -> T) -> T {
    main.read(cx).board.boards.iter().find(|d| d.id == id).map(f).unwrap_or_default()
}

fn board_group(main: &Entity<Backboard>, d: &BoardDef, open: usize, removable: bool, t: &'static Tr) -> SettingGroup {
    let (m1, m2, m3, m4, m5, m6, m7) = (main.clone(), main.clone(), main.clone(), main.clone(), main.clone(), main.clone(), main.clone());
    let (i1, i2, i3, i4, i5, i6, i7) = (d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone(), d.id.clone());
    let colors: Vec<(SharedString, SharedString)> = BOARD_COLORS.iter().zip(t.colors).map(|(c, name)| (format!("{c:06X}").into(), name.into())).collect();
    SettingGroup::new().title(d.name.clone()).description(format!("{open} {}", if open == 1 { t.open_n.0 } else { t.open_n.1 })).items([
        SettingItem::new(
            t.name,
            SettingField::input(
                move |cx| read_board(&m1, &i1, cx, |d| SharedString::from(d.name.clone())),
                move |v, cx| {
                    let name = v.trim().to_string();
                    if !name.is_empty() {
                        edit_board(&m2, &i2, cx, |d| d.name = name);
                    }
                },
            ),
        ),
        SettingItem::new(
            t.color,
            SettingField::dropdown(
                colors,
                move |cx| read_board(&m3, &i3, cx, |d| SharedString::from(format!("{:06X}", d.color))),
                move |v, cx| {
                    if let Ok(color) = u32::from_str_radix(&v, 16) {
                        edit_board(&m4, &i4, cx, |d| d.color = color);
                    }
                },
            ),
        ),
        SettingItem::new(
            t.now_limit,
            SettingField::number_input(
                NumberFieldOptions { min: 1., max: 9., step: 1. },
                move |cx| read_board(&m5, &i5, cx, |d| d.wip as f64),
                move |v, cx| edit_board(&m6, &i6, cx, |d| d.wip = v.clamp(1., 9.) as usize),
            ),
        ),
        SettingItem::new(
            t.delete_board,
            SettingField::render(move |_, _, _| {
                let (main, id) = (m7.clone(), i7.clone());
                Button::new(SharedString::from(format!("delete-{id}")))
                    .small()
                    .danger()
                    .label(t.delete_board)
                    .disabled(!removable)
                    .on_click(move |_, _, cx| {
                        let id = id.clone();
                        main.update(cx, |m, cx| {
                            m.change(cx, |b| b.remove_board(&id));
                        });
                    })
            }),
        )
        .description(if removable { "" } else { t.board_in_use }),
    ])
}

/// Keeps a project's name field alive across renders, keyed by the project's id.
struct ProjectRow {
    input: Entity<InputState>,
    _sub: Subscription,
}

/// One project in Settings: color, name (saved on Enter or when the field loses focus), open count, delete.
fn project_row(main: &Entity<Backboard>, board: &str, pd: &ProjectDef, open: usize, t: &'static Tr, window: &mut Window, cx: &mut App) -> AnyElement {
    let p = Pal::of(cx);
    let key = format!("project-{board}-{}", pd.id);
    let state = window.use_keyed_state(SharedString::from(key.clone()), cx, {
        let (main, board, id, name) = (main.clone(), board.to_string(), pd.id, pd.name.clone());
        move |window, cx| {
            let input = cx.new(|cx| InputState::new(window, cx).default_value(name));
            let _sub = cx.subscribe(&input, move |_, input, ev: &InputEvent, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let value = input.read(cx).value().to_string();
                    main.update(cx, |m, cx| {
                        m.change(cx, |b| b.rename_project(&board, id, &value));
                    });
                }
            });
            ProjectRow { input, _sub }
        }
    });
    let input = state.read(cx).input.clone();
    if !input.read(cx).focus_handle(cx).is_focused(window) && input.read(cx).value() != pd.name {
        let name = pd.name.clone();
        input.update(cx, |s, cx| s.set_value(name, window, cx));
    }

    let color_name: SharedString = match pd.color {
        Some(col) => BOARD_COLORS.iter().position(|x| *x == col).map(|i| t.colors[i]).unwrap_or(t.auto_color).into(),
        None => t.auto_color.into(),
    };
    let dot = pd.color.map(c).unwrap_or_else(|| project_color(&pd.name));
    let set_color = {
        let (main, board, id) = (main.clone(), board.to_string(), pd.id);
        move |color: Option<u32>, cx: &mut App| {
            let board = board.clone();
            main.update(cx, |m, cx| {
                m.change(cx, |b| {
                    if let Some(pr) = b.boards.iter_mut().find(|d| d.id == board).and_then(|d| d.projects.iter_mut().find(|pr| pr.id == id)) {
                        pr.color = color;
                    }
                    Ok(())
                });
            })
        }
    };
    let colors = Button::new(SharedString::from(format!("{key}-color")))
        .outline()
        .xsmall()
        .label(color_name)
        .dropdown_caret(true)
        .dropdown_menu(move |menu, _, _| {
            let auto = set_color.clone();
            let menu = menu.item(PopupMenuItem::new(t.auto_color).on_click(move |_, _, cx| auto(None, cx)));
            BOARD_COLORS.iter().zip(t.colors).fold(menu, |menu, (col, name)| {
                let (set, col) = (set_color.clone(), *col);
                menu.item(PopupMenuItem::new(name).on_click(move |_, _, cx| set(Some(col), cx)))
            })
        });
    let remove = {
        let (main, board, id) = (main.clone(), board.to_string(), pd.id);
        move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
            let board = board.clone();
            main.update(cx, |m, cx| {
                m.change(cx, |b| b.remove_project(&board, id));
            })
        }
    };
    h_flex()
        .w_full()
        .gap(px(10.))
        .child(div().size(px(10.)).rounded_full().bg(dot))
        .child(div().w(px(220.)).child(Input::new(&input).small()))
        .child(div().flex_1().text_size(px(13.)).text_color(p.muted).child(format!("{open} {}", if open == 1 { t.open_n.0 } else { t.open_n.1 })))
        .child(colors)
        .child(Button::new(SharedString::from(format!("{key}-delete"))).ghost().xsmall().icon(IconName::Delete).tooltip(t.delete_project).on_click(remove))
        .into_any_element()
}

fn project_group(main: &Entity<Backboard>, d: &BoardDef, tasks: &[Task], t: &'static Tr) -> SettingGroup {
    let rows = d.projects.iter().map(|pd| {
        let open = tasks.iter().filter(|x| x.board == d.id && !x.status.is_closed() && x.project.as_deref() == Some(pd.name.as_str())).count();
        let (main, board, pd) = (main.clone(), d.id.clone(), pd.clone());
        SettingItem::render(move |_, window, cx| project_row(&main, &board, &pd, open, t, window, cx))
    });
    let (main, board) = (main.clone(), d.id.clone());
    SettingGroup::new().title(d.name.clone()).description(t.project_hint).items(rows).item(SettingItem::render(move |_, _, _| {
        let (main, board) = (main.clone(), board.clone());
        h_flex().child(Button::new(SharedString::from(format!("add-project-{board}"))).small().icon(Icon::empty().path("bb/plus.svg")).label(t.new_project).on_click(
            move |_, _, cx| {
                let board = board.clone();
                main.update(cx, |m, cx| {
                    m.change(cx, |b| b.add_project(&board, t.new_project));
                })
            },
        ))
    }))
}

impl Render for SettingsWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Pal::of(cx);
        let m = self.main.read(cx);
        let t = m.t();
        let single = m.board.boards.len() <= 1;
        let groups: Vec<SettingGroup> = m
            .board
            .boards
            .iter()
            .map(|d| {
                let open = m.board.tasks.iter().filter(|x| x.board == d.id && !x.status.is_closed()).count();
                let empty = !m.board.tasks.iter().any(|x| x.board == d.id);
                board_group(&self.main, d, open, empty && !single, t)
            })
            .collect();
        let project_groups: Vec<SettingGroup> = m.board.boards.iter().map(|d| project_group(&self.main, d, &m.board.tasks, t)).collect();
        let claude = m.claude.as_ref().map(|p| p.display().to_string()).unwrap_or_else(|| t.not_found.to_string());

        let (add, lang_get, lang_set, days_get, days_set, mcp) =
            (self.main.clone(), self.main.clone(), self.main.clone(), self.main.clone(), self.main.clone(), self.main.clone());
        let main_window = self.main_window;
        let boards = SettingPage::new(t.boards).icon(Icon::empty().path("bb/kanban.svg")).groups(groups).group(SettingGroup::new().item(SettingItem::render(
            move |_, _, _| {
                let add = add.clone();
                h_flex().child(Button::new("add-board").small().icon(Icon::empty().path("bb/plus.svg")).label(t.new_board).on_click(move |_, _, cx| {
                    add.update(cx, |m, cx| {
                        m.change(cx, |b| Ok(b.add_board(t.new_board)));
                    });
                }))
            },
        )));
        let projects = SettingPage::new(t.projects).icon(Icon::empty().path("bb/folder.svg")).groups(project_groups);
        let general = SettingPage::new(t.general).icon(IconName::Globe).group(
            SettingGroup::new()
                .item(SettingItem::new(
                    t.language,
                    SettingField::dropdown(
                        vec![("en".into(), "English".into()), ("pt".into(), "Português".into())],
                        move |cx| SharedString::from(lang_get.read(cx).lang.code()),
                        move |v, cx| {
                            if lang_set.read(cx).lang.code() != v.as_ref() {
                                let main = lang_set.clone();
                                let _ = main_window.update(cx, |_, window, cx| main.update(cx, |m, cx| m.toggle_lang(window, cx)));
                            }
                        },
                    ),
                ))
                .item(
                    SettingItem::new(
                        t.done_days,
                        SettingField::number_input(
                            NumberFieldOptions { min: 1., max: 90., step: 1. },
                            move |cx| days_get.read(cx).board.done_days as f64,
                            move |v, cx| {
                                days_set.update(cx, |m, cx| {
                                    m.change(cx, |b| {
                                        b.done_days = v.clamp(1., 90.) as u64;
                                        Ok(())
                                    });
                                })
                            },
                        ),
                    )
                    .description(t.done_days_hint),
                ),
        );
        let claude_page = SettingPage::new("Claude").icon(Icon::empty().path("bb/sparkles.svg")).group(
            SettingGroup::new()
                .item(SettingItem::new(t.claude_cli, SettingField::render(move |_, _, _| div().text_size(px(13.)).child(claude.clone()))))
                .item(
                    SettingItem::new(
                        t.connect_claude,
                        SettingField::render(move |_, _, _| {
                            let mcp = mcp.clone();
                            Button::new("copy-mcp").small().label(t.copy_command).on_click(move |_, _, cx| mcp.update(cx, |m, cx| m.copy_mcp(cx)))
                        }),
                    )
                    .description(t.mcp_tooltip),
                )
                .item(SettingItem::new(t.triage_model, SettingField::render(|_, _, _| div().text_size(px(13.)).child("Haiku")))),
        );
        div().size_full().bg(p.content).text_color(p.text).child(Settings::new("settings")
                .sidebar_width(px(200.))
                .default_selected_index(SelectIndex { page_ix: 0, group_ix: None })
                .pages([boards, projects, general, claude_page]))
    }
}
