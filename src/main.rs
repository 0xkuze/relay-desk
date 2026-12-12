#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod config;
mod digitalocean;
mod doctor;
#[cfg(target_os = "linux")]
mod linux;
mod ui;
#[cfg(windows)]
mod windows;
// The Windows routing rules are plain byte handling, so their tests run on every platform.
#[cfg(all(test, not(windows)))]
#[path = "windows/routing.rs"]
mod windows_routing;

use anyhow::{Context, Result};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
};

const CONNECTED_STATUS: &str = "Connected · Discord only";

fn run(args: &[OsString]) -> Result<()> {
    let action = args.first().and_then(|s| s.to_str()).unwrap_or_default();
    let arg_path = || {
        args.get(1)
            .map(Path::new)
            .context("The configuration file is required.")
    };
    match action {
        "--doctor" => cli::doctor(args),
        "--do-sign-in" => cli::do_sign_in(),
        "--do-options" => cli::do_options(),
        "--do-create" => cli::do_create(args),
        "--do-remove-all" => cli::do_remove_all(),
        #[cfg(windows)]
        "--worker" => windows::worker(),
        #[cfg(windows)]
        "--engine" => windows::foreground(
            args.get(1).and_then(|link| link.to_str()).context("The relay link is required.")?,
            Path::new(args.get(2).context("The Discord executable is required.")?),
        ),
        #[cfg(windows)]
        "--setup" => windows::setup(arg_path()?),
        #[cfg(windows)]
        "--start" => windows::control(true),
        #[cfg(windows)]
        "--stop" => windows::control(false),
        #[cfg(windows)]
        "--prepare" => {
            let prefs = config::Preferences {
                link: args
                    .get(1)
                    .and_then(|link| link.to_str())
                    .context("The relay link is required.")?
                    .to_owned(),
                discord: PathBuf::from(
                    args.get(2).context("The Discord executable is required.")?,
                ),
                start_on_login: args.get(3).is_some_and(|x| x == "--autostart"),
            };
            config::Settings::import(&prefs)?;
            let path = config::save_preferences(&prefs)?;
            windows::elevate("--setup", Some(&path))
        }
        #[cfg(target_os = "linux")]
        "--linux-launch" => linux::launch(arg_path()?, &args[2..]),
        _ => {
            ui::show();
            Ok(())
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    if let Err(error) = run(&args) {
        eprintln!("{error:#}");
        #[cfg(windows)]
        windows::report_error(&error);
        std::process::exit(1);
    }
}
