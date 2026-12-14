//! Windows tray icon: opens the flyout window, connects or disconnects, quits. It also follows the
//! background relay's status so the window and the menu stay current.

use super::{State, current_status, toggle_connection};
use crate::CONNECTED_STATUS;
use rune::{Align, AppHandle, DisplayTarget, OverlayPlacement, ScreenEdge, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use std::{thread, time::Duration};

const STATUS_POLL: Duration = Duration::from_secs(2);

fn menu(connected: bool) -> Vec<TrayItem> {
    vec![
        TrayItem::action("open", "Open Relay Desk"),
        TrayItem::action("toggle", if connected { "Disconnect" } else { "Connect" }),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit"),
    ]
}

/// A filled Windows-blue disc with a white ring: readable on light and dark taskbars.
fn icon() -> TrayIcon {
    const SIZE: u32 = 32;
    let center = (SIZE as f32 - 1.0) / 2.0;
    let mut pixels = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let distance = ((x as f32 - center).powi(2) + (y as f32 - center).powi(2)).sqrt();
            let disc = (15.5 - distance).clamp(0.0, 1.0);
            let ring = (1.6 - (distance - 8.0).abs()).clamp(0.0, 1.0);
            let [r, g, b] = if ring > 0.0 { [255, 255, 255] } else { [0, 120, 212] };
            pixels.extend_from_slice(&[r, g, b, (disc * 255.0) as u8]);
        }
    }
    TrayIcon::rgba(SIZE, SIZE, pixels)
}

/// Shows the window above the taskbar's notification area, like a tray flyout.
fn open_flyout(handle: &AppHandle<State>) {
    let corner = OverlayPlacement::Edge { edge: ScreenEdge::Bottom, margin: 12.0, align: Align::End, inset: 12.0 };
    handle.place(DisplayTarget::UnderPointer, corner);
    handle.open();
}

fn on_event(handle: &AppHandle<State>, event: TrayEvent) {
    match event {
        TrayEvent::Activate { .. } => open_flyout(handle),
        TrayEvent::Menu(id) => match id.as_str() {
            "open" => open_flyout(handle),
            "toggle" => handle.update(|s, _| toggle_connection(s)),
            "quit" => handle.quit(),
            _ => {}
        },
        _ => {}
    }
}

pub fn install(handle: AppHandle<State>) {
    thread::spawn(move || {
        let events = handle.clone();
        let spec = TraySpec::new("org.relaydesk.RelayDesk", "Relay Desk", icon()).tooltip("Relay Desk").menu(menu(false));
        let tray = match Tray::new(spec, move |event| on_event(&events, event)) {
            Ok(tray) => tray,
            Err(error) => {
                eprintln!("Relay Desk: the tray icon is unavailable: {error}");
                return;
            }
        };
        let mut shown = String::new();
        loop {
            let status = current_status();
            if status != shown {
                tray.set_menu(menu(status == CONNECTED_STATUS));
                tray.set_tooltip(format!("Relay Desk · {status}"));
                let next = status.clone();
                handle.update_if(move |s, _| s.status != next && { s.status = next; true });
                shown = status;
            }
            thread::sleep(STATUS_POLL);
        }
    });
}
