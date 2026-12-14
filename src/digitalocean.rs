//! Creates a relay droplet on the user's DigitalOcean account: browser sign-in, region, plan, droplet, firewall.

use crate::config::{Server, new_password, random_key};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs},
    process::Command,
    thread,
    time::{Duration, Instant},
};

const API: &str = "https://api.digitalocean.com/v2";
const OAUTH: &str = "https://cloud.digitalocean.com/v1/oauth";
// Public PKCE client registered once through DigitalOcean's dynamic client registration; it has no secret.
const CLIENT_ID: &str = "8220634ebafb15117d178889f6932f45007bc28da3fa2e129337bc1c6efaebac";
// DigitalOcean redirects to the registered callback exactly, port included, so the port is fixed.
const CALLBACK_PORT: u16 = 47615;
const INSTALL_SCRIPT: &str = include_str!("../server/install.sh");
const TAG: &str = "relay-desk";
pub const PLANS: [&str; 2] = ["s-1vcpu-512mb-10gb", "s-1vcpu-1gb"];

pub struct Region {
    pub slug: String,
    pub name: String,
    pub latency_ms: Option<u32>,
}

/// A droplet the user already has; the relay can be installed next to what it runs.
pub struct Droplet {
    pub id: u64,
    pub name: String,
    pub region: String,
    pub ip: Ipv4Addr,
}

pub struct Plan {
    pub slug: String,
    pub price_monthly: f64,
    pub transfer_tb: f64,
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(30)))
        .build()
        .into()
}

/// Returns the JSON body, or DigitalOcean's own error message.
fn read(response: Result<ureq::http::Response<ureq::Body>, ureq::Error>) -> Result<Value> {
    let mut response = response.context("Could not reach DigitalOcean.")?;
    let status = response.status();
    let body: Value = if status == 204 {
        Value::Null
    } else {
        response.body_mut().read_json().unwrap_or(Value::Null)
    };
    if status == 401 {
        bail!("Your DigitalOcean session expired. Sign in again.");
    }
    if !status.is_success() {
        let message = body["message"].as_str().unwrap_or("Unknown error");
        bail!("DigitalOcean answered {status}: {message}");
    }
    Ok(body)
}

fn get(token: &str, path: &str) -> Result<Value> {
    read(agent().get(format!("{API}{path}")).header("Authorization", format!("Bearer {token}")).call())
}

fn post(token: &str, path: &str, body: &Value) -> Result<Value> {
    read(agent().post(format!("{API}{path}")).header("Authorization", format!("Bearer {token}")).send_json(body))
}

fn delete(token: &str, path: &str) -> Result<()> {
    read(agent().delete(format!("{API}{path}")).header("Authorization", format!("Bearer {token}")).call())?;
    Ok(())
}

fn random_url_token() -> Result<String> {
    Ok(URL_SAFE_NO_PAD.encode(random_key()?))
}

fn open_browser(url: &str) -> Result<()> {
    #[cfg(target_os = "macos")]
    let mut command = Command::new("open");
    #[cfg(target_os = "linux")]
    let mut command = Command::new("xdg-open");
    #[cfg(windows)]
    let mut command = {
        let mut command = Command::new("rundll32");
        command.arg("url.dll,FileProtocolHandler");
        command
    };
    command.arg(url).spawn().context("Could not open the browser.")?;
    Ok(())
}

/// Reads the `code` from the browser's redirect and answers with a page the user can close.
fn receive_code(listener: &TcpListener, state: &str) -> Result<String> {
    // A user who closes the browser tab must not leave the sign-in waiting forever.
    listener.set_nonblocking(true)?;
    let deadline = Instant::now() + Duration::from_secs(300);
    let (mut stream, request_line) = loop {
        match listener.accept() {
            Ok((stream, _)) => {
                // Browsers open spare connections that never send a request; skip them.
                if let Some(request_line) = read_callback_request(&stream) {
                    break (stream, request_line);
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                ensure!(Instant::now() < deadline, "DigitalOcean sign-in timed out. Try again.");
                thread::sleep(Duration::from_millis(200));
            }
            Err(error) => return Err(error.into()),
        }
    };
    let query = request_line
        .split_whitespace()
        .nth(1)
        .and_then(|target| target.split_once('?'))
        .map(|(_, query)| query)
        .unwrap_or_default();
    let param = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .map(str::to_owned)
    };
    let accepted = param("state").as_deref() == Some(state) && param("code").is_some();
    let page = if accepted {
        "Relay Desk is signed in to DigitalOcean. You can close this tab."
    } else {
        "DigitalOcean did not authorize Relay Desk. Return to the app and try again."
    };
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<!doctype html><title>Relay Desk</title><p style=\"font:16px system-ui;margin:3em\">{page}</p>"
    )?;
    ensure!(accepted, "DigitalOcean did not authorize Relay Desk.");
    param("code").context("DigitalOcean did not return a code.")
}

