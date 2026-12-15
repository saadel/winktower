//! The status item and the dropdown panel's placement under it.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use rune::{AppHandle, DisplayTarget, OverlayPlacement, Tray, TrayEvent, TrayIcon, TrayItem, TraySpec};
use crate::{Bar, Tab, prefs, ui};

static TRAY: OnceLock<Tray> = OnceLock::new();
static OPEN: AtomicBool = AtomicBool::new(false);

/// Gap between the menu bar and the panel, in points.
const GAP: f32 = 4.0;

pub fn installed() -> bool {
    TRAY.get().is_some()
}

/// Create the status item. Must run on the main thread (`on_ready`).
pub fn install_tray(me: AppHandle<Bar>) {
    let spec = TraySpec::new("dev.agenttower.bar", "", icon(false)).tooltip("Winktower").menu(vec![
        TrayItem::action("open", "Open Winktower"),
        TrayItem::action("settings", "Settings…"),
        TrayItem::Separator,
        TrayItem::action("quit", "Quit Winktower"),
    ]);
    let result = Tray::new(spec, move |ev| {
        match ev {
            TrayEvent::Activate { .. } => me.update(|s, _| s.toggle_panel()),
            TrayEvent::Menu(id) => me.update(move |s, tx| match id.as_str() {
                "settings" => prefs::open(s),
                "quit" => tx.quit(),
                _ => s.open_panel(Tab::Now, false),
            }),
            _ => {}
        }
    });
    match result {
        Ok(t) => {
            let _ = TRAY.set(t);
        }
        Err(e) => eprintln!("winktower: no menu-bar item: {e}"),
    }
}

/// While requests wait, their number next to a wide-awake robot; otherwise it just winks.
pub fn set_count(n: usize) {
    if let Some(t) = TRAY.get() {
        let _ = t.set_icon(icon(n > 0));
        t.set_title(if n > 0 { n.to_string() } else { String::new() });
        t.set_tooltip(match n {
            0 => "Winktower".to_string(),
            1 => "Winktower — 1 request waiting".to_string(),
            n => format!("Winktower — {n} requests waiting"),
        });
    }
}

pub fn is_open() -> bool {
    OPEN.load(Ordering::Relaxed)
}

/// Record open/closed and keep the status item highlighted while the panel shows.
pub fn set_open(open: bool) {
    OPEN.store(open, Ordering::Relaxed);
    if let Some(t) = TRAY.get() {
        t.set_highlighted(open);
    }
}

pub fn close(me: &AppHandle<Bar>) {
    me.hide();
    set_open(false);
}

pub fn open(me: &AppHandle<Bar>, height: f32) {
    place(me, height);
    me.show();
    me.focus();
    set_open(true);
}

/// Center the panel under the status item. Also used to resize it while open.
pub fn place(me: &AppHandle<Bar>, height: f32) {
    let Some([x, y, w, h]) = TRAY.get().and_then(Tray::rect) else { return };
    // `rect` is physical desktop pixels; placement wants points.
    let scale = rune::displays()
        .into_iter()
        .find(|d| {
            let (dx, dy) = d.position;
            let (dw, dh) = (d.size.0 as i32, d.size.1 as i32);
            x >= dx && x < dx + dw && y >= dy && y < dy + dh
        })
        .map(|d| d.scale as f32)
        .or_else(|| rune::primary_display_scale().map(|s| s as f32))
        .unwrap_or(2.0);
    let center = (x as f32 + w as f32 / 2.0) / scale;
    let top = (y + h) as f32 / scale + GAP;
    me.place(
        DisplayTarget::Primary,
        OverlayPlacement::Rect { x: center - ui::PANEL_W / 2.0, y: top, width: ui::PANEL_W, height },
    );
}

/// 18pt template glyph (36 px @2x): `assets/tower-glyph.svg` or `tower-awake.svg`,
/// rasterized to raw RGBA by `scripts/icons.sh`.
fn icon(awake: bool) -> TrayIcon {
    let pixels: &[u8] = if awake { include_bytes!("../assets/tray-awake.rgba") } else { include_bytes!("../assets/tray-glyph.rgba") };
    TrayIcon::rgba(36, 36, pixels.to_vec()).template(true)
}
