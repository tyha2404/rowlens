//! The shared look of the tool tabs that take settings and then run something
//! (Data Transfer, Import, Export, Schema / Data Compare, Dump, Restore).
//!
//! From top to bottom each of them is: a [`heading`], where the data comes
//! from and goes to ([`sides`] of two [`side`] boxes), an [`options`] row, the
//! content, and a [`footer`] with what is happening on the left and the main
//! button, always last, on the right. While the tool runs, [`stop_button`]
//! takes the place of the main button.

use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{
    ActiveTheme as _, Disableable as _, Icon, Sizable as _, Size, StyleSized as _, StyledExt as _,
    WindowExt as _, h_flex, v_flex,
};
use gpui_kit::*;
use rowlens_core::{DriverKind, Environment};

use crate::pointer::PointerExt as _;

/// How good the news in a status text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Muted,
    Normal,
    Good,
    Warn,
    Bad,
}

impl Tone {
    pub fn color(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Tone::Muted => theme.muted_foreground,
            Tone::Normal => theme.foreground,
            Tone::Good => theme.success,
            Tone::Warn => theme.warning,
            Tone::Bad => theme.danger,
        }
    }
}

/// A whole tool tab: `content` takes the room the `footer` leaves.
pub fn page(content: Div, footer: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .size_full()
        .bg(cx.theme().background)
        .child(content.flex_1().min_h_0())
        .child(footer)
}

/// The part of a [`page`] above the footer; add the sections as children.
pub fn content() -> Div {
    v_flex().p_4().gap_3()
}

/// Title of the tool, or of a section in it.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div().text_sm().font_semibold().child(text.into())
}

/// A control with its label above it.
pub fn field(label: &'static str, control: impl IntoElement, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .min_w_0()
        .child(
            div()
                .text_xs()
                .text_color(cx.theme().muted_foreground)
                .child(label),
        )
        .child(control)
}

/// A labelled dropdown that shares the width of its row.
pub fn wide_field(label: &'static str, control: Div, cx: &App) -> Div {
    field(label, control.w_full(), cx).flex_1()
}

/// One side of the work (where data comes from, or where it goes): a box with
/// a title; add its fields as children.
pub fn side(title: &'static str, environment: Option<Environment>, cx: &App) -> Div {
    let theme = cx.theme();
    v_flex()
        .flex_1()
        .min_w_0()
        .gap_2()
        .p_3()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .child(
            h_flex()
                .gap_2()
                .child(heading(title))
                .children(environment.and_then(|e| crate::connections::environment_tag(e, cx))),
        )
}

/// Two [`side`] boxes with an arrow from the first to the second.
pub fn sides(from: impl IntoElement, to: impl IntoElement, cx: &App) -> Div {
    h_flex()
        .flex_none()
        .gap_3()
        .items_stretch()
        .child(from)
        .child(
            v_flex().justify_center().child(
                Icon::new(IconName::ArrowRight)
                    .small()
                    .text_color(cx.theme().muted_foreground),
            ),
        )
        .child(to)
}

/// The connection a tool was opened on. It cannot be changed there: the same
/// frame as a dropdown, without its arrow.
pub fn fixed_connection(name: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    let frame = div()
        .input_size(Size::Small)
        .input_text_size(Size::Small)
        .flex()
        .items_center()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
        .bg(theme.muted)
        .child(div().min_w_0().truncate().child(name.into()));
    field("Connection", frame, cx)
}

/// Database, schema and table of a side, as far as its kind of server has
/// them: a MySQL schema is a database, and a SQLite file is just one place.
pub fn place_fields(
    kind: Option<DriverKind>,
    database: Div,
    schema: Div,
    table: Option<Div>,
    cx: &App,
) -> Option<Div> {
    let mut fields = match kind {
        Some(DriverKind::Sqlite) => Vec::new(),
        Some(DriverKind::MySql) => vec![wide_field("Database", schema, cx)],
        _ => vec![
            wide_field("Database", database, cx),
            wide_field("Schema", schema, cx),
        ],
    };
    fields.extend(table.map(|t| wide_field("Table", t, cx)));
    (!fields.is_empty()).then(|| h_flex().gap_2().children(fields))
}

/// A file path with its Browse button.
pub fn file_field(
    label: &'static str,
    input: &Entity<InputState>,
    browse: Button,
    cx: &App,
) -> Div {
    field(
        label,
        h_flex()
            .gap_2()
            .child(div().flex_1().min_w_0().child(Input::new(input).small()))
            .child(browse),
        cx,
    )
}

/// The button of a [`file_field`].
pub fn browse_button(id: impl Into<ElementId>) -> Button {
    Button::new(id)
        .cursor_pointer()
        .small()
        .ghost()
        .icon(crate::icons::BROWSE)
        .label("Browse…")
}

/// A row of choices under the sides. Labelled fields and checkboxes line up
/// at the bottom.
pub fn options() -> Div {
    h_flex().flex_none().gap_4().flex_wrap().items_end()
}

