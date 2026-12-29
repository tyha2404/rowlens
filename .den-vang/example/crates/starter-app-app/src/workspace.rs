//! Main application window shell.

use std::cell::Cell;
use std::time::Duration;

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::menu::AppMenuBar;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{
    ActiveTheme as _, Sizable as _, TitleBar, WindowExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use starter_app_core::tabs::TabList;

use crate::app_info::{APP_NAME, APP_VERSION};
use crate::confirm;
use crate::icons::{PALETTE_ICON, SETTINGS_ICON};
use crate::menus;
use crate::motion::tab_enter;
use crate::notes::NotesPanel;
use crate::palette::{PaletteEvent, PaletteModal};
use crate::settings::{self, SettingsLoadError, SettingsPanel};
use crate::status_bar::render_status_bar;
use crate::tabs_bar::{TabEntry, render_tabs_bar};
use crate::{
    CloseTab, MoveTabLeft, MoveTabRight, NewTab, OpenCommandPalette, OpenLogFile, OpenSettings,
    Quit, ShowAbout,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PendingReason {
    Unsaved,
    Saving,
}

/// Contract for any tab hosted inside [`Workspace`].
pub trait TabView {
    fn title(&self, cx: &App) -> String;
    fn pending_reason(&self, cx: &App) -> Option<PendingReason>;
}

pub enum TabContent {
    #[cfg(test)]
    Blank(String),
    Notes(Entity<NotesPanel>),
    Settings(Entity<SettingsPanel>),
    #[cfg(test)]
    Unsaved(String),
}

impl TabView for TabContent {
    fn title(&self, _cx: &App) -> String {
        match self {
            #[cfg(test)]
            TabContent::Blank(t) => t.clone(),
            TabContent::Notes(_) => "Notes".into(),
            TabContent::Settings(_) => "Settings".into(),
            #[cfg(test)]
            TabContent::Unsaved(t) => t.clone(),
        }
    }

    fn pending_reason(&self, cx: &App) -> Option<PendingReason> {
        match self {
            TabContent::Settings(_) => None,
            TabContent::Notes(panel) => {
                let p = panel.read(cx);
                if p.is_saving(cx) {
                    Some(PendingReason::Saving)
                } else if p.has_unsaved_work(cx) {
                    Some(PendingReason::Unsaved)
                } else {
                    None
                }
            }
            #[cfg(test)]
            TabContent::Blank(_) => None,
            #[cfg(test)]
            TabContent::Unsaved(_) => Some(PendingReason::Unsaved),
        }
    }
}

pub struct TabItem {
    pub id: u64,
    pub title: String,
    pub content: TabContent,
}

pub struct Workspace {
    focus_handle: FocusHandle,
    tabs: TabList<TabItem>,
    next_id: u64,
    tab_scroll: ScrollHandle,
    tab_shown: Cell<Option<usize>>,
    menu_bar: Option<Entity<AppMenuBar>>,
    palette: Option<Entity<PaletteModal>>,
    _palette_sub: Option<Subscription>,
    window_save: Option<Task<()>>,
    #[cfg_attr(not(test), allow(dead_code))]
    last_notice: Option<String>,
    _bounds_sub: Subscription,
}

impl Workspace {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self::build(window, cx, !cfg!(target_os = "macos"))
    }

    #[cfg(test)]
    pub fn new_with_menu_bar(
        window: &mut Window,
        cx: &mut Context<Self>,
        show_menu_bar: bool,
    ) -> Self {
        Self::build(window, cx, show_menu_bar)
    }

    fn build(window: &mut Window, cx: &mut Context<Self>, show_menu_bar: bool) -> Self {
        let focus_handle = cx.focus_handle();
        focus_handle.focus(window, cx);

        let last_notice = cx.try_global::<SettingsLoadError>().map(|e| {
            tracing::warn!("settings load warning: {}", e.0);
            "Your settings file could not be read cleanly. Default values are in use.".to_owned()
        });
        if let Some(notice) = last_notice.clone() {
            cx.remove_global::<SettingsLoadError>();
            window.defer(cx, move |window, cx| {
                window.push_notification(notice, cx);
            });
        }

        let mut prev_state = starter_app_config::WindowState {
            width: window.bounds().size.width.to_f64() as f32,
            height: window.bounds().size.height.to_f64() as f32,
            maximized: window.is_maximized(),
        };
        let _bounds_sub = cx.observe_window_bounds(window, move |this, window, cx| {
            let bounds = window.bounds();
            let state = starter_app_config::WindowState {
                width: bounds.size.width.to_f64() as f32,
                height: bounds.size.height.to_f64() as f32,
                maximized: window.is_maximized(),
            };
            if state == prev_state {
                return;
            }
            prev_state = state;
            this.window_save = Some(cx.spawn(async move |_, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(500))
                    .await;
                cx.update(|cx| {
                    if let Some(app_settings) = cx.try_global::<settings::AppSettings>() {
                        let mut updated = app_settings.0.clone();
                        updated.window = Some(state);
                        let _ = updated.save(&starter_app_config::Settings::default_path());
                        cx.set_global(settings::AppSettings(updated));
                    }
                });
            }));
        });

        let weak = cx.entity().downgrade();
        window.on_window_should_close(cx, move |window, cx| {
            weak.update(cx, |ws, cx| ws.on_close_requested(window, cx))
                .unwrap_or(true)
        });

        Self {
            focus_handle,
            tabs: TabList::new(),
            next_id: 1,
            tab_scroll: ScrollHandle::new(),
            tab_shown: Cell::new(None),
            menu_bar: show_menu_bar.then(|| AppMenuBar::new(cx)),
            palette: None,
            _palette_sub: None,
            window_save: None,
            last_notice,
            _bounds_sub,
        }
    }

    fn save_window_state(&mut self, window: &Window, cx: &mut App) {
        self.window_save = None;
        let bounds = window.bounds();
        let state = starter_app_config::WindowState {
            width: bounds.size.width.to_f64() as f32,
            height: bounds.size.height.to_f64() as f32,
            maximized: window.is_maximized(),
        };
        if let Some(app_settings) = cx.try_global::<settings::AppSettings>() {
            let mut updated = app_settings.0.clone();
            updated.window = Some(state);
            let _ = updated.save(&starter_app_config::Settings::default_path());
            cx.set_global(settings::AppSettings(updated));
        }
    }

    pub fn new_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        let panel = cx.new(|cx| NotesPanel::new(window, cx));
        self.tabs.push(TabItem {
            id,
            title: "Notes".into(),
            content: TabContent::Notes(panel),
        });
        cx.notify();
    }

    pub fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(existing) = self
            .tabs
            .items()
            .iter()
            .position(|t| matches!(t.content, TabContent::Settings(_)))
        {
            self.tabs.select(existing);
            cx.notify();
            return;
        }
        let id = self.next_id;
        self.next_id += 1;
        let panel = cx.new(|cx| SettingsPanel::new(window, cx));
        self.tabs.push(TabItem {
            id,
            title: "Settings".into(),
            content: TabContent::Settings(panel),
        });
        cx.notify();
    }

    pub fn select_tab(&mut self, index: usize, _window: &mut Window, cx: &mut Context<Self>) {
        self.tabs.select(index);
        cx.notify();
    }

    fn confirm_leave(
        &self,
        indices: &[usize],
        single_tab: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
        on_confirm: impl FnOnce(&mut Window, &mut App) + 'static,
    ) -> bool {
        if window.has_active_dialog(cx) {
            return false;
        }
        let mut saving = false;
        let mut names = Vec::new();
        for &ix in indices {
            let Some(tab) = self.tabs.items().get(ix) else {
                continue;
            };
            match tab.content.pending_reason(cx) {
                Some(PendingReason::Saving) => {
                    saving = true;
                    names.push(tab.content.title(cx));
                }
                Some(PendingReason::Unsaved) => {
                    names.push(tab.content.title(cx));
                }
                None => {}
            }
        }
        if names.is_empty() {
            return true;
        }
        let msg = if saving {
            "A save is still in progress.".to_owned()
        } else if single_tab {
            format!("Tab \"{}\" has unsaved work.", names[0])
        } else {
            format!("Unsaved work in: {}.", names.join(", "))
        };
        confirm::ask_discard_unsaved(msg, window, cx, on_confirm);
        false
    }

    pub fn close_tab(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.items().get(index) else {
            return;
        };
        let id = tab.id;
        let view = cx.entity().downgrade();
        let can_close = self.confirm_leave(&[index], true, window, cx, move |window, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(pos) = this.tabs.items().iter().position(|t| t.id == id) {
                    this.tabs.close(pos);
                    this.focus_handle.focus(window, cx);
                    cx.notify();
                }
            });
        });
        if can_close {
            self.tabs.close(index);
            self.focus_handle.focus(window, cx);
            cx.notify();
        }
    }

    pub fn on_close_requested(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.save_window_state(window, cx);
        let all: Vec<usize> = (0..self.tabs.items().len()).collect();
        self.confirm_leave(&all, false, window, cx, |_, cx| cx.quit())
    }

    pub fn request_quit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.on_close_requested(window, cx) {
            cx.quit();
        }
    }

    pub fn close_active_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(ix) = self.tabs.active_index() {
            self.close_tab(ix, window, cx);
        }
    }

    pub fn move_tab(
        &mut self,
        from: usize,
        to: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tabs.move_tab(from, to) {
            cx.notify();
        }
    }

    pub fn move_active_left(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.move_active_left() {
            cx.notify();
        }
    }

    pub fn move_active_right(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.move_active_right() {
            cx.notify();
        }
    }

    pub fn show_about(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.open_dialog(cx, |dialog, _, _| {
            dialog
                .title(format!("About {APP_NAME}"))
                .child(format!("{APP_NAME} v{APP_VERSION}"))
        });
    }

    pub fn open_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let modal = cx.new(|cx| PaletteModal::new(window, cx));
        let sub = cx.subscribe_in(&modal, window, |this, _, event, window, cx| match event {
            PaletteEvent::Close => this.close_palette(window, cx),
            PaletteEvent::Run(cmd) => {
                this.close_palette(window, cx);
                window.dispatch_action((cmd.make_action)(), cx);
            }
        });
        self.palette = Some(modal);
        self._palette_sub = Some(sub);
        cx.notify();
    }

    fn close_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.palette = None;
        self._palette_sub = None;
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub fn open_log_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = crate::log_file_path() {
            cx.open_with_system(&path);
        } else {
            window.push_notification("Log file path is unavailable.", cx);
        }
    }

    #[cfg(test)]
    pub(crate) fn active_tab_index(&self) -> Option<usize> {
        self.tabs.active_index()
    }

    #[cfg(test)]
    pub(crate) fn tab_id(&self, index: usize) -> Option<u64> {
        self.tabs.items().get(index).map(|t| t.id)
    }

    #[cfg(test)]
    pub(crate) fn open_named_tab(&mut self, title: String, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(TabItem {
            id,
            title: title.clone(),
            content: TabContent::Blank(title),
        });
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn select_tab_for_test(&mut self, index: usize, cx: &mut Context<Self>) {
        self.tabs.select(index);
        cx.notify();
    }

    #[cfg(test)]
    pub(crate) fn last_notice(&self) -> Option<&str> {
        self.last_notice.as_deref()
    }

    #[cfg(test)]
    pub(crate) fn open_unsaved_test_tab(&mut self, title: String, cx: &mut Context<Self>) {
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(TabItem {
            id,
            title: title.clone(),
            content: TabContent::Unsaved(title),
        });
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (bg, fg, muted_fg) = {
            let t = cx.theme();
            (t.background, t.foreground, t.muted_foreground)
        };
        let active_ix = self.tabs.active_index();
        if self.tab_shown.replace(active_ix) != active_ix
            && let Some(ix) = active_ix
        {
            self.tab_scroll.scroll_to_item(ix);
        }
        let entries: Vec<TabEntry<'_>> = self
            .tabs
            .items()
            .iter()
            .enumerate()
            .map(|(ix, item)| TabEntry {
                id: item.id,
                title: &item.title,
                active: Some(ix) == active_ix,
            })
            .collect();

        let active_tab = self.tabs.active().map(|t| {
            (
                t.id,
                match &t.content {
                    #[cfg(test)]
                    TabContent::Blank(text) => {
                        div().text_base().child(text.clone()).into_any_element()
                    }
                    TabContent::Notes(panel) => panel.clone().into_any_element(),
                    TabContent::Settings(panel) => panel.clone().into_any_element(),
                    #[cfg(test)]
                    TabContent::Unsaved(text) => {
                        div().text_base().child(text.clone()).into_any_element()
                    }
                },
            )
        });

        v_flex()
            .key_context("Workspace")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(|this, _: &NewTab, window, cx| this.new_tab(window, cx)))
            .on_action(
                cx.listener(|this, _: &CloseTab, window, cx| this.close_active_tab(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &MoveTabLeft, window, cx| this.move_active_left(window, cx)),
            )
            .on_action(
                cx.listener(|this, _: &MoveTabRight, window, cx| {
                    this.move_active_right(window, cx)
                }),
            )
            .on_action(cx.listener(|this, _: &OpenCommandPalette, window, cx| {
                this.open_palette(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenSettings, window, cx| {
                this.open_settings(window, cx);
            }))
            .on_action(cx.listener(|this, _: &OpenLogFile, window, cx| {
                this.open_log_file(window, cx);
            }))
            .on_action(cx.listener(|this, _: &ShowAbout, window, cx| {
                this.show_about(window, cx);
            }))
            .on_action(cx.listener(|this, _: &Quit, window, cx| {
                this.request_quit(window, cx);
            }))
            .size_full()
            .bg(bg)
            .text_color(fg)
            .child(
                TitleBar::new()
                    .on_close_window(cx.listener(|this, _, window, cx| {
                        if this.on_close_requested(window, cx) {
                            window.remove_window();
                        }
                    }))
                    .child(
                        h_flex()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .px_2()
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_sm()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(APP_NAME),
                                    )
                                    .when_some(self.menu_bar.clone(), |el, bar| {
                                        el.child(div().id("app-menu-bar").test_support().child(bar))
                                    }),
                            )
                            .child(
                                h_flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        Button::new("toolbar-palette")
                                            .icon(PALETTE_ICON)
                                            .ghost()
                                            .small()
                                            .tooltip("Command Palette")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_palette(window, cx);
                                            })),
                                    )
                                    .child(
                                        Button::new("toolbar-settings")
                                            .icon(SETTINGS_ICON)
                                            .ghost()
                                            .small()
                                            .tooltip("Settings")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_settings(window, cx);
                                            })),
                                    ),
                            ),
                    ),
            )
            .child(render_tabs_bar(
                &entries,
                &self.tab_scroll,
                cx,
                Self::select_tab,
                Self::close_tab,
                Self::move_tab,
                Self::new_tab,
            ))
            .child(match active_tab {
                Some((id, body)) => tab_enter(
                    ("tab-body", id),
                    v_flex()
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scrollbar()
                        .p_4()
                        .child(body),
                )
                .into_any_element(),
                None => v_flex()
                    .flex_1()
                    .min_h_0()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .p_4()
                    .child(
                        div()
                            .id("app-name")
                            .test_support()
                            .aria_label(APP_NAME)
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(APP_NAME),
                    )
                    .child(
                        div()
                            .id("empty-hint")
                            .test_support()
                            .text_sm()
                            .text_color(muted_fg)
                            .child("Open a new tab to get started."),
                    )
                    .child(
                        div()
                            .id("empty-shortcut")
                            .test_support()
                            .text_xs()
                            .text_color(muted_fg)
                            .child(format!(
                                "Press {} for a new tab",
                                menus::command("new-tab").shortcut.unwrap_or("")
                            )),
                    )
                    .into_any_element(),
            })
            .child(render_status_bar("Ready", cx))
            .children(self.palette.clone())
    }
}
