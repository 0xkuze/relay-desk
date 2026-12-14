use crate::config::{Preferences, Settings};
use anyhow::{Context, Result, bail, ensure};
use shadowsocks_service::{
    config::{Config, ConfigType},
    local::Server,
};
use std::{
    env,
    ffi::OsString,
    fs,
    io::Write,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};
use tokio::signal::unix::{SignalKind, signal};

// Fixed names make a run after a crash replace the leftovers instead of piling up new ones.
const CGROUP: &str = "/sys/fs/cgroup/relay-desk";
const NFT_TABLE: &str = "relay_desk";
// Any mark and routing table id work, as long as other software on the system does not use them.
const MARK: &str = "0x5244";
const ROUTE_TABLE: &str = "5244";
const REDIR_PORT: u16 = 19052;
const DESKTOP_VARS: [&str; 5] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_RUNTIME_DIR",
    "DBUS_SESSION_BUS_ADDRESS",
    "XAUTHORITY",
];

struct DesktopUser {
    name: String,
    uid: String,
    gid: String,
    home: String,
}

/// Starts the root launcher; its stderr carries the reason when it fails.
pub fn request_launch(path: &Path) -> Result<Child> {
    let mut command = Command::new("pkexec");
    command
        .arg(env::current_exe()?)
        .arg("--linux-launch")
        .arg(path);
    for name in DESKTOP_VARS {
        if let Ok(value) = env::var(name) {
            command.arg(format!("{name}={value}"));
        }
    }
    command
        .stderr(Stdio::piped())
        .spawn()
        .context("Opening Discord through the relay requires pkexec.")
}

/// Runs as root: relays Discord's TCP and UDP traffic in-process and blocks every other route for it.
pub fn launch(path: &Path, desktop_env: &[OsString]) -> Result<()> {
    let user = desktop_user()?;
    let prefs: Preferences = serde_json::from_slice(&fs::read(path)?)?;
    let settings = Settings::import(&prefs)?;
    ensure!(
        !Path::new(CGROUP).exists() || !is_discord_running()?,
        "Discord is already open through Relay Desk. Close it and try again."
    );
    // A second Discord hands off to the running one and exits, which would leave that one unrouted.
    ensure!(
        !is_running_outside_relay(&settings.discord),
        "Quit Discord first, then open it from Relay Desk."
    );
    remove_routing();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let result = runtime.block_on(route_discord(&settings, &user, desktop_env));
    remove_routing();
    result
}

async fn route_discord(
    settings: &Settings,
    user: &DesktopUser,
    desktop_env: &[OsString],
) -> Result<()> {
    let config = Config::load_from_json_str(&settings.redir_json(REDIR_PORT), ConfigType::Local)?;
    config.check_integrity()?;
    let relay = Server::new(config)
        .await
        .context("Could not start the relay. Is another Relay Desk session running?")?;
    fs::create_dir_all(CGROUP).context("Relay Desk requires cgroup v2.")?;
    install_routing(REDIR_PORT)?;
    let discord = spawn_discord(&settings.discord, user, desktop_env)?;
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = relay.run() => bail!("The relay stopped ({result:?}), so Discord was closed."),
        result = wait_for_discord(discord) => result,
        _ = terminate.recv() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

fn desktop_user() -> Result<DesktopUser> {
    let uid = env::var("PKEXEC_UID")
        .or_else(|_| env::var("SUDO_UID"))
        .context("Run the Linux session with pkexec or sudo from your desktop account.")?;
    ensure!(uid.parse::<u32>()? != 0, "Run Discord as the desktop user.");
    let account = Command::new("getent").args(["passwd", &uid]).output()?;
    ensure!(account.status.success(), "Could not find the desktop user.");
    let account = String::from_utf8(account.stdout)?;
    let fields: Vec<_> = account.trim().split(':').collect();
    ensure!(
        fields.len() >= 7,
        "The system returned an incomplete user record."
    );
    Ok(DesktopUser {
        name: fields[0].to_owned(),
        uid,
        gid: fields[3].to_owned(),
        home: fields[5].to_owned(),
    })
}

/// Marks every connection the Discord cgroup opens off the machine; the connection mark also covers
/// packets the kernel sends for it without a socket (TIME_WAIT ACKs, resets). The fwmark rule loops
/// marked IPv4 back into the relay listener. The guard drops marked packets that would still leave
/// directly (IPv6, or IPv4 if another tool removes the fwmark rule); it sits in postrouting because
/// only there `oifname` shows the rerouted device.
fn nft_script(relay_port: u16) -> String {
    format!(
        r#"table inet {NFT_TABLE} {{
  chain steer {{
    type route hook output priority mangle; policy accept;
    socket cgroupv2 level 1 "relay-desk" oifname != "lo" ct mark set {MARK}
    ct direction original ct mark {MARK} meta mark set {MARK}
  }}
  chain guard {{
    type filter hook postrouting priority filter; policy accept;
    meta mark {MARK} oifname != "lo" drop
  }}
  chain divert {{
    type filter hook prerouting priority mangle; policy accept;
    meta mark {MARK} meta l4proto {{ tcp, udp }} tproxy ip to 127.0.0.1:{relay_port}
  }}
}}
"#
    )
}

