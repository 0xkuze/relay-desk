//! Named start states for reproducible screenshots (`--scene NAME`, `--list-scenes`). They use
//! fixture data and make no network calls.

use super::theme::Look;
use super::*;
use std::net::Ipv4Addr;

type Scene = (&'static str, fn(&mut State));

pub const ALL: &[Scene] = &[
    ("start", |s| go(s, Screen::Start)),
    ("do-sign-in", |s| {
        go(s, Screen::DoSignIn);
        s.busy = true;
    }),
    ("do-servers", |s| {
        fixture_options(s);
        go(s, Screen::DoServers);
    }),
    ("do-choose", |s| {
        fixture_options(s);
        go(s, Screen::DoChoose);
        s.billing_ok = true;
    }),
    ("do-creating", |s| {
        go(s, Screen::DoCreating);
        s.busy = true;
        s.progress = ["Creating the server", "Opening the relay port", "Starting the server"].map(String::from).to_vec();
    }),
    ("other-vps", |s| {
        s.vps_key.clear();
        open_other_vps(s);
    }),
    ("link", |s| go(s, Screen::Link)),
    ("check", |s| {
        fixture_relay(s);
        go(s, Screen::Check);
    }),
    ("check-running", |s| {
        s.link.replace_text(fixture_link());
        go(s, Screen::Check);
        s.busy = true;
    }),
    ("discord", |s| {
        fixture_relay(s);
        go(s, Screen::Discord);
    }),
    ("finish", |s| {
        fixture_relay(s);
        s.autostart = true;
        go(s, Screen::Finish);
    }),
    ("status", |s| {
        fixture_relay(s);
        s.status = CONNECTED_STATUS.into();
        go(s, Screen::Status);
    }),
    ("status-off", |s| {
        fixture_relay(s);
        s.status = "Stopped".into();
        go(s, Screen::Status);
    }),
    ("settings", |s| {
        fixture_relay(s);
        s.autostart = true;
        go(s, Screen::Settings);
    }),
    ("settings-remove", |s| {
        fixture_relay(s);
        go(s, Screen::Settings);
        s.confirm_remove = true;
    }),
];

fn fixture_link() -> String {
    Server { host: Ipv4Addr::new(203, 0, 113, 7), port: 24567, password: "A".repeat(43) + "=" }.link()
}

fn fixture_relay(s: &mut State) {
    s.link.replace_text(fixture_link());
    s.report = Some(doctor::Report { egress_ip: Ipv4Addr::new(203, 0, 113, 7), tcp_ms: 38, udp_ms: 41 });
    let discord = match s.look {
        Look::Windows => r"C:\Users\Ana\AppData\Local\Discord\app-1.0.9187\Discord.exe",
        Look::Linux => "/usr/bin/discord",
    };
    s.discord.replace_text(discord);
}

fn fixture_options(s: &mut State) {
    let region = |slug: &str, name: &str, latency_ms| digitalocean::Region { slug: slug.into(), name: name.into(), latency_ms };
    s.regions = vec![
        region("nyc1", "New York 1", Some(118)),
        region("atl1", "Atlanta 1", Some(126)),
        region("tor1", "Toronto 1", Some(141)),
        region("sfo3", "San Francisco 3", Some(172)),
        region("ams3", "Amsterdam 3", Some(198)),
        region("lon1", "London 1", Some(204)),
    ];
    s.plans = vec![
        digitalocean::Plan { slug: digitalocean::PLANS[0].into(), price_monthly: 4.0, transfer_tb: 0.5 },
        digitalocean::Plan { slug: digitalocean::PLANS[1].into(), price_monthly: 6.0, transfer_tb: 1.0 },
    ];
    let droplet = |id, name: &str, region: &str, ip| digitalocean::Droplet { id, name: name.into(), region: region.into(), ip };
    s.droplets = vec![
        droplet(41, "web-app", "New York 1", Ipv4Addr::new(203, 0, 113, 21)),
        droplet(42, "bot-runner", "San Francisco 3", Ipv4Addr::new(203, 0, 113, 22)),
    ];
    s.token = "fixture".into();
}
