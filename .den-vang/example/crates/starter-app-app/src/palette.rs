//! Command palette overlay (`Mod+Shift+P`).

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use starter_app_core::fuzzy;

use crate::live_input;
use crate::menus::{self, CommandSpec};

pub(crate) enum PaletteEvent {
    Close,
    Run(&'static CommandSpec),
}

impl EventEmitter<PaletteEvent> for PaletteModal {}

pub(crate) struct PaletteModal {
    input: Entity<InputState>,
    matches: Vec<&'static CommandSpec>,
    selected: usize,
    _sub: Subscription,
}

impl PaletteModal {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Type a command…"));
        input.read(cx).focus_handle(cx).focus(window, cx);
        let _sub = live_input::on_text_change(&input, window, cx, |this, input, _, cx| {
            let query = input.read(cx).value();
            this.refilter(&query);
            cx.notify();
        });
        let matches = menus::commands().iter().collect();
        Self {
            input,
            matches,
            selected: 0,
            _sub,
        }
    }

    fn refilter(&mut self, query: &str) {
        let mut scored: Vec<(i32, &'static CommandSpec)> = menus::commands()
            .iter()
            .filter_map(|cmd| fuzzy::score(query, cmd.label).map(|s| (s, cmd)))
            .collect();
        scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(b.1.label)));
        self.matches = scored.into_iter().map(|(_, cmd)| cmd).collect();
        self.selected = 0;
    }

    fn run_selected(&mut self, cx: &mut Context<Self>) {
        if let Some(&cmd) = self.matches.get(self.selected) {
            cx.emit(PaletteEvent::Run(cmd));
        }
    }
}

impl Render for PaletteModal {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let panel_bg = theme.popover;
        let border = theme.border;
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let accent = theme.primary;
        let selected_bg = theme.list_active;

        div()
            .id("palette-backdrop")
            .absolute()
            .inset_0()
            .flex()
            .items_start()
            .justify_center()
            .pt(px(72.))
            .bg(theme.overlay)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|_, _, _, cx| cx.emit(PaletteEvent::Close)),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "escape" => cx.emit(PaletteEvent::Close),
                    "enter" => this.run_selected(cx),
                    "up" if !this.matches.is_empty() => {
                        this.selected = if this.selected == 0 {
                            this.matches.len() - 1
                        } else {
                            this.selected - 1
                        };
                        cx.notify();
                    }
                    "down" if !this.matches.is_empty() => {
                        this.selected = (this.selected + 1) % this.matches.len();
                        cx.notify();
                    }
                    _ => {}
                }
            }))
            .child(
                v_flex()
                    .id("palette-dialog")
                    .w(px(480.))
                    .max_w_full()
                    .bg(panel_bg)
                    .border_1()
                    .border_color(border)
                    .rounded(theme.radius_lg)
                    .shadow_lg()
                    .p_2()
                    .gap_2()
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(
                        div()
                            .id("palette-input")
                            .test_support()
                            .child(Input::new(&self.input).small()),
                    )
                    .child(if self.matches.is_empty() {
                        div()
                            .id("palette-empty")
                            .test_support()
                            .px_3()
                            .py_2()
                            .text_sm()
                            .text_color(muted)
                            .child("No matching commands.")
                            .into_any_element()
                    } else {
                        v_flex()
                            .id("palette-list")
                            .max_h(px(300.))
                            .gap_0p5()
                            .children(self.matches.iter().enumerate().map(|(ix, cmd)| {
                                let is_selected = ix == self.selected;
                                let cmd_ref = *cmd;
                                h_flex()
                                    .id(("palette-item", ix))
                                    .test_support()
                                    .items_center()
                                    .justify_between()
                                    .px_3()
                                    .py_1p5()
                                    .rounded(theme.radius)
                                    .border_1()
                                    .border_color(if is_selected {
                                        accent
                                    } else {
                                        transparent_black()
                                    })
                                    .bg(if is_selected {
                                        selected_bg
                                    } else {
                                        transparent_black()
                                    })
                                    .text_sm()
                                    .text_color(fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |_, _, _, cx| {
                                        cx.emit(PaletteEvent::Run(cmd_ref));
                                    }))
                                    .child(cmd.label)
                                    .when_some(cmd.shortcut, |row, shortcut| {
                                        row.child(div().text_xs().text_color(muted).child(shortcut))
                                    })
                            }))
                            .into_any_element()
                    }),
            )
    }
}
