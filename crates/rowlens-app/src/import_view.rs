//! "Import connections": bring over what other tools saved, instead of typing
//! each connection again.
//!
//! Opening the dialog searches this computer (DataGrip and other JetBrains
//! IDEs, DBeaver, pgAdmin, TablePlus, MongoDB Compass, `~/.pgpass`…). Step 1
//! lists the kinds of database it found, with how many connections and which
//! apps have them: the person picks one, say PostgreSQL. Step 2 lists those
//! connections, each with the apps it came from; the ones already saved in
//! Rowlens start unticked, and the ticked ones are saved. A file or a list of
//! URLs that the search cannot find can be added by hand and joins the same
//! lists. Reading the files is [`rowlens_import`]'s job; this view only shows
//! and saves.

use std::path::PathBuf;

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState, Textarea, TextareaState};
use gpui_kit::component::notification::Notification;
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, StyledExt as _, WindowExt as _, h_flex,
    v_flex,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use rowlens_core::Product;
use rowlens_import::{Import, Located, Origin, Scan, Source as App};

use crate::connections::{Connections, environment_tag};
use crate::runtime;

pub struct ImportView {
    connections: Entity<Connections>,
    stage: Stage,
    /// What the search of this computer found; `None` while it is running
    /// (so "nothing found" never shows before the search is over).
    scan: Option<Scan>,
    /// Files and URLs the person added by hand. They are kept when the
    /// search is run again.
    extras: Vec<(Origin, Import)>,
    urls: Entity<TextareaState>,
    /// The URL box is shown (it is folded away until asked for).
    urls_open: bool,
    /// The folder the imported connections go to (those without their own).
    group: Entity<InputState>,
    /// Reading or saving is running: a second click does nothing.
    busy: bool,
    /// Good news that is not a toast ("Added 3 connections from …").
    notice: Option<SharedString>,
    error: Option<SharedString>,
    _subscriptions: Vec<Subscription>,
}

/// What saving the ticked connections did.
#[derive(Default)]
struct Saved {
    count: usize,
    /// Saved without a password (the person enters it on first connect).
    need_password: usize,
    failed: Vec<String>,
}

enum Stage {
    Pick,
    Review(Review),
}

struct Review {
    product: Product,
    /// The connections of that kind, the ones not yet saved first.
    items: Vec<Located>,
    picked: Vec<bool>,
    /// The person already has this connection.
    existing: Vec<bool>,
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Names for a list of apps: "DataGrip, TablePlus".
fn app_names(apps: &[App]) -> String {
    apps.iter().map(|a| a.name()).collect::<Vec<_>>().join(", ")
}

/// The apps that have any of `items`, once each, in the order found.
fn apps_in<'a>(items: impl IntoIterator<Item = &'a Located>) -> Vec<App> {
    let mut apps = Vec::new();
    for item in items {
        for app in item.apps() {
            if !apps.contains(&app) {
                apps.push(app);
            }
        }
    }
    apps
}

/// A note about the password (said once for the list, not under each row).
fn is_password_note(note: &str) -> bool {
    note.contains("password")
}

impl ImportView {
    pub fn new(
        connections: Entity<Connections>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::build(connections, None, window, cx)
    }

