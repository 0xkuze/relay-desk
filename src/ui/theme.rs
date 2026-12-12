//! Native-looking palettes: Fluent on Windows, Adwaita on Linux, each in light and dark.

use rune::Color;
use rune::tok::TextStyle;

#[derive(Clone, Copy, PartialEq)]
pub enum Look {
    Windows,
    Linux,
}

impl Look {
    /// The platform's look; `RELAY_DESK_THEME=windows|linux` forces one for screenshots.
    pub fn current() -> Self {
        match std::env::var("RELAY_DESK_THEME").as_deref() {
            Ok("windows") => Self::Windows,
            Ok("linux") => Self::Linux,
            _ if cfg!(target_os = "linux") => Self::Linux,
            _ => Self::Windows,
        }
    }

    /// Sans and mono families; missing fonts fall back to Rune's bundled Inter.
    pub fn families(self) -> (&'static str, &'static str) {
        match self {
            Self::Windows => ("Segoe UI Variable Text, Segoe UI", "Cascadia Mono, Consolas"),
            Self::Linux => ("Adwaita Sans, Cantarell", "Adwaita Mono, DejaVu Sans Mono"),
        }
    }
}

#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color,
    pub card: Color,
    pub card_hover: Color,
    pub border: Color,
    pub text: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_hover: Color,
    pub on_accent: Color,
    /// Accent used for text and icons on the card colour.
    pub accent_text: Color,
    pub success: Color,
    pub danger: Color,
    pub control_radius: f32,
    pub card_radius: f32,
    pub control_height: f32,
    pub body: TextStyle,
    pub strong: TextStyle,
    pub caption: TextStyle,
    pub title: TextStyle,
}

fn hex(value: &str) -> Color {
    rune::theme::hex(value).expect("static UI colour is valid")
}

pub fn palette(look: Look, dark: bool) -> Palette {
    match (look, dark) {
        (Look::Windows, false) => fluent(["#f3f3f3", "#fbfbfb", "#f6f6f6", "#e5e5e5", "#1a1a1a", "#5f5f5f", "#005fb8", "#196ebf", "#ffffff", "#005fb8", "#0f7b0f", "#c42b1c"]),
        (Look::Windows, true) => fluent(["#202020", "#2b2b2b", "#323232", "#3b3b3b", "#ffffff", "#c5c5c5", "#60cdff", "#5bbbe8", "#000000", "#60cdff", "#6ccb5f", "#ff99a4"]),
        (Look::Linux, false) => adwaita(["#fafafb", "#ffffff", "#f2f2f4", "#dedee2", "#2e2e33", "#6e6e75", "#3584e4", "#4a92e8", "#ffffff", "#1c71d8", "#2e9e5b", "#e01b24"]),
        (Look::Linux, true) => adwaita(["#222226", "#2e2e32", "#38383d", "#3d3d42", "#ffffff", "#b5b5ba", "#3584e4", "#4a92e8", "#ffffff", "#78aeed", "#57e389", "#ff7b63"]),
    }
}

fn fluent(c: [&str; 12]) -> Palette {
    let [bg, card, card_hover, border, text, muted, accent, accent_hover, on_accent, accent_text, success, danger] = c.map(hex);
    Palette {
        bg, card, card_hover, border, text, muted, accent, accent_hover, on_accent, accent_text, success, danger,
        control_radius: 4.0,
        card_radius: 8.0,
        control_height: 32.0,
        body: TextStyle::new(14.0, 400.0),
        strong: TextStyle::new(14.0, 600.0),
        caption: TextStyle::new(12.0, 400.0),
        title: TextStyle::new(20.0, 600.0),
    }
}

fn adwaita(c: [&str; 12]) -> Palette {
    Palette {
        control_radius: 6.0,
        card_radius: 12.0,
        control_height: 34.0,
        body: TextStyle::new(15.0, 400.0),
        strong: TextStyle::new(15.0, 600.0),
        caption: TextStyle::new(13.0, 400.0),
        title: TextStyle::new(20.0, 700.0),
        ..fluent(c)
    }
}
