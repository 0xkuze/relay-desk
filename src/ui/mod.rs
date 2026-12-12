//! Desktop UI for Windows and Linux: a first-run wizard, then a status view that lives in the
//! tray on Windows and in a small window on Linux.

mod scenes;
mod theme;
mod tray;
mod views;
mod widgets;

use crate::config::{self, Preferences, Server, Settings};
use crate::{CONNECTED_STATUS, digitalocean, doctor};
use anyhow::{Context, Result};
use rune::{App, AppHandle, AppSpec, TextEdit, Tx};
use std::{net::Ipv4Addr, path::PathBuf};
use theme::Look;

const INSTALL_URL: &str = "https://raw.githubusercontent.com/0xkuze/relay-desk/main/server/install.sh";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Start,
    DoSignIn,
    DoChoose,
    DoCreating,
    OtherVps,
    Link,
    Check,
    Discord,
    Finish,
    Status,
    Settings,
}

pub struct State {
    handle: AppHandle<State>,
    look: Look,
    screen: Screen,
    /// Increments on every navigation, so results of work the user left behind are dropped.
    job: u64,
    busy: bool,
    error: String,
    /// The relay link is the single source of truth for the server, whichever path produced it.
    link: TextEdit,
    vps_ip: TextEdit,
    vps_port: u16,
    vps_key: String,
    token: String,
    regions: Vec<digitalocean::Region>,
    plans: Vec<digitalocean::Plan>,
    region: usize,
    plan: usize,
    billing_ok: bool,
    progress: Vec<String>,
    report: Option<doctor::Report>,
    discord: TextEdit,
    autostart: bool,
    status: String,
}

/// The shell command that installs the relay on any VPS; the key is Base64, so it needs no quoting.
fn install_command(port: u16, key: &str) -> String {
    format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- {port} {key}")
}

fn vps_link(ip: &str, port: u16, password: &str) -> Result<String> {
    let host: Ipv4Addr = ip.trim().parse().context("Enter the IPv4 address of your VPS, like 203.0.113.7.")?;
    Ok(Server { host, port, password: password.to_owned() }.link())
}

fn default_discord() -> PathBuf {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        candidates.push(local.join("DiscordPhoenix/app/Discord.exe"));
        // shortcut: picks the last app-* folder by name; compare versions numerically if Discord ever mixes digit counts.
        let mut versions: Vec<PathBuf> = std::fs::read_dir(local.join("Discord"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.file_name().is_some_and(|name| name.to_string_lossy().starts_with("app-")))
            .collect();
        versions.sort();
        candidates.extend(versions.pop().map(|dir| dir.join("Discord.exe")));
    }
    for path in ["/usr/bin/discord", "/usr/share/discord/Discord", "/opt/discord/Discord", "/Applications/Discord.app/Contents/MacOS/Discord"] {
        candidates.push(PathBuf::from(path));
    }
    candidates.into_iter().find(|path| path.is_file()).unwrap_or_default()
}

fn current_status() -> String {
    #[cfg(windows)]
    return crate::windows::status();
    #[cfg(not(windows))]
    return "Ready · Discord only".into();
}

impl State {
    fn new(handle: AppHandle<State>) -> Self {
        let prefs = config::read_preferences();
        let discord = if prefs.discord.as_os_str().is_empty() { default_discord() } else { prefs.discord.clone() };
        let configured = Settings::import(&prefs).is_ok();
        let mut state = Self {
            handle,
            look: Look::current(),
            screen: Screen::Start,
            job: 0,
            busy: false,
            error: String::new(),
            link: TextEdit::new(prefs.link),
            vps_ip: TextEdit::new(""),
            vps_port: 0,
            vps_key: String::new(),
            token: String::new(),
            regions: Vec::new(),
            plans: Vec::new(),
            region: 0,
            plan: 0,
            billing_ok: false,
            progress: Vec::new(),
            report: None,
            discord: TextEdit::new(discord.to_string_lossy()),
            autostart: prefs.start_on_login,
            status: current_status(),
        };
        if configured {
            open_status(&mut state);
        }
        state
    }

