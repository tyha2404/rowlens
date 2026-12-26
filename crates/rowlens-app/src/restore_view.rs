//! Restore Database tool tab: streams `.sql` / `.sql.gz` statements into
//! the target database without loading large dumps into the editor.

use crate::pointer::PointerExt as _;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::InputState;
use gpui_kit::component::notification::Notification;
use gpui_kit::component::select::{SearchableVec, SelectState};
use gpui_kit::component::{Disableable as _, IndexPath, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::Environment;
use rowlens_transfer::{RestoreOptions, RestoreProgress, restore_sql_file};

use crate::confirm::{TypedConfirm, confirm_typed};
use crate::connection_manager::Choice;
use crate::tool_ui::{self, Tone};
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
            let target = db.clone().unwrap_or_else(|| self.ctx.source.name.clone());
            // A SQLite database is a path: its file name is enough to type,
            // and the message shows all of it.
            let expected = if self.ctx.kind() == rowlens_core::DriverKind::Sqlite {
                crate::workspace::short_database_name(&target)
            } else {
                target.clone()
            };
            let panel = cx.entity();
            confirm_typed(
                window,
                cx,
                TypedConfirm {
                    title: "Restore into Production database?".into(),
                    headline: None,
                    message: format!(
                        "This will execute SQL statements from {} against {}.",
                        path.display(),
                        target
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
                        this.status_note = Some((msg.clone(), Tone::Good));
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
                        this.status_note = Some((msg.clone(), Tone::Bad));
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

impl Render for RestorePanel {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let busy = self.progress.is_some();
        let stopping = self
            .cancel
            .as_ref()
            .is_some_and(|c| c.load(Ordering::Relaxed));
        let (status, tone) = match (&self.progress, &self.status_note) {
            (Some(p), _) => {
                let done = p.statements_done.load(Ordering::Relaxed);
                let mb = p.bytes_read.load(Ordering::Relaxed) as f64 / (1024.0 * 1024.0);
                (
                    format!(
                        "{} run · {mb:.1} MB read",
                        crate::results::plural(done, "statement")
                    ),
                    Tone::Normal,
                )
            }
            (None, Some((note, tone))) => (note.clone(), *tone),
            (None, None) => (
                "Runs every statement of a .sql or .sql.gz file (from Dump, or any SQL script)."
                    .to_string(),
                Tone::Muted,
            ),
        };
        let source = tool_ui::side("Restore from", None, cx).child(tool_ui::file_field(
            "File",
            &self.file_input,
            tool_ui::browse_button("restore-browse")
                .disabled(busy)
                .pointer_if(!busy)
                .on_click(cx.listener(|this, _, window, cx| this.browse_file(window, cx))),
            cx,
        ));
        let target = tool_ui::side("Restore into", Some(self.ctx.source.environment), cx)
            .child(tool_ui::fixed_connection(
                self.ctx.source.display_name(),
                cx,
            ))
            .child(tool_ui::field(
                "Database",
                crate::pick::select(&self.db_select),
                cx,
            ));
        let options = tool_ui::options()
            .child(
                tool_ui::check(
                    "restore-tx",
                    "Run in transaction (rollback on error)",
                    self.transactional,
                )
                .disabled(busy)
                .pointer_if(!busy)
                .on_click(cx.listener(|this, v: &bool, _, cx| {
                    this.transactional = *v;
                    cx.notify();
                })),
            )
            .child(
                tool_ui::check(
                    "restore-continue",
                    "Continue on error",
                    self.continue_on_error,
                )
                .disabled(busy)
                .pointer_if(!busy)
                .on_click(cx.listener(|this, v: &bool, _, cx| {
                    this.continue_on_error = *v;
                    cx.notify();
                })),
            );
        let footer = tool_ui::footer(cx).child(
            tool_ui::status_row(status, tone, cx)
                .when(busy, |this| {
                    this.child(
                        tool_ui::stop_button("restore-cancel", stopping)
                            .on_click(cx.listener(|this, _, _, cx| this.cancel_restore(cx))),
                    )
                })
                .when(!busy, |this| {
                    this.child(
                        Button::new("restore-start")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .icon(crate::icons::RESTORE)
                            .label("Restore")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.start_restore(window, cx)),
                            ),
                    )
                }),
        );
        tool_ui::page(
            tool_ui::content()
                .child(tool_ui::heading("Restore a database from a file"))
                .child(tool_ui::sides(source, target, cx))
                .child(options),
            footer,
            cx,
        )
    }
}

#[cfg(test)]
mod ui_tests {
    use gpui_kit::{AppContext as _, TestAppContext};

    use super::{RestorePanel, RestoreRequest};
    use crate::test_support::ToolBench;

    /// A restore panel with a script that adds table `restored`.
    fn open(cx: &mut TestAppContext, read_only: bool) -> ToolBench<RestorePanel> {
        let bench = ToolBench::open(
            cx,
            &[],
            |config| {
                config.environment = rowlens_core::Environment::Production;
                config.read_only = read_only;
            },
            |ctx, window, cx| RestorePanel::new(ctx, RestoreRequest::default(), window, cx),
        );
        let file = bench.dir.path().join("script.sql");
        std::fs::write(&file, "CREATE TABLE restored (id INTEGER);").unwrap();
        let panel = bench.view.clone();
        cx.update_window(bench.window.into(), |_, window, cx| {
            let input = panel.read(cx).file_input.clone();
            input.update(cx, |i, cx| {
                i.set_value(file.display().to_string(), window, cx)
            });
        })
        .unwrap();
        bench.frame(cx);
        bench
    }

    const RESTORED: &str = "SELECT COUNT(*) FROM sqlite_master WHERE name = 'restored'";

    /// DATA-34: a restore into Production needs the name typed.
    #[gpui_kit::test]
    fn a_production_restore_needs_the_name_typed(cx: &mut TestAppContext) {
        let bench = open(cx, false);
        bench.click(cx, "restore-start");
        assert!(bench.asks(cx));
        bench.press(cx, "enter");
        // A SQLite database goes by its file name, not the whole path.
        bench.type_text(cx, "t.d");
        bench.press(cx, "enter");
        assert!(bench.asks(cx), "a wrong name keeps the question open");
        assert!(cx.read_entity(&bench.view, |p, _| p.progress.is_none()));
        assert_eq!(bench.value(RESTORED), "0");

        bench.type_text(cx, "b");
        bench.press(cx, "enter");
        bench.wait(cx, "the restore", |p| p.status_note.is_some());
        assert_eq!(bench.value(RESTORED), "1");
    }

    /// DATA-34, SAFE-05: nothing is restored into a read-only connection.
    #[gpui_kit::test]
    fn a_read_only_connection_restores_nothing(cx: &mut TestAppContext) {
        let bench = open(cx, true);
        bench.click(cx, "restore-start");
        assert!(!bench.asks(cx));
        assert!(cx.read_entity(&bench.view, |p, _| p.progress.is_none()));
        assert_eq!(bench.value(RESTORED), "0");
    }
}