fn read_callback_request(stream: &TcpStream) -> Option<String> {
    stream.set_nonblocking(false).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    let mut request_line = String::new();
    BufReader::new(stream).read_line(&mut request_line).ok()?;
    request_line.starts_with("GET /callback?").then_some(request_line)
}

/// Signs in through the browser with PKCE and returns a one-hour access token. Nothing is stored.
pub fn sign_in() -> Result<String> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, CALLBACK_PORT)).with_context(|| {
        format!("Port {CALLBACK_PORT} is busy. Close any other DigitalOcean sign-in and try again.")
    })?;
    let redirect = format!("http://127.0.0.1:{CALLBACK_PORT}/callback");
    let verifier = random_url_token()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_url_token()?;
    let encoded_redirect = redirect.replace(':', "%3A").replace('/', "%2F");
    // shortcut: asks for full read/write; switch to granular droplet/firewall scopes once their names are verified.
    open_browser(&format!(
        "{OAUTH}/authorize?client_id={CLIENT_ID}&redirect_uri={encoded_redirect}&response_type=code&scope=read%20write&code_challenge={challenge}&code_challenge_method=S256&state={state}"
    ))?;
    let code = receive_code(&listener, &state)?;
    let body = read(agent().post(format!("{OAUTH}/token")).send_form([
        ("grant_type", "authorization_code"),
        ("code", code.as_str()),
        ("client_id", CLIENT_ID),
        ("code_verifier", verifier.as_str()),
        ("redirect_uri", redirect.as_str()),
    ]))?;
    body["access_token"]
        .as_str()
        .map(str::to_owned)
        .context("DigitalOcean did not return a session.")
}

/// TCP connect time to the region's Spaces endpoint, a cheap stand-in for droplet latency.
fn latency_ms(region: &str) -> Option<u32> {
    let host = match region {
        "nyc1" | "nyc2" => "nyc3",
        other => other,
    };
    let address: SocketAddr = format!("{host}.digitaloceanspaces.com:443").to_socket_addrs().ok()?.next()?;
    let started = Instant::now();
    TcpStream::connect_timeout(&address, Duration::from_secs(2)).ok()?;
    Some(started.elapsed().as_millis() as u32)
}

#[derive(Deserialize)]
struct RegionJson {
    slug: String,
    name: String,
    available: bool,
    sizes: Vec<String>,
}

/// Regions that offer the cheapest plan, fastest first.
pub fn regions(token: &str) -> Result<Vec<Region>> {
    let body = get(token, "/regions?per_page=200")?;
    let listed: Vec<RegionJson> = serde_json::from_value(body["regions"].clone())?;
    let usable: Vec<RegionJson> = listed
        .into_iter()
        .filter(|region| region.available && region.sizes.iter().any(|size| size == PLANS[0]))
        .collect();
    let mut regions: Vec<Region> = thread::scope(|scope| {
        let probes: Vec<_> = usable
            .iter()
            .map(|region| scope.spawn(|| latency_ms(&region.slug)))
            .collect();
        usable
            .iter()
            .zip(probes)
            .map(|(region, probe)| Region {
                slug: region.slug.clone(),
                name: region.name.clone(),
                latency_ms: probe.join().ok().flatten(),
            })
            .collect()
    });
    regions.sort_by_key(|region| region.latency_ms.unwrap_or(u32::MAX));
    Ok(regions)
}

pub fn plans(token: &str) -> Result<Vec<Plan>> {
    let body = get(token, "/sizes?per_page=200")?;
    let sizes = body["sizes"].as_array().context("DigitalOcean did not list plans.")?;
    Ok(PLANS
        .iter()
        .filter_map(|slug| sizes.iter().find(|size| size["slug"] == *slug))
        .map(|size| Plan {
            slug: size["slug"].as_str().unwrap_or_default().to_owned(),
            price_monthly: size["price_monthly"].as_f64().unwrap_or_default(),
            transfer_tb: size["transfer"].as_f64().unwrap_or_default(),
        })
        .collect())
}

pub fn random_port() -> Result<u16> {
    let offset = getrandom::u32().context("Could not generate a port.")? % 40000;
    Ok(20000 + offset as u16)
}

pub fn user_data(port: u16, password: &str) -> String {
    format!("#!/bin/bash\ncat > /root/relay-desk-install.sh <<'RELAY_DESK_EOF'\n{INSTALL_SCRIPT}RELAY_DESK_EOF\nbash /root/relay-desk-install.sh {port} '{password}'\n")
}