    fn preferences(&self) -> Preferences {
        Preferences {
            link: self.link.text.trim().to_owned(),
            discord: PathBuf::from(self.discord.text.trim()),
            start_on_login: self.autostart,
        }
    }

    fn is_connected(&self) -> bool {
        self.status == CONNECTED_STATUS
    }

    fn is_configured(&self) -> bool {
        Settings::import(&self.preferences()).is_ok()
    }
}

/// Moves to a screen, dropping pending results and the previous error.
fn go(s: &mut State, screen: Screen) {
    s.screen = screen;
    s.job += 1;
    s.busy = false;
    s.error.clear();
}

/// Runs blocking work on a thread and applies its result on the UI thread, unless the user has
/// navigated away. `job` gets a reporter for progress messages.
fn in_background<T: Send + 'static>(
    s: &mut State,
    job: impl FnOnce(&dyn Fn(String)) -> Result<T> + Send + 'static,
    done: impl FnOnce(&mut State, T) + Send + 'static,
) {
    let (handle, id) = (s.handle.clone(), s.job);
    s.busy = true;
    s.error.clear();
    std::thread::spawn(move || {
        let progress_handle = handle.clone();
        let report = move |step: String| {
            progress_handle.update_if(move |s, _| s.job == id && { s.progress.push(step); true });
        };
        let result = job(&report);
        handle.update_if(move |s, _| {
            if s.job != id {
                return false;
            }
            s.busy = false;
            match result {
                Ok(value) => done(s, value),
                Err(error) => s.error = format!("{error:#}"),
            }
            true
        });
    });
}

fn run_check(s: &mut State) {
    s.report = None;
    let link = s.link.text.clone();
    in_background(s, move |_| doctor::check(&Server::parse(&link)?), |s, report| s.report = Some(report));
}

fn check_link(s: &mut State) {
    if let Err(error) = Server::parse(&s.link.text) {
        s.error = error.to_string();
        return;
    }
    go(s, Screen::Check);
    run_check(s);
}

fn open_other_vps(s: &mut State) {
    go(s, Screen::OtherVps);
    if !s.vps_key.is_empty() {
        return;
    }
    match (digitalocean::random_port(), config::new_password()) {
        (Ok(port), Ok(key)) => (s.vps_port, s.vps_key) = (port, key),
        (Err(error), _) | (_, Err(error)) => s.error = error.to_string(),
    }
}

fn verify_vps(s: &mut State) {
    match vps_link(&s.vps_ip.text, s.vps_port, &s.vps_key) {
        Ok(link) => {
            s.link.replace_text(link);
            check_link(s);
        }
        Err(error) => s.error = error.to_string(),
    }
}

fn do_sign_in(s: &mut State) {
    go(s, Screen::DoSignIn);
    in_background(
        s,
        |_| {
            let token = digitalocean::sign_in()?;
            Ok((digitalocean::regions(&token)?, digitalocean::plans(&token)?, token))
        },
        |s, (regions, plans, token)| {
            (s.regions, s.plans, s.token) = (regions, plans, token);
            (s.region, s.plan, s.billing_ok) = (0, 0, false);
            go(s, Screen::DoChoose);
        },
    );
}

fn do_create(s: &mut State) {
    let (Some(region), Some(plan)) = (s.regions.get(s.region), s.plans.get(s.plan)) else { return };
    if !s.billing_ok {
        return;
    }
    let (token, region, plan) = (s.token.clone(), region.slug.clone(), plan.slug.clone());
    go(s, Screen::DoCreating);
    s.progress.clear();
    in_background(
        s,
        move |report| digitalocean::create(&token, &region, &plan, &mut |step| report(step.to_owned())),
        |s, server| {
            s.link.replace_text(server.link());
            go(s, Screen::Check);
            run_check(s);
        },
    );
}

fn open_discord_step(s: &mut State) {
    go(s, Screen::Discord);
}

