//! Whether phones can reach this computer through Tailscale, and turning that on.

use std::io::{BufRead, BufReader, Read};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use serde_json::Value;

/// What stands between a phone and this computer, if anything.
#[derive(Debug, Clone, Default, PartialEq)]
pub enum Tailnet {
    #[default]
    Checking,
    Missing,
    Off,
    SignedOut,
    /// On, but not forwarding to us yet.
    Unshared,
    /// `tailscale serve` already shows something else at this computer's address.
    Taken,
    /// Funnel puts us on the public internet.
    Public,
    Ready { url: String },
}

impl Tailnet {
    /// Known to be unreachable (not merely still checking).
    pub fn broken(&self) -> bool {
        !matches!(self, Tailnet::Checking | Tailnet::Ready { .. })
    }
}

/// Apps launched from Finder have a bare PATH, so look in the usual places.
fn cli() -> Option<&'static str> {
    #[cfg(windows)]
    const PATHS: &[&str] = &[
        r"C:\Program Files\Tailscale\tailscale.exe",
        r"C:\Program Files (x86)\Tailscale\tailscale.exe",
    ];
    #[cfg(not(windows))]
    const PATHS: &[&str] = &[
        "/usr/local/bin/tailscale",
        "/opt/homebrew/bin/tailscale",
        "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
        "/usr/bin/tailscale",
    ];
    PATHS.iter().copied().find(|p| Path::new(p).exists())
}

/// Ask Tailscale about [`crate::DEFAULT_ADDR`]. Can take seconds.
pub fn check() -> Tailnet {
    check_addr(crate::DEFAULT_ADDR)
}

/// Ask Tailscale about `addr`. Can take seconds.
pub fn check_addr(addr: &str) -> Tailnet {
    let Some(cli) = cli() else { return Tailnet::Missing };
    let json = |args: &[&str]| -> Value {
        Command::new(cli).args(args).output().ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
    };
    read(&json(&["status", "--json"]), &json(&["serve", "status", "--json"]), addr)
}

fn read(status: &Value, serve: &Value, addr: &str) -> Tailnet {
    match status["BackendState"].as_str() {
        Some("Running") => {}
        Some("NeedsLogin" | "NeedsMachineAuth") => return Tailnet::SignedOut,
        _ => return Tailnet::Off,
    }
    let web = serve["Web"].as_object();
    let target = format!("http://{addr}");
    let root = |site: &Value| {
        let proxy = site["Handlers"]["/"]["Proxy"].as_str().unwrap_or_default().trim_end_matches('/');
        proxy == target
    };
    if let Some((host, _)) = web.into_iter().flatten().find(|(_, site)| root(site)) {
        if serve["AllowFunnel"][host.as_str()] == true {
            return Tailnet::Public;
        }
        return Tailnet::Ready { url: format!("https://{}", host.trim_end_matches(":443")) };
    }
    let name = status["Self"]["DNSName"].as_str().unwrap_or_default().trim_end_matches('.');
    let https = web.and_then(|w| w.get(&format!("{name}:443")));
    if https.is_some_and(|site| !site["Handlers"]["/"].is_null()) || !serve["TCP"]["443"]["TCPForward"].is_null() {
        return Tailnet::Taken;
    }
    Tailnet::Unshared
}

/// Let the tailnet reach us. `Err` is a message for the user; `Ok(Some(url))` is a page where
/// they have to allow it first (Tailscale asks once per tailnet). Only call when
/// [`Tailnet::Unshared`], so nobody's own setup is replaced.
pub fn share() -> Result<Option<String>, String> {
    let cli = cli().ok_or("Tailscale isn't installed.")?;
    let mut child = Command::new(cli)
        .args(["serve", "--bg", &format!("http://{}", crate::DEFAULT_ADDR)])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    let (tx, rx) = mpsc::channel();
    let streams: [Option<Box<dyn Read + Send>>; 2] =
        [child.stdout.take().map(|s| Box::new(s) as _), child.stderr.take().map(|s| Box::new(s) as _)];
    for stream in streams.into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || BufReader::new(stream).lines().map_while(Result::ok).for_each(|l| drop(tx.send(l))));
    }
    drop(tx);
    let end = Instant::now() + Duration::from_secs(30);
    let mut said = String::new();
    loop {
        match rx.recv_timeout(end.saturating_duration_since(Instant::now())) {
            Ok(line) => {
                // It prints this and then waits for the user.
                if let Some(url) = consent_url(&line) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Ok(Some(url));
                }
                said = line;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Tailscale didn't answer. Try again.".into());
            }
        }
    }
    match child.wait() {
        Ok(s) if s.success() => Ok(None),
        _ => Err(if said.is_empty() { "Tailscale couldn't turn this on.".into() } else { said }),
    }
}

/// Only Tailscale's own sign-in site: we open this for the user.
fn consent_url(line: &str) -> Option<String> {
    line.split_whitespace().find(|w| w.starts_with("https://login.tailscale.com/")).map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_the_next_step() {
        let on = json!({ "BackendState": "Running", "Self": { "DNSName": "mac.tail1.ts.net." } });
        let site = |proxy: &str| json!({ "TCP": { "443": { "HTTPS": true } }, "Web": { "mac.tail1.ts.net:443": { "Handlers": { "/": { "Proxy": proxy } } } } });
        let ours = site("http://127.0.0.1:47821");

        assert_eq!(read(&json!({ "BackendState": "Stopped" }), &ours, "127.0.0.1:47821"), Tailnet::Off);
        assert_eq!(read(&Value::Null, &Value::Null, "127.0.0.1:47821"), Tailnet::Off);
        assert_eq!(read(&json!({ "BackendState": "NeedsLogin" }), &Value::Null, "127.0.0.1:47821"), Tailnet::SignedOut);
        assert_eq!(read(&on, &json!({}), "127.0.0.1:47821"), Tailnet::Unshared);
        assert_eq!(read(&on, &ours, "127.0.0.1:47821"), Tailnet::Ready { url: "https://mac.tail1.ts.net".into() });
        assert_eq!(read(&on, &site("http://127.0.0.1:478210"), "127.0.0.1:47821"), Tailnet::Taken);
        assert_eq!(read(&on, &site("http://127.0.0.1:3000"), "127.0.0.1:47821"), Tailnet::Taken);
        assert_eq!(read(&on, &json!({ "TCP": { "443": { "TCPForward": "127.0.0.1:47821" } } }), "127.0.0.1:47821"), Tailnet::Taken);

        let mut public = ours;
        public["AllowFunnel"] = json!({ "mac.tail1.ts.net:443": true });
        assert_eq!(read(&on, &public, "127.0.0.1:47821"), Tailnet::Public);
    }

    #[test]
    fn opens_only_tailscales_own_page() {
        assert_eq!(consent_url("  https://login.tailscale.com/f/serve?node=n1"), Some("https://login.tailscale.com/f/serve?node=n1".into()));
        assert_eq!(consent_url("see https://login.tailscale.com.evil.test/"), None);
    }
}