fn public_ipv4(droplet: &Value) -> Option<Ipv4Addr> {
    droplet["networks"]["v4"]
        .as_array()?
        .iter()
        .find(|network| network["type"] == "public")?["ip_address"]
        .as_str()?
        .parse()
        .ok()
}

/// Creates the droplet and its firewall, then waits until the relay accepts connections.
pub fn create(token: &str, region: &str, plan: &str, progress: &mut dyn FnMut(&str)) -> Result<Server> {
    ensure!(PLANS.contains(&plan), "Unknown plan.");
    let port = random_port()?;
    let password = new_password()?;
    progress("Creating the server");
    let created = post(
        token,
        "/droplets",
        &json!({
            "name": format!("relay-desk-{region}"), "region": region, "size": plan,
            "image": "ubuntu-24-04-x64", "user_data": user_data(port, &password),
            "tags": [TAG], "ipv6": false, "monitoring": false,
        }),
    )?;
    let id = created["droplet"]["id"].as_u64().context("DigitalOcean did not return the server.")?;
    match open_and_wait(token, id, port, progress) {
        Ok(host) => Ok(Server { host, port, password }),
        Err(error) => {
            // A failed setup must not leave a billed server the app no longer knows about.
            remove_droplet(token, id).context("Delete the server from your DigitalOcean account.")?;
            Err(error)
        }
    }
}

fn add_firewall(token: &str, id: u64, port: u16) -> Result<()> {
    let any = json!({"addresses": ["0.0.0.0/0", "::/0"]});
    post(
        token,
        "/firewalls",
        &json!({
            "name": format!("relay-desk-{id}"), "droplet_ids": [id], "tags": [],
            "inbound_rules": [
                {"protocol": "tcp", "ports": port.to_string(), "sources": any},
                {"protocol": "udp", "ports": port.to_string(), "sources": any},
            ],
            "outbound_rules": [
                {"protocol": "tcp", "ports": "all", "destinations": any},
                {"protocol": "udp", "ports": "all", "destinations": any},
                {"protocol": "icmp", "destinations": any},
            ],
        }),
    )?;
    Ok(())
}

/// Opens the relay port in a firewall and waits until the relay accepts connections.
fn open_and_wait(token: &str, id: u64, port: u16, progress: &mut dyn FnMut(&str)) -> Result<Ipv4Addr> {
    progress("Opening the relay port");
    add_firewall(token, id, port)?;
    progress("Starting the server");
    let deadline = Instant::now() + Duration::from_secs(600);
    let host = loop {
        let droplet = get(token, &format!("/droplets/{id}"))?;
        if droplet["droplet"]["status"] == "active"
            && let Some(ip) = public_ipv4(&droplet["droplet"])
        {
            break ip;
        }
        ensure!(Instant::now() < deadline, "The server did not start in 10 minutes.");
        thread::sleep(Duration::from_secs(3));
    };
    progress("Installing the relay");
    while TcpStream::connect_timeout(&SocketAddr::from((host, port)), Duration::from_secs(3)).is_err() {
        ensure!(Instant::now() < deadline, "The relay did not start in 10 minutes.");
        thread::sleep(Duration::from_secs(3));
    }
    Ok(host)
}

/// The account's droplets with a public IPv4 address.
pub fn droplets(token: &str) -> Result<Vec<Droplet>> {
    Ok(parse_droplets(&get(token, "/droplets?per_page=200")?))
}

fn parse_droplets(body: &Value) -> Vec<Droplet> {
    body["droplets"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|droplet| {
            Some(Droplet {
                id: droplet["id"].as_u64()?,
                name: droplet["name"].as_str()?.to_owned(),
                region: droplet["region"]["name"].as_str().unwrap_or_default().to_owned(),
                ip: public_ipv4(droplet)?,
            })
        })
        .collect()
}

/// Opens the relay port on a droplet the user already has, before they paste the install command.
pub fn open_port(token: &str, id: u64, port: u16) -> Result<()> {
    let droplet = get(token, &format!("/droplets/{id}"))?;
    let firewalls = get(token, "/firewalls?per_page=200")?;
    // Outside every cloud firewall all ports are already open, and adding one would block the droplet's other services.
    if is_behind_firewall(&firewalls, &droplet["droplet"]) {
        add_firewall(token, id, port)?;
    }
    Ok(())
}

/// Firewalls apply to a droplet by id or through one of its tags.
fn is_behind_firewall(firewalls: &Value, droplet: &Value) -> bool {
    let contains = |list: &Value, item: &Value| list.as_array().is_some_and(|items| items.contains(item));
    firewalls["firewalls"].as_array().into_iter().flatten().any(|firewall| {
        let has_tag = droplet["tags"].as_array().into_iter().flatten().any(|tag| contains(&firewall["tags"], tag));
        contains(&firewall["droplet_ids"], &droplet["id"]) || has_tag
    })
}

