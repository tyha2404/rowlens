//! Restore Database tool tab: streams `.sql` / `.sql.gz` statements into
//! the target database without loading large dumps into the editor.

use crate::pointer::PointerExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, IndexPath, Sizable as _, StyledExt as _, h_flex, v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::Environment;
use rowlens_transfer::{RestoreOptions, RestoreProgress, restore_sql_file};

use crate::confirm::{TypedConfirm, confirm_typed};
use crate::connection_manager::Choice;
use crate::tools::{ToolContext, ToolEvent};

#[derive(Debug, Clone, Default)]
pub struct RestoreRequest {
    pub database: Option<String>,
}

pub struct RestorePanel {
    ctx: ToolContext,
    db_select: Entity<SelectState<SearchableVec<Choice<String>>>>,
    file_input: Entity<InputState>,
    transactional: bool,
    continue_on_error: bool,
    progress: Option<Arc<RestoreProgress>>,
    cancel: Option<Arc<AtomicBool>>,
    /// Outcome of the last run and how it went (colours the line).
    status_note: Option<(String, Tone)>,
    _run_task: Option<Task<()>>,
}

impl EventEmitter<ToolEvent> for RestorePanel {}

impl RestorePanel {
    pub fn new(
        ctx: ToolContext,
        req: RestoreRequest,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut db_names: Vec<String> = ctx.databases.read(cx).names().to_vec();
        if db_names.is_empty()
            && let Some(def) = req
                .database
                .clone()
                .or_else(|| ctx.databases.read(cx).default_name().map(str::to_owned))
                .or_else(|| ctx.source.database.clone())
        {
            db_names.push(def);
        }
        let db_choices: Vec<Choice<String>> = db_names
            .iter()
            .map(|n| Choice::new(n.clone(), n.clone()))
            .collect();
        let target_db = req
            .database
            .or_else(|| ctx.source.database.clone())
            .filter(|d| db_choices.iter().any(|c| &c.value == d));
        let db_ix = target_db
            .as_deref()
            .and_then(|d| db_choices.iter().position(|c| c.value == d))
            .or_else(|| (!db_choices.is_empty()).then_some(0))
            .map(IndexPath::new);
        let db_select =
            cx.new(|cx| SelectState::new(db_choices, db_ix, window, cx).searchable(true));

        let file_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("Path to .sql or .sql.gz file"));

