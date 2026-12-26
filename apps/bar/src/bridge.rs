//! Runs tower-core's server on a tokio thread and carries its changes to the UI, the status
//! item and notifications.

use std::collections::HashSet;
use std::sync::Arc;
use std::time::Duration;

use rune::AppHandle;
use tokio::sync::broadcast::error::RecvError;
use tower_core::{Approval, Decision, Store, TowerEvent, server};

use crate::settings::{self, OnRequest};
use crate::{Bar, Tab, panel, prefs};

pub fn start(store: Arc<Store>, me: AppHandle<Bar>) {
    install_notification_actions(store.clone(), me.clone());
    store.seed_history(settings::load_history());
    // Seeded before anyone listens for changes, so the panel is told here.
    me.update(|s, _| s.snap = s.store.snapshot());
    // Loading makes the token, so without one this is the first start ever: show where we live.
    let first = !settings::data_dir().join(tower_core::devices::LOCAL_TOKEN_FILE).exists();
    store.devices.load(&settings::data_dir());
    me.update(move |s, _| {
        if let Err(e) = tower_core::install::update_opencode_plugin() {
            eprintln!("OpenCode plugin not updated: {e:#}");
        }
        prefs::refresh_agents(s);
        prefs::check_tailnet(s);
        if first {
            s.open_panel(Tab::Now, false);
        }
    });

    std::thread::Builder::new()
        .name("tower-server".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("tokio runtime");
            rt.block_on(run(store, me));
        })
        .expect("spawn server thread");
}

async fn run(store: Arc<Store>, me: AppHandle<Bar>) {
    let mut rx = store.subscribe();

    let forward_me = me.clone();
    tokio::spawn(async move {
        let mut notified: HashSet<String> = HashSet::new();
        let mut last_saved: Option<(usize, Option<uuid::Uuid>)> = None;
        loop {
            match rx.recv().await {
                Ok(TowerEvent::Changed(snap)) => {
                    // Clear notifications for requests that were answered (anywhere).
                    let live: HashSet<String> = snap.approvals.iter().map(|a| a.id.to_string()).collect();
                    let gone: Vec<String> = notified.difference(&live).cloned().collect();
                    if !gone.is_empty() {
                        rune_notify::remove(&gone.iter().map(String::as_str).collect::<Vec<_>>());
                        notified.retain(|id| live.contains(id));
                    }

                    // Save history when it gains (or loses) entries.
                    let head = (snap.history.len(), snap.history.first().map(|h| h.approval.id));
                    if last_saved.is_some_and(|l| l != head) {
                        settings::save_history(&snap.history);
                    }
                    last_saved = Some(head);

                    panel::set_count(snap.approvals.len());
                    forward_me.update(move |s, tx| {
                        // Data from the server doesn't animate unless asked: a new request
                        // should slide in, an answered one fade out.
                        if s.snap.approvals.len() != snap.approvals.len() {
                            tx.animated();
                        }
                        s.snap = snap;
                        s.after_snapshot();
                    });
                }
                Ok(TowerEvent::ApprovalRequested(a)) => match settings::get().on_request {
                    _ if panel::is_open() || !wanted(&a) => {}
                    OnRequest::OpenPanel => {
                        // After the Changed event that carries it, so the panel sizes to it.
                        forward_me.update(|s, _| s.open_panel(Tab::Now, true));
                    }
                    OnRequest::Notify => {
                        if notify(&a) {
                            notified.insert(a.id.to_string());
                        }
                    }
                    OnRequest::MenuBarOnly => {}
                },
                Ok(TowerEvent::Finished(s)) => {
                    let cfg = settings::get();
                    if !cfg.alerts.finished || panel::is_open() {
                    } else if cfg.on_request == OnRequest::OpenPanel {
                        forward_me.update(|s, _| s.open_panel(Tab::Now, false));
                    } else if rune_notify::available() {
                        // One per session: the next turn replaces it.
                        rune_notify::post(&rune_notify::Notification::new(format!("finished-{}", s.key), format!("{} · {} finished", s.project, s.agent.label()))
                            .body(s.last_message.map_or("Your turn.".into(), |m| m.chars().take(180).collect::<String>()))
                            .sound(settings::get().sound));
                    }
                }
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            }
        }
    });

    // Keep "12s" / "3m" labels fresh while anything is on screen.
    let tick_me = me.clone();
    tokio::spawn(async move {
        let mut every = tokio::time::interval(Duration::from_secs(15));
        loop {
            every.tick().await;
            if panel::is_open() || prefs::is_open() {
                tick_me.update(|_, _| {});
            }
        }
    });

    let lan_port = tower_core::pairing::DEFAULT_LAN_PORT;
    let lan_ip = tower_core::pairing::discover_lan_ip();
    let ts_ip = tower_core::pairing::discover_tailscale_ip();
    let local_name = tower_core::pairing::local_hostname();
    let mut sans = vec!["127.0.0.1".to_owned(), "localhost".to_owned()];
    if let Some(ip) = lan_ip {
        sans.push(ip.to_string());
    }
    if let Some(ip) = ts_ip {
        sans.push(ip.to_string());
    }
    if let Some(ln) = local_name {
        sans.push(ln);
    }
    let cert_fp = tower_core::tls::HostCert::load_or_generate(&settings::data_dir(), &sans)
        .ok()
        .map(|c| c.fingerprint);
    let lan_url = lan_ip.map(|ip| tower_core::pairing::lan_url(ip, lan_port));
    let host_name = tower_core::pairing::host_display_name();
    me.update(move |s, _| {
        s.prefs.lan_url = lan_url;
        s.prefs.cert_fp = cert_fp;
        s.prefs.host_name = host_name;
    });

    let cfg = server::Config {
        lan_addr: Some(std::net::SocketAddr::from(([0, 0, 0, 0], lan_port))),
        tls_dir: Some(settings::data_dir()),
        ..Default::default()
    };
    if let Err(e) = server::serve(store, cfg).await {
        eprintln!("winktower: server failed: {e:#}\n(is another copy of Winktower running?)");
        me.quit();
    }
}

