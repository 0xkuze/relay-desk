use std::{
    fs,
    net::Ipv4Addr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

const METHOD: &str = "2022-blake3-aes-256-gcm";

/// Server address and key, as carried by a SIP002 `ss://` link.
#[derive(Debug, PartialEq)]
pub struct Server {
    pub host: Ipv4Addr,
    pub port: u16,
    pub password: String,
}

impl Server {
    pub fn link(&self) -> String {
        let password: String = self
            .password
            .chars()
            .map(|ch| match ch {
                '+' => "%2B".to_owned(),
                '/' => "%2F".to_owned(),
                '=' => "%3D".to_owned(),
                other => other.to_string(),
            })
            .collect();
        format!("ss://{METHOD}:{password}@{}:{}#Relay%20Desk", self.host, self.port)
    }

    pub fn parse(link: &str) -> Result<Self> {
        let invalid = "Paste the full ss:// link of your relay.";
        let rest = link.trim().strip_prefix("ss://").context(invalid)?;
        let rest = rest.split('#').next().unwrap_or_default();
        let (user, address) = rest.rsplit_once('@').context(invalid)?;
        let (method, password) = user.split_once(':').context(invalid)?;
        ensure!(method == METHOD, "The link must use {METHOD}.");
        let password = password
            .replace("%2B", "+")
            .replace("%2F", "/")
            .replace("%3D", "=");
        let (host, port) = address.trim_end_matches('/').rsplit_once(':').context(invalid)?;
        let server = Self {
            host: host.parse().context("The link must contain an IPv4 address.")?,
            port: port.parse().context(invalid)?,
            password,
        };
        ensure!(
            STANDARD
                .decode(server.password.as_bytes())
                .is_ok_and(|key| key.len() == 32),
            "The link requires a Base64-encoded 32-byte key."
        );
        Ok(server)
    }
}

// Pinned to the commit of the current server/install.sh, so the pasted command works before a merge and
// always runs the reviewed script. Update the commit whenever the script changes.
const INSTALL_URL: &str =
    "https://raw.githubusercontent.com/0xkuze/relay-desk/e4392005951c9d7c360241fb0d2d24d92da322e5/server/install.sh";

/// The shell command that installs the relay on any VPS; the key is Base64, so it needs no quoting.
pub fn install_command(port: u16, key: &str) -> String {
    format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- {port} {key}")
}

/// Link of a relay installed with `install_command`; parsing it applies the same checks as a pasted link.
pub fn vps_link(ip: &str, port: u16, key: &str) -> Result<String> {
    let host = ip.trim().parse().context("Enter the IPv4 address of your VPS, like 203.0.113.7.")?;
    Ok(Server::parse(&Server { host, port, password: key.to_owned() }.link())?.link())
}

pub fn random_key() -> Result<[u8; 32]> {
    let mut key = [0u8; 32];
    getrandom::fill(&mut key).context("Could not generate a random key.")?;
    Ok(key)
}

pub fn new_password() -> Result<String> {
    Ok(STANDARD.encode(random_key()?))
}

#[derive(Default, Serialize, Deserialize)]
pub struct Preferences {
    pub link: String,
    pub discord: PathBuf,
    pub start_on_login: bool,
}

#[derive(Serialize, Deserialize)]
pub struct Settings {
    pub server: Ipv4Addr,
    pub server_port: u16,
    pub password: String,
    pub discord: PathBuf,
    pub start_on_login: bool,
}

pub fn app_dir() -> Result<PathBuf> {
    let dirs = ProjectDirs::from("org", "Relay Desk", "Relay Desk")
        .context("Could not find the user's configuration directory.")?;
    Ok(dirs.config_dir().to_owned())
}

pub fn read_preferences() -> Preferences {
    app_dir()
        .ok()
        .and_then(|dir| fs::read(dir.join("preferences.json")).ok())
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

pub fn save_preferences(prefs: &Preferences) -> Result<PathBuf> {
    let dir = app_dir()?;
    fs::create_dir_all(&dir)?;
    let path = dir.join("preferences.json");
    // The link carries the relay key, so keep the file private to the user.
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    std::io::Write::write_all(&mut options.open(&path)?, &serde_json::to_vec_pretty(prefs)?)?;
    Ok(path)
}

pub fn canonical_discord(path: &Path) -> Result<PathBuf> {
    let full = fs::canonicalize(path).context("Could not find the Discord executable.")?;
    let name = full
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let accepted = [
        "discord",
        "discord.exe",
        "discordcanary.exe",
        "discordptb.exe",
        "discord-phoenix",
        "discord-phoenix.exe",
        "discord-desktop",
        "discord-desktop.exe",
    ];
    ensure!(
        full.is_file()
            && (accepted.contains(&name.as_str())
                || (!cfg!(windows)
                    && name.starts_with("discord-desktop")
                    && name.ends_with(".appimage"))),
        "Select the actual Discord or Phoenix executable."
    );
    #[cfg(windows)]
    {
        let text = full.to_str().context("Invalid Discord path.")?;
        let ordinary = text.strip_prefix(r"\\?\").unwrap_or(text);
        ensure!(
            ordinary.as_bytes().get(1) == Some(&b':'),
            "Discord must be installed on a local drive."
        );
        return Ok(PathBuf::from(ordinary));
    }
    #[cfg(not(windows))]
    Ok(full)
}

impl Settings {
    pub fn import(prefs: &Preferences) -> Result<Self> {
        let server = Server::parse(&prefs.link)?;
        let settings = Self {
            server: server.host,
            server_port: server.port,
            password: server.password,
            discord: canonical_discord(&prefs.discord)?,
            start_on_login: prefs.start_on_login,
        };
        settings.validate()?;
        Ok(settings)
    }

    pub fn validate(&self) -> Result<()> {
        let a = self.server.octets();
        ensure!(
            a[0] != 0
                && a[0] < 224
                && !self.server.is_private()
                && !self.server.is_loopback()
                && !self.server.is_link_local()
                && !self.server.is_documentation()
                && !(a[0] == 100 && (64..=127).contains(&a[1])),
            "Enter the public IPv4 address of the VPS."
        );
        ensure!(
            self.server_port >= 1024,
            "Use ports between 1024 and 65535."
        );
        ensure!(
            STANDARD
                .decode(self.password.as_bytes())
                .map(|key| key.len() == 32)
                .unwrap_or(false),
            "The profile requires a Base64-encoded 32-byte key."
        );
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn tun_json(&self, name: &str, address: &str, peer: &str) -> String {
        serde_json::json!({
            "server": self.server, "server_port": self.server_port, "password": self.password,
            "method": METHOD, "mode": "tcp_and_udp", "no_delay": true,
            "locals": [{"protocol":"tun","mode":"tcp_and_udp","tun_interface_name":name,
                "tun_interface_address":format!("{address}/30"),"tun_interface_destination":format!("{peer}/32")}]
        }).to_string()
    }

    #[cfg(target_os = "linux")]
    pub fn redir_json(&self, local_port: u16) -> String {
        serde_json::json!({
            "server": self.server, "server_port": self.server_port, "password": self.password,
            "method": METHOD, "mode": "tcp_and_udp", "no_delay": true,
            "locals": [{"protocol":"redir","local_address":"127.0.0.1","local_port":local_port,
                "mode":"tcp_and_udp","tcp_redir":"tproxy","udp_redir":"tproxy"}]
        }).to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_round_trips_a_key_with_url_reserved_characters() {
        let server = Server {
            host: Ipv4Addr::new(203, 0, 113, 7),
            port: 18388,
            password: STANDARD.encode([0xfbu8; 32]),
        };
        let link = server.link();
        assert!(!link[5..].contains('+') && !link[5..].contains('/'));
        assert_eq!(Server::parse(&link).unwrap(), server);
    }

    #[test]
    fn link_rejects_other_ciphers_and_short_keys() {
        let short = "ss://2022-blake3-aes-256-gcm:c2hvcnQ%3D@203.0.113.7:18388";
        assert!(Server::parse(short).is_err());
        let valid = Server {
            host: Ipv4Addr::new(203, 0, 113, 7),
            port: 18388,
            password: STANDARD.encode([7u8; 32]),
        }
        .link();
        assert!(Server::parse(&valid.replace(METHOD, "aes-128-gcm")).is_err());
    }

    #[test]
    fn install_command_passes_port_and_key_to_the_installer() {
        assert_eq!(
            install_command(24567, "a2V5+/=="),
            format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- 24567 a2V5+/==")
        );
    }

    #[test]
    fn vps_link_round_trips_and_rejects_host_names_and_bad_keys() {
        let key = new_password().unwrap();
        let link = vps_link(" 203.0.113.7 ", 24567, &key).unwrap();
        let expected = Server { host: Ipv4Addr::new(203, 0, 113, 7), port: 24567, password: key.clone() };
        assert_eq!(Server::parse(&link).unwrap(), expected);
        assert!(vps_link("vps.example.com", 24567, &key).is_err());
        assert!(vps_link("203.0.113.7", 24567, "short").is_err());
    }

    #[test]
    fn validate_accepts_only_public_relays_with_a_32_byte_key() {
        let settings = |server: [u8; 4], server_port: u16, password: String| Settings {
            server: server.into(),
            server_port,
            password,
            discord: PathBuf::new(),
            start_on_login: false,
        };
        let key = new_password().unwrap();
        assert!(settings([159, 203, 10, 20], 24567, key.clone()).validate().is_ok());
        for blocked in [[0, 1, 2, 3], [10, 0, 0, 1], [127, 0, 0, 1], [169, 254, 169, 254], [100, 64, 0, 1], [224, 0, 0, 1], [203, 0, 113, 7]] {
            assert!(settings(blocked, 24567, key.clone()).validate().is_err(), "{blocked:?}");
        }
        assert!(settings([159, 203, 10, 20], 1023, key.clone()).validate().is_err());
        assert!(settings([159, 203, 10, 20], 24567, "c2hvcnQ=".into()).validate().is_err());
    }

    #[test]
    fn new_passwords_are_distinct_32_byte_keys() {
        let (a, b) = (new_password().unwrap(), new_password().unwrap());
        assert_ne!(a, b);
        assert_eq!(STANDARD.decode(a).unwrap().len(), 32);
    }
}