fn install_routing(relay_port: u16) -> Result<()> {
    let local_route = [
        "route",
        "replace",
        "local",
        "0.0.0.0/0",
        "dev",
        "lo",
        "table",
        ROUTE_TABLE,
    ];
    run(Command::new("ip").args(local_route))?;
    run(Command::new("ip").args(["rule", "add", "fwmark", MARK, "lookup", ROUTE_TABLE]))?;
    let mut nft = Command::new("nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("Relay Desk requires nftables.")?;
    nft.stdin
        .take()
        .context("Could not configure nftables.")?
        .write_all(nft_script(relay_port).as_bytes())?;
    let output = nft.wait_with_output()?;
    ensure!(
        output.status.success(),
        "Could not configure nftables: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

/// Best effort: each piece may already be gone. Discord is killed first so it never runs unprotected.
fn remove_routing() {
    if Path::new(CGROUP).exists() {
        let _ = fs::write(Path::new(CGROUP).join("cgroup.kill"), "1");
        for _ in 0..50 {
            if !is_discord_running().unwrap_or(false) {
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let _ = fs::remove_dir(CGROUP);
    }
    let _ = Command::new("nft")
        .args(["delete", "table", "inet", NFT_TABLE])
        .output();
    let rule = ["rule", "del", "fwmark", MARK, "lookup", ROUTE_TABLE];
    while Command::new("ip")
        .args(rule)
        .output()
        .is_ok_and(|out| out.status.success())
    {}
    let _ = Command::new("ip")
        .args(["route", "flush", "table", ROUTE_TABLE])
        .output();
}

fn spawn_discord(discord: &Path, user: &DesktopUser, desktop_env: &[OsString]) -> Result<Child> {
    let mut cgroup = fs::OpenOptions::new()
        .write(true)
        .open(Path::new(CGROUP).join("cgroup.procs"))?;
    // setpriv switches user without PAM, so no session manager moves Discord out of the cgroup.
    let mut command = Command::new("setpriv");
    command
        .args([
            "--reuid",
            &user.uid,
            "--regid",
            &user.gid,
            "--init-groups",
            "--",
        ])
        .arg(discord)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/local/bin:/usr/bin:/bin")
        .env("HOME", &user.home)
        .env("USER", &user.name)
        .env("LOGNAME", &user.name);
    for (key, value) in desktop_env
        .iter()
        .filter_map(|assignment| assignment.to_str()?.split_once('='))
    {
        if DESKTOP_VARS.contains(&key) {
            command.env(key, value);
        }
    }
    // Joining between fork and exec keeps Discord and every helper it starts inside the cgroup.
    // SAFETY: the closure only calls write(2) on an already open file.
    unsafe {
        command.pre_exec(move || cgroup.write_all(b"0"));
    }
    command.spawn().context("Could not start Discord.")
}

async fn wait_for_discord(mut launcher: Child) -> Result<()> {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        // Reaps the launcher; Discord may keep running in processes it forked.
        launcher.try_wait()?;
        if !is_discord_running()? {
            return Ok(());
        }
    }
}

fn is_running_outside_relay(discord: &Path) -> bool {
    fs::read_dir("/proc")
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| fs::read_link(entry.path().join("exe")).is_ok_and(|exe| exe == discord))
}

fn is_discord_running() -> Result<bool> {
    let events = fs::read_to_string(Path::new(CGROUP).join("cgroup.events"))?;
    Ok(events.lines().any(|line| line == "populated 1"))
}

fn run(command: &mut Command) -> Result<()> {
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "{} failed: {}",
        command.get_program().to_string_lossy(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nft_script_relays_discord_and_blocks_its_other_routes() {
        let script = nft_script(19052);
        let rules = [
            r#"socket cgroupv2 level 1 "relay-desk" oifname != "lo" ct mark set 0x5244"#,
            "ct direction original ct mark 0x5244 meta mark set 0x5244",
            r#"hook postrouting priority filter; policy accept;
    meta mark 0x5244 oifname != "lo" drop"#,
            "meta mark 0x5244 meta l4proto { tcp, udp } tproxy ip to 127.0.0.1:19052",
        ];
        for rule in rules {
            assert!(script.contains(rule), "missing: {rule}");
        }
        assert!(!script.contains('+'));
    }
}
