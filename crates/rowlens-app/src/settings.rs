//! Application settings: the global value read across the app, how it is
//! applied (theme, fonts), and the "Settings" dialog.

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::select::{SearchableVec, SelectEvent, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, Theme, ThemeMode,
    h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_ai::AiProvider;
use rowlens_config::{
    AiProviderChoice, FormatKeywordCase, GridDensity, Settings, ThemeChoice, UiFont,
};

use crate::connection_manager::Choice;

/// The settings in effect, as a GPUI global.
pub struct AppSettings(pub Settings);

impl Global for AppSettings {}

/// Why `settings.toml` could not be read at startup (defaults are in use).
pub struct SettingsLoadError(pub String);

impl Global for SettingsLoadError {}

/// The settings in effect (defaults before they are loaded).
pub fn settings(cx: &App) -> &Settings {
    static DEFAULT: std::sync::OnceLock<Settings> = std::sync::OnceLock::new();
    cx.try_global::<AppSettings>()
        .map(|s| &s.0)
        .unwrap_or_else(|| DEFAULT.get_or_init(Settings::default))
}

/// Save the current settings off the UI thread.
pub fn save_in_background(cx: &mut App) {
    let current = settings(cx).clone();
    cx.background_spawn(async move {
        if let Err(e) = current.save(&Settings::default_path()) {
            tracing::warn!("cannot save settings: {e}");
        }
    })
    .detach();
}

/// The fonts on this computer, once they were listed.
pub struct InstalledFonts(pub Vec<String>);

impl Global for InstalledFonts {}

/// List the installed fonts off the UI thread, once, then put a UI font that
/// was chosen by name into effect: until then the editor's font is shown.
fn list_fonts(window: &mut Window, cx: &mut App) {
    struct Listing;
    impl Global for Listing {}
    if cx.has_global::<InstalledFonts>() || cx.has_global::<Listing>() {
        return;
    }
    cx.set_global(Listing);
    let text_system = cx.text_system().clone();
    let names = cx.background_spawn(async move { text_system.all_font_names() });
    window
        .spawn(cx, async move |cx| {
            let mut names = names.await;
            // Private fonts of the system, such as `.SystemUIFont`.
            names.retain(|name| !name.starts_with('.'));
            cx.update(|window, cx| {
                cx.set_global(InstalledFonts(names));
                apply_appearance(window, cx);
            })
            .ok();
        })
        .detach();
}

fn installed_fonts(cx: &App) -> &[String] {
    cx.try_global::<InstalledFonts>()
        .map_or(&[], |fonts| fonts.0.as_slice())
}

/// Apply theme mode and fonts.
pub fn apply_appearance(window: &mut Window, cx: &mut App) {
    let appearance = settings(cx).appearance.clone();
    let mode = match appearance.theme {
        ThemeChoice::System => ThemeMode::from(window.appearance()),
        ThemeChoice::Light => ThemeMode::Light,
        ThemeChoice::Dark => ThemeMode::Dark,
    };
    let fonts = installed_fonts(cx);
    let ui_font = UiFont::resolve(&appearance.ui_font_family, fonts);
    if !matches!(
        appearance.ui_font_family.as_str(),
        "" | rowlens_config::SYSTEM_UI_FONT
    ) {
        list_fonts(window, cx);
    }
    if cx.theme().mode != mode {
        Theme::change(mode, Some(window), cx);
    }
    Theme::update(cx, |theme| {
        // The light theme's input border (also the border of unchecked
        // checkboxes) is too faint to see; use a firmer gray.
        if !mode.is_dark() {
            theme.colors.input = hsla(220. / 360., 0.12, 0.72, 1.0);
        }
        // No outer focus ring: a focused control just tints its own border
        // with this softer, bluer color.
        theme.focus_ring = false;
        theme.colors.ring = if mode.is_dark() {
            hsla(212. / 360., 0.75, 0.66, 1.0)
        } else {
            hsla(214. / 360., 0.72, 0.58, 1.0)
        };
        theme.font_size = px(appearance.ui_font_size);
        theme.mono_font_size = px(appearance.editor_font_size);
        theme.mono_font_family = if appearance.editor_font_family.is_empty() {
            // Bundled editor font.
            crate::assets::APP_FONT.into()
        } else {
            appearance.editor_font_family.clone().into()
        };
        theme.font_family = match ui_font {
            UiFont::Editor => theme.mono_font_family.clone(),
            // The name GPUI resolves on every platform.
            UiFont::System => ".SystemUIFont".into(),
            UiFont::Named(name) => name.into(),
        };
        // Toasts at the bottom right, above the status bar: at the top they
        // covered the toolbars (Cancel, Commit, AI Assistant).
        theme.notification.placement = gpui_kit::Anchor::BottomRight;
        theme.notification.margins.bottom = px(40.);
    });
    window.refresh();
}

pub enum SettingsEvent {
    /// New settings were saved and are in effect.
    Changed,
}

enum Status {
    None,
    Ok(SharedString),
    Error(SharedString),
}

/// Content of the "Settings" dialog.
/// Index, among the scrolling form's children, of the AI assistant block.
const AI_SECTION: usize = 1;

pub struct SettingsPanel {
    theme: Entity<SelectState<SearchableVec<Choice<ThemeChoice>>>>,
    ui_font_size: Entity<InputState>,
    editor_font_size: Entity<InputState>,
    editor_font_family: Entity<InputState>,
    ui_font: Entity<SelectState<SearchableVec<Choice<String>>>>,
    grid_density: Entity<SelectState<SearchableVec<Choice<GridDensity>>>>,
    open_table_limit: Entity<InputState>,
    max_result_rows: Entity<InputState>,
    transaction_warn_minutes: Entity<InputState>,
    format_case: Entity<SelectState<SearchableVec<Choice<FormatKeywordCase>>>>,
    format_indent: Entity<SelectState<SearchableVec<Choice<u8>>>>,
    ai_provider: Entity<SelectState<SearchableVec<Choice<AiProviderChoice>>>>,
    ai_model: Entity<InputState>,
    ai_effort: Entity<SelectState<SearchableVec<Choice<&'static str>>>>,
    ai_base_url: Entity<InputState>,
    ai_key: Entity<InputState>,
    /// Whether an AI key is saved (`None` while checking).
    ai_key_saved: Option<bool>,
    /// The key comes from this environment variable, not from the store.
    ai_key_env: Option<&'static str>,
    draft: Settings,
    /// `settings.toml` is being written.
    saving: bool,
    status: Status,
    scroll: ScrollHandle,
}

impl EventEmitter<SettingsEvent> for SettingsPanel {}

impl SettingsPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let theme = cx.new(|cx| {
            let items = ThemeChoice::ALL
                .iter()
                .map(|t| Choice::new(*t, t.to_string()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let ui_font = cx.new(|cx| {
            let items = ui_font_choices("", installed_fonts(cx));
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let grid_density = cx.new(|cx| {
            let items = GridDensity::ALL
                .iter()
                .map(|d| Choice::new(*d, d.to_string()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let ai_provider = cx.new(|cx| {
            let items = AiProviderChoice::ALL
                .iter()
                .map(|p| Choice::new(*p, crate::ai::provider_from_choice(*p).label()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let ai_effort = cx.new(|cx| {
            let items = AI_EFFORTS
                .iter()
                .map(|e| Choice::new(*e, e.to_string()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(1)), window, cx).searchable(true)
        });
        let format_case = cx.new(|cx| {
            let items = FORMAT_CASES
                .iter()
                .map(|(c, label)| Choice::new(*c, label.to_string()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let format_indent = cx.new(|cx| {
            let items = FORMAT_INDENTS
                .iter()
                .map(|(n, label)| Choice::new(*n, label.to_string()))
                .collect::<Vec<_>>();
            SelectState::new(items, Some(IndexPath::new(0)), window, cx).searchable(true)
        });
        let ai_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(AiProvider::Anthropic.key_placeholder())
        });
        let mut this = Self {
            ai_provider: ai_provider.clone(),
            ai_model: input(rowlens_ai::DEFAULT_MODEL, window, cx),
            ai_effort,
            format_case,
            format_indent,
            ai_base_url: input("default provider URL", window, cx),
            ai_key,
            ai_key_saved: None,
            ai_key_env: None,
            theme,
            ui_font,
            grid_density,
            ui_font_size: input("14", window, cx),
            editor_font_size: input("13", window, cx),
            editor_font_family: input("JetBrains Mono NL", window, cx),
            open_table_limit: input("500", window, cx),
            max_result_rows: input("0 = no limit", window, cx),
            transaction_warn_minutes: input("0 = never", window, cx),
            draft: Settings::default(),
            saving: false,
            status: Status::None,
            scroll: ScrollHandle::new(),
        };
        cx.subscribe_in(
            &ai_provider,
            window,
            |this, _, event: &SelectEvent<SearchableVec<Choice<AiProviderChoice>>>, window, cx| {
                if let SelectEvent::Confirm(Some(choice)) = event {
                    let provider = crate::ai::provider_from_choice(*choice);
                    let cur_model = this.ai_model.read(cx).value().trim().to_string();
                    let is_other_default = AiProvider::ALL
                        .iter()
                        .any(|p| *p != provider && p.default_model() == cur_model);
                    if cur_model.is_empty() || is_other_default {
                        this.ai_model.update(cx, |i, cx| {
                            i.set_value(provider.default_model(), window, cx);
                        });
                    }
                    this.ai_key_saved = None;
                    this.check_ai_key(cx);
                    cx.notify();
                }
            },
        )
        .detach();
        if let Some(updater) = cx
            .try_global::<crate::updater::AppUpdater>()
            .map(|g| g.0.clone())
        {
            cx.observe(&updater, |_, _, cx| cx.notify()).detach();
        }
        cx.observe_global_in::<InstalledFonts>(window, |this, window, cx| {
            // Keep what is chosen in the form, saved or not.
            let chosen = this.ui_font.read(cx).selected_value().cloned();
            this.set_ui_font(chosen.unwrap_or_default(), window, cx);
        })
        .detach();
        this.load(settings(cx).clone(), window, cx);
        this.check_ai_key(cx);
        this
    }

    fn selected_ai_provider(&self, cx: &App) -> AiProvider {
        let choice = self
            .ai_provider
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        crate::ai::provider_from_choice(choice)
    }

    fn check_ai_key(&mut self, cx: &mut Context<Self>) {
        let provider = self.selected_ai_provider(cx);
        cx.spawn(async move |this, cx| {
            let (saved, env) = crate::runtime::blocking(move || {
                (
                    crate::ai::stored_key(provider).is_some(),
                    crate::ai::key_from_env(provider),
                )
            })
            .await
            .unwrap_or((false, None));
            this.update(cx, |this, cx| {
                this.ai_key_saved = Some(saved);
                this.ai_key_env = env;
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Store (or, with an empty field, delete) the AI key.
    fn save_ai_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let provider = self.selected_ai_provider(cx);
        let key = self.ai_key.read(cx).value().trim().to_string();
        self.ai_key.update(cx, |i, cx| i.set_value("", window, cx));
        cx.spawn(async move |this, cx| {
            let saved = !key.is_empty();
            let result = crate::runtime::blocking(move || crate::ai::store_key(provider, &key))
                .await
                .and_then(|r| r.map_err(rowlens_core::Error::Connect));
            this.update(cx, |this, cx| {
                match result {
                    Ok(()) => {
                        this.ai_key_saved = Some(saved);
                        this.ai_key_env = None;
                        this.status = Status::Ok(
                            if saved {
                                "API key saved"
                            } else {
                                "API key removed"
                            }
                            .into(),
                        );
                    }
                    Err(e) => this.status = Status::Error(e.to_string().into()),
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// Fill the form with the settings in effect, scrolled to the top.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        list_fonts(window, cx);
        self.load(settings(cx).clone(), window, cx);
        self.status = Status::None;
        self.scroll.set_offset(gpui_kit::point(px(0.), px(0.)));
        cx.notify();
    }

    /// Like [`Self::show`], scrolled to the AI assistant section.
    pub fn show_ai(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show(window, cx);
        self.scroll.scroll_to_top_of_item(AI_SECTION);
    }

    fn set_ui_font(&mut self, font: String, window: &mut Window, cx: &mut Context<Self>) {
        let items = ui_font_choices(&font, installed_fonts(cx));
        let ix = items
            .iter()
            .position(|c| c.value == font)
            .map(IndexPath::new);
        self.ui_font.update(cx, |t, cx| {
            t.set_items(items, window, cx);
            t.set_selected_index(ix, window, cx);
        });
    }

    fn load(&mut self, s: Settings, window: &mut Window, cx: &mut Context<Self>) {
        let set = |input: &Entity<InputState>, value: String, window: &mut Window, cx: &mut App| {
            input.update(cx, |i, cx| i.set_value(value, window, cx));
        };
        set(
            &self.ui_font_size,
            fmt_num(s.appearance.ui_font_size),
            window,
            cx,
        );
        set(
            &self.editor_font_size,
            fmt_num(s.appearance.editor_font_size),
            window,
            cx,
        );
        set(
            &self.editor_font_family,
            s.appearance.editor_font_family.clone(),
            window,
            cx,
        );
        set(
            &self.open_table_limit,
            s.query.open_table_limit.to_string(),
            window,
            cx,
        );
        set(
            &self.max_result_rows,
            s.query.max_result_rows.to_string(),
            window,
            cx,
        );
        set(
            &self.transaction_warn_minutes,
            s.query.transaction_warn_minutes.to_string(),
            window,
            cx,
        );
        let provider = AiProviderChoice::ALL
            .iter()
            .position(|p| *p == s.ai.provider)
            .map(IndexPath::new);
        self.ai_provider
            .update(cx, |t, cx| t.set_selected_index(provider, window, cx));
        set(&self.ai_model, s.ai.model.clone(), window, cx);
        set(&self.ai_base_url, s.ai.base_url.clone(), window, cx);
        let effort = AI_EFFORTS
            .iter()
            .position(|e| *e == s.ai.effort)
            .map(IndexPath::new);
        self.ai_effort
            .update(cx, |t, cx| t.set_selected_index(effort, window, cx));
        let case_ix = FORMAT_CASES
            .iter()
            .position(|(c, _)| *c == s.editor.format_keyword_case)
            .map(IndexPath::new);
        self.format_case
            .update(cx, |t, cx| t.set_selected_index(case_ix, window, cx));
        let indent_ix = FORMAT_INDENTS
            .iter()
            .position(|(n, _)| *n == s.editor.format_indent)
            .map(IndexPath::new);
        self.format_indent
            .update(cx, |t, cx| t.set_selected_index(indent_ix, window, cx));
        let ix = ThemeChoice::ALL
            .iter()
            .position(|t| *t == s.appearance.theme)
            .map(IndexPath::new);
        self.theme
            .update(cx, |t, cx| t.set_selected_index(ix, window, cx));
        self.set_ui_font(s.appearance.ui_font_family.clone(), window, cx);
        let density = GridDensity::ALL
            .iter()
            .position(|d| *d == s.appearance.grid_density)
            .map(IndexPath::new);
        self.grid_density
            .update(cx, |t, cx| t.set_selected_index(density, window, cx));
        self.draft = s;
    }

    /// Read the form into a full `Settings`.
    fn collect(&self, cx: &App) -> Result<Settings, String> {
        let text = |i: &Entity<InputState>| i.read(cx).value().trim().to_string();
        let number = |i: &Entity<InputState>, what: &str| -> Result<f32, String> {
            text(i)
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite() && *v > 0.0)
                .ok_or_else(|| format!("{what}: enter a number"))
        };
        let mut s = self.draft.clone();
        s.appearance.theme = self
            .theme
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        s.appearance.ui_font_size = number(&self.ui_font_size, "UI font size")?;
        s.appearance.editor_font_size = number(&self.editor_font_size, "Editor font size")?;
        s.appearance.editor_font_family = text(&self.editor_font_family);
        if let Some(font) = self.ui_font.read(cx).selected_value() {
            s.appearance.ui_font_family = font.clone();
        }
        if let Some(density) = self.grid_density.read(cx).selected_value() {
            s.appearance.grid_density = *density;
        }
        s.query.open_table_limit = text(&self.open_table_limit)
            .parse()
            .map_err(|_| "Open table limit: enter a whole number".to_string())?;
        s.query.max_result_rows = text(&self.max_result_rows)
            .parse()
            .map_err(|_| "Max rows in a result: enter a whole number".to_string())?;
        s.query.transaction_warn_minutes = text(&self.transaction_warn_minutes)
            .parse()
            .map_err(|_| "Warn about open transactions: enter whole minutes".to_string())?;
        if let Some(c) = self.format_case.read(cx).selected_value() {
            s.editor.format_keyword_case = *c;
        }
        if let Some(n) = self.format_indent.read(cx).selected_value() {
            s.editor.format_indent = *n;
        }
        s.ai.provider = self
            .ai_provider
            .read(cx)
            .selected_value()
            .copied()
            .unwrap_or_default();
        s.ai.model = text(&self.ai_model);
        s.ai.base_url = text(&self.ai_base_url);
        s.ai.effort = self
            .ai_effort
            .read(cx)
            .selected_value()
            .map(|e| e.to_string())
            .unwrap_or_default();
        // Keep the window size recorded since the dialog opened.
        s.window = settings(cx).window;
        Ok(s.sanitized())
    }

    fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        match self.collect(cx) {
            Ok(new) => {
                cx.set_global(AppSettings(new.clone()));
                apply_appearance(window, cx);
                self.load(new.clone(), window, cx);
                cx.emit(SettingsEvent::Changed);
                self.saving = true;
                self.status = Status::None;
                self.write(new, cx);
            }
            Err(e) => self.status = Status::Error(e.into()),
        }
        cx.notify();
    }

    /// Write the settings file, then say how that went.
    fn write(&self, new: Settings, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let written = crate::runtime::blocking(move || new.save(&Settings::default_path()))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map_err(|e| e.to_string()));
            this.update(cx, |this, cx| {
                this.saving = false;
                this.status = match written {
                    Ok(()) => Status::Ok("Saved".into()),
                    Err(e) => {
                        tracing::warn!("cannot save settings: {e}");
                        Status::Error(
                            "The settings are in effect, but could not be saved for the next \
                             start. Check the disk space and the settings folder, then press \
                             Save again."
                                .into(),
                        )
                    }
                };
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    fn reset(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let defaults = Settings {
            window: settings(cx).window,
            ..Settings::default()
        };
        self.load(defaults, window, cx);
        self.status = Status::Ok("Defaults loaded — press Save to apply".into());
        cx.notify();
    }

    fn checkbox(
        &self,
        id: &'static str,
        label: &'static str,
        checked: bool,
        update: fn(&mut Settings, bool),
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        Checkbox::new(id)
            .cursor_pointer()
            .small()
            .label(label)
            .checked(checked)
            .on_click(cx.listener(move |this, checked: &bool, _, cx| {
                update(&mut this.draft, *checked);
                cx.notify();
            }))
    }

    fn render_update_controls(&self, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme();
        let current = rowlens_updater::current_version();
        let Some(updater) = cx
            .try_global::<crate::updater::AppUpdater>()
            .map(|g| g.0.clone())
        else {
            return div()
                .text_sm()
                .child(format!("v{current}"))
                .into_any_element();
        };

        let state = updater.read(cx).state().clone();
        let checking = matches!(state, crate::updater::UpdateState::Checking);
        let downloading = matches!(state, crate::updater::UpdateState::Downloading { .. });

        let u_check = updater.clone();
        let u_install = updater;

        let (status_text, status_color) = match &state {
            crate::updater::UpdateState::Idle => (String::new(), theme.muted_foreground),
            crate::updater::UpdateState::Checking => ("Checking…".into(), theme.muted_foreground),
            crate::updater::UpdateState::UpToDate => {
                ("You are on the latest version.".into(), theme.success)
            }
            crate::updater::UpdateState::NoReleases => (
                "No published releases found yet.".into(),
                theme.muted_foreground,
            ),
            crate::updater::UpdateState::Available(rel) => {
                (format!("v{} is available!", rel.version), theme.info)
            }
            crate::updater::UpdateState::Downloading {
                release,
                downloaded,
                total,
            } => {
                let text = match total {
                    Some(t) if *t > 0 => {
                        let pct = (downloaded.saturating_mul(100) / *t).min(100);
                        format!("Downloading v{}… {pct}%", release.version)
                    }
                    _ => format!(
                        "Downloading v{}… {}",
                        release.version,
                        crate::updater::format_bytes(*downloaded)
                    ),
                };
                (text, theme.primary)
            }
            crate::updater::UpdateState::Error(e) => (e.clone(), theme.danger),
        };

        h_flex()
            .gap_2()
            .items_center()
            .flex_wrap()
            .child(div().text_sm().child(format!("v{current}")))
            .child(
                Button::new("settings-check-updates")
                    .cursor_pointer()
                    .small()
                    .outline()
                    .disabled(checking || downloading)
                    .icon(crate::icons::REFRESH)
                    .label("Check for Updates")
                    .on_click(move |_, _, cx| {
                        u_check.update(cx, |u, cx| u.check(true, cx));
                    }),
            )
            .when_some(
                match &state {
                    crate::updater::UpdateState::Available(rel) => Some(rel.version.clone()),
                    _ => None,
                },
                |row, ver| {
                    let u_install = u_install.clone();
                    row.child(
                        Button::new("settings-install-update")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::DUMP)
                            .label(format!("Update & Restart (v{ver})"))
                            .on_click(move |_, window, cx| {
                                crate::updater::request_install(&u_install, window, cx);
                            }),
                    )
                },
            )
            .when(!status_text.is_empty(), |row| {
                row.child(div().text_xs().text_color(status_color).child(status_text))
            })
            .into_any_element()
    }
}

/// The entries of the "UI font" dropdown. A chosen font that is not installed
/// stays in the list, so saving other settings does not drop it.
fn ui_font_choices(chosen: &str, installed: &[String]) -> Vec<Choice<String>> {
    let mut items = vec![
        Choice::new(String::new(), "Same as editor"),
        Choice::new(rowlens_config::SYSTEM_UI_FONT.to_string(), "System"),
    ];
    if UiFont::resolve(chosen, installed) == UiFont::Editor && !chosen.is_empty() {
        let title = if installed.is_empty() {
            chosen.to_string() // not listed yet
        } else {
            format!("{chosen} (not installed)")
        };
        items.push(Choice::new(chosen.to_string(), title));
    }
    items.extend(installed.iter().map(|f| Choice::new(f.clone(), f.clone())));
    items
}

const AI_EFFORTS: [&str; 3] = ["low", "medium", "high"];

const FORMAT_CASES: [(FormatKeywordCase, &str); 3] = [
    (FormatKeywordCase::Upper, "UPPERCASE"),
    (FormatKeywordCase::Lower, "lowercase"),
    (FormatKeywordCase::Preserve, "As typed"),
];

const FORMAT_INDENTS: [(u8, &str); 3] = [(2, "2 spaces"), (4, "4 spaces"), (0, "Tab")];

fn fmt_num(v: f32) -> String {
    if v.fract() == 0.0 {
        format!("{v:.0}")
    } else {
        v.to_string()
    }
}

impl Render for SettingsPanel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // Shrink with a small window so the dialog's buttons stay on screen.
        let height = (window.viewport_size().height - px(240.)).clamp(px(240.), px(500.));
        let muted = cx.theme().muted_foreground;
        let d = self.draft.clone();
        let section = |title: &'static str| {
            div()
                .pt_2()
                .text_xs()
                .font_semibold()
                .text_color(muted)
                .child(title)
        };
        let field = |label: &'static str, control: AnyElement| {
            h_flex()
                .gap_3()
                .child(
                    div()
                        .w(px(176.))
                        .flex_shrink_0()
                        .text_sm()
                        .text_color(muted)
                        .whitespace_nowrap()
                        .truncate()
                        .child(label),
                )
                .child(div().flex_1().min_w_0().child(control))
        };
        let (status, color) = match &self.status {
            Status::None => (SharedString::default(), muted),
            Status::Ok(t) => (t.clone(), cx.theme().success),
            Status::Error(t) => (t.clone(), cx.theme().danger),
        };

        v_flex()
            .w_full()
            .gap_2()
            .child(
                // The form scrolls; a visible scrollbar shows there is more below.
                div().relative().w_full().h(height).child(
                v_flex()
                    .id("settings-form")
                    .h(height)
                    .overflow_y_scroll()
                    .gap_2()
                    .pr_2()
                    .track_scroll(&self.scroll)
                    .child(
                        v_flex()
                            .gap_2()
                            .child(section("APPEARANCE"))
                            .child(field(
                                "Theme",
                                crate::pick::select(&self.theme).into_any_element(),
                            ))
                            .child(field(
                                "UI font",
                                crate::pick::select(&self.ui_font)
                                    .id("ui-font")
                                    .into_any_element(),
                            ))
                            .child(field(
                                "UI font size",
                                div()
                                    .w(px(100.))
                                    .child(Input::new(&self.ui_font_size).id("ui-font-size").small())
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Editor font size",
                                div()
                                    .w(px(100.))
                                    .child(Input::new(&self.editor_font_size).small())
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Editor font",
                                Input::new(&self.editor_font_family)
                                    .id("editor-font")
                                    .small()
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Grid density",
                                crate::pick::select(&self.grid_density)
                                    .id("grid-density")
                                    .into_any_element(),
                            ))
                            .child(section("EDITOR"))
                            .child(field(
                                "",
                                v_flex()
                                    .gap_1()
                                    .child(self.checkbox(
                                        "line-numbers",
                                        "Show line numbers",
                                        d.editor.line_numbers,
                                        |s, v| s.editor.line_numbers = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "soft-wrap",
                                        "Wrap long lines",
                                        d.editor.soft_wrap,
                                        |s, v| s.editor.soft_wrap = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "auto-complete",
                                        "Show completions while typing (Ctrl+Space / Alt+Space always work)",
                                        d.editor.auto_complete,
                                        |s, v| s.editor.auto_complete = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "format-leading-commas",
                                        "Format SQL with commas at the start of a line",
                                        d.editor.format_leading_commas,
                                        |s, v| s.editor.format_leading_commas = v,
                                        cx,
                                    ))
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Format keywords",
                                div()
                                    .w(px(crate::pick::SELECT_SHORT_WIDTH))
                                    .child(crate::pick::select(&self.format_case))
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Format indent",
                                div()
                                    .w(px(crate::pick::SELECT_SHORT_WIDTH))
                                    .child(crate::pick::select(&self.format_indent))
                                    .into_any_element(),
                            ))
                            .child(section("QUERIES"))
                            .child(field(
                                "Open table limit",
                                div()
                                    .w(px(100.))
                                    .child(Input::new(&self.open_table_limit).small())
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Max result rows",
                                div()
                                    .w(px(100.))
                                    .child(Input::new(&self.max_result_rows).small())
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Open tx warning",
                                h_flex()
                                    .gap_2()
                                    .items_center()
                                    .child(
                                        div()
                                            .w(px(100.))
                                            .child(Input::new(&self.transaction_warn_minutes).small()),
                                    )
                                    .child(
                                        div()
                                            .text_xs()
                                            .text_color(muted)
                                            .child("minutes a transaction may stay open"),
                                    )
                                    .into_any_element(),
                            ))
                            .child(field(
                                "",
                                v_flex()
                                    .gap_1()
                                    .child(self.checkbox(
                                        "confirm-dangerous",
                                        "Confirm UPDATE/DELETE without WHERE, DROP, TRUNCATE",
                                        d.query.confirm_dangerous,
                                        |s, v| s.query.confirm_dangerous = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "confirm-production",
                                        "Confirm every write on Production connections",
                                        d.query.confirm_production_writes,
                                        |s, v| s.query.confirm_production_writes = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "manual-tx",
                                        "New consoles use manual transactions",
                                        d.query.manual_transactions,
                                        |s, v| s.query.manual_transactions = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "tables-as-console",
                                        "Open tables as a console (SQL editor above the grid)",
                                        d.query.open_tables_as_console,
                                        |s, v| s.query.open_tables_as_console = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "auto-count",
                                        "Count all rows (COUNT(*)) when paging on the server",
                                        d.query.auto_count_rows,
                                        |s, v| s.query.auto_count_rows = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "detect-concurrent",
                                        "Detect concurrent changes when saving edited rows",
                                        d.query.detect_concurrent_changes,
                                        |s, v| s.query.detect_concurrent_changes = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "history",
                                        "Record executed statements in Query History",
                                        d.history.enabled,
                                        |s, v| s.history.enabled = v,
                                        cx,
                                    ))
                                    .into_any_element(),
                            ))
                            .child(section("SSH"))
                            .child(field(
                                "",
                                self.checkbox(
                                    "trust-new-hosts",
                                    "Trust and remember SSH hosts seen for the first time",
                                    d.ssh.trust_new_hosts,
                                    |s, v| s.ssh.trust_new_hosts = v,
                                    cx,
                                )
                                .into_any_element(),
                            )),
                    )
                    // Child 1 (AI_SECTION): Open Settings from the assistant scrolls here.
                    .child(
                        v_flex()
                            .gap_2()
                            .child(section("AI ASSISTANT"))
                            .child(field(
                                "",
                                v_flex()
                                    .gap_1()
                                    .child(self.checkbox(
                                        "ai-enabled",
                                        "Enable the AI assistant",
                                        d.ai.enabled,
                                        |s, v| s.ai.enabled = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "ai-schema",
                                        "Send the schema and the console statement as context (never query results)",
                                        d.ai.send_schema,
                                        |s, v| s.ai.send_schema = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "ai-save-chats",
                                        "Keep chats on this computer (delete them from the assistant)",
                                        d.ai.save_chats,
                                        |s, v| s.ai.save_chats = v,
                                        cx,
                                    ))
                                    .child(self.checkbox(
                                        "ai-production",
                                        "Allow the assistant on Production connections",
                                        d.ai.allow_production,
                                        |s, v| s.ai.allow_production = v,
                                        cx,
                                    ))
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Provider",
                                div()
                                    .w(px(crate::pick::SELECT_WIDE_WIDTH))
                                    .child(crate::pick::select(&self.ai_provider))
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Model",
                                Input::new(&self.ai_model).small().into_any_element(),
                            ))
                            .child(field(
                                "Effort",
                                div()
                                    .w(px(crate::pick::SELECT_SHORT_WIDTH))
                                    .child(crate::pick::select(&self.ai_effort))
                                    .into_any_element(),
                            ))
                            .child(field(
                                "Base URL",
                                Input::new(&self.ai_base_url).small().into_any_element(),
                            ))
                            .child(field(
                                "API key",
                                h_flex()
                                    .gap_2()
                                    .child(div().flex_1().child(Input::new(&self.ai_key).small()))
                                    .child(
                                        Button::new("save-ai-key")
                                            .cursor_pointer()
                                            .small()
                                            .icon(crate::icons::KEY)
                                            .label("Save key")
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.save_ai_key(window, cx)
                                            })),
                                    )
                                    .child(div().text_xs().text_color(muted).child({
                                        let requires_key =
                                            self.selected_ai_provider(cx).requires_api_key();
                                        match self.ai_key_saved {
                                            None => SharedString::default(),
                                            Some(true) => match self.ai_key_env {
                                                Some(var) => format!("using ${var}").into(),
                                                None => "a key is saved".into(),
                                            },
                                            Some(false) if !requires_key => {
                                                "optional (not needed locally)".into()
                                            }
                                            Some(false) => "no key saved".into(),
                                        }
                                    }))
                                    .into_any_element(),
                            )),
                    )
                    .child(section("UPDATES"))
                    .child(field(
                        "",
                        self.checkbox(
                            "update-auto-check",
                            "Automatically check for updates on startup",
                            d.update.auto_check,
                            |s, v| s.update.auto_check = v,
                            cx,
                        )
                        .into_any_element(),
                    ))
                    .child(field("Version", self.render_update_controls(cx)))
                    .child(section("ABOUT"))
                    .child(div().text_xs().text_color(muted).child(format!(
                        "Rowlens {} · settings in {}",
                        env!("CARGO_PKG_VERSION"),
                        rowlens_config::config_dir().display()
                    ))),
                )
                .vertical_scrollbar(&self.scroll),
            )
            .child(
                h_flex()
                    .gap_2()
                    .pt_2()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(color)
                            .child(status),
                    )
                    .child(
                        Button::new("reset-settings")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(crate::icons::RESET)
                            .label("Reset to defaults")
                            .on_click(cx.listener(|this, _, window, cx| this.reset(window, cx))),
                    )
                    .child(
                        Button::new("save-settings")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::SAVE)
                            .label("Save")
                            .disabled(self.saving)
                            .on_click(cx.listener(|this, _, window, cx| this.save(window, cx))),
                    ),
            )
    }
}

#[cfg(test)]
#[path = "settings_ui_tests.rs"]
mod ui_tests;
