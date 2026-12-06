//! UI state and background orchestration for Rowlens self-updates.

use futures::StreamExt;
use futures::channel::mpsc;
use gpui_kit::*;
use std::rc::Rc;

use gpui_kit::component::WindowExt as _;
use gpui_kit::component::button::ButtonVariant;
use rowlens_updater::{CheckOutcome, DownloadProgress, InstalledUpdate, ReleaseInfo, UpdateError};

use crate::runtime;
use crate::settings::{self, AppSettings};

#[derive(Debug, Clone)]
pub enum UpdateState {
    Idle,
    Checking,
    UpToDate,
    NoReleases,
    Available(ReleaseInfo),
    Downloading {
        release: ReleaseInfo,
        downloaded: u64,
        total: Option<u64>,
    },
    Error(String),
}

pub struct AppUpdater(pub Entity<Updater>);

impl Global for AppUpdater {}

/// Titles of the consoles holding an open transaction (on connection `id`,
/// or on any connection for `None`), set by the workspace. Installing an
/// update quits Rowlens, and deleting a connection closes its sessions:
/// both would roll them back.
type OpenTransactionsFn = dyn Fn(Option<&str>, &App) -> Vec<SharedString>;

pub struct OpenTransactions(pub Rc<OpenTransactionsFn>);

impl Global for OpenTransactions {}

/// Install the available update, confirming first if quitting would roll
/// back open transactions.
pub fn request_install(updater: &Entity<Updater>, window: &mut Window, cx: &mut App) {
    let open = cx
        .try_global::<OpenTransactions>()
        .map(|g| g.0.clone())
        .map(|f| f(None, cx))
        .unwrap_or_default();
    if open.is_empty() {
        updater.update(cx, |u, cx| u.install_available(cx));
        return;
    }
    let updater = updater.downgrade();
    let names = open.join(", ");
    window.open_alert_dialog(cx, move |alert, _, _| {
        let updater = updater.clone();
        alert
            .ok_variant(ButtonVariant::Danger)
            .title("Uncommitted transactions")
            .description(format!(
                "Rowlens restarts after the update. Open transactions in {names} will be rolled back."
            ))
            .show_cancel(true)
            .ok_text("Roll back and update")
            .on_ok(move |_, _, cx| {
                updater.update(cx, |u, cx| u.install_available(cx)).ok();
                true
            })
    });
}

pub struct Updater {
    state: UpdateState,
    banner_dismissed: bool,
    check_task: Option<Task<()>>,
    install_task: Option<Task<()>>,
}

impl Updater {
    pub fn new() -> Self {
        Self {
            state: UpdateState::Idle,
            banner_dismissed: false,
            check_task: None,
            install_task: None,
        }
    }

    pub fn state(&self) -> &UpdateState {
        &self.state
    }

    pub fn show_banner(&self) -> bool {
        if self.banner_dismissed {
            return false;
        }
        matches!(
            self.state,
            UpdateState::Available(_) | UpdateState::Downloading { .. }
        )
    }

    pub fn dismiss_banner(&mut self, cx: &mut Context<Self>) {
        self.banner_dismissed = true;
        cx.notify();
    }

    pub fn skip_version(&mut self, version: String, cx: &mut Context<Self>) {
        self.banner_dismissed = true;
        if let Some(app_settings) = cx.try_global::<AppSettings>() {
            let mut next = app_settings.0.clone();
            next.update.skipped_version = version;
            cx.set_global(AppSettings(next));
            settings::save_in_background(cx);
        }
        cx.notify();
    }

