//! Small building blocks styled by the palette: icons, buttons, fields, cards and rows.

use super::State;
use super::theme::Palette;
use rune::{Align, Color, El, Icon, TextEdit, col, el, icon, row, text, text_input};

macro_rules! lucide {
    ($name:ident, $body:literal) => {
        pub static $name: Icon = Icon {
            name: concat!("relay-", stringify!($name)),
            view: 24.0,
            body: concat!(
                r#"<g fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">"#,
                $body,
                "</g>"
            ),
        };
    };
}

// Lucide icons (ISC licence).
lucide!(CLOUD, r#"<path d="M17.5 19H9a7 7 0 1 1 6.71-9h1.79a4.5 4.5 0 1 1 0 9Z"/>"#);
lucide!(SERVER, r#"<rect width="20" height="8" x="2" y="2" rx="2"/><rect width="20" height="8" x="2" y="14" rx="2"/><path d="M6 6h.01"/><path d="M6 18h.01"/>"#);
lucide!(LINK, r#"<path d="M10 13a5 5 0 0 0 7.54.54l3-3a5 5 0 0 0-7.07-7.07l-1.72 1.71"/><path d="M14 11a5 5 0 0 0-7.54-.54l-3 3a5 5 0 0 0 7.07 7.07l1.71-1.71"/>"#);
lucide!(CHECK_CIRCLE, r#"<circle cx="12" cy="12" r="10"/><path d="m9 12 2 2 4-4"/>"#);
lucide!(ALERT_CIRCLE, r#"<circle cx="12" cy="12" r="10"/><path d="M12 8v4"/><path d="M12 16h.01"/>"#);
lucide!(LOADER, r#"<path d="M21 12a9 9 0 1 1-6.22-8.56"/>"#);
lucide!(CIRCLE, r#"<circle cx="12" cy="12" r="10"/>"#);
lucide!(CHEVRON_RIGHT, r#"<path d="m9 18 6-6-6-6"/>"#);
lucide!(ARROW_LEFT, r#"<path d="m12 19-7-7 7-7"/><path d="M19 12H5"/>"#);
lucide!(SHIELD, r#"<path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1z"/><path d="m9 12 2 2 4-4"/>"#);
lucide!(HEADPHONES, r#"<path d="M3 14h3a2 2 0 0 1 2 2v3a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-7a9 9 0 0 1 18 0v7a2 2 0 0 1-2 2h-1a2 2 0 0 1-2-2v-3a2 2 0 0 1 2-2h3"/>"#);
lucide!(GLOBE, r#"<circle cx="12" cy="12" r="10"/><path d="M12 2a14.5 14.5 0 0 0 0 20 14.5 14.5 0 0 0 0-20"/><path d="M2 12h20"/>"#);
lucide!(TRASH, r#"<path d="M3 6h18"/><path d="M19 6v14c0 1-1 2-2 2H7c-1 0-2-1-2-2V6"/><path d="M8 6V4c0-1 1-2 2-2h4c1 0 2 1 2 2v2"/>"#);
lucide!(POWER, r#"<path d="M12 2v10"/><path d="M18.4 6.6a9 9 0 1 1-12.77.04"/>"#);
lucide!(SQUARE, r#"<rect width="18" height="18" x="3" y="3" rx="2"/>"#);
lucide!(SQUARE_CHECK, r#"<rect width="18" height="18" x="3" y="3" rx="2"/><path d="m9 12 2 2 4-4"/>"#);

pub fn glyph(i: &'static Icon, size: f32, color: Color) -> El {
    icon(i, size).color(color).a11y_hidden()
}

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Primary,
    Secondary,
}

/// A labelled button without a handler; disabled ones are dimmed. Attach `on_press_tx` for actions that need `Tx`.
pub fn button(p: &Palette, label: &str, key: &str, kind: Kind, enabled: bool) -> El {
    let (fill, hover, fg, border) = match kind {
        Kind::Primary => (p.accent, p.accent_hover, p.on_accent, p.accent),
        Kind::Secondary => (p.card, p.card_hover, p.text, p.border),
    };
    let base = row()
        .key(key)
        .role("button")
        .label(label)
        .center()
        .h(p.control_height)
        .px(14.0)
        .radius(p.control_radius)
        .fill(fill)
        .border(1.0, border)
        .child(text(label).font(p.strong).color(fg).a11y_hidden());
    if enabled { base.focusable(true).hover(hover) } else { base.opacity(0.45) }
}

/// A button that runs `on_press` only while enabled.
pub fn action(p: &Palette, label: &str, key: &str, kind: Kind, enabled: bool, on_press: fn(&mut State)) -> El {
    let base = button(p, label, key, kind, enabled);
    if enabled { base.on_press(on_press) } else { base }
}

pub fn field(p: &Palette, edit: &TextEdit, label: &str, hint: &str, key: &str) -> El {
    text_input(edit, p.body)
        .key(key)
        .label(label)
        .single_line()
        .w_full()
        .h(p.control_height + 2.0)
        .px(10.0)
        .align_y(Align::Center)
        .radius(p.control_radius)
        .color(p.text)
        .fill(p.card)
        .border(1.0, p.border)
        .placeholder(hint, p.muted)
}

pub fn card(p: &Palette) -> El {
    col().w_full().fill(p.card).border(1.0, p.border).radius(p.card_radius)
}

pub fn body(p: &Palette, content: &str) -> El {
    text(content).font(p.body).color(p.muted).wrap()
}

/// One line of a boxed list: icon, title, subtitle and something trailing.
pub fn list_row(p: &Palette, glyph_icon: &'static Icon, title: &str, subtitle: &str, trailing: El) -> El {
    row()
        .w_full()
        .gap(12.0)
        .px(14.0)
        .py(11.0)
        .align_y(Align::Center)
        .child(glyph(glyph_icon, 20.0, p.accent_text))
        .child(
            col()
                .grow(1.0)
                .shrink()
                .gap(2.0)
                .child(text(title).font(p.strong).color(p.text).truncate())
                .child(text(subtitle).font(p.caption).color(p.muted).wrap()),
        )
        .child(trailing)
}

pub fn divider(p: &Palette) -> El {
    el().w_full().h(1.0).fill(p.border)
}

/// A pressable list row; `selected` draws the accent ring used by radio-like choices.
pub fn choice(p: &Palette, key: &str, glyph_icon: &'static Icon, title: &str, subtitle: &str, selected: bool) -> El {
    let border = if selected { p.accent } else { p.border };
    card(p)
        .key(key)
        .role("button")
        .label(title)
        .focusable(true)
        .hover(p.card_hover)
        .border(if selected { 2.0 } else { 1.0 }, border)
        .child(list_row(p, glyph_icon, title, subtitle, glyph(&CHEVRON_RIGHT, 16.0, p.muted)))
}

pub fn switch(p: &Palette, key: &str, label: &str, on: bool) -> El {
    let knob = if on { 22.0 } else { 4.0 };
    el()
        .key(key)
        .role("switch")
        .label(label)
        .focusable(true)
        .checked(on)
        .size(40.0, 20.0)
        .radius(10.0)
        .fill(if on { p.accent } else { p.card })
        .border(1.0, if on { p.accent } else { p.muted })
        .child(el().absolute(knob, 4.0).size(12.0, 12.0).radius(6.0).fill(if on { p.on_accent } else { p.muted }))
}

/// Screen header with an optional back arrow.
pub fn header(p: &Palette, title: &str, subtitle: &str, back: Option<fn(&mut State)>) -> El {
    let mut top = row().w_full().gap(8.0).align_y(Align::Center);
    if let Some(back) = back {
        top = top.child(
            row()
                .key("back")
                .role("button")
                .label("Back")
                .focusable(true)
                .center()
                .size(28.0, 28.0)
                .radius(p.control_radius)
                .hover(p.card_hover)
                .on_press(back)
                .child(glyph(&ARROW_LEFT, 16.0, p.text)),
        );
    }
    col()
        .w_full()
        .gap(6.0)
        .child(top.child(text(title).font(p.title).color(p.text).wrap()))
        .child(body(p, subtitle))
}

/// A row of diagnostics: icon, label, value.
pub fn result_row(p: &Palette, ok: Option<bool>, label: &str, value: &str) -> El {
    let (glyph_icon, color) = match ok {
        Some(true) => (&CHECK_CIRCLE, p.success),
        Some(false) => (&ALERT_CIRCLE, p.danger),
        None => (&LOADER, p.muted),
    };
    row()
        .w_full()
        .gap(10.0)
        .px(14.0)
        .py(10.0)
        .align_y(Align::Center)
        .child(glyph(glyph_icon, 18.0, color))
        .child(text(label).font(p.body).color(p.text).grow(1.0))
        .child(text(value).font(p.body).color(p.muted))
}