pub fn check(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool) -> Checkbox {
    Checkbox::new(id)
        .cursor_pointer()
        .small()
        .label(label.into())
        .checked(on)
}

/// Folds the less used options in and out; sits at the right of the heading.
pub fn more_options(id: &'static str, open: bool) -> Button {
    Button::new(id)
        .cursor_pointer()
        .small()
        .ghost()
        .icon(crate::icons::SETTINGS)
        .label(if open {
            "Fewer options"
        } else {
            "More options"
        })
}

/// The bordered, scrolling box a list or a grid is shown in.
pub fn list_box(id: &'static str, cx: &App) -> Stateful<Div> {
    let theme = cx.theme();
    div()
        .id(id)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .rounded(theme.radius)
        .border_1()
        .border_color(theme.border)
}

/// One line of a [`list_box`].
pub fn list_row(cx: &App) -> Div {
    h_flex()
        .gap_3()
        .px_2()
        .py_1()
        .border_b_1()
        .border_color(cx.theme().border)
}

/// Why a list is empty.
pub fn list_note(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    div()
        .p_3()
        .text_sm()
        .text_color(tone.color(cx))
        .child(text.into())
}

/// Case-insensitive "contains", ignoring spaces around the filter.
pub fn matches_filter(name: &str, filter: &str) -> bool {
    crate::tools::contains_ci(name, &filter.trim().to_lowercase())
}

/// Stands where the result will be until there is one.
pub fn empty_result(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .items_center()
        .justify_center()
        .px_6()
        .text_sm()
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

/// The bar at the bottom; add a progress bar and a [`status_row`].
pub fn footer(cx: &App) -> Div {
    v_flex()
        .flex_none()
        .gap_2()
        .px_4()
        .py_2()
        .border_t_1()
        .border_color(cx.theme().border)
}

/// What happens next (or happened last); add the buttons as children.
pub fn status_row(text: impl Into<SharedString>, tone: Tone, cx: &App) -> Div {
    h_flex().gap_2().child(
        div()
            .flex_1()
            .min_w_0()
            .text_sm()
            .text_color(tone.color(cx))
            .child(text.into()),
    )
}

/// Shown instead of the main button while the tool runs.
pub fn stop_button(id: &'static str, stopping: bool) -> Button {
    Button::new(id)
        .cursor_pointer()
        .small()
        .icon(crate::icons::STOP)
        .label(if stopping { "Stopping…" } else { "Stop" })
        .disabled(stopping)
        .pointer_if(!stopping)
}

/// The Presets menu: pick a saved one to load it, or save the current setup.
pub fn presets_menu(
    id: &'static str,
    busy: bool,
    list: impl Fn() -> Vec<String> + 'static,
    on_load: impl Fn(String, &mut Window, &mut App) + 'static,
    on_save: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_load = std::rc::Rc::new(on_load);
    let on_save = std::rc::Rc::new(on_save);
    crate::pick::action_menu(id, crate::icons::BOOKMARKS, "Presets")
        .disabled(busy)
        .pointer_if(!busy)
        .dropdown_menu(move |mut menu, _, _| {
            let names = list();
            if names.is_empty() {
                menu = menu.item(PopupMenuItem::new("No presets yet").disabled(true));
            }
            for name in names {
                let on_load = on_load.clone();
                menu = menu.item(
                    PopupMenuItem::new(name.clone())
                        .on_click(move |_, window, cx| on_load(name.clone(), window, cx)),
                );
            }
            let on_save = on_save.clone();
            menu.separator().item(
                PopupMenuItem::new("Save this setup…")
                    .on_click(move |_, window, cx| on_save(window, cx)),
            )
        })
        .into_any_element()
}

/// Ask for the name to save a preset under. `on_save` closes the dialog once
/// it worked.
pub fn ask_preset_name(
    name: &Entity<InputState>,
    keeps: &'static str,
    on_save: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    name.update(cx, |i, cx| i.focus(window, cx));
    let name = name.clone();
    let on_save = std::rc::Rc::new(on_save);
    window.open_dialog(cx, move |dialog, _, _| {
        let on_save = on_save.clone();
        dialog
            .title("Save as preset")
            .w(px(420.))
            .child(
                v_flex()
                    .gap_2()
                    .text_sm()
                    .child(keeps)
                    .child(Input::new(&name).small()),
            )
            .footer(
                h_flex().w_full().justify_end().child(
                    Button::new("preset-save")
                        .cursor_pointer()
                        .small()
                        .primary()
                        .icon(crate::icons::SAVE)
                        .label("Save")
                        .on_click(move |_, window, cx| on_save(window, cx)),
                ),
            )
    });
}

#[cfg(test)]
mod tests {
    use super::matches_filter;

    #[test]
    fn the_filter_ignores_case_and_spaces() {
        assert!(matches_filter("Order_Items", " order "));
        assert!(matches_filter("orders", ""));
        assert!(!matches_filter("customers", "order"));
    }
}