    /// `scan`: a finished search (tests); `None` searches this computer.
    fn build(
        connections: Entity<Connections>,
        scan: Option<Scan>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let urls = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(3, 6)
                .placeholder("postgres://user@host:5432/db\njdbc:mysql://host:3306/app")
        });
        let group = cx.new(|cx| InputState::new(window, cx).placeholder("No folder"));
        // The Add button follows what is typed.
        let subscriptions = vec![cx.observe(&urls, |_, _, cx| cx.notify())];
        let search = scan.is_none();
        let mut this = Self {
            connections,
            stage: Stage::Pick,
            scan,
            extras: Vec::new(),
            urls,
            urls_open: false,
            group,
            busy: false,
            notice: None,
            error: None,
            _subscriptions: subscriptions,
        };
        if search {
            this.start_search(cx);
        }
        this
    }

    /// Search this computer in the background.
    fn start_search(&mut self, cx: &mut Context<Self>) {
        self.scan = None;
        self.notice = None;
        self.error = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let scan = runtime::blocking(rowlens_import::scan).await;
            let _ = this.update(cx, |this, cx| {
                let mut scan = scan.unwrap_or_default();
                for (origin, import) in &this.extras {
                    scan.add(origin.clone(), import.clone());
                }
                this.scan = Some(scan);
                cx.notify();
            });
        })
        .detach();
    }

    fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(
                "Choose dataSources.xml (DataGrip), data-sources.json (DBeaver), \
                 servers.json or pgadmin4.db (pgAdmin), Connections.plist (TablePlus), \
                 .pgpass, or a text file of URLs"
                    .into(),
            ),
        });
        cx.spawn_in(window, async move |this, cx| {
            if let Ok(Ok(Some(paths))) = picked.await
                && let Some(path) = paths.into_iter().next()
            {
                let _ = this.update(cx, |this, cx| this.add_path(path, cx));
            }
        })
        .detach();
    }

    /// Add a file chosen or dropped in: its connections join the lists.
    fn add_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        if self.extras.iter().any(|(o, _)| o.path == path) {
            self.notice = Some("That file is already added.".into());
            cx.notify();
            return;
        }
        self.busy = true;
        self.error = None;
        self.notice = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let read = path.clone();
            let result = runtime::blocking(move || rowlens_import::read_file(&read)).await;
            let result = result.map_err(|e| e.to_string()).and_then(|r| r);
            let _ = this.update(cx, |this, cx| {
                this.busy = false;
                let label = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                match result {
                    Ok(import) => {
                        let origin = Origin {
                            source: import.source,
                            label,
                            path: path.clone(),
                        };
                        this.add_import(origin, import, cx);
                    }
                    Err(message) => {
                        this.error = Some(message.into());
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    /// Add the pasted URLs. The box is emptied once they are in; when they
    /// cannot be used it keeps the text, so it can be fixed.
    fn add_urls(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.urls.read(cx).value().to_string();
        if text.trim().is_empty() {
            self.error = Some("Paste at least one connection URL.".into());
            cx.notify();
            return;
        }
        let import = rowlens_import::read_urls(&text);
        let origin = Origin {
            source: App::Urls,
            label: "pasted URLs".into(),
            path: PathBuf::new(),
        };
        if self.add_import(origin, import, cx) {
            self.urls.update(cx, |t, cx| t.set_value("", window, cx));
        }
    }

    /// Put what a file or URLs held into the lists, or say why it could not
    /// (then `false`).
    fn add_import(&mut self, origin: Origin, import: Import, cx: &mut Context<Self>) -> bool {
        if import.candidates.is_empty() {
            let reasons: Vec<String> = import
                .skipped
                .iter()
                .take(3)
                .map(|s| format!("{}: {}", s.name, s.reason))
                .collect();
            self.error = Some(
                format!(
                    "Nothing can be imported from {}. {}",
                    origin.label,
                    reasons.join("; ")
                )
                .trim()
                .to_owned()
                .into(),
            );
            cx.notify();
            return false;
        }
        let n = import.candidates.len();
        self.notice =
            Some(format!("Added {n} connection{} from {}.", plural(n), origin.label).into());
        self.error = None;
        self.urls_open = false;
        if let Some(scan) = &mut self.scan {
            scan.add(origin.clone(), import.clone());
        }
        // (Kept either way: a search still running adds them when it ends.)
        self.extras.push((origin, import));
        cx.notify();
        true
    }

    /// Move to the list of one kind of database.
    fn open_product(&mut self, product: Product, window: &mut Window, cx: &mut Context<Self>) {
        let Some(scan) = &self.scan else {
            return;
        };
        let found: Vec<Located> = scan.of(product).into_iter().cloned().collect();
        if found.is_empty() {
            return;
        }
        let connections = self.connections.read(cx);
        let saved = connections.list();
        let mut keyed: Vec<(bool, Located)> = found
            .into_iter()
            .map(|l| (rowlens_import::is_duplicate(&l.candidate.config, &saved), l))
            .collect();
        // What is new first (the sort is stable: the rest keeps its order).
        keyed.sort_by_key(|(already, _)| *already);
        let existing: Vec<bool> = keyed.iter().map(|(already, _)| *already).collect();
        let items: Vec<Located> = keyed.into_iter().map(|(_, l)| l).collect();
        let picked = existing.iter().map(|dup| !dup).collect();

        // A folder for connections that come without one, so they are easy
        // to find (and to remove) afterwards.
        let needs_group = items.iter().any(|l| l.candidate.config.group.is_none());
        let apps = apps_in(&items);
        let group = match (&apps[..], needs_group) {
            (_, false) => String::new(),
            ([only], true) => format!("Imported from {}", only.name()),
            (_, true) => "Imported connections".to_owned(),
        };
        self.group
            .update(cx, |g, cx| g.set_value(group, window, cx));
        self.error = None;
        self.notice = None;
        self.stage = Stage::Review(Review {
            product,
            items,
            picked,
            existing,
        });
        cx.notify();
    }

    fn toggle(&mut self, ix: usize, checked: bool, cx: &mut Context<Self>) {
        if let Stage::Review(review) = &mut self.stage
            && let Some(slot) = review.picked.get_mut(ix)
        {
            *slot = checked;
            cx.notify();
        }
    }

    fn set_all(&mut self, checked: bool, cx: &mut Context<Self>) {
        if let Stage::Review(review) = &mut self.stage {
            for (slot, existing) in review.picked.iter_mut().zip(&review.existing) {
                *slot = checked && !existing;
            }
            cx.notify();
        }
    }

    /// Save the ticked connections. `None`: nothing was ticked (the error is
    /// set). Otherwise how many were saved, and whether any failed.
    fn save_selected(&mut self, cx: &mut Context<Self>) -> Option<Saved> {
        let Stage::Review(review) = &self.stage else {
            return None;
        };
        let group = self.group.read(cx).value().trim().to_owned();
        let chosen: Vec<_> = review
            .items
            .iter()
            .zip(&review.picked)
            .filter(|(_, picked)| **picked)
            .map(|(l, _)| l.candidate.clone())
            .collect();
        if chosen.is_empty() {
            self.error = Some("Tick at least one connection to import.".into());
            cx.notify();
            return None;
        }
        let mut saved = Saved::default();
        for candidate in chosen {
            let mut config = candidate.config;
            if config.group.is_none() && !group.is_empty() {
                config.group = Some(group.clone());
            }
            let wants_password = config.kind.is_networked() && config.password.is_none();
            let name = config.display_name();
            match self.connections.update(cx, |c, cx| c.save(config, cx)) {
                Ok(_) => {
                    saved.count += 1;
                    saved.need_password += usize::from(wants_password);
                }
                Err(e) => saved.failed.push(format!("{name}: {e}")),
            }
        }
        Some(saved)
    }

    /// Save the ticked connections and close.
    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.busy = true;
        let saved = self.save_selected(cx);
        self.busy = false;
        let Some(saved) = saved else {
            return;
        };
        if !saved.failed.is_empty() {
            // Keep the dialog open so the person sees what did not go through.
            self.error = Some(
                format!(
                    "Imported {}; could not save {} ({})",
                    saved.count,
                    saved.failed.len(),
                    saved.failed.join("; ")
                )
                .into(),
            );
            cx.notify();
            return;
        }
        window.close_dialog(cx);
        let mut message = format!(
            "Imported {} connection{}.",
            saved.count,
            plural(saved.count)
        );
        if saved.need_password > 0 {
            message.push_str(&format!(
                " {} need{} a password: enter it the first time you connect.",
                saved.need_password,
                if saved.need_password == 1 { "s" } else { "" }
            ));
        }
        window.push_notification(Notification::success(message), cx);
    }

    fn render_pick(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;

        let found = match &self.scan {
            None => div()
                .text_sm()
                .text_color(muted)
                .child("Searching this computer…")
                .into_any_element(),
            Some(scan) => {
                let products = scan.products();
                if products.is_empty() {
                    div()
                        .text_sm()
                        .text_color(muted)
                        .child(
                            "No saved connections were found in DataGrip or other JetBrains \
                             IDEs, DBeaver, pgAdmin, TablePlus, MongoDB Compass or ~/.pgpass. \
                             If you keep them elsewhere, add the file or the URLs below.",
                        )
                        .into_any_element()
                } else {
                    let tiles = products.chunks(2).enumerate().map(|(row, pair)| {
                        h_flex()
                            .gap_2()
                            .children(pair.iter().enumerate().map(|(col, (product, count))| {
                                let product = *product;
                                let apps = apps_in(scan.of(product));
                                h_flex()
                                    .id(("product", row * 2 + col))
                                    .flex_1()
                                    .min_w_0()
                                    .gap_2()
                                    .px_2()
                                    .py_1p5()
                                    .rounded_md()
                                    .border_1()
                                    .border_color(theme.border)
                                    .cursor_pointer()
                                    .hover(|s| s.bg(theme.accent.opacity(0.6)))
                                    .child(
                                        crate::assets::product_icon(product)
                                            .size_4()
                                            .flex_shrink_0(),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .truncate()
                                                    .child(product.display_name()),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .truncate()
                                                    .text_color(muted)
                                                    .child(app_names(&apps)),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .text_sm()
                                            .font_semibold()
                                            .child(count.to_string()),
                                    )
                                    .child(
                                        Icon::new(IconName::ChevronRight)
                                            .size_4()
                                            .flex_shrink_0()
                                            .text_color(muted),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.open_product(product, window, cx)
                                    }))
                            }))
                            .when(pair.len() == 1, |r| r.child(div().flex_1()))
                    });
                    v_flex().gap_2().children(tiles).into_any_element()
                }
            }
        };
        let searched = self.scan.as_ref().map(|scan| {
            let mut parts = vec![format!(
                "Searched {} file{}.",
                scan.files,
                plural(scan.files)
            )];
            if !scan.skipped.is_empty() {
                let n = scan.skipped.len();
                parts.push(format!(
                    "{n} entr{} use databases Rowlens does not support yet.",
                    if n == 1 { "y" } else { "ies" }
                ));
            }
            for (label, why) in scan.unreadable.iter().take(2) {
                parts.push(format!("Could not read {label}: {why}"));
            }
            parts.join(" ")
        });

        let drop_area = v_flex()
            .id("drop-file")
            .gap_1p5()
            .p_2()
            .rounded_md()
            .border_1()
            .border_dashed()
            .border_color(theme.border)
            .drag_over::<ExternalPaths>(|style, _, _, cx| {
                style
                    .border_color(cx.theme().primary)
                    .bg(cx.theme().accent.opacity(0.4))
            })
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(path) = paths.paths().first() {
                    this.add_path(path.clone(), cx);
                }
            }))
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        Icon::new(IconName::FileInput)
                            .size_4()
                            .flex_shrink_0()
                            .text_color(muted),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_sm()
                            .text_color(muted)
                            .child("Drop a file here, or"),
                    )
                    .child(
                        Button::new("browse")
                            .cursor_pointer()
                            .small()
                            .label("Choose file…")
                            .disabled(self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    )
                    .child(
                        Button::new("paste-urls")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .icon(IconName::Plus)
                            .label("Paste URLs")
                            .disabled(self.urls_open)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.urls_open = true;
                                this.urls.update(cx, |t, cx| t.focus(window, cx));
                                cx.notify();
                            })),
                    ),
            )
            .when(self.urls_open, |this| {
                let has_urls = !self.urls.read(cx).value().trim().is_empty();
                this.child(Textarea::new(&self.urls).small()).child(
                    h_flex().justify_end().child(
                        Button::new("add-urls")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .label("Add URLs")
                            .disabled(!has_urls)
                            .on_click(cx.listener(|this, _, window, cx| this.add_urls(window, cx))),
                    ),
                )
            });

        v_flex()
            .gap_3()
            .child(div().text_sm().text_color(muted).child(
                "Pick a kind of database: Rowlens lists the connections your other tools \
                 saved for it.",
            ))
            .when_some(self.error.clone(), |this, error| {
                this.child(alert(error, theme.danger))
            })
            .when_some(self.notice.clone(), |this, notice| {
                this.child(alert(notice, theme.success))
            })
            .child(
                v_flex()
                    .gap_1p5()
                    .child(
                        h_flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_xs()
                                    .font_semibold()
                                    .text_color(muted)
                                    .child("FOUND ON THIS COMPUTER"),
                            )
                            .child(
                                Button::new("search-again")
                                    .cursor_pointer()
                                    .xsmall()
                                    .ghost()
                                    .label("Search again")
                                    .disabled(self.scan.is_none())
                                    .on_click(cx.listener(|this, _, _, cx| this.start_search(cx))),
                            ),
                    )
                    .child(found)
                    .children(searched.map(|text| div().text_xs().text_color(muted).child(text))),
            )
            .child(section(
                "Not found? Add it yourself",
                drop_area.into_any_element(),
                cx,
            ))
            .child(div().text_xs().text_color(muted).child(
                "Hosts, ports, databases, users, TLS settings and SSH tunnels come across. \
                 Passwords come only from DBeaver and ~/.pgpass: DataGrip, TablePlus and \
                 MongoDB Compass keep them in the keychain, and pgAdmin encrypts them.",
            ))
    }

    fn render_review(
        &self,
        review: &Review,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let theme = cx.theme().clone();
        let muted = theme.muted_foreground;
        let total = review.items.len();
        let picked = review.picked.iter().filter(|p| **p).count();
        let already = review.existing.iter().filter(|e| **e).count();
        let with_password = review
            .items
            .iter()
            .filter(|l| l.candidate.config.password.is_some())
            .count();
        // A remark every connection has is said once above the list, not
        // under each row. The password is said in the summary instead.
        let shared = shared_notes(&review.items);
        // The list takes what the window can spare, so a small window still
        // shows the buttons.
        let list_max = (window.viewport_size().height * 0.38).max(px(120.));

        let rows = review.items.iter().enumerate().map(|(i, located)| {
            let c = &located.candidate;
            let k = &c.config;
            let is_picked = review.picked[i];
            let existing = review.existing[i];
            let badge = |text: String| {
                div()
                    .flex_shrink_0()
                    .px_1()
                    .rounded_sm()
                    .bg(theme.muted)
                    .text_xs()
                    .text_color(muted)
                    .child(text)
            };
            v_flex()
                .id(("row", i))
                .gap_0p5()
                .px_2()
                .py_1p5()
                .cursor_pointer()
                .hover(|s| s.bg(theme.accent.opacity(0.5)))
                .when(i > 0, |row| {
                    row.border_t_1().border_color(theme.border.opacity(0.6))
                })
                .when(existing && !is_picked, |row| row.opacity(0.65))
                .child(
                    h_flex()
                        .gap_2()
                        .child(
                            // Display only: the whole row is the click target.
                            Checkbox::new(("pick", i)).small().checked(is_picked),
                        )
                        .child(crate::assets::config_icon(k).size_4().flex_shrink_0())
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_sm()
                                .truncate()
                                .child(k.display_name()),
                        )
                        .when_some(environment_tag(k.environment, cx), |row, tag| {
                            row.child(tag)
                        })
                        .children(located.apps().into_iter().map(|a| badge(a.name().into())))
                        .when(existing, |row| row.child(badge("already saved".into()))),
                )
                .child(
                    h_flex()
                        .pl_8()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_xs()
                                .truncate()
                                .text_color(muted)
                                // `display_target` is `user@host:port/database`.
                                .child(k.display_target()),
                        )
                        .when(k.password.is_some(), |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_xs()
                                    .text_color(theme.success)
                                    .child("password found"),
                            )
                        }),
                )
                .children(
                    c.notes
                        .iter()
                        .filter(|n| !shared.contains(n) && !is_password_note(n))
                        .map(|note| {
                            div()
                                .pl_8()
                                .text_xs()
                                .text_color(theme.warning)
                                .child(note.clone())
                        }),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.toggle(i, !is_picked, cx)))
        });

        let mut summary = vec![format!("{} new", total - already)];
        if already > 0 {
            summary.push(format!("{already} already saved"));
        }
        if with_password > 0 {
            summary.push(format!("{with_password} with a password"));
        }
        let without = total - with_password;
        let password_line = (without > 0).then(|| {
            format!(
                "{without} will ask for the password the first time you connect: your other \
                 tools do not hand it over."
            )
        });

        v_flex()
            .gap_3()
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        crate::assets::product_icon(review.product)
                            .size_4()
                            .flex_shrink_0(),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .child(div().text_sm().font_semibold().child(format!(
                                "{total} {} connection{} on this computer",
                                review.product.display_name(),
                                plural(total),
                            )))
                            .child(div().text_xs().text_color(muted).child(summary.join(" · "))),
                    )
                    .child(
                        Button::new("select-all")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .label("Select all")
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(true, cx))),
                    )
                    .child(
                        Button::new("select-none")
                            .cursor_pointer()
                            .xsmall()
                            .ghost()
                            .label("Select none")
                            .on_click(cx.listener(|this, _, _, cx| this.set_all(false, cx))),
                    ),
            )
            .when_some(self.error.clone(), |this, error| {
                this.child(alert(error, theme.danger))
            })
            .children(
                shared
                    .iter()
                    .filter(|n| !is_password_note(n))
                    .map(|n| alert(n.clone().into(), theme.warning)),
            )
            .child(
                v_flex()
                    .id("import-rows")
                    .max_h(list_max)
                    .overflow_y_scroll()
                    .border_1()
                    .border_color(theme.border)
                    .rounded_md()
                    .children(rows),
            )
            .children(password_line.map(|text| div().text_xs().text_color(muted).child(text)))
            .child(
                h_flex()
                    .gap_2()
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(60.))
                            .text_sm()
                            .text_color(muted)
                            .child("Folder"),
                    )
                    .child(div().flex_1().child(Input::new(&self.group).small())),
            )
            .child(
                h_flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .text_color(muted)
                            .child(format!("{picked} of {total} selected")),
                    )
                    .child(
                        Button::new("back")
                            .cursor_pointer()
                            .small()
                            .ghost()
                            .label("Back")
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.stage = Stage::Pick;
                                this.error = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("import")
                            .cursor_pointer()
                            .small()
                            .primary()
                            .label(format!("Import {picked} connection{}", plural(picked)))
                            .disabled(picked == 0 || self.busy)
                            .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx))),
                    ),
            )
    }
}

