use crate::config::{Preferences, Settings};
use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::Duration,
};

struct Session {
    name: String,
    admin: PathBuf,
    files: PathBuf,
    children: Vec<Child>,
    created: bool,
    created_admin: bool,
}

impl Drop for Session {
    fn drop(&mut self) {
        for child in self.children.iter_mut().rev() {
            let _ = child.kill();
            let _ = child.wait();
        }
        if self.created {
            let _ = Command::new("ip")
                .args(["netns", "del", &self.name])
                .status();
        }
        if self.created_admin {
            let _ = fs::remove_file(self.admin.join("resolv.conf"));
            let _ = fs::remove_dir(&self.admin);
        }
        let _ = fs::remove_file(self.files.join("sing.json"));
        let _ = fs::remove_dir(&self.files);
    }
}

fn command_ok(command: &mut Command) -> Result<()> {
    let result = command.output()?;
    ensure!(
        result.status.success(),
        "{} failed: {}",
        command.get_program().to_string_lossy(),
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(())
}

fn namespace(name: &str, program: &str) -> Command {
    let mut command = Command::new("ip");
    command.args(["netns", "exec", name, program]);
    command
}

pub fn request_launch(path: &Path) -> Result<()> {
    let mut command = Command::new("pkexec");
    command
        .arg(env::current_exe()?)
        .arg("--linux-launch")
        .arg(path);
    for name in [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY",
    ] {
        if let Ok(value) = env::var(name) {
            command.arg(format!("{name}={value}"));
        }
    }
    command
        .spawn()
        .context("Creating an isolated Discord session requires pkexec.")?;
    Ok(())
}

pub fn launch(path: &Path, desktop_env: &[std::ffi::OsString]) -> Result<()> {
    let uid = env::var("PKEXEC_UID")
        .or_else(|_| env::var("SUDO_UID"))
        .context("Run the Linux session with pkexec or sudo from your desktop account.")?;
    ensure!(
        uid.parse::<u32>()? != 0,
        "Run Discord as the desktop user."
    );
    let account = Command::new("getent").args(["passwd", &uid]).output()?;
    ensure!(
        account.status.success(),
        "Could not find the desktop user."
    );
    let account = String::from_utf8(account.stdout)?;
    let account: Vec<_> = account.trim().split(':').collect();
    ensure!(account.len() >= 7, "The system returned an incomplete user record.");
    let user = account[0];
    let home = account[5];
    let prefs: Preferences = serde_json::from_slice(&fs::read(path)?)?;
    let settings = Settings::import(&prefs)?;
    ensure!(
        Path::new("/dev/net/tun").exists(),
        "Could not find /dev/net/tun."
    );
    let name = format!("relay-desk-{}", std::process::id());
    let files = Path::new("/run").join(&name);
    let admin = Path::new("/etc/netns").join(&name);
    fs::create_dir(&files)?;
    fs::set_permissions(&files, fs::Permissions::from_mode(0o700))?;
    let mut s = Session {
        name,
        admin,
        files,
        children: Vec::new(),
        created: false,
        created_admin: false,
    };
    let settings_file = s.files.join("sing.json");
    fs::write(&settings_file, settings.linux_json())?;
    command_ok(
        Command::new("sing-box")
            .args(["check", "-c"])
            .arg(&settings_file),
    )?;
    command_ok(Command::new("ip").args(["netns", "add", &s.name]))?;
    s.created = true;
    fs::create_dir_all("/etc/netns")?;
    fs::create_dir(&s.admin)?;
    s.created_admin = true;
    fs::write(
        s.admin.join("resolv.conf"),
        "nameserver 198.18.74.2\noptions timeout:2 attempts:2\n",
    )?;
    command_ok(Command::new("ip").args(["-n", &s.name, "link", "set", "lo", "up"]))?;
    s.children.push(
        Command::new("slirp4netns")
            .args([
                "--configure",
                "--disable-host-loopback",
                "--mtu=1400",
                "--netns-type=path",
                &format!("/run/netns/{}", s.name),
                "tap0",
            ])
            .spawn()?,
    );
    let mut ready = false;
    for _ in 0..35 {
        if s.children[0].try_wait()?.is_some() {
            bail!("slirp4netns stopped.");
        }
        let route = Command::new("ip")
            .args(["-n", &s.name, "route", "show", "default"])
            .output()?;
        if String::from_utf8_lossy(&route.stdout).contains("dev tap0") {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    ensure!(ready, "The isolated network route did not become ready.");
    let mut nft = namespace(&s.name, "nft")
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .spawn()?;
    write!(
        nft.stdin
            .take()
            .context("Could not configure nftables.")?,
        "table inet relay_desk {{ chain output {{ type filter hook output priority 0; policy drop;\n+         oifname \"lo\" accept\n oifname \"relaytun0\" accept\n+         oifname \"tap0\" meta skuid 0 ip daddr {} tcp dport {} accept\n+         oifname \"tap0\" meta skuid 0 ip daddr {} udp dport {} accept\n }} }}\n",
        settings.server,
        settings.server_port,
        settings.server,
        settings.server_port
    )?;
    ensure!(
        nft.wait()?.success(),
        "Could not block direct outbound traffic from the network namespace."
    );
    s.children.push(
        namespace(&s.name, "sing-box")
            .args(["run", "-c"])
            .arg(settings_file)
            .spawn()?,
    );
    let mut ready = false;
    for _ in 0..35 {
        if s.children[1].try_wait()?.is_some() {
            bail!("sing-box stopped.");
        }
        if Command::new("ip")
            .args(["-n", &s.name, "link", "show", "relaytun0"])
            .output()?
            .status
            .success()
        {
            ready = true;
            break;
        }
        thread::sleep(Duration::from_millis(200));
    }
    ensure!(ready, "The relay did not become ready.");
    let mut app = namespace(&s.name, "runuser");
    app.args(["-u", user, "--", "env"])
        .arg(format!("HOME={home}"))
        .arg(format!("USER={user}"));
    let allowed = [
        "DISPLAY",
        "WAYLAND_DISPLAY",
        "XDG_RUNTIME_DIR",
        "DBUS_SESSION_BUS_ADDRESS",
        "XAUTHORITY",
    ];
    for assignment in desktop_env {
        if assignment
            .to_str()
            .and_then(|s| s.split_once('='))
            .is_some_and(|(key, _)| allowed.contains(&key))
        {
            app.arg(assignment);
        }
    }
    s.children.push(app.arg(settings.discord).spawn()?);
    loop {
        if s.children[2].try_wait()?.is_some() {
            return Ok(());
        }
        if s.children[0].try_wait()?.is_some() || s.children[1].try_wait()?.is_some() {
            bail!("The relay stopped. The network namespace still blocks direct outbound traffic.");
        }
        thread::sleep(Duration::from_millis(750));
    }
}
