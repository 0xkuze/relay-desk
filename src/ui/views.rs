//! One function per screen. Layout only: actions live in `mod.rs`.

use super::theme::{Look, Palette, palette};
use super::widgets::*;
use super::*;
use rune::{Align, Cx, El, ScrollSpec, col, el, row, text};

pub fn view(s: &State, cx: &mut Cx<State>) -> El {
    let p = palette(s.look, cx.system_dark());
    let screen = match s.screen {
        Screen::Start => start(s, &p),
        Screen::DoSignIn => do_sign_in_view(s, &p),
        Screen::DoServers => do_servers(s, &p),
        Screen::DoChoose => do_choose(s, &p),
        Screen::DoCreating => do_creating(s, &p),
        Screen::OtherVps => other_vps(s, &p),
        Screen::Link => link(s, &p),
        Screen::Check => check(s, &p),
        Screen::Discord => discord(s, &p),
        Screen::Finish => finish(s, &p),
        Screen::Status => status(s, &p),
        Screen::Settings => settings(s, &p),
    };
    let mut page = col().key("app").w_full().h_full().fill(p.bg).padding(20.0).gap(14.0).child(screen);
    if !s.error.is_empty() {
        page = page.child(error_banner(&p, &s.error));
    }
    page
}

fn error_banner(p: &Palette, message: &str) -> El {
    row()
        .key("error")
        .role("alert")
        .w_full()
        .gap(10.0)
        .padding(12.0)
        .radius(p.card_radius)
        .fill(p.card)
        .border(1.0, p.danger)
        .child(glyph(&ALERT_CIRCLE, 18.0, p.danger))
        .child(text(message).font(p.body).color(p.text).wrap().grow(1.0).shrink())
}

fn screen(head: El) -> El {
    col().w_full().grow(1.0).shrink().gap(14.0).child(head)
}

fn spacer() -> El {
    el().grow(1.0)
}

fn footer(buttons: Vec<El>) -> El {
    row().w_full().gap(8.0).justify_end().children(buttons)
}

fn section(p: &Palette, title: &str) -> El {
    text(title).font(p.strong).color(p.text)
}

fn start(s: &State, p: &Palette) -> El {
    let back: Option<fn(&mut State)> = if s.is_configured() { Some(open_status) } else { None };
    screen(header(p, "Where does your relay run?", "Relay Desk sends only Discord through your own server. Pick how to set it up.", back))
        .child(
            choice(p, "digitalocean", &CLOUD, "DigitalOcean (recommended)", "Relay Desk creates the server for you in about two minutes.", false)
                .on_press(do_sign_in),
        )
        .child(
            choice(p, "other-vps", &SERVER, "Another VPS", "Paste one command in your provider's web console.", false)
                .on_press(open_other_vps),
        )
        .child(
            choice(p, "have-link", &LINK, "I have a link", "Paste the ss:// link of a relay you already run.", false)
                .on_press(|s: &mut State| go(s, Screen::Link)),
        )
}

fn do_sign_in_view(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let mut page = screen(header(
        p,
        "Sign in to DigitalOcean",
        "Your browser opened DigitalOcean. Sign in, allow Relay Desk, then come back here. Nothing is stored after setup.",
        Some(back),
    ));
    if s.busy {
        page = page.child(card(p).child(result_row(p, None, "Waiting for DigitalOcean", "")));
    }
    let retry = action(p, "Try again", "retry", Kind::Primary, !s.busy, do_sign_in);
    page.child(spacer()).child(footer(vec![retry]))
}

fn price(monthly: f64) -> String {
    if monthly.fract() == 0.0 { format!("${monthly:.0} per month") } else { format!("${monthly:.2} per month") }
}

fn plan_name(slug: &str) -> &str {
    match slug {
        "s-1vcpu-512mb-10gb" => "Basic · 512 MB memory",
        "s-1vcpu-1gb" => "Basic · 1 GB memory",
        other => other,
    }
}

fn radio(p: &Palette, key: String, title: &str, detail: String, selected: bool) -> El {
    let (mark, color) = if selected { (&CHECK_CIRCLE, p.accent_text) } else { (&CIRCLE, p.muted) };
    row()
        .key(key)
        .role("radio")
        .label(title)
        .checked(selected)
        .focusable(true)
        .w_full()
        .gap(10.0)
        .px(14.0)
        .py(9.0)
        .align_y(Align::Center)
        .hover(p.card_hover)
        .child(glyph(mark, 18.0, color))
        .child(text(title).font(p.body).color(p.text).grow(1.0).shrink().truncate())
        .child(text(detail).font(p.body).color(p.muted))
}