/// The droplet's page, where the Console button opens a root shell in the browser.
pub fn console_url(id: u64) -> String {
    format!("https://cloud.digitalocean.com/droplets/{id}")
}

pub fn open_console(id: u64) -> Result<()> {
    open_browser(&console_url(id))
}

/// Deletes every droplet and firewall Relay Desk created on this account.
pub fn remove_all(token: &str) -> Result<()> {
    delete(token, &format!("/droplets?tag_name={TAG}"))?;
    delete_firewalls(token, |name| name.starts_with("relay-desk-"))
}

fn remove_droplet(token: &str, id: u64) -> Result<()> {
    delete(token, &format!("/droplets/{id}"))?;
    let own = format!("relay-desk-{id}");
    delete_firewalls(token, |name| name == own)
}

fn delete_firewalls(token: &str, matches: impl Fn(&str) -> bool) -> Result<()> {
    let firewalls = get(token, "/firewalls?per_page=200")?;
    for firewall in firewalls["firewalls"].as_array().into_iter().flatten() {
        if firewall["name"].as_str().is_some_and(&matches) {
            delete(token, &format!("/firewalls/{}", firewall["id"].as_str().unwrap_or_default()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_data_embeds_the_installer_with_the_generated_key() {
        let script = user_data(24567, "a2V5");
        assert!(script.starts_with("#!/bin/bash\n"));
        assert!(script.contains(INSTALL_SCRIPT));
        assert!(script.ends_with("bash /root/relay-desk-install.sh 24567 'a2V5'\n"));
    }

    #[test]
    fn existing_droplets_get_a_firewall_only_when_one_already_applies() {
        let droplet = json!({"id": 7, "tags": ["web"]});
        let firewalls = |rules: Value| json!({"firewalls": [rules]});
        assert!(is_behind_firewall(&firewalls(json!({"droplet_ids": [7], "tags": []})), &droplet));
        assert!(is_behind_firewall(&firewalls(json!({"droplet_ids": [], "tags": ["web"]})), &droplet));
        assert!(!is_behind_firewall(&firewalls(json!({"droplet_ids": [8], "tags": ["db"]})), &droplet));
        assert!(!is_behind_firewall(&json!({"firewalls": []}), &droplet));
    }

    #[test]
    fn droplets_list_only_servers_reachable_on_a_public_ipv4() {
        let public = json!({"type": "public", "ip_address": "159.203.10.20"});
        let private = json!({"type": "private", "ip_address": "10.10.0.5"});
        let body = json!({"droplets": [
            {"id": 7, "name": "web-app", "region": {"name": "New York 1"}, "networks": {"v4": [private, public]}},
            {"id": 8, "name": "private-only", "region": {"name": "London 1"}, "networks": {"v4": [private]}},
        ]});
        let droplets = parse_droplets(&body);
        assert_eq!(droplets.len(), 1);
        let droplet = &droplets[0];
        assert_eq!((droplet.id, droplet.name.as_str(), droplet.region.as_str()), (7, "web-app", "New York 1"));
        assert_eq!(droplet.ip, Ipv4Addr::new(159, 203, 10, 20));
    }

    #[test]
    fn public_ipv4_ignores_private_networks() {
        let droplet = json!({"networks": {"v4": [
            {"type": "private", "ip_address": "10.10.0.5"},
            {"type": "public", "ip_address": "159.203.10.20"},
        ]}});
        assert_eq!(public_ipv4(&droplet), Some(Ipv4Addr::new(159, 203, 10, 20)));
    }

    fn redirect(query: &str) -> Result<String> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let request = format!("GET /callback?{query} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n");
        let browser = thread::spawn(move || {
            drop(TcpStream::connect(address).unwrap());
            let mut favicon = TcpStream::connect(address).unwrap();
            favicon.write_all(b"GET /favicon.ico HTTP/1.1\r\n\r\n").unwrap();
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(request.as_bytes()).unwrap();
            let mut page = String::new();
            std::io::Read::read_to_string(&mut stream, &mut page).unwrap();
            page
        });
        let code = receive_code(&listener, "s1");
        assert!(browser.join().unwrap().starts_with("HTTP/1.1 200 OK"));
        code
    }

    #[test]
    fn sign_in_callback_accepts_only_the_matching_state() {
        assert_eq!(redirect("code=abc&state=s1").unwrap(), "abc");
        assert!(redirect("code=abc&state=forged").is_err());
        assert!(redirect("error=access_denied&state=s1").is_err());
    }

    #[test]
    fn random_ports_stay_in_the_unprivileged_range() {
        for _ in 0..200 {
            assert!((20000..60000).contains(&random_port().unwrap()));
        }
    }
}
