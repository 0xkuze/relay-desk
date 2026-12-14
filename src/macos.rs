//! Routes Discord through the relay with what macOS ships: pf steers the packets of one group id
//! into a utun device that the in-process relay serves. Discord runs under that group id.
//!
//! shortcut: with VPN software installed macOS sometimes hides a socket's owner from pf, and that
//! connection goes out directly; upgrade to a signed Network Extension for exact per-app routing.

use crate::config::{Preferences, Settings};
use anyhow::{Context, Result, bail, ensure};
use shadowsocks_service::{
    config::{Config, ConfigType},
    local::Server,
};
use std::{
    ffi::{CString, OsStr},
    fs,
    io::Write,
    os::unix::ffi::OsStrExt,
    path::Path,
    process::{Child, Command, Stdio},
    ptr, thread,
    time::Duration,
};
use tokio::signal::unix::{SignalKind, signal};

// Fixed names make a run after a crash replace the leftovers instead of piling up new ones.
// The main ruleset in /etc/pf.conf evaluates every anchor under com.apple, so no system file changes.
const ANCHOR: &str = "com.apple/relay-desk";
const TUN: &str = "utun244";
// Addresses from the benchmarking range, which no real host uses.
const TUN_ADDRESS: &str = "198.18.52.1";
const TUN_PEER: &str = "198.18.52.2";
const TUN_VPN_PEER: &str = "198.18.52.6";
/// discord.com: its route tells whether a VPN carries Discord's traffic.
const DISCORD_ADDRESS: &str = "162.159.128.233";
/// Only Discord runs under this group id, so pf can tell its packets apart. The id needs no group record.
const ROUTED_GID: u32 = 5244;
/// The app creates this file next to the hand-over file when the user turns routing off.
const STOP_FILE: &str = "relay-desk.stop";
/// Discord took nine seconds to come back after an update.
const RESTART_WAIT_SECS: u32 = 20;

struct DesktopUser<'a> {
    name: &'a str,
    home: &'a str,
}

/// Runs as root: relays Discord's TCP and UDP traffic in-process and blocks every other route for it.
pub fn launch(path: &Path, name: &str, home: &str) -> Result<()> {
    let prefs: Preferences = serde_json::from_slice(&fs::read(path)?)?;
    // The file carries the relay key and is only a hand-over from the app.
    fs::remove_file(path)?;
    let settings = Settings::import(&prefs)?;
    ensure!(!is_discord_running(), "Discord is already open through Relay Desk. Close it and try again.");
    remove_routing(None);
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
    let mut token = None;
    let stop = path.with_file_name(STOP_FILE);
    let result = runtime.block_on(route_discord(&settings, &DesktopUser { name, home }, &stop, &mut token));
    remove_routing(token.as_deref());
    result
}