fn region_list(s: &State, p: &Palette) -> El {
    let rows = s.regions.iter().enumerate().map(|(index, region)| {
        let latency = region.latency_ms.map_or("unreachable".into(), |ms| format!("{ms} ms"));
        radio(p, format!("region-{}", region.slug), &region.name, latency, index == s.region)
            .on_press(move |s: &mut State| s.region = index)
    });
    card(p).key("regions").h(168.0).scroll(ScrollSpec { stick_bottom: false }).children(rows.collect::<Vec<_>>())
}

fn plan_list(s: &State, p: &Palette) -> El {
    let rows = s.plans.iter().enumerate().map(|(index, plan)| {
        let detail = format!("{} · {} TB", price(plan.price_monthly), plan.transfer_tb);
        radio(p, format!("plan-{}", plan.slug), plan_name(&plan.slug), detail, index == s.plan)
            .on_press(move |s: &mut State| s.plan = index)
    });
    card(p).children(rows.collect::<Vec<_>>())
}

fn billing_consent(s: &State, p: &Palette) -> El {
    let monthly = s.plans.get(s.plan).map_or(String::new(), |plan| format!(" ({})", price(plan.price_monthly)));
    let mark = if s.billing_ok { &SQUARE_CHECK } else { &SQUARE };
    row()
        .key("billing")
        .role("checkbox")
        .label("Billing consent")
        .checked(s.billing_ok)
        .focusable(true)
        .w_full()
        .gap(10.0)
        .on_press(|s: &mut State| s.billing_ok = !s.billing_ok)
        .child(glyph(mark, 20.0, if s.billing_ok { p.accent_text } else { p.muted }))
        .child(body(p, &format!("I understand this server is billed to my DigitalOcean account{monthly}. I can delete it there at any time.")).grow(1.0).shrink())
}

fn droplet_list(s: &State, p: &Palette) -> El {
    let rows = s.droplets.iter().enumerate().map(|(index, droplet)| {
        let detail = format!("{} · {}", droplet.region, droplet.ip);
        radio(p, format!("droplet-{}", droplet.id), &droplet.name, detail, index == s.droplet)
            .on_press(move |s: &mut State| s.droplet = index)
    });
    card(p).key("droplets").h(168.0).scroll(ScrollSpec { stick_bottom: false }).children(rows.collect::<Vec<_>>())
}

fn do_servers(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let create = action(p, "New server", "new-server", Kind::Secondary, true, |s: &mut State| go(s, Screen::DoChoose));
    let use_it = action(p, "Use this server", "use-server", Kind::Primary, true, use_droplet);
    screen(header(p, "Choose a server", "Use a droplet you already have, or create a new one for the relay.", Some(back)))
        .child(droplet_list(s, p))
        .child(body(p, "Relay Desk opens the relay port, then you paste one command in the droplet's console. What already runs there keeps working."))
        .child(spacer())
        .child(footer(vec![create, use_it]))
}

fn do_choose(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let create = action(p, "Create server", "create", Kind::Primary, s.billing_ok, do_create);
    screen(header(p, "Create your relay", "Regions are sorted by speed from your connection.", Some(back)))
        .child(section(p, "Region"))
        .child(region_list(s, p))
        .child(section(p, "Plan"))
        .child(plan_list(s, p))
        .child(billing_consent(s, p))
        .child(spacer())
        .child(footer(vec![create]))
}

fn do_creating(s: &State, p: &Palette) -> El {
    let last = s.progress.len().saturating_sub(1);
    let steps = s.progress.iter().enumerate().map(|(index, step)| {
        let ok = if index == last && s.busy { None } else { Some(true) };
        result_row(p, ok, step, "")
    });
    let mut page = screen(header(p, "Creating your relay", "This takes a few minutes. Keep Relay Desk open until it finishes.", None))
        .child(card(p).children(steps.collect::<Vec<_>>()));
    if !s.busy {
        let back = action(p, "Start over", "start-over", Kind::Secondary, true, |s: &mut State| go(s, Screen::Start));
        page = page
            .child(body(p, "Relay Desk deletes a server it could not finish, so you are not billed for it."))
            .child(spacer())
            .child(footer(vec![back]));
    }
    page
}

