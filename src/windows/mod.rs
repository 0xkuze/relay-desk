#[cfg(target_arch = "x86_64")]
mod divert;
#[cfg(target_arch = "x86_64")]
mod engine;
#[cfg(target_arch = "x86_64")]
mod routing;

use crate::{
    CONNECTED_STATUS,
    config::{Preferences, Server, Settings, canonical_discord},
};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs, io,
    os::windows::{ffi::OsStrExt, fs::MetadataExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    ptr, thread,
    time::Duration,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;

const TASK: &str = "Relay Desk";
const NO_WINDOW: u32 = 0x0800_0000;
const ROUTING_UNAVAILABLE: &str =
    "Routing is not available on Windows on ARM: the WinDivert driver has no ARM64 build.";
/// Bundled next to relay-desk.exe and installed with it.
const WINDIVERT_FILES: [&str; 2] = ["WinDivert.dll", "WinDivert64.sys"];

fn system_tool(name: &str) -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("SystemRoot").context("Could not find SystemRoot.")?)
            .join("System32")
            .join(name),
    )
}

fn tool(name: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(system_tool(name)?)
        .args(args)
        .creation_flags(NO_WINDOW)
        .output()?;
    if !output.status.success() {
        let code = output.status.code().unwrap_or(-1);
        let error = String::from_utf8_lossy(if output.stderr.is_empty() {
            &output.stdout
        } else {
            &output.stderr
        });
        let summary: String = error.trim().chars().take(200).collect();
        bail!("{name} exited with code {code}. {summary}");
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn program_files() -> Result<PathBuf> {
    Ok(PathBuf::from(
        env::var_os("ProgramFiles").context("Could not find Program Files.")?,
    ))
}

pub fn install_dir() -> Result<PathBuf> {
    Ok(program_files()?.join("Relay Desk"))
}

pub fn status() -> String {
    if cfg!(not(target_arch = "x86_64")) {
        return ROUTING_UNAVAILABLE.into();
    }
    install_dir()
        .ok()
        .and_then(|dir| fs::read_to_string(dir.join("status.txt")).ok())
        .map(|stored| display_status(&stored).to_owned())
        .unwrap_or_else(|| "Setup required".into())
}

fn display_status(stored: &str) -> &str {
    // Read status files written by the 0.1.0 Windows worker during upgrades.
    match stored {
        "Activo · solo Discord" => CONNECTED_STATUS,
        "Iniciando" => "Starting",
        "Detenido" => "Stopped",
        "Esperando la red o ProxiFyre" => "Waiting for the network or ProxiFyre",
        previous if previous.starts_with("Pendiente · ") => {
            "The relay needs attention. Save settings to update the background worker."
        }
        current => current,
    }
}

fn write_status(value: &str) {
    eprintln!("{value}");
    if let Ok(dir) = install_dir() {
        let path = dir.join("status.txt");
        if fs::read_to_string(&path).ok().as_deref() != Some(value) {
            let _ = fs::write(path, value);
        }
    }
}

pub fn report_error(error: &anyhow::Error) {
    write_status(&format!("Pending · {error:#}"));
}

fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

pub fn elevate(action: &str, path: Option<&Path>) -> Result<()> {
    let exe = env::current_exe()?;
    let arguments = match path {
        Some(path) => format!("{action} \"{}\"", path.display()),
        None => action.to_owned(),
    };
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let args = wide(arguments.as_ref());
    // The OS owns the consent dialog. No secret is passed on the command line.
    let result = unsafe {
        ShellExecuteW(
            ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            args.as_ptr(),
            ptr::null(),
            0,
        )
    };
    ensure!((result as usize) > 32, "Windows did not approve the change.");
    Ok(())
}

fn secure_dir(path: &Path, read_by_users: bool) -> Result<()> {
    fs::create_dir_all(path)?;
    ensure!(
        fs::symlink_metadata(path)?.file_attributes() & 0x400 == 0,
        "The installation path is a link."
    );
    let path = path.to_str().context("Invalid installation path.")?;
    let mut args = vec![
        path,
        "/inheritance:r",
        "/grant:r",
        "*S-1-5-18:(OI)(CI)F",
        "*S-1-5-32-544:(OI)(CI)F",
    ];
    if read_by_users {
        args.push("*S-1-5-32-545:(OI)(CI)RX");
    }
    tool("icacls.exe", &args)?;
    Ok(())
}

fn xml(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn account_sid() -> Result<String> {
    let output = tool("whoami.exe", &["/user", "/fo", "csv", "/nh"])?;
    let sid = output
        .split('"')
        .find(|part| {
            part.starts_with("S-1-")
                && part[4..]
                    .bytes()
                    .all(|ch| ch.is_ascii_digit() || ch == b'-')
        })
        .context("Could not find the Windows user SID.")?;
    Ok(sid.to_owned())
}

pub fn profile(path: &Path) -> Result<Settings> {
    let prefs: Preferences = serde_json::from_slice(&fs::read(path)?)?;
    Settings::import(&prefs)
}

pub fn setup(path: &Path) -> Result<()> {
    ensure!(cfg!(target_arch = "x86_64"), ROUTING_UNAVAILABLE);
    let settings = profile(path)?;
    let dir = install_dir()?;
    secure_dir(&dir, true)?;
    let private = dir.join("private");
    secure_dir(&private, false)?;
    let image = dir.join("relay-desk.exe");
    install_files(&dir, &image, &private)?;
    release_proxifyre()?;

    let _ = tool("schtasks.exe", &["/End", "/TN", TASK]);
    fs::write(
        private.join("settings.json"),
        serde_json::to_vec_pretty(&settings)?,
    )?;
    register_task(&settings, &image, &private)?;
    write_status("Starting");
    tool("schtasks.exe", &["/Run", "/TN", TASK])?;
    Ok(())
}

/// Copies this executable and the driver files into the installation folder.
fn install_files(dir: &Path, image: &Path, private: &Path) -> Result<()> {
    let source = env::current_exe()?;
    if source == image {
        return Ok(());
    }
    if image.exists() {
        ensure!(
            private.join("settings.json").is_file()
                && fs::symlink_metadata(image)?.file_attributes() & 0x400 == 0,
            "The existing file does not appear to be a Relay Desk installation."
        );
        let _ = tool("schtasks.exe", &["/End", "/TN", TASK]);
    }
    copy_executable(&source, dir, image)?;
    install_windivert(source.parent().context("Could not find the Relay Desk folder.")?, dir)
}

/// Stages the copy first so a failed update keeps the installed executable intact.
fn copy_executable(source: &Path, dir: &Path, image: &Path) -> Result<()> {
    let staged = dir.join(format!("relay-desk.{}.pending", std::process::id()));
    let mut input = fs::File::open(source)?;
    let mut output = fs::File::create_new(&staged)?;
    io::copy(&mut input, &mut output)?;
    output.sync_all()?;
    drop(output);
    let mut updated = fs::rename(&staged, image);
    for _ in 0..10 {
        if !updated
            .as_ref()
            .is_err_and(|error| error.kind() == io::ErrorKind::PermissionDenied)
        {
            break;
        }
        thread::sleep(Duration::from_millis(200));
        updated = fs::rename(&staged, image);
    }
    if let Err(error) = updated {
        let _ = fs::remove_file(&staged);
        return Err(error)
            .context("Close the installed copy of Relay Desk and save settings again.");
    }
    Ok(())
}

fn register_task(settings: &Settings, image: &Path, private: &Path) -> Result<()> {
    let triggers = if settings.start_on_login {
        format!(
            "<Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{}</UserId></LogonTrigger></Triggers>",
            account_sid()?
        )
    } else {
        String::new()
    };
    let task_xml = format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.3" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
{triggers}
<Principals><Principal id="Relay"><UserId>S-1-5-18</UserId><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
<Settings><MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy><DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries><StopIfGoingOnBatteries>false</StopIfGoingOnBatteries><StartWhenAvailable>true</StartWhenAvailable><ExecutionTimeLimit>PT0S</ExecutionTimeLimit><RestartOnFailure><Interval>PT1M</Interval><Count>8</Count></RestartOnFailure></Settings>
<Actions Context="Relay"><Exec><Command>{}</Command><Arguments>--worker</Arguments></Exec></Actions>
</Task>"#,
        xml(image.to_str().context("Invalid installation path.")?)
    );
    let task = private.join("task.xml");
    let xml_bytes: Vec<_> = std::iter::once(0xfeffu16)
        .chain(task_xml.encode_utf16())
        .flat_map(u16::to_le_bytes)
        .collect();
    fs::write(&task, xml_bytes)?;
    tool(
        "schtasks.exe",
        &[
            "/Create",
            "/TN",
            TASK,
            "/XML",
            task.to_str().context("Invalid scheduled task path.")?,
            "/F",
        ],
    )?;
    Ok(())
}

/// Stops the relay for good after its server was deleted, so it does not block Discord at sign-in.
pub fn remove_task() -> Result<()> {
    let _ = tool("schtasks.exe", &["/End", "/TN", TASK]);
    tool("schtasks.exe", &["/Delete", "/TN", TASK, "/F"])?;
    write_status("Setup required");
    Ok(())
}

pub fn control(start: bool) -> Result<()> {
    tool("schtasks.exe", &[if start { "/Run" } else { "/End" }, "/TN", TASK])?;
    write_status(if start { "Starting" } else { "Stopped" });
    Ok(())
}

/// Copies the driver files unless the installed ones already match, since a loaded driver
/// keeps its file locked.
fn install_windivert(source: &Path, dir: &Path) -> Result<()> {
    for name in WINDIVERT_FILES {
        let bundled = fs::read(source.join(name))
            .with_context(|| format!("{name} must be in the same folder as relay-desk.exe."))?;
        let target = dir.join(name);
        if fs::read(&target).ok().as_deref() != Some(bundled.as_slice()) {
            fs::write(&target, bundled)?;
        }
    }
    Ok(())
}

/// Relay Desk 0.1 routed Discord through ProxiFyre. Restoring the profile it replaced stops
/// ProxiFyre from sending Discord to a port that no longer speaks SOCKS.
fn release_proxifyre() -> Result<()> {
    let backup = install_dir()?.join("private/proxifyre-before.json");
    if !backup.exists() {
        return Ok(());
    }
    // The service may already be stopped; the restored profile applies at its next start.
    let _ = tool("sc.exe", &["stop", "ProxiFyreService"]);
    fs::copy(&backup, program_files()?.join("ProxiFyre/app-config.json")).context("Could not restore the earlier ProxiFyre profile")?;
    fs::remove_file(backup)?;
    Ok(())
}

pub fn worker() -> Result<()> {
    let path = install_dir()?.join("private/settings.json");
    let settings: Settings = serde_json::from_slice(&fs::read(path)?)?;
    settings.validate()?;
    run_engine(&settings)
}

/// Runs the engine in the foreground for diagnostics. Unlike setup, it accepts a relay on this
/// machine, so a local test server works.
pub fn foreground(link: &str, discord: &Path) -> Result<()> {
    let server = Server::parse(link)?;
    run_engine(&Settings {
        server: server.host,
        server_port: server.port,
        password: server.password,
        discord: canonical_discord(discord)?,
        start_on_login: false,
    })
}

fn run_engine(settings: &Settings) -> Result<()> {
    // A panic would otherwise end the worker with the last status still reading "Connected".
    std::panic::set_hook(Box::new(|info| {
        write_status(&format!("Pending · The relay stopped unexpectedly. {info}"));
        std::process::exit(1);
    }));
    #[cfg(target_arch = "x86_64")]
    return engine::run(settings);
    #[cfg(not(target_arch = "x86_64"))]
    {
        let _ = settings;
        bail!(ROUTING_UNAVAILABLE)
    }
}