async fn route_discord(settings: &Settings, user: &DesktopUser<'_>, stop: &Path, token: &mut Option<String>) -> Result<()> {
    let config = Config::load_from_json_str(&settings.tun_json(TUN, TUN_ADDRESS, TUN_PEER), ConfigType::Local)?;
    config.check_integrity()?;
    let relay = Server::new(config)
        .await
        .context("Could not start the relay. Is another Relay Desk session running?")?;
    share_vpn_address()?;
    *token = Some(install_routing(&pf_rules(&settings.server.to_string()))?);
    let mut terminate = signal(SignalKind::terminate())?;
    tokio::select! {
        result = relay.run() => bail!("The relay stopped ({result:?}), so Discord was closed."),
        result = keep_discord_routed(&settings.discord, user, stop) => result,
        _ = terminate.recv() => Ok(()),
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

/// A VPN such as WARP makes its own address the source of Discord's packets, and macOS drops the
/// relay's replies to that address unless the interface they arrive on has it too. So the relay
/// device takes the same address.
fn share_vpn_address() -> Result<()> {
    let route = output("route", &["-n", "get", DISCORD_ADDRESS])?;
    let Some(vpn) = vpn_interface(&route) else {
        return Ok(());
    };
    let addresses = output("ifconfig", &[vpn])?;
    let Some(address) = ipv4_address(&addresses) else {
        return Ok(());
    };
    output("ifconfig", &[TUN, "alias", address, TUN_VPN_PEER, "netmask", "255.255.255.255"])?;
    Ok(())
}

/// The interface of a `route get` report, when it is one of the kinds macOS applies that check to.
fn vpn_interface(route: &str) -> Option<&str> {
    route
        .lines()
        .filter_map(|line| line.trim().strip_prefix("interface: "))
        .find(|interface| interface.starts_with("utun") || interface.starts_with("ipsec"))
}

fn ipv4_address(ifconfig: &str) -> Option<&str> {
    ifconfig.lines().find_map(|line| line.trim().strip_prefix("inet ")?.split(' ').next())
}

/// Discord's public IPv4 goes into the relay device; LAN and the relay server stay direct. Its IPv6
/// is refused so it falls back to IPv4. The state pins a connection to the device from its first
/// packet; if the relay dies the device disappears and the packets are dropped, never sent direct.
fn pf_rules(server: &str) -> String {
    format!(
        "table <relay_desk_direct> const {{ 0.0.0.0/8, 10.0.0.0/8, 100.64.0.0/10, 127.0.0.0/8, 169.254.0.0/16, \
         172.16.0.0/12, 192.168.0.0/16, 198.18.0.0/15, 224.0.0.0/3, {server} }}\n\
         pass out quick route-to ({TUN} {TUN_PEER}) inet proto {{ tcp, udp }} from any to ! <relay_desk_direct> group {ROUTED_GID} keep state\n\
         block return out quick inet6 proto {{ tcp, udp }} from any to ! ::1 group {ROUTED_GID}\n"
    )
}

/// Loads the rules and turns pf on; returns the token that releases this app's hold on pf.
fn install_routing(rules: &str) -> Result<String> {
    if let Some(main_rules) = main_rules_with_apple_anchor(&output("pfctl", &["-sr"])?) {
        // -R replaces only the filter rules, the part `pfctl -sr` printed.
        load_rules(&["-R", "-f", "-"], &main_rules)?;
    }
    load_rules(&["-a", ANCHOR, "-f", "-"], rules)?;
    let enabled = Command::new("pfctl").arg("-E").output()?;
    pf_token(&String::from_utf8_lossy(&enabled.stderr)).context("Could not turn the firewall on.")
}

/// The main ruleset reaches Relay Desk's anchor through the stock `anchor "com.apple/*"` line.
/// Other software can reload the main ruleset without it; this returns the ruleset with the line
/// back, or `None` when it is already there. The line goes first among the filter rules, as in
/// the stock ruleset, because another app's `quick` rules would otherwise take Discord's traffic.
// shortcut: restored once per session, re-check while routed if software keeps removing the line.
fn main_rules_with_apple_anchor(main_rules: &str) -> Option<String> {
    const APPLE_ANCHOR: &str = r#"anchor "com.apple/*""#;
    let mut rules: Vec<&str> = main_rules.lines().collect();
    if rules.iter().any(|rule| rule.starts_with(APPLE_ANCHOR)) {
        return None;
    }
    let is_scrub = |rule: &&str| rule.starts_with("scrub") || rule.starts_with("no scrub");
    let first_filter_rule = rules.iter().position(|rule| !is_scrub(rule)).unwrap_or(rules.len());
    let apple_anchor = format!("{APPLE_ANCHOR} all");
    rules.insert(first_filter_rule, &apple_anchor);
    Some(rules.join("\n") + "\n")
}

fn load_rules(pfctl_args: &[&str], rules: &str) -> Result<()> {
    let mut pfctl = Command::new("pfctl").args(pfctl_args).stdin(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    pfctl.stdin.take().context("Could not configure the firewall.")?.write_all(rules.as_bytes())?;
    let loaded = pfctl.wait_with_output()?;
    ensure!(loaded.status.success(), "Could not configure the firewall: {}", String::from_utf8_lossy(&loaded.stderr).trim());
    Ok(())
}

/// `pfctl -E` reports the reference it took on pf as `Token : <number>`.
fn pf_token(enabled: &str) -> Option<String> {
    enabled.lines().find_map(|line| line.strip_prefix("Token : ")).map(str::to_owned)
}

/// Best effort: each piece may already be gone. Discord is killed first so it never runs unprotected.
fn remove_routing(token: Option<&str>) {
    let _ = Command::new("pkill").args(["-KILL", "-G", &ROUTED_GID.to_string()]).output();
    for _ in 0..50 {
        if !is_discord_running() {
            break;
        }
        thread::sleep(Duration::from_millis(100));
    }
    let _ = Command::new("pfctl").args(["-a", ANCHOR, "-F", "all"]).output();
    if let Some(token) = token {
        let _ = Command::new("pfctl").args(["-X", token]).output();
    }
}

/// Returns when the user closes Discord. After an update Discord restarts itself through macOS,
/// outside the routed group, so that copy is closed and Discord opens under the relay again.
async fn keep_discord_routed(discord: &Path, user: &DesktopUser<'_>, stop: &Path) -> Result<()> {
    loop {
        wait_for_discord(spawn_discord(discord, user)?).await?;
        if !closed_unrouted_restart(discord, user, stop).await {
            return Ok(());
        }
    }
}

/// True when Discord came back by itself and was closed again; false when it stayed closed.
async fn closed_unrouted_restart(discord: &Path, user: &DesktopUser<'_>, stop: &Path) -> bool {
    // Discord runs from /Applications or from its own versioned copy, under the same process name.
    let Some(name) = discord.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let unrouted_copies = ["-U", user.name, "-x", name];
    for _ in 0..RESTART_WAIT_SECS {
        if stop.exists() {
            return false;
        }
        if finds_process(&unrouted_copies) {
            let _ = Command::new("pkill").args(unrouted_copies).output();
            for _ in 0..10 {
                if !finds_process(&unrouted_copies) {
                    break;
                }
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
            return true;
        }
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
    false
}

fn spawn_discord(discord: &Path, user: &DesktopUser) -> Result<Child> {
    let uid = output("id", &["-u", user.name])?;
    ensure!(uid != "0", "Run Discord as the desktop user.");
    // A fresh copy of this program switches ids and becomes Discord; see `exec_as_user`.
    // The administrator prompt can start this helper outside the user's login session, where
    // Discord gets no microphone, keychain or clipboard; `launchctl asuser` puts it back inside.
    Command::new("launchctl")
        .args(["asuser", &uid])
        .arg(std::env::current_exe()?)
        .arg("--macos-exec")
        .arg(discord)
        .args([user.name, &uid])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_clear()
        .env("PATH", "/usr/bin:/bin:/usr/sbin:/sbin")
        .env("HOME", user.home)
        .env("USER", user.name)
        .env("LOGNAME", user.name)
        .spawn()
        .context("Could not start Discord.")
}

unsafe extern "C" {
    // Private but stable since macOS 10.14; browsers and terminals use it for the same purpose.
    fn responsibility_spawnattrs_setdisclaim(attrs: *mut libc::posix_spawnattr_t, disclaim: libc::c_int) -> libc::c_int;
    fn posix_spawn_file_actions_addinherit_np(actions: *mut libc::posix_spawn_file_actions_t, fd: libc::c_int) -> libc::c_int;
}

/// Replaces this root process with Discord running as the user under the routed group id. Discord
/// becomes its own "responsible process", so macOS asks for the microphone and screen recording
/// in Discord's name and reuses the permissions it already has.
pub fn exec_as_user(program: &OsStr, name: &str, uid: &str) -> Result<()> {
    let (name, uid) = (CString::new(name)?, uid.parse()?);
    // SAFETY: `name` is a valid C string; the calls only change this process's ids.
    let switched = unsafe {
        libc::initgroups(name.as_ptr(), ROUTED_GID as libc::c_int) == 0 && libc::setgid(ROUTED_GID) == 0 && libc::setuid(uid) == 0
    };
    ensure!(switched, "Could not switch to the desktop user: {}", std::io::Error::last_os_error());
    let path = CString::new(program.as_bytes())?;
    let argv = [path.as_ptr().cast_mut(), ptr::null_mut()];
    unsafe extern "C" {
        static environ: *const *mut libc::c_char;
    }
    // SAFETY: every pointer outlives the call, and posix_spawn with SETEXEC only returns on failure.
    let error = unsafe {
        let mut attrs = std::mem::zeroed();
        libc::posix_spawnattr_init(&mut attrs);
        // Discord must not inherit the relay device this process got from the root helper.
        let flags = libc::POSIX_SPAWN_SETEXEC | libc::POSIX_SPAWN_CLOEXEC_DEFAULT;
        libc::posix_spawnattr_setflags(&mut attrs, flags as libc::c_short);
        responsibility_spawnattrs_setdisclaim(&mut attrs, 1);
        let mut standard_streams = std::mem::zeroed();
        libc::posix_spawn_file_actions_init(&mut standard_streams);
        for stream in 0..=2 {
            posix_spawn_file_actions_addinherit_np(&mut standard_streams, stream);
        }
        libc::posix_spawn(ptr::null_mut(), path.as_ptr(), &standard_streams, &attrs, argv.as_ptr(), environ)
    };
    bail!("Could not start Discord: {}", std::io::Error::from_raw_os_error(error))
}

async fn wait_for_discord(mut discord: Child) -> Result<()> {
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        // Discord's helpers can outlive its main process.
        if let Some(status) = discord.try_wait()?
            && !is_discord_running()
        {
            ensure!(status.success(), "Discord closed unexpectedly ({status}).");
            return Ok(());
        }
    }
}

fn is_discord_running() -> bool {
    finds_process(&["-G", &ROUTED_GID.to_string()])
}

fn finds_process(pgrep_args: &[&str]) -> bool {
    Command::new("pgrep").args(pgrep_args).output().is_ok_and(|found| found.status.success())
}

fn output(program: &str, args: &[&str]) -> Result<String> {
    let output = Command::new(program).args(args).output()?;
    ensure!(
        output.status.success(),
        "{program} failed: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pf_rules_relay_discord_and_block_its_other_routes() {
        let rules = pf_rules("203.0.113.7");
        let expected = [
            "192.168.0.0/16, 198.18.0.0/15, 224.0.0.0/3, 203.0.113.7 }",
            "pass out quick route-to (utun244 198.18.52.2) inet proto { tcp, udp } from any to ! <relay_desk_direct> group 5244 keep state",
            "block return out quick inet6 proto { tcp, udp } from any to ! ::1 group 5244",
        ];
        for rule in expected {
            assert!(rules.contains(rule), "missing: {rule}");
        }
    }

    #[test]
    fn the_relay_engine_accepts_the_device_config() {
        let settings = Settings {
            server: "203.0.113.7".parse().unwrap(),
            server_port: 24567,
            password: "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA=".into(),
            discord: "/Applications/Discord.app/Contents/MacOS/Discord".into(),
            start_on_login: false,
        };
        let json = settings.tun_json(TUN, TUN_ADDRESS, TUN_PEER);
        let config = Config::load_from_json_str(&json, ConfigType::Local).unwrap();
        config.check_integrity().unwrap();
        assert!(json.contains(r#""tun_interface_name":"utun244""#));
        assert!(json.contains(r#""tun_interface_address":"198.18.52.1/30""#));
        assert!(json.contains(r#""tun_interface_destination":"198.18.52.2/32""#));
    }

    #[test]
    fn the_apple_anchor_is_restored_only_when_the_main_ruleset_lost_it() {
        let stock = "scrub-anchor \"com.apple/*\" all fragment reassemble\nanchor \"com.apple/*\" all";
        assert_eq!(main_rules_with_apple_anchor(stock), None);

        // What a Mac with ExpressVPN reported: only the scrub line could pass for the anchor.
        let replaced = "scrub-anchor \"com.apple/*\" all fragment reassemble\nanchor \"com.express.vpn/*\" all";
        assert_eq!(
            main_rules_with_apple_anchor(replaced).as_deref(),
            Some("scrub-anchor \"com.apple/*\" all fragment reassemble\nanchor \"com.apple/*\" all\nanchor \"com.express.vpn/*\" all\n")
        );
        assert_eq!(main_rules_with_apple_anchor("").as_deref(), Some("anchor \"com.apple/*\" all\n"));
        assert_eq!(
            main_rules_with_apple_anchor("no scrub in all").as_deref(),
            Some("no scrub in all\nanchor \"com.apple/*\" all\n")
        );
    }

    #[test]
    fn pf_token_comes_from_the_enable_report() {
        let report = "No ALTQ support in kernel\npf enabled\nToken : 1234567890\n";
        assert_eq!(pf_token(report).as_deref(), Some("1234567890"));
        assert_eq!(pf_token("pfctl: Permission denied\n"), None);
    }

    #[test]
    fn only_tunnel_interfaces_count_as_a_vpn() {
        assert_eq!(vpn_interface("   route to: 162.159.128.233\n  interface: utun5\n      flags: <UP>\n"), Some("utun5"));
        assert_eq!(vpn_interface("  interface: ipsec0\n"), Some("ipsec0"));
        assert_eq!(vpn_interface("    gateway: 192.168.3.1\n  interface: en0\n"), None);
        assert_eq!(vpn_interface("destination: utun5\n"), None);
    }

    #[test]
    fn ipv4_address_is_the_first_one_the_interface_lists() {
        let warp = "utun5: flags=8051<UP,POINTOPOINT,RUNNING,MULTICAST> mtu 1280\n\tinet6 fe80::1%utun5 prefixlen 64\n\tinet 172.16.0.2 --> 172.16.0.2 netmask 0xffffffff\n";
        assert_eq!(ipv4_address(warp), Some("172.16.0.2"));
        assert_eq!(ipv4_address("utun3: flags=8051<UP> mtu 1380\n\tinet6 fe80::2%utun3 prefixlen 64\n"), None);
    }
}