fn wanted(a: &Approval) -> bool {
    let on = settings::get().alerts;
    if a.tool_label() == "question" { on.questions } else { on.requests }
}

/// Post a notification with Allow / Deny buttons. Allow is there only when the notification
/// shows the whole request; otherwise Review opens the panel. Skipped outside a `.app` bundle (macOS
/// can't post from a bare binary).
fn notify(a: &Approval) -> bool {
    if !rune_notify::available() {
        return false;
    }
    let n = rune_notify::Notification::new(a.id.to_string(), format!("{} · {} needs you", a.project, a.agent.label()))
        .body(format!("{}: {}", a.tool_label(), a.summary))
        .info("id", a.id.to_string());
    // A question is answered in the panel, which a click opens.
    if !a.questions().is_empty() {
        return rune_notify::post(&n.sound(settings::get().sound));
    }
    let n = match a.always_label() {
        _ if !a.fits_notification() => n.action("review", "Review"),
        Some(rule) => n
            .body(format!("{}: {}\nDon't ask again allows {rule}", a.tool_label(), a.summary))
            .action("allow", "Allow")
            .action("always", "Allow, don't ask again"),
        None => n.action("allow", "Allow"),
    };
    let n = n
        .action("deny", "Deny")
        .reply("reason", format!("Tell {} what to do instead", a.agent.label()), "Deny with reason")
        .sound(settings::get().sound);
    rune_notify::post(&n)
}

fn install_notification_actions(store: Arc<Store>, me: AppHandle<Bar>) {
    rune_notify::on_click(move |click| {
        let id = click.get("id").and_then(|s| s.parse().ok());
        match (click.action(), id) {
            (Some("allow"), Some(id)) => {
                store.decide(id, Decision::Allow);
            }
            (Some("always"), Some(id)) => {
                store.decide(id, Decision::AllowAlways { permissions: Vec::new() });
            }
            (Some("deny"), Some(id)) => {
                store.decide(id, Decision::Deny { message: None });
            }
            (Some("reason"), Some(id)) => {
                let reason = click.input("reason").map(str::trim).filter(|r| !r.is_empty()).map(str::to_owned);
                store.decide(id, Decision::Deny { message: reason });
            }
            // Review, or a click on the notification itself, opens the panel.
            _ => me.update(|s, _| s.open_panel(Tab::Now, true)),
        }
    });
}
