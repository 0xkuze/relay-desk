//! Headless commands that print JSON lines. The macOS app and the diagnostics use them.

use crate::{config::Server, digitalocean, doctor};
use anyhow::{Context, Result};
use serde_json::json;
use std::ffi::OsString;

fn arg(args: &[OsString], index: usize, name: &str) -> Result<String> {
    args.get(index)
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .with_context(|| format!("The {name} is required."))
}

/// A token from the environment lets the macOS app and tests skip the browser after the first sign-in.
fn token() -> Result<String> {
    match std::env::var("DIGITALOCEAN_TOKEN") {
        Ok(token) => Ok(token),
        Err(_) => digitalocean::sign_in(),
    }
}

pub fn doctor(args: &[OsString]) -> Result<()> {
    let report = doctor::check(&Server::parse(&arg(args, 1, "link")?)?)?;
    println!(
        "{}",
        json!({"egress_ip": report.egress_ip, "tcp_ms": report.tcp_ms, "udp_ms": report.udp_ms})
    );
    Ok(())
}

pub fn do_sign_in() -> Result<()> {
    println!("{}", json!({"token": digitalocean::sign_in()?}));
    Ok(())
}

pub fn do_options() -> Result<()> {
    let token = token()?;
    let regions: Vec<_> = digitalocean::regions(&token)?
        .into_iter()
        .map(|region| json!({"slug": region.slug, "name": region.name, "latency_ms": region.latency_ms}))
        .collect();
    let plans: Vec<_> = digitalocean::plans(&token)?
        .into_iter()
        .map(|plan| json!({"slug": plan.slug, "price_monthly": plan.price_monthly, "transfer_tb": plan.transfer_tb}))
        .collect();
    println!("{}", json!({"regions": regions, "plans": plans}));
    Ok(())
}

pub fn do_create(args: &[OsString]) -> Result<()> {
    let token = token()?;
    let server = digitalocean::create(&token, &arg(args, 1, "region")?, &arg(args, 2, "plan")?, &mut |step| {
        println!("{}", json!({"progress": step}));
    })?;
    println!("{}", json!({"link": server.link()}));
    Ok(())
}

pub fn do_remove_all() -> Result<()> {
    digitalocean::remove_all(&token()?)?;
    println!("{}", json!({"removed": true}));
    Ok(())
}

const INSTALL_URL: &str = "https://raw.githubusercontent.com/0xkuze/relay-desk/main/server/install.sh";

fn relay_command(port: u16, key: &str) -> String {
    format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- {port} '{key}'")
}

/// Port and key for a relay the user installs on any VPS by pasting the command in its web console.
pub fn new_relay_command() -> Result<()> {
    let mut bytes = [0u8; 2];
    getrandom::fill(&mut bytes).map_err(|error| anyhow::anyhow!("Could not generate a port: {error}"))?;
    let port = 20000 + u16::from_le_bytes(bytes) % 40000;
    let key = crate::config::new_password()?;
    println!("{}", json!({"port": port, "key": key, "command": relay_command(port, &key)}));
    Ok(())
}

fn relay_link(host: &str, port: &str, key: &str) -> Result<String> {
    let server = Server {
        host: host.trim().parse().context("Type the IPv4 address of your VPS, for example 203.0.113.10.")?,
        port: port.parse().context("The relay port is invalid.")?,
        password: key.to_owned(),
    };
    // Parsing the built link applies the same key checks as a pasted one.
    Ok(Server::parse(&server.link())?.link())
}

/// Builds the ss:// link of a relay installed with the command from `--new-relay-command`.
pub fn link(args: &[OsString]) -> Result<()> {
    let link = relay_link(&arg(args, 1, "IPv4 address")?, &arg(args, 2, "port")?, &arg(args, 3, "key")?)?;
    println!("{}", json!({"link": link}));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: &str = "AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=";

    #[test]
    fn relay_command_pipes_the_installer_with_port_and_key() {
        assert_eq!(
            relay_command(24567, KEY),
            format!("curl -fsSL {INSTALL_URL} | sudo bash -s -- 24567 '{KEY}'")
        );
    }

    #[test]
    fn relay_link_round_trips_through_the_link_parser() {
        let link = relay_link(" 203.0.113.10 ", "24567", KEY).unwrap();
        assert_eq!(link, format!("ss://2022-blake3-aes-256-gcm:AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8%3D@203.0.113.10:24567#Relay%20Desk"));
    }

    #[test]
    fn relay_link_rejects_hostnames_and_bad_keys() {
        assert!(relay_link("vps.example.com", "24567", KEY).is_err());
        assert!(relay_link("203.0.113.10", "24567", "short").is_err());
        assert!(relay_link("203.0.113.10", "99999", KEY).is_err());
    }
}
