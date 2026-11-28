use crate::config::{self, Preferences, Settings};
use anyhow::Result;
use rune::tok::type_;
use rune::{
    AppSpec, Color, Cx, El, FileDialogOptions, TextEdit, Tx, col, el, row, text, text_input,
};
use std::path::PathBuf;

struct State {
    profile: TextEdit,
    discord: TextEdit,
    autostart: bool,
    status: String,
    feedback: String,
}

fn default_discord() -> PathBuf {
    #[cfg(windows)]
    if let Some(path) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(path).join("DiscordPhoenix/app/Discord.exe");
    }
    PathBuf::new()
}

fn status() -> String {
    #[cfg(windows)]
    return crate::windows::status();
    #[cfg(target_os = "linux")]
    return "Sesión aislada disponible".into();
    #[cfg(not(any(windows, target_os = "linux")))]
    return "Usa una VM Linux para el tráfico".into();
}

impl State {
    fn load() -> Self {
        let prefs = config::read_preferences();
        let discord = if prefs.discord.as_os_str().is_empty() {
            default_discord()
        } else {
            prefs.discord
        };
        Self {
            profile: TextEdit::new(prefs.profile.to_string_lossy()),
            discord: TextEdit::new(discord.to_string_lossy()),
            autostart: prefs.start_on_login,
            status: status(),
            feedback: String::new(),
        }
    }

    fn apply(&mut self) {
        let result = (|| -> Result<()> {
            let prefs = Preferences {
                profile: PathBuf::from(self.profile.text.trim()),
                discord: PathBuf::from(self.discord.text.trim()),
                start_on_login: self.autostart,
            };
            Settings::import(&prefs)?;
            let settings = config::save_preferences(&prefs)?;
            #[cfg(windows)]
            crate::windows::elevate("--setup", Some(&settings))?;
            #[cfg(target_os = "linux")]
            crate::linux::request_launch(&settings)?;
            Ok(())
        })();
        self.feedback = match result {
            Ok(()) => {
                if cfg!(windows) {
                    "Acepta el permiso de Windows y pulsa Actualizar.".into()
                } else if cfg!(target_os = "linux") {
                    "Acepta el permiso para abrir Discord en la sesión aislada.".into()
                } else {
                    "Perfil guardado para configurar la VM.".into()
                }
            }
            Err(error) => error.to_string(),
        };
    }
}

fn ink(value: &str) -> Color {
    rune::theme::hex(value).expect("static UI colour is valid")
}

fn button(label: &'static str, key: &'static str, primary: bool) -> El {
    let fill = ink(if primary { "#fafafa" } else { "#131316" });
    let fg = ink(if primary { "#18181b" } else { "#e4e4e7" });
    row()
        .key(key)
        .role("button")
        .label(label)
        .focusable(true)
        .center()
        .h(36.0)
        .px(13.0)
        .radius(7.0)
        .fill(fill)
        .border(1.0, ink(if primary { "#fafafa" } else { "#303036" }))
        .hover(ink(if primary { "#dedee3" } else { "#252528" }))
        .child(text(label).font(type_::LABEL).color(fg).a11y_hidden())
}

fn field(edit: &TextEdit, label: &'static str, hint: &'static str, key: &'static str) -> El {
    text_input(edit, type_::BODY)
        .key(key)
        .label(label)
        .single_line()
        .w_full()
        .h(39.0)
        .px(11.0)
        .align_y(rune::Align::Center)
        .radius(7.0)
        .color(ink("#fafafa"))
        .fill(ink("#101012"))
        .border(1.0, ink("#303036"))
        .placeholder(hint, ink("#777782"))
}

fn text_muted(content: &str) -> El {
    text(content).font(type_::BODY).color(ink("#a1a1aa")).wrap()
}

