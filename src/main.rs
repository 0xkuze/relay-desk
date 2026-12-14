#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod cli;
mod config;
mod digitalocean;
mod doctor;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
mod ui;
#[cfg(windows)]
mod windows;
// The Windows routing rules are plain byte handling, so their tests run on every platform.
#[cfg(all(test, not(windows)))]
#[path = "windows/routing.rs"]
mod windows_routing;

use anyhow::Result;
#[cfg(any(windows, unix))]
use anyhow::Context;
use std::ffi::OsString;
#[cfg(any(windows, unix))]
use std::path::Path;

const CONNECTED_STATUS: &str = "Connected · Discord only";

fn run(args: &[OsString]) -> Result<()> {
    let action = args.first().and_then(|s| s.to_str()).unwrap_or_default();
    #[cfg(any(windows, unix))]
    let arg_path = || {
        args.get(1)
            .map(Path::new)
            .context("The configuration file is required.")
    };
    #[cfg(target_os = "macos")]
    let text = |index: usize| args.get(index).and_then(|arg| arg.to_str()).context("The desktop user is required.");
    match action {
        "--doctor" => cli::doctor(args),
        "--do-sign-in" => cli::do_sign_in(),
        "--do-options" => cli::do_options(),
        "--do-create" => cli::do_create(args),
        "--do-open-port" => cli::do_open_port(args),
        "--do-remove-all" => cli::do_remove_all(),
        "--new-relay-command" => cli::new_relay_command(),
        "--link" => cli::link(args),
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
        "--remove-task" => windows::remove_task(),
        #[cfg(target_os = "linux")]
        "--linux-launch" => linux::launch(arg_path()?, &args[2..]),
        #[cfg(target_os = "macos")]
        "--macos-launch" => macos::launch(arg_path()?, text(2)?, text(3)?),
        #[cfg(target_os = "macos")]
        "--macos-exec" => macos::exec_as_user(args.get(1).context("The Discord executable is required.")?, text(2)?, text(3)?),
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
