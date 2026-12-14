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
    // The macOS app passes the link through the environment, so the relay key stays out of the process list.
    let link = match std::env::var("RELAY_DESK_LINK") {
        Ok(link) => link,
        Err(_) => arg(args, 1, "link")?,
    };
    let report = doctor::check(&Server::parse(&link)?)?;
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
    let droplets: Vec<_> = digitalocean::droplets(&token)?
        .into_iter()
        .map(|droplet| json!({"id": droplet.id, "name": droplet.name, "region": droplet.region, "ip": droplet.ip}))
        .collect();
    println!("{}", json!({"regions": regions, "plans": plans, "droplets": droplets}));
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

pub fn do_open_port(args: &[OsString]) -> Result<()> {
    let id = arg(args, 1, "server")?.parse().context("The server id is invalid.")?;
    let port = arg(args, 2, "port")?.parse().context("The relay port is invalid.")?;
    digitalocean::open_port(&token()?, id, port)?;
    println!("{}", json!({"console": digitalocean::console_url(id)}));
    Ok(())
}

pub fn do_remove_all() -> Result<()> {
    digitalocean::remove_all(&token()?)?;
    println!("{}", json!({"removed": true}));
    Ok(())
}

/// Port and key for a relay the user installs on any VPS by pasting the command in its web console.
pub fn new_relay_command() -> Result<()> {
    let port = digitalocean::random_port()?;
    let key = crate::config::new_password()?;
    println!("{}", json!({"port": port, "key": key, "command": crate::config::install_command(port, &key)}));
    Ok(())
}

/// Builds the ss:// link of a relay installed with the command from `--new-relay-command`.
/// The key comes through the environment, so it stays out of the process list.
pub fn link(args: &[OsString]) -> Result<()> {
    let port = arg(args, 2, "port")?.parse().context("The relay port is invalid.")?;
    let key = std::env::var("RELAY_DESK_KEY").ok().context("The key is required.")?;
    let link = crate::config::vps_link(&arg(args, 1, "IPv4 address")?, port, &key)?;
    println!("{}", json!({"link": link}));
    Ok(())
}