fn confirm_discord(s: &mut State) {
    match config::canonical_discord(&PathBuf::from(s.discord.text.trim())) {
        Ok(path) => {
            s.discord.replace_text(path.to_string_lossy());
            go(s, Screen::Finish);
        }
        Err(error) => s.error = error.to_string(),
    }
}

fn browse_discord(_: &mut State, tx: &mut Tx) {
    let options = rune::FileDialogOptions { title: "Select Discord".into(), ..Default::default() };
    tx.open_file(options, |s: &mut State, result, _| match result {
        Ok(Some(path)) => s.discord.replace_text(path.to_string_lossy()),
        Ok(None) => {}
        Err(error) => s.error = error.to_string(),
    });
}

/// Saves the profile and hands it to the platform: the elevated setup on Windows, the isolated
/// Discord session on Linux.
fn apply_profile(s: &State) -> Result<()> {
    let prefs = s.preferences();
    Settings::import(&prefs)?;
    let path = config::save_preferences(&prefs)?;
    #[cfg(windows)]
    crate::windows::elevate("--setup", Some(&path))?;
    #[cfg(target_os = "linux")]
    crate::linux::request_launch(&path)?;
    let _ = path;
    Ok(())
}

fn finish_setup(s: &mut State) {
    match apply_profile(s) {
        Ok(()) => open_status(s),
        Err(error) => s.error = format!("{error:#}"),
    }
}

fn open_status(s: &mut State) {
    go(s, Screen::Status);
    s.status = current_status();
    run_check(s);
}

fn open_settings(s: &mut State) {
    go(s, Screen::Settings);
}

fn toggle_autostart(s: &mut State) {
    s.autostart = !s.autostart;
    if let Err(error) = apply_profile(s) {
        s.autostart = !s.autostart;
        s.error = format!("{error:#}");
    }
}

/// Windows: starts or stops the background relay through an elevated helper.
fn toggle_connection(s: &mut State) {
    #[cfg(windows)]
    {
        let action = if s.is_connected() { "--stop" } else { "--start" };
        if let Err(error) = crate::windows::elevate(action, None) {
            s.error = error.to_string();
        }
    }
    #[cfg(not(windows))]
    let _ = s;
}

/// Linux: opens Discord in the isolated session that routes it through the relay.
fn launch_discord(s: &mut State) {
    if let Err(error) = apply_profile(s) {
        s.error = format!("{error:#}");
    }
}

fn copy_link(s: &mut State, tx: &mut Tx) {
    tx.copy(s.link.text.trim().to_owned());
}

fn quit(_: &mut State, tx: &mut Tx) {
    tx.quit();
}

pub fn show() {
    let look = Look::current();
    let spec = AppSpec {
        scenes: scenes::ALL,
        families: look.families(),
        min_size: Some((380.0, 520.0)),
        ..AppSpec::new("Relay Desk", (400.0, 600.0), || unreachable!("State is built by App::init"), views::view)
    };
    // A standard titled window on macOS (used for development); other platforms keep their native frame.
    let mut app = App::new(spec).chrome(rune::Chrome { full_size_content: false, ..rune::Chrome::DEFAULT });
    let handle = app.handle();
    if look == Look::Windows && cfg!(windows) {
        // Closing the window keeps the relay controls in the tray, once setup is done.
        app = app.keep_running().on_close(|s, tx| {
            if !s.is_configured() {
                tx.quit();
            }
        });
        tray::install(handle.clone());
    }
    app.init(move || State::new(handle)).run();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_command_passes_port_and_key_to_the_installer() {
        let key = config::new_password().unwrap();
        assert_eq!(
            install_command(24567, &key),
            format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- 24567 {key}")
        );
    }

    #[test]
    fn vps_link_round_trips_through_the_link_parser() {
        let key = config::new_password().unwrap();
        let server = Server::parse(&vps_link(" 203.0.113.7 ", 24567, &key).unwrap()).unwrap();
        assert_eq!(server, Server { host: Ipv4Addr::new(203, 0, 113, 7), port: 24567, password: key });
    }

    #[test]
    fn vps_link_rejects_host_names() {
        assert!(vps_link("vps.example.com", 24567, "a2V5").is_err());
    }
}