fn other_vps(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let command = crate::config::install_command(s.vps_port, &s.vps_key);
    let copy = button(p, "Copy command", "copy-command", Kind::Secondary, true)
        .on_press_tx(|s: &mut State, tx: &mut Tx| tx.copy(crate::config::install_command(s.vps_port, &s.vps_key)));
    let verify = action(p, "Check relay", "verify", Kind::Primary, !s.busy, verify_vps);
    let (step_one, buttons) = match s.console {
        Some(_) => (
            "1. On the droplet page in your browser, click Console and run this command. It installs the relay with a key made on this computer.",
            vec![action(p, "Open droplet page", "open-console", Kind::Secondary, true, open_console), copy],
        ),
        None => ("1. Open your provider's web console and run this command. It installs the relay with a key made on this computer.", vec![copy]),
    };
    screen(header(p, "Set up your VPS", step_one, Some(back)))
        .child(card(p).padding(12.0).child(text(command).font(p.caption.mono()).color(p.text).wrap().selectable(true)))
        .child(footer(buttons))
        .child(body(p, "2. When it finishes, enter the server's public IPv4 address."))
        .child(field(p, &s.vps_ip, "VPS IPv4 address", "203.0.113.7", "vps-ip").on_edit(|s: &mut State| &mut s.vps_ip).on_submit(|s: &mut State, _| verify_vps(s)))
        .child(spacer())
        .child(footer(vec![verify]))
}

fn link(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let verify = action(p, "Check relay", "verify", Kind::Primary, !s.busy, check_link);
    screen(header(p, "Paste your relay link", "It starts with ss:// and contains your server address and private key.", Some(back)))
        .child(field(p, &s.link, "Relay link", "ss://...", "link").on_edit(|s: &mut State| &mut s.link).on_submit(|s: &mut State, _| check_link(s)))
        .child(spacer())
        .child(footer(vec![verify]))
}

/// TCP, UDP and egress results of the last relay check.
fn check_card(s: &State, p: &Palette) -> El {
    let rows = match (&s.report, s.busy) {
        (Some(report), _) => [
            (Some(true), "TCP through the relay", format!("{} ms", report.tcp_ms)),
            (Some(true), "UDP through the relay", format!("{} ms", report.udp_ms)),
            (Some(true), "Internet sees", report.egress_ip.to_string()),
        ],
        (None, true) => [(None, "TCP through the relay", "Testing".into()), (None, "UDP through the relay", "Testing".into()), (None, "Internet sees", "Testing".into())],
        (None, false) => [(Some(false), "TCP through the relay", "Failed".into()), (Some(false), "UDP through the relay", "Not tested".into()), (Some(false), "Internet sees", "Unknown".into())],
    };
    card(p).key("check").children(rows.into_iter().map(|(ok, label, value)| result_row(p, ok, label, &value)).collect::<Vec<_>>())
}

fn check(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Start);
    let next = match (&s.report, s.busy) {
        (Some(_), _) => action(p, "Continue", "continue", Kind::Primary, true, open_discord_step),
        (None, true) => button(p, "Continue", "continue", Kind::Primary, false),
        (None, false) => action(p, "Try again", "retry", Kind::Primary, true, run_check),
    };
    screen(header(p, "Checking your relay", "Relay Desk sends test traffic through your server, the way Discord will.", Some(back)))
        .child(check_card(s, p))
        .child(spacer())
        .child(footer(vec![next]))
}

fn discord(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Check);
    let browse = button(p, "Browse", "browse", Kind::Secondary, true).on_press_tx(browse_discord);
    let next = action(p, "Continue", "continue", Kind::Primary, true, confirm_discord);
    screen(header(p, "Select Discord", "Only this app goes through the relay. Relay Desk found it automatically when it could.", Some(back)))
        .child(field(p, &s.discord, "Discord executable", "Path to Discord", "discord").on_edit(|s: &mut State| &mut s.discord))
        .child(footer(vec![browse]))
        .child(spacer())
        .child(footer(vec![next]))
}

fn finish(s: &State, p: &Palette) -> El {
    let back = |s: &mut State| go(s, Screen::Discord);
    if s.look == Look::Linux {
        let open = action(p, "Open Discord", "open-discord", Kind::Primary, true, finish_setup);
        return screen(header(p, "Open Discord through the relay", "Quit Discord first. Linux asks for your password to start Discord through the relay. Other apps keep your normal connection.", Some(back)))
            .child(spacer())
            .child(footer(vec![open]));
    }
    let autostart = switch(p, "autostart", "Start with Windows", s.autostart).on_press(|s: &mut State| s.autostart = !s.autostart);
    let allow = action(p, "Allow and connect", "allow", Kind::Primary, true, finish_setup);
    screen(header(p, "Allow Relay Desk", "Windows asks for permission once, to route Discord through your relay.", Some(back)))
        .child(
            card(p)
                .child(list_row(p, &SHIELD, "Only Discord uses the relay", "Games, browsers and other apps connect as usual.", el()))
                .child(divider(p))
                .child(list_row(p, &POWER, "Start with Windows", "Connect automatically when you sign in.", autostart)),
        )
        .child(spacer())
        .child(footer(vec![allow]))
}