fn view(s: &State, _: &mut Cx<State>) -> El {
    let is_ready = s.status.starts_with("Activo");
    let label_color = ink("#e4e4e7");
    let connection = col()
        .key("connection")
        .w_full()
        .padding(17.0)
        .gap(12.0)
        .fill(ink("#171719"))
        .border(1.0, ink("#26262a"))
        .radius(11.0)
        .child(
            row()
                .w_full()
                .gap(9.0)
                .align_y(rune::Align::Center)
                .child(el().size(8.0, 8.0).radius(4.0).fill(ink(if is_ready {
                    "#4ade80"
                } else {
                    "#a1a1aa"
                })))
                .child(
                    text(&s.status)
                        .font(type_::LABEL)
                        .color(ink("#fafafa"))
                        .wrap(),
                ),
        )
        .child(text_muted(
            "Solo Phoenix o Discord. Las demás aplicaciones conservan su conexión.",
        ))
        .child(
            row()
                .gap(8.0)
                .child(
                    button("Actualizar", "refresh", false)
                        .on_press(|s: &mut State| s.status = status()),
                )
                .child(if cfg!(windows) {
                    button(
                        if is_ready { "Detener" } else { "Conectar" },
                        "connection-action",
                        false,
                    )
                    .on_press(move |s: &mut State| {
                        #[cfg(windows)]
                        {
                            let action = if is_ready { "--stop" } else { "--start" };
                            s.feedback = crate::windows::elevate(action, None)
                                .err()
                                .map(|e| e.to_string())
                                .unwrap_or_else(|| "Acepta el permiso y pulsa Actualizar.".into());
                        }
                        #[cfg(not(windows))]
                        let _ = s;
                    })
                } else {
                    el()
                }),
        );

    let mut options = col()
        .w_full()
        .padding(17.0)
        .gap(13.0)
        .fill(ink("#171719"))
        .border(1.0, ink("#26262a"))
        .radius(11.0)
        .child(
            text("Configuración")
                .font(type_::SECTION)
                .color(ink("#fafafa")),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("Perfil de la VPS")
                        .font(type_::LABEL)
                        .color(label_color),
                )
                .child(
                    row()
                        .w_full()
                        .gap(8.0)
                        .align_y(rune::Align::Center)
                        .child(
                            field(
                                &s.profile,
                                "Perfil de la VPS",
                                "Ruta a client.json",
                                "profile",
                            )
                            .grow(1.0)
                            .shrink()
                            .on_edit(|s: &mut State| &mut s.profile),
                        )
                        .child(button("Elegir", "pick-profile", false).on_press_tx(
                            |_: &mut State, tx: &mut Tx| {
                                tx.open_file(
                                    FileDialogOptions {
                                        title: "Selecciona el perfil de tu VPS".into(),
                                        ..FileDialogOptions::default()
                                    }
                                    .filter("Perfil JSON", &["json"]),
                                    |s: &mut State, answer, _| match answer {
                                        Ok(Some(path)) => {
                                            s.profile.replace_text(path.to_string_lossy())
                                        }
                                        Ok(None) => {}
                                        Err(error) => s.feedback = error.to_string(),
                                    },
                                );
                            },
                        )),
                ),
        )
        .child(
            col()
                .w_full()
                .gap(6.0)
                .child(
                    text("Ejecutable de Discord")
                        .font(type_::LABEL)
                        .color(label_color),
                )
                .child(
                    field(
                        &s.discord,
                        "Ejecutable de Discord",
                        "Ruta al ejecutable",
                        "discord",
                    )
                    .on_edit(|s: &mut State| &mut s.discord),
                ),
        );

    if cfg!(windows) {
        let shift = if s.autostart { 19.0 } else { 2.0 };
        let toggle = el()
            .key("autostart")
            .role("switch")
            .label("Iniciar con Windows")
            .focusable(true)
            .checked(s.autostart)
            .size(38.0, 21.0)
            .radius(10.5)
            .fill(ink(if s.autostart { "#fafafa" } else { "#3f3f46" }))
            .on_press(|s: &mut State| s.autostart = !s.autostart)
            .child(
                el().absolute(shift, 2.0)
                    .size(17.0, 17.0)
                    .radius(8.5)
                    .fill(ink(if s.autostart { "#18181b" } else { "#fafafa" })),
            );
        options = options.child(
            row()
                .w_full()
                .gap(10.0)
                .align_y(rune::Align::Center)
                .py(1.0)
                .child(toggle)
                .child(
                    text("Iniciar con Windows")
                        .font(type_::LABEL)
                        .color(label_color),
                ),
        );
    }
    let action = if cfg!(target_os = "linux") {
        "Abrir Discord aislado"
    } else {
        "Guardar configuración"
    };
    options = options.child(button(action, "save", true).on_press(State::apply));
    if !s.feedback.is_empty() {
        options = options.child(text_muted(&s.feedback));
    }

    col()
        .key("app")
        .w_full()
        .h_full()
        .fill(ink("#0d0d0f"))
        .padding(24.0)
        .gap(18.0)
        .child(
            col()
                .gap(6.0)
                .child(
                    text("Relay Desk")
                        .key("title")
                        .font(type_::TITLE)
                        .color(ink("#fafafa")),
                )
                .child(text_muted("Conexión de Discord a través de tu VPS.")),
        )
        .child(connection)
        .child(options)
}

pub fn show() {
    rune::run(AppSpec {
        scenes: &[("connected", |s: &mut State| {
            s.status = "Activo · solo Discord".into();
            s.autostart = true;
            s.profile.replace_text("C:\\Relay\\client.json");
            s.discord.replace_text("C:\\Apps\\Discord.exe");
        })],
        ..AppSpec::new("Relay Desk", (500.0, 575.0), State::load, view)
    });
}