/// Notes that every connection of a list carries (only when there are
/// several connections: a single one keeps its notes under it).
fn shared_notes(items: &[Located]) -> Vec<String> {
    let Some(first) = items.first() else {
        return Vec::new();
    };
    if items.len() < 2 {
        return Vec::new();
    }
    first
        .candidate
        .notes
        .iter()
        .filter(|note| items.iter().all(|l| l.candidate.notes.contains(note)))
        .cloned()
        .collect()
}

/// A boxed message in the color of its severity.
fn alert(text: SharedString, color: Hsla) -> Div {
    div()
        .px_3()
        .py_2()
        .rounded_md()
        .border_1()
        .border_color(color.opacity(0.5))
        .bg(color.opacity(0.08))
        .text_sm()
        .text_color(color)
        .child(text)
}

fn section(title: &str, body: AnyElement, cx: &gpui_kit::App) -> impl IntoElement {
    v_flex()
        .gap_1p5()
        .child(
            div()
                .text_xs()
                .font_semibold()
                .text_color(cx.theme().muted_foreground)
                .child(title.to_uppercase()),
        )
        .child(body)
}

impl Render for ImportView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match &self.stage {
            Stage::Pick => self.render_pick(cx).into_any_element(),
            Stage::Review(review) => self.render_review(review, window, cx).into_any_element(),
        };
        v_flex()
            .w_full()
            .gap_3()
            .child(body)
            .when(self.busy, |this| {
                this.child(
                    div()
                        .text_xs()
                        .text_color(cx.theme().muted_foreground)
                        .child("Working…"),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use gpui_kit::component::Root;
    use gpui_kit::{AppContext as _, Entity, TestAppContext, WindowHandle, WindowOptions};
    use rowlens_core::Product;
    use rowlens_import::{Origin, Scan, Source};

    use super::{ImportView, Stage};
    use crate::connections::Connections;

    fn scan_of(urls: &str) -> Scan {
        let mut scan = Scan::default();
        scan.add(
            Origin {
                source: Source::Urls,
                label: "test".into(),
                path: PathBuf::new(),
            },
            rowlens_import::read_urls(urls),
        );
        scan
    }

    fn open(
        cx: &mut TestAppContext,
        scan: Scan,
    ) -> (WindowHandle<Root>, Entity<ImportView>, Entity<Connections>) {
        crate::test_support::isolate_config_dir();
        cx.executor().allow_parking();
        cx.update(gpui_kit::init);
        cx.update(|cx| {
            let connections = cx.new(|_| Connections::load());
            let shared = connections.clone();
            let (window, view) =
                gpui_kit::open_window(WindowOptions::default(), cx, move |window, cx| {
                    cx.new(|cx| ImportView::build(connections, Some(scan), window, cx))
                })
                .expect("window");
            (window.downcast::<Root>().expect("root"), view, shared)
        })
    }

    #[gpui_kit::test]
    fn a_kind_of_database_lists_its_connections_and_the_ticked_ones_are_saved(
        cx: &mut TestAppContext,
    ) {
        let _serial = crate::test_support::serial();
        let (window, view, connections) = open(
            cx,
            scan_of(
                "postgres://ana@import-test-one.example.com/shop\n\
                 postgres://bob@import-test-two.example.com/app\n\
                 jdbc:mysql://import-test-my.example.com/logs\n\
                 oracle://x@nowhere/XE",
            ),
        );
        window
            .update(cx, |_, window, cx| {
                let scan = view.read(cx).scan.as_ref().unwrap();
                assert_eq!(
                    scan.products(),
                    vec![(Product::Postgres, 2), (Product::MySql, 1)]
                );
                assert_eq!(scan.skipped.len(), 1, "the oracle URL is reported");

                view.update(cx, |v, cx| v.open_product(Product::Postgres, window, cx));
                let v = view.read(cx);
                let Stage::Review(review) = &v.stage else {
                    panic!("expected the list of PostgreSQL connections");
                };
                assert_eq!(review.items.len(), 2, "only PostgreSQL, not the MySQL one");
                assert_eq!(review.picked, vec![true, true]);
                assert_eq!(v.group.read(cx).value().as_ref(), "Imported from URL list");

                // Untick the second one, then import.
                view.update(cx, |v, cx| {
                    v.toggle(1, false, cx);
                    let saved = v.save_selected(cx).expect("something was ticked");
                    assert_eq!(
                        (saved.count, saved.need_password),
                        (1, 1),
                        "failed: {:?}",
                        saved.failed
                    );
                });
            })
            .unwrap();
        cx.run_until_parked();
        cx.update(|cx| {
            let saved = connections.read(cx).list();
            let one = saved
                .iter()
                .find(|c| c.host == "import-test-one.example.com")
                .expect("the ticked connection was saved");
            assert_eq!(one.group.as_deref(), Some("Imported from URL list"));
            assert!(!one.id.is_empty());
            assert!(
                !saved
                    .iter()
                    .any(|c| c.host == "import-test-two.example.com"),
                "an unticked connection is not saved"
            );
            assert!(
                !saved.iter().any(|c| c.host == "import-test-my.example.com"),
                "another kind of database is not saved"
            );
        });
    }

    #[gpui_kit::test]
    fn what_is_already_saved_starts_unticked_and_added_urls_join_the_lists(
        cx: &mut TestAppContext,
    ) {
        let _serial = crate::test_support::serial();
        let (window, view, _connections) = open(cx, Scan::default());
        window
            .update(cx, |_, window, cx| {
                // Nothing typed: it says what to do and stays on the first step.
                view.update(cx, |v, cx| v.add_urls(window, cx));
                assert!(view.read(cx).error.is_some());
                assert!(matches!(view.read(cx).stage, Stage::Pick));
                assert!(view.read(cx).scan.as_ref().unwrap().products().is_empty());

                // The same server twice: the second time it is already saved.
                for _ in 0..2 {
                    view.update(cx, |v, cx| {
                        v.urls.update(cx, |t, cx| {
                            t.set_value("postgres://bob@import-test-dup.example.com/db", window, cx)
                        });
                        v.add_urls(window, cx);
                        assert!(v.notice.is_some(), "adding says what it added");
                        assert_eq!(
                            v.urls.read(cx).value().as_ref(),
                            "",
                            "the box is emptied once the URLs are in"
                        );
                        v.open_product(Product::Postgres, window, cx);
                        if let Stage::Review(r) = &v.stage
                            && r.picked == [true]
                        {
                            v.save_selected(cx);
                            v.stage = Stage::Pick;
                        }
                    });
                }
                let v = view.read(cx);
                let Stage::Review(review) = &v.stage else {
                    panic!("expected review");
                };
                assert_eq!(
                    review.items.len(),
                    1,
                    "the same server added twice is one entry"
                );
                assert_eq!(review.existing, vec![true]);
                assert_eq!(
                    review.picked,
                    vec![false],
                    "duplicates are not imported twice"
                );

                // URLs that are not databases Rowlens can use: an error, no list.
                view.update(cx, |v, cx| {
                    v.stage = Stage::Pick;
                    v.urls
                        .update(cx, |t, cx| t.set_value("oracle://x@nowhere/XE", window, cx));
                    v.add_urls(window, cx);
                });
                assert!(view.read(cx).error.is_some());
                assert_eq!(
                    view.read(cx).urls.read(cx).value().as_ref(),
                    "oracle://x@nowhere/XE",
                    "unusable URLs stay in the box to be fixed"
                );
            })
            .unwrap();
    }
}