fn server_summary(s: &State) -> String {
    let address = Server::parse(&s.link.text).map_or("Not set".into(), |server| server.host.to_string());
    match (&s.report, s.busy) {
        (Some(report), _) => format!("{address} · {} ms", report.tcp_ms),
        (None, true) => format!("{address} · checking"),
        (None, false) => format!("{address} · not reachable"),
    }
}

fn connection_card(s: &State, p: &Palette) -> El {
    let (title, subtitle, trailing) = if s.look == Look::Linux {
        let open = action(p, "Open Discord", "open-discord", Kind::Primary, true, launch_discord);
        ("Ready · Discord only", "Discord opens in its own session through your relay.", open)
    } else {
        let toggle = switch(p, "connection", "Connected", s.is_connected()).on_press(toggle_connection);
        let subtitle = if s.is_connected() { "Only Discord uses the relay." } else { "Turn on to route Discord through your relay." };
        (s.status.as_str(), subtitle, toggle)
    };
    card(p).key("connection").child(list_row(p, &SHIELD, title, subtitle, trailing))
}

fn status(s: &State, p: &Palette) -> El {
    let settings = action(p, "Settings", "settings", Kind::Secondary, true, open_settings);
    let quit = button(p, "Quit", "quit", Kind::Secondary, true).on_press_tx(quit);
    col()
        .w_full()
        .grow(1.0)
        .gap(14.0)
        .child(
            row()
                .w_full()
                .gap(10.0)
                .align_y(Align::Center)
                .child(glyph(&SHIELD, 22.0, p.accent_text))
                .child(text("Relay Desk").font(p.title).color(p.text)),
        )
        .child(connection_card(s, p))
        .child(
            card(p)
                .child(list_row(p, &GLOBE, "Server", &server_summary(s), el()))
                .child(divider(p))
                .child(list_row(p, &HEADPHONES, "Discord", s.discord.text.trim(), el())),
        )
        .child(spacer())
        .child(footer(vec![settings, quit]))
}

fn remove_buttons(s: &State, p: &Palette) -> Vec<El> {
    if !s.confirm_remove {
        return vec![action(p, "Remove server", "remove-server", Kind::Secondary, !s.busy, |s: &mut State| s.confirm_remove = true)];
    }
    let cancel = action(p, "Cancel", "cancel-remove", Kind::Secondary, true, |s: &mut State| s.confirm_remove = false);
    vec![cancel, action(p, "Delete server", "confirm-remove", Kind::Primary, true, remove_server)]
}

fn settings(s: &State, p: &Palette) -> El {
    let host = Server::parse(&s.link.text).map_or("Not set".into(), |server| format!("{}:{}", server.host, server.port));
    let copy = button(p, "Copy", "copy-link", Kind::Secondary, true).on_press_tx(copy_link);
    let replace = action(p, "Replace", "replace-link", Kind::Secondary, true, |s: &mut State| go(s, Screen::Start));
    let rerun = action(p, "Run again", "rerun", Kind::Secondary, !s.busy, run_check);
    let mut page = screen(header(p, "Settings", "Your relay, diagnostics and startup.", Some(open_status)))
        .child(section(p, "Relay link"))
        .child(card(p).child(list_row(p, &LINK, &host, "Your ss:// link includes the private key. Share it only with your own devices.", el())))
        .child(footer(vec![copy, replace]))
        .child(section(p, "Diagnostics"))
        .child(check_card(s, p))
        .child(footer(vec![rerun]))
        .child(section(p, "DigitalOcean"))
        .child(card(p).child(list_row(p, &TRASH, "Remove server", "Deletes the relay Relay Desk created in your DigitalOcean account and stops its billing. You will need to set up a relay again.", el())))
        .child(footer(remove_buttons(s, p)));
    if s.look == Look::Windows {
        let autostart = switch(p, "autostart", "Start with Windows", s.autostart).on_press(toggle_autostart);
        page = page.child(card(p).child(list_row(p, &POWER, "Start with Windows", "Connect automatically when you sign in.", autostart)));
    }
    page.key("settings-page").scroll(ScrollSpec { stick_bottom: false })
}

#[cfg(test)]
mod tests {
    use super::price;

    #[test]
    fn prices_drop_cents_only_when_whole() {
        assert_eq!(price(4.0), "$4 per month");
        assert_eq!(price(4.5), "$4.50 per month");
    }
}