    pub fn check(&mut self, manual: bool, cx: &mut Context<Self>) {
        if matches!(
            self.state,
            UpdateState::Checking | UpdateState::Downloading { .. }
        ) {
            return;
        }

        // A startup check is noise where this copy cannot update itself.
        if !manual
            && rowlens_updater::self_update_support() == rowlens_updater::SelfUpdate::DevBuild
        {
            return;
        }
        let current = rowlens_updater::current_version().to_owned();
        let skipped = if manual {
            String::new()
        } else {
            settings::settings(cx).update.skipped_version.clone()
        };

        if manual {
            self.state = UpdateState::Checking;
            cx.notify();
        }

        self.check_task = Some(cx.spawn(async move |this, cx| {
            // `runtime::run` only moves the future to the Tokio runtime; the
            // updater's own error travels inside its `Ok`.
            let result =
                match runtime::run(
                    async move { Ok(rowlens_updater::check_for_updates(&current).await) },
                )
                .await
                {
                    Ok(result) => result,
                    Err(e) => Err(UpdateError::Install(e.to_string())),
                };

            let _ = this.update(cx, |this, cx| {
                this.check_task = None;
                match result {
                    Ok(CheckOutcome::UpdateAvailable(release)) => {
                        if !manual && release.version == skipped {
                            return;
                        }
                        this.banner_dismissed = false;
                        this.state = UpdateState::Available(release);
                    }
                    Ok(CheckOutcome::UpToDate { .. }) => {
                        this.state = if manual {
                            UpdateState::UpToDate
                        } else {
                            UpdateState::Idle
                        };
                    }
                    Ok(CheckOutcome::NoReleases { .. }) => {
                        this.state = if manual {
                            UpdateState::NoReleases
                        } else {
                            UpdateState::Idle
                        };
                    }
                    Err(e) => {
                        tracing::warn!("update check failed: {e}");
                        this.state = if manual {
                            UpdateState::Error(e.user_message())
                        } else {
                            UpdateState::Idle
                        };
                    }
                }
                cx.notify();
            });
        }));
    }

    pub fn install_available(&mut self, cx: &mut Context<Self>) {
        let release = match &self.state {
            UpdateState::Available(r) => r.clone(),
            _ => return,
        };
        if self.install_task.is_some() {
            return;
        }

        self.banner_dismissed = false;
        self.state = UpdateState::Downloading {
            release: release.clone(),
            downloaded: 0,
            total: (release.asset_size > 0).then_some(release.asset_size),
        };
        cx.notify();

        enum Msg {
            Progress(DownloadProgress),
            Done(Result<InstalledUpdate, UpdateError>),
        }

        let (tx, mut rx) = mpsc::unbounded::<Msg>();
        let rel_clone = release.clone();
        let tx_done = tx.clone();

        // Spawn download + install on the Tokio runtime.
        cx.spawn(async move |_, _| {
            let _ = runtime::run(async move {
                let res = rowlens_updater::download_and_install(&rel_clone, move |progress| {
                    let _ = tx.unbounded_send(Msg::Progress(progress));
                })
                .await;
                let _ = tx_done.unbounded_send(Msg::Done(res));
                Ok(())
            })
            .await;
        })
        .detach();

        self.install_task = Some(cx.spawn(async move |this, cx| {
            let mut installed: Option<InstalledUpdate> = None;
            let mut err_msg: Option<String> = None;

            while let Some(msg) = rx.next().await {
                match msg {
                    Msg::Progress(p) => {
                        let _ = this.update(cx, |this, cx| {
                            if let UpdateState::Downloading {
                                downloaded, total, ..
                            } = &mut this.state
                            {
                                *downloaded = p.downloaded;
                                if p.total.is_some() {
                                    *total = p.total;
                                }
                                cx.notify();
                            }
                        });
                    }
                    Msg::Done(res) => {
                        match res {
                            Ok(info) => installed = Some(info),
                            Err(e) => {
                                tracing::warn!("update failed: {e}");
                                err_msg = Some(e.user_message());
                            }
                        }
                        break;
                    }
                }
            }

            if let Some(info) = installed {
                if let Err(e) = rowlens_updater::relaunch(&info) {
                    tracing::warn!("relaunch failed: {e}");
                    let _ = this.update(cx, |this, cx| {
                        this.install_task = None;
                        this.state = UpdateState::Error(format!(
                            "Updated to v{}. Quit and open Rowlens again to use it.",
                            info.version
                        ));
                        cx.notify();
                    });
                    return;
                }
                cx.update(|cx| cx.quit());
                return;
            }

            let message = err_msg.unwrap_or_else(|| "Update task ended unexpectedly.".into());
            let _ = this.update(cx, |this, cx| {
                this.install_task = None;
                this.state = UpdateState::Error(message);
                cx.notify();
            });
        }));
    }
}

pub fn format_bytes(bytes: u64) -> String {
    const MB: f64 = 1024.0 * 1024.0;
    const KB: f64 = 1024.0;
    if bytes as f64 >= MB {
        format!("{:.1} MB", bytes as f64 / MB)
    } else if bytes as f64 >= KB {
        format!("{:.0} KB", bytes as f64 / KB)
    } else {
        format!("{bytes} B")
    }
}
