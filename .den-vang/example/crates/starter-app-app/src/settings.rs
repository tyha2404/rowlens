//! Application settings state, appearance application, and Settings tab UI.

use gpui_kit::base::TestSupportExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, Theme, ThemeMode, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use starter_app_config::{Settings, ThemeChoice, UiFont};

use crate::theme;

pub(crate) struct AppSettings(pub Settings);
impl Global for AppSettings {}

pub(crate) struct SettingsLoadError(pub String);
impl Global for SettingsLoadError {}

/// Load settings into `AppSettings` global, immediately persisting valid parts
/// if a partially damaged file was recovered.
pub(crate) fn load_into_globals(cx: &mut App) -> Settings {
    let path = Settings::default_path();
    let (loaded, err) = Settings::load(&path);
    if let Some(msg) = err {
        if loaded.can_save()
            && loaded != Settings::default()
            && let Err(save_err) = loaded.save(&path)
        {
            tracing::warn!("could not save recovered settings: {save_err}");
        }
        cx.set_global(SettingsLoadError(msg));
    }
    cx.set_global(AppSettings(loaded.clone()));
    loaded
}

pub fn apply_appearance(window: &mut Window, cx: &mut App) {
    theme::install(cx);
    let appearance = cx
        .try_global::<AppSettings>()
        .map(|s| s.0.appearance.clone())
        .unwrap_or_default();

    let mode = match appearance.theme {
        ThemeChoice::System => match window.appearance() {
            WindowAppearance::Light | WindowAppearance::VibrantLight => ThemeMode::Light,
            WindowAppearance::Dark | WindowAppearance::VibrantDark => ThemeMode::Dark,
        },
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
    };
    Theme::change(mode, Some(window), cx);

    let installed = cx.text_system().all_font_names();
    let ui_font = UiFont::resolve(&appearance.ui_font_family, &installed);
    let family: SharedString = match ui_font {
        UiFont::Bundled => "JetBrains Mono NL".into(),
        UiFont::System => ".SystemUIFont".into(),
        UiFont::Named(name) => name.into(),
    };
    Theme::update(cx, |theme| {
        theme.font_size = px(appearance.ui_font_size);
        theme.font_family = family;
    });
}

pub(crate) struct SettingsPanel {
    draft: Settings,
    font_input: Entity<InputState>,
    save_error: Option<String>,
}

impl SettingsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let draft = cx
            .try_global::<AppSettings>()
            .map(|s| s.0.clone())
            .unwrap_or_default();
        let initial_font = draft.appearance.ui_font_family.clone();
        let font_input = cx.new(|cx| {
            InputState::new(window, cx)
                .default_value(initial_font)
                .placeholder("Bundled font (or 'system', or font name)")
        });
        Self {
            draft,
            font_input,
            save_error: None,
        }
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.draft.appearance.ui_font_family = self.font_input.read(cx).value().to_string();
        if let Some(current) = cx.try_global::<AppSettings>() {
            self.draft.window = current.0.window;
        }
        let sanitized = self.draft.clone().sanitized();
        match sanitized.save(&Settings::default_path()) {
            Ok(()) => {
                self.draft = sanitized.clone();
                self.save_error = None;
                cx.set_global(AppSettings(sanitized));
                apply_appearance(window, cx);
                cx.notify();
            }
            Err(err) => {
                tracing::warn!("failed to save settings: {err}");
                self.save_error = Some("Could not save settings. Open the log for details.".into());
                cx.notify();
            }
        }
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let fg = theme.foreground;
        let muted = theme.muted_foreground;
        let border = theme.border;
        let danger = theme.danger;

        let current_theme = self.draft.appearance.theme;
        let font_size = self.draft.appearance.ui_font_size;
        let check_on_start = self.draft.update.check_on_start;

        v_flex()
            .id("settings-panel")
            .size_full()
            .overflow_y_scrollbar()
            .p_6()
            .gap_5()
            .text_color(fg)
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Settings"),
            )
            .when_some(self.save_error.clone(), |el, msg| {
                el.child(
                    div()
                        .id("settings-save-error")
                        .test_support()
                        .px_3()
                        .py_2()
                        .rounded(theme.radius)
                        .border_1()
                        .border_color(danger)
                        .text_sm()
                        .text_color(danger)
                        .child(msg),
                )
            })
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("Theme"),
                    )
                    .child(
                        h_flex()
                            .gap_2()
                            .child(
                                Button::new("settings-theme-system")
                                    .label("System")
                                    .small()
                                    .when(current_theme == ThemeChoice::System, |b| b.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.appearance.theme = ThemeChoice::System;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("settings-theme-light")
                                    .label("Light")
                                    .small()
                                    .when(current_theme == ThemeChoice::Light, |b| b.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.appearance.theme = ThemeChoice::Light;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("settings-theme-dark")
                                    .label("Dark")
                                    .small()
                                    .when(current_theme == ThemeChoice::Dark, |b| b.primary())
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.appearance.theme = ThemeChoice::Dark;
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("UI Font Size"),
                    )
                    .child(
                        h_flex()
                            .items_center()
                            .gap_2()
                            .child(
                                Button::new("settings-font-dec")
                                    .label("-")
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.appearance.ui_font_size =
                                            (this.draft.appearance.ui_font_size - 1.0).max(10.0);
                                        cx.notify();
                                    })),
                            )
                            .child(div().text_sm().child(format!("{font_size:.0} px")))
                            .child(
                                Button::new("settings-font-inc")
                                    .label("+")
                                    .small()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.draft.appearance.ui_font_size =
                                            (this.draft.appearance.ui_font_size + 1.0).min(24.0);
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                v_flex()
                    .gap_2()
                    .max_w(px(360.))
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child("UI Font Family"),
                    )
                    .child(
                        div()
                            .id("settings-font-input")
                            .test_support()
                            .child(Input::new(&self.font_input).small()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("Leave empty for the bundled font, or enter 'system'."),
                    ),
            )
            .child(
                Checkbox::new("settings-check-updates")
                    .label("Check for updates on start")
                    .small()
                    .checked(check_on_start)
                    .on_click(cx.listener(|this, checked: &bool, _, cx| {
                        this.draft.update.check_on_start = *checked;
                        cx.notify();
                    })),
            )
            .child(
                h_flex()
                    .pt_2()
                    .border_t_1()
                    .border_color(border)
                    .justify_end()
                    .child(
                        Button::new("settings-save")
                            .label("Save")
                            .primary()
                            .small()
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.save(window, cx);
                            })),
                    ),
            )
    }
}