        Self {
            ctx,
            db_select,
            file_input,
            transactional: true,
            continue_on_error: false,
            progress: None,
            cancel: None,
            status_note: None,
            _run_task: None,
        }
    }

    fn browse_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Choose .sql or .sql.gz backup file".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(p) = paths.into_iter().next()
            {
                let _ = this.update_in(cx, |this, window, cx| {
                    this.file_input.update(cx, |st, cx| {
                        st.set_value(p.display().to_string(), window, cx);
                    });
                });
            }
        })
        .detach();
    }

    fn start_restore(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.progress.is_some() {
            return;
        }
        if self.ctx.source.read_only {
            window.push_notification(
                Notification::warning("Connection is read-only: restore is disabled."),
                cx,
            );
            return;
        }
        let path_str = self.file_input.read(cx).value().trim().to_string();
        if path_str.is_empty() {
            window.push_notification(
                Notification::warning("Choose a .sql or .sql.gz file first."),
                cx,
            );
            return;
        }
        let path = PathBuf::from(&path_str);
        if !path.is_file() {
            window.push_notification(
                Notification::error(format!("File not found: {}", path.display())),
                cx,
            );
            return;
        }

        let db = self.db_select.read(cx).selected_value().cloned();
        if self.ctx.source.environment == Environment::Production {
            let expected = db.clone().unwrap_or_else(|| self.ctx.source.name.clone());
            let panel = cx.entity();
            confirm_typed(
                window,
                cx,
                TypedConfirm {
                    title: "Restore into Production database?".into(),
                    message: format!(
                        "This will execute SQL statements from {} against {}.",
                        path.display(),
                        expected
                    ),
                    sql: None,
                    expected,
                    ok_label: "Restore".into(),
                },
                move |window, cx| {
                    panel.update(cx, |this, cx| {
                        this.run_restore(db.clone(), path.clone(), window, cx)
                    });
                },
            );
            return;
        }

        self.run_restore(db, path, window, cx);
    }

    fn run_restore(
        &mut self,
        db: Option<String>,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let progress = Arc::new(RestoreProgress::default());
        let cancel = Arc::new(AtomicBool::new(false));
        self.progress = Some(progress.clone());
        self.cancel = Some(cancel.clone());
        self.status_note = None;
        cx.notify();

        let ctx = self.ctx.clone();
        let opts = RestoreOptions {
            transactional: self.transactional,
            stop_on_error: !self.continue_on_error,
        };
        let path_display = path.display().to_string();
        // MySQL commits DDL at once, so its rollback cannot undo a dump.
        let rolled_back = self.transactional && self.ctx.kind() != rowlens_core::DriverKind::MySql;

        self._run_task = Some(cx.spawn_in(window, async move |this, cx| {
            let progress_bg = progress.clone();
            let cancel_bg = cancel.clone();
            let task = crate::runtime::run(async move {
                let conn = ctx.open(db).await?;
                restore_sql_file(conn, &path, &opts, Some(&progress_bg), Some(&cancel_bg)).await
            });

            let mut task = std::pin::pin!(task);
            let result = loop {
                if let std::task::Poll::Ready(r) = futures::poll!(&mut task) {
                    break r;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let _ = this.update(cx, |_, cx| cx.notify());
            };

            let _ = this.update_in(cx, |this, window, cx| {
                this.progress = None;
                this.cancel = None;
                this._run_task = None;
                let note = match result {
                    Ok(stats) if stats.failed_statements.is_empty() => {
                        let msg = format!(
                            "Restored {} from {path_display}",
                            crate::results::plural(stats.statements_executed, "statement")
                        );
                        this.status_note = Some((msg.clone(), Tone::Ok));
                        Notification::success(msg)
                    }
                    Ok(stats) => {
                        let msg = format!(
                            "Restored {}, {} failed (first: {})",
                            crate::results::plural(stats.statements_executed, "statement"),
                            stats.failed_statements.len(),
                            stats.failed_statements[0].1
                        );
                        this.status_note = Some((msg.clone(), Tone::Warn));
                        Notification::warning(msg)
                    }
                    Err(rowlens_core::Error::Cancelled) => {
                        let msg = "Restore cancelled. Changes made so far were rolled back if the restore ran in a transaction.".to_string();
                        this.status_note = Some((msg.clone(), Tone::Warn));
                        Notification::warning(msg)
                    }
                    Err(e) => {
                        // Say whether the database was left as it was.
                        let msg = if rolled_back {
                            format!("Restore failed: {e}. Nothing was changed: the transaction was rolled back.")
                        } else {
                            format!("Restore failed: {e}. Statements before it may have run.")
                        };
                        this.status_note = Some((msg.clone(), Tone::Err));
                        Notification::error(msg)
                    }
                };
                window.push_notification(note, cx);
                cx.notify();
            });
        }));
    }

    fn cancel_restore(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = &self.cancel {
            c.store(true, Ordering::Relaxed);
        }
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum Tone {
    Ok,
    Warn,
    Err,
}

impl Render for RestorePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let busy = self.progress.is_some();

        let mut root = v_flex()
            .size_full()
            .p_4()
            .gap_3()
            .bg(theme.background)
            .child(
                h_flex()
                    .gap_3()
                    .items_center()
                    .child(div().text_sm().font_semibold().child("Restore Database"))
                    .child(div().flex_1())
                    .when_some(self.progress.as_ref(), |this, p| {
                        let stmts = p.statements_done.load(Ordering::Relaxed);
                        let mb = p.bytes_read.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0);
                        this.child(
                            h_flex()
                                .gap_2()
                                .items_center()
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(theme.muted_foreground)
                                        .child(format!("Restoring {stmts} stmts · {mb:.1} MB")),
                                )
                                .child(
                                    Button::new("restore-cancel")
                                        .cursor_pointer()
                                        .small()
                                        .ghost()
                                        .icon(crate::icons::STOP)
                                        .label("Cancel")
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cancel_restore(cx);
                                        })),
                                ),
                        )
                    })
                    .child(
                        Button::new("restore-start")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::RESTORE)
                            .label("Start Restore")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.start_restore(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(px(crate::pick::TOOLBAR_SELECT_WIDTH))
                            .child(crate::pick::select(&self.db_select)),
                    )
                    .child(div().flex_1().child(Input::new(&self.file_input).small()))
                    .child(
                        Button::new("restore-browse")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(crate::icons::BROWSE)
                            .label("Browse…")
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.browse_file(window, cx);
                            })),
                    ),
            )
            .child(
                h_flex()
                    .gap_4()
                    .items_center()
                    .child(
                        Checkbox::new("restore-tx")
                            .cursor_pointer()
                            .small()
                            .label("Run in transaction (rollback on error)")
                            .checked(self.transactional)
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.transactional = *v;
                                cx.notify();
                            })),
                    )
                    .child(
                        Checkbox::new("restore-continue")
                            .cursor_pointer()
                            .small()
                            .label("Continue on error")
                            .checked(self.continue_on_error)
                            .disabled(busy)
                            .pointer_if(!busy)
                            .on_click(cx.listener(|this, v: &bool, _, cx| {
                                this.continue_on_error = *v;
                                cx.notify();
                            })),
                    ),
            );

        match &self.status_note {
            Some((note, tone)) => {
                let color = match tone {
                    Tone::Ok => theme.success,
                    Tone::Warn => theme.warning,
                    Tone::Err => theme.danger,
                };
                root = root.child(div().text_sm().text_color(color).child(note.clone()));
            }
            None if !busy => {
                root = root.child(div().text_sm().text_color(theme.muted_foreground).child(
                    format!(
                        "Runs every statement of a .sql or .sql.gz file (from Dump, or any SQL \
                         script) on {}. Pick the file, then Start Restore.",
                        self.ctx.source.display_name()
                    ),
                ));
            }
            None => {}
        }

        root
    }
}
