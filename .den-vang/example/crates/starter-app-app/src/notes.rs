//! Sample Notes page demonstrating loading, empty, error, and populated states.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui_kit::assets::IconName;
use gpui_kit::base::{Disableable as _, TestSupportExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::{ActiveTheme as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use starter_app_core::notes::Note;

use crate::confirm;
use crate::live_input;
use crate::notes_model::{LoadState, NotesModel};
use crate::tool_ui;

static NEXT_NOTE_ID: AtomicU64 = AtomicU64::new(1);

#[cfg(test)]
#[derive(Default)]
pub(crate) struct TestLatches {
    pub load: Option<crate::test_support::BackgroundLatch>,
    pub save: Option<crate::test_support::BackgroundLatch>,
}

#[cfg(test)]
impl Global for TestLatches {}

pub(crate) struct NotesPanel {
    model: Entity<NotesModel>,
    input: Entity<InputState>,
    save_error: Option<String>,
    _subs: Vec<Subscription>,
}

impl NotesPanel {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let model = NotesModel::global(cx);
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("Write a note…"));
        let mut subs = Vec::new();
        subs.push(cx.observe(&model, |_, _, cx| cx.notify()));
        subs.push(live_input::on_text_change(
            &input,
            window,
            cx,
            |_, _, _, cx| {
                cx.notify();
            },
        ));
        subs.push(
            cx.subscribe_in(&input, window, |this, _, event: &InputEvent, window, cx| {
                if matches!(
                    event,
                    InputEvent::PressEnter {
                        secondary: false,
                        ..
                    }
                ) {
                    this.add_note(window, cx);
                }
            }),
        );

        Self {
            model,
            input,
            save_error: None,
            _subs: subs,
        }
    }

    pub fn has_unsaved_work(&self, cx: &App) -> bool {
        !self.input.read(cx).value().trim().is_empty()
    }

    pub fn is_saving(&self, cx: &App) -> bool {
        self.model.read(cx).is_saving()
    }

    fn load_notes(&mut self, cx: &mut Context<Self>) {
        self.save_error = None;
        self.model.update(cx, |m, cx| m.load(cx));
    }

    fn add_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.read(cx).is_saving() {
            return;
        }
        if !matches!(self.model.read(cx).state(), LoadState::Ready(_)) {
            return;
        }
        let raw = self.input.read(cx).value().to_string();
        if raw.trim().is_empty() {
            return;
        }
        let id = format!(
            "{}-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_millis()),
            NEXT_NOTE_ID.fetch_add(1, Ordering::Relaxed)
        );
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let note = match Note::new(id, &raw, created_at) {
            Ok(note) => note,
            Err(err) => {
                self.save_error = Some(err.user_message());
                cx.notify();
                return;
            }
        };

        self.save_error = None;
        self.input.update(cx, |state, cx| {
            state.set_value("", window, cx);
        });
        let rx = self.model.update(cx, |m, cx| m.enqueue_add(note, cx));
        cx.spawn_in(window, async move |view, cx| {
            if let Ok(Err(msg)) = rx.await {
                let _ = view.update_in(cx, |this, window, cx| {
                    this.save_error = Some(msg);
                    this.input.update(cx, |state, cx| {
                        let current = state.value().to_string();
                        let merged = if current.trim().is_empty() {
                            raw
                        } else {
                            format!("{raw} {current}")
                        };
                        state.set_value(merged, window, cx);
                    });
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn confirm_delete(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.model.read(cx).is_saving() {
            return;
        }
        let view = cx.entity().downgrade();
        confirm::ask_confirm(
            "Delete this note?",
            "Delete this note?",
            "Delete",
            "confirm-delete",
            true,
            window,
            cx,
            move |window, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.delete_note(id.clone(), window, cx);
                });
            },
        );
    }

    fn delete_note(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        self.save_error = None;
        cx.notify();
        let rx = self.model.update(cx, |m, cx| m.enqueue_delete(id, cx));
        cx.spawn_in(window, async move |view, cx| {
            if let Ok(Err(msg)) = rx.await {
                let _ = view.update(cx, |this, cx| {
                    this.save_error = Some(msg);
                    cx.notify();
                });
            }
        })
        .detach();
    }
}

impl Render for NotesPanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let muted_bg = theme.muted;
        let muted_fg = theme.muted_foreground;
        let border = theme.border;
        let danger = theme.danger;

        let model = self.model.read(cx);
        let saving = model.is_saving();
        let save_error = self.save_error.clone();
        let state = model.state();

        let can_add = !saving
            && matches!(state, LoadState::Ready(_))
            && !self.input.read(cx).value().trim().is_empty();

        let status = match state {
            LoadState::Loading => "Loading notes…".to_owned(),
            LoadState::Error => "Could not read notes".to_owned(),
            LoadState::Ready(list) => {
                let n = list.items().len();
                if n == 1 {
                    "1 note".to_owned()
                } else {
                    format!("{n} notes")
                }
            }
        };

        let body = v_flex()
            .size_full()
            .min_h_0()
            .gap_3()
            .child(
                h_flex()
                    .w_full()
                    .flex_shrink_0()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .id("notes-input")
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.input).small()),
                    )
                    .child(
                        Button::new("notes-add")
                            .label("Add")
                            .primary()
                            .small()
                            .disabled(!can_add)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.add_note(window, cx);
                            })),
                    ),
            )
            .when_some(save_error, |el, msg| {
                el.child(
                    div()
                        .id("notes-save-error")
                        .test_support()
                        .flex_shrink_0()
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
            .child(match state {
                LoadState::Loading => v_flex()
                    .id("notes-loading")
                    .test_support()
                    .gap_2()
                    .children(
                        (0..3)
                            .map(|_| div().h(px(36.)).w_full().rounded(theme.radius).bg(muted_bg)),
                    )
                    .into_any_element(),
                LoadState::Error => {
                    v_flex()
                        .id("notes-read-error")
                        .test_support()
                        .flex_1()
                        .items_center()
                        .justify_center()
                        .gap_3()
                        .child(
                            div()
                                .text_sm()
                                .text_color(muted_fg)
                                .child("Your notes could not be read. The file was left as it is."),
                        )
                        .child(Button::new("notes-retry").label("Retry").small().on_click(
                            cx.listener(|this, _, _, cx| {
                                this.load_notes(cx);
                            }),
                        ))
                        .into_any_element()
                }
                LoadState::Ready(list) if list.items().is_empty() => v_flex()
                    .id("notes-empty")
                    .test_support()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .child(
                        div()
                            .text_sm()
                            .text_color(muted_fg)
                            .child("No notes yet. Write one above and press Add."),
                    )
                    .into_any_element(),
                LoadState::Ready(list) => v_flex()
                    .id("notes-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scrollbar()
                    .gap_1p5()
                    .children(list.items().iter().enumerate().map(|(ix, note)| {
                        let id = note.id.clone();
                        h_flex()
                            .id(("note-row", ix))
                            .test_support()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .rounded(theme.radius)
                            .border_1()
                            .border_color(border)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_sm()
                                    .child(note.text.clone()),
                            )
                            .child(
                                Button::new(("note-delete", ix))
                                    .icon(IconName::Close)
                                    .ghost()
                                    .xsmall()
                                    .tooltip("Delete note")
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.confirm_delete(id.clone(), window, cx);
                                    })),
                            )
                    }))
                    .into_any_element(),
            })
            .into_any_element();

        tool_ui::tool_page("Notes", body, &status, None, cx)
    }
}
