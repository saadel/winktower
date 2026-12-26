//! `towerd` — run Winktower without the tray (servers, SSH boxes, debugging),
//! and install/remove the hooks that point agents at it.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::Context;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use tower_core::{install, server, Agent, Store, TowerEvent};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    /// Address to listen on / point hooks at.
    #[arg(long, env = "TOWER_ADDR", default_value = tower_core::DEFAULT_ADDR, global = true)]
    addr: String,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Run the daemon (default).
    Serve {
        /// Seconds a permission request waits before falling back to the agent's own prompt.
        #[arg(long, default_value_t = 590)]
        approval_timeout: u64,
        /// Port for the direct LAN HTTPS listener (pinned self-signed TLS).
        #[arg(long, default_value_t = tower_core::pairing::DEFAULT_LAN_PORT)]
        lan_port: u16,
        /// Disable the direct LAN HTTPS listener (Tailscale/loopback only).
        #[arg(long, default_value_t = false)]
        no_lan: bool,
    },
    /// Wire (or inspect) agent hooks so agents report to towerd.
    Connect {
        /// Agent to connect (`claude`, `codex`, `opencode`, `antigravity`, `hermes`).
        agent: Option<AgentArg>,
        /// Connect (or disconnect with `--disconnect`) all supported agents.
        #[arg(long, conflicts_with_all = ["agent", "status"])]
        all: bool,
        /// Show which agents are currently wired.
        #[arg(long, conflicts_with_all = ["agent", "all"])]
        status: bool,
        /// Remove Winktower hooks instead of adding them.
        #[arg(long, conflicts_with = "status")]
        disconnect: bool,
    },
    /// Pair a phone or browser with the running daemon (single-use QR link + countdown).
    Pair {
        /// What the device is called in `/api/devices`.
        #[arg(long, default_value = "")]
        name: String,
        /// Generate a universal browser URL (`https://<host>/pair?tok=...`, default).
        #[arg(long, conflicts_with = "ios")]
        browser: bool,
        /// Generate a native iOS app deep link (`winktower://pair?v=1&...`, pinned TLS).
        #[arg(long, conflicts_with = "browser")]
        ios: bool,
        /// Render a compact Unicode QR code in the terminal (auto-enabled on a TTY).
        #[arg(long)]
        qr: bool,
        /// Print the link/QR and exit immediately instead of waiting for pairing.
        #[arg(long, default_value_t = false)]
        no_wait: bool,
    },
    /// List paired devices on the running daemon.
    Devices,
    /// Revoke a paired device by id.
    Revoke {
        /// Device UUID from `towerd devices`.
        id: String,
    },
    /// Check daemon health, transports, paired devices, agent hooks, and systemd status.
    Doctor,
    /// Send a simulated approval request and print the decision returned from your UI/phone.
    Test {
        /// Command to simulate in the approval card.
        #[arg(long, default_value = "rm -rf ./build")]
        cmd: String,
        /// Agent slug to simulate (`claude`, `codex`, `opencode`, `cursor`, `copilot`, ...).
        #[arg(long, default_value = "claude")]
        agent: String,
    },
    /// Print, install or remove the hook config for an agent.
    Hooks {
        agent: AgentArg,
        /// Merge into this settings file (e.g. ~/.claude/settings.json or ./.claude/settings.json).
        #[arg(long, conflicts_with = "uninstall")]
        install: Option<PathBuf>,
        /// Remove our entries from this settings file.
        #[arg(long)]
        uninstall: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum AgentArg {
    Claude,
    Codex,
    /// Writes a plugin file; `--install`/`--uninstall` take the plugin path (default:
    /// `~/.config/opencode/plugins/agent-tower.js` when given as `default`).
    Opencode,
    /// Merges shell/MCP and session lifecycle hooks into `~/.cursor/hooks.json`.
    Cursor,
    /// Writes a drop-in hook file (`~/.copilot/hooks/winktower.json`).
    Copilot,
    /// Writes the `agent-tower` entry into `~/.gemini/config/hooks.json`.
    Antigravity,
    /// Writes a plugin folder (`plugin.yaml` + `__init__.py`); `--install`/`--uninstall` take the
    /// plugin directory (default: `~/.hermes/plugins/agent-tower` when given as `default`).
    Hermes,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tower_core=info".into()),
        )
        .init();

    let cli = Cli::parse();
    match cli.cmd.unwrap_or(Cmd::Serve {
        approval_timeout: 590,
        lan_port: tower_core::pairing::DEFAULT_LAN_PORT,
        no_lan: false,
    }) {
        Cmd::Serve { approval_timeout, lan_port, no_lan } => {
            serve(&cli.addr, approval_timeout, (!no_lan).then_some(lan_port)).await
        }
        Cmd::Connect { agent, all, status, disconnect } => {
            connect(&cli.addr, agent, all, status, disconnect)
        }
        Cmd::Pair { name, browser: _, ios, qr, no_wait } => pair(&cli.addr, &name, ios, qr, no_wait),
        Cmd::Devices => list_devices(&cli.addr),
        Cmd::Revoke { id } => revoke_device(&cli.addr, &id),
        Cmd::Doctor => doctor(&cli.addr),
        Cmd::Test { cmd, agent } => test_approval(&cli.addr, &agent, &cmd),
        Cmd::Hooks { agent: AgentArg::Opencode, install: inst, uninstall } => {
            let plugin = install::opencode_plugin(&cli.addr);
            let resolve = |p: std::path::PathBuf| {
                if p.as_os_str() == "default" { install::opencode_plugin_path().unwrap_or(p) } else { p }
            };
            if let Some(path) = inst.map(resolve) {
                install::set_file(&path, &plugin, true)?;
                println!("installed opencode plugin at {}", path.display());
            } else if let Some(path) = uninstall.map(resolve) {
                install::set_file(&path, &plugin, false)?;
                println!("removed opencode plugin at {}", path.display());
            } else {
                print!("{plugin}");
            }
            Ok(())
        }
        Cmd::Hooks { agent: AgentArg::Antigravity, install: inst, uninstall } => {
            let hooks = install::antigravity_hooks(&cli.addr);
            if let Some(path) = inst {
                install::set_entry(&path, "agent-tower", Some(&hooks))?;
                println!("installed antigravity hooks into {}", path.display());
            } else if let Some(path) = uninstall {
                install::set_entry(&path, "agent-tower", None)?;
                println!("removed antigravity hooks from {}", path.display());
            } else {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "agent-tower": hooks }))?);
            }
            Ok(())
        }
        Cmd::Hooks { agent: AgentArg::Hermes, install: inst, uninstall } => {
            let resolve = |p: std::path::PathBuf| {
                if p.as_os_str() == "default" { install::hermes_plugin_dir().unwrap_or(p) } else { p }
            };
            if let Some(dir) = inst.map(resolve) {
                install::set_hermes_plugin(&dir, &cli.addr, true)?;
                println!("installed hermes plugin at {}", dir.display());
            } else if let Some(dir) = uninstall.map(resolve) {
                install::set_hermes_plugin(&dir, &cli.addr, false)?;
                println!("removed hermes plugin at {}", dir.display());
            } else {
                print!("{}", install::hermes_plugin(&cli.addr));
            }
            Ok(())
        }
        Cmd::Hooks { agent: AgentArg::Copilot, install: inst, uninstall } => {
            let file = install::copilot_hook_file(&cli.addr);
            let resolve = |p: std::path::PathBuf| {
                if p.as_os_str() == "default" { install::copilot_hook_path().unwrap_or(p) } else { p }
            };
            if let Some(path) = inst.map(resolve) {
                install::set_file(&path, &file, true)?;
                println!("installed copilot hooks at {}", path.display());
            } else if let Some(path) = uninstall.map(resolve) {
                install::set_file(&path, &file, false)?;
                println!("removed copilot hooks from {}", path.display());
            } else {
                print!("{file}");
            }
            Ok(())
        }
        Cmd::Hooks { agent, install: inst, uninstall } => {
            let (hooks, slug) = match agent {
                AgentArg::Opencode | AgentArg::Copilot | AgentArg::Antigravity | AgentArg::Hermes => unreachable!("handled above"),
                AgentArg::Claude => (install::claude_hooks(&cli.addr), "claude"),
                AgentArg::Codex => (install::codex_hooks(&cli.addr), "codex"),
                AgentArg::Cursor => (install::cursor_hooks(&cli.addr), "cursor"),
            };
            let marker = install::marker(&cli.addr, slug);
            if let Some(path) = inst {
                install::install(&path, &hooks, &marker)?;
                println!("installed {slug} hooks into {}", path.display());
            } else if let Some(path) = uninstall {
                install::uninstall(&path, &marker)?;
                println!("removed {slug} hooks from {}", path.display());
            } else {
                println!("{}", serde_json::to_string_pretty(&serde_json::json!({ "hooks": hooks }))?);
            }
            Ok(())
        }
    }
}

async fn serve(addr: &str, approval_timeout: u64, lan_port: Option<u16>) -> anyhow::Result<()> {
    let store = Store::new();
    store.devices.load(&tower_core::data_dir());
    let token_file = tower_core::data_dir().join(tower_core::devices::LOCAL_TOKEN_FILE);
    let lan_addr = lan_port.map(|port| std::net::SocketAddr::from(([0, 0, 0, 0], port)));
    let cfg = server::Config {
        addr: addr.parse()?,
        lan_addr,
        approval_timeout: Duration::from_secs(approval_timeout),
        ..Default::default()
    };

    // Headless: log what a UI would show, and how to answer from a shell.
    let mut rx = store.subscribe();
    let log_addr = addr.to_owned();
    let auth = format!("-H \"Authorization: Bearer $(cat '{}')\"", token_file.display());
    tokio::spawn(async move {
        while let Ok(ev) = rx.recv().await {
            if let TowerEvent::ApprovalRequested(a) = ev {
                tracing::info!(
                    "[{}] {} wants {}: {}\n  allow: curl -X POST {auth} -H 'Content-Type: application/json' -d '{{\"behavior\":\"allow\"}}' http://{addr}/api/approvals/{}\n  deny:  curl -X POST {auth} -H 'Content-Type: application/json' -d '{{\"behavior\":\"deny\"}}' http://{addr}/api/approvals/{}",
                    a.project, a.agent.label(), a.tool_name, a.summary, a.id, a.id,
                    addr = log_addr,
                    auth = auth,
                );
            }
        }
    });

    tokio::select! {
        r = server::serve(store, cfg) => r,
        _ = tokio::signal::ctrl_c() => Ok(()),
    }
}

/// Call the running local daemon with the token passed on stdin, never in argv.
fn api(addr: &str, method: &str, path: &str, body: Option<&str>) -> anyhow::Result<Vec<u8>> {
    let token = std::fs::read_to_string(tower_core::data_dir().join(tower_core::devices::LOCAL_TOKEN_FILE))
        .context("no API token yet: run `towerd serve` first")?;
    let mut cmd = Command::new("curl");
    cmd.args(["-sSf", "-X", method, "-H", "@-"]);
    if let Some(body) = body {
        cmd.args(["-H", "Content-Type: application/json", "-d", body]);
    }
    let mut curl = cmd
        .arg(format!("http://{addr}{path}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .context("running curl")?;
    writeln!(curl.stdin.take().context("curl stdin")?, "Authorization: Bearer {}", token.trim())?;
    let out = curl.wait_with_output()?;
    anyhow::ensure!(out.status.success(), "the daemon didn't answer at {addr}: is `towerd serve` running?");
    Ok(out.stdout)
}

fn test_hook_payload(cmd: &str) -> serde_json::Value {
    let cwd = std::env::current_dir()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "/tmp/winktower-test".into());
    serde_json::json!({
        "hook_event_name": "PermissionRequest",
        "session_id": "winktower-test",
        "cwd": cwd,
        "tool_name": "Bash",
        "tool_input": { "command": cmd, "description": "Simulated approval from `towerd test`" },
    })
}

fn format_test_decision(reply: &serde_json::Value) -> String {
    let d = &reply["hookSpecificOutput"]["decision"];
    match d["behavior"].as_str() {
        Some("allow") => "Allowed!".into(),
        Some("deny") => match d["message"].as_str().filter(|m| !m.is_empty()) {
            Some(msg) => format!("Denied (reason: {msg})"),
            None => "Denied.".into(),
        },
        _ => "Fell back to ask (answered in agent or timed out).".into(),
    }
}

fn test_approval(addr: &str, agent: &str, cmd: &str) -> anyhow::Result<()> {
    let payload = test_hook_payload(cmd).to_string();
    println!("Sending simulated approval ({agent}): {cmd}");
    println!("Waiting for Allow/Deny from the menu bar, iOS app, or Browser PWA…");
    let out = Command::new("curl")
        .args([
            "-sS",
            "--max-time",
            "600",
            "-X",
            "POST",
            "-H",
            "Content-Type: application/json",
            "-d",
            &payload,
        ])
        .arg(format!("http://{addr}/hooks/{agent}"))
        .output()
        .context("running curl")?;
    anyhow::ensure!(out.status.success(), "the daemon didn't answer at {addr}: is `towerd serve` running?");
    let reply: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    println!("{}", format_test_decision(&reply));
    Ok(())
}

fn doctor(addr: &str) -> anyhow::Result<()> {
    use tower_core::tailnet::{self, Tailnet};

    println!("Winktower doctor ({addr})");
    println!();

    // 1. Daemon reachability + transport info.
    let health = Command::new("curl")
        .args(["-sf", "--max-time", "2", &format!("http://{addr}/health")])
        .output()
        .is_ok_and(|o| o.status.success());
    if health {
        println!("  ✓ Daemon        reachable at http://{addr}");
    } else {
        println!("  ✗ Daemon        not reachable (start with `towerd serve` or systemd)");
    }

    if let Ok(raw) = api(addr, "GET", "/api/info", None) {
        if let Ok(info) = serde_json::from_slice::<serde_json::Value>(&raw) {
            if let Some(lan) = info["lan"].as_str() {
                let fp = info["fp"].as_str().unwrap_or("");
                let short_fp = if fp.len() >= 12 { format!(" (fp {}…)", &fp[..12]) } else { String::new() };
                println!("  ✓ Local Wi-Fi   {lan}{short_fp}");
            } else if info["lan_enabled"] == true {
                println!("  ! Local Wi-Fi   enabled, no LAN IP detected");
            } else {
                println!("  - Local Wi-Fi   disabled (--no-lan)");
            }
        }
    }

    match tailnet::check_addr(addr) {
        Tailnet::Ready { url } => println!("  ✓ Tailscale     {url}"),
        Tailnet::Public => println!("  ! Tailscale     EXPOSED via Funnel (`tailscale funnel reset`)"),
        Tailnet::Unshared => println!("  - Tailscale     installed, run `tailscale serve --bg http://{addr}`"),
        Tailnet::Off => println!("  - Tailscale     stopped"),
        Tailnet::SignedOut => println!("  - Tailscale     signed out"),
        Tailnet::Taken => println!("  ! Tailscale     serving another app on port 443"),
        Tailnet::Missing => println!("  - Tailscale     not installed (optional for remote access)"),
        Tailnet::Checking => println!("  - Tailscale     checking…"),
    }

    // 2. Paired devices.
    if let Ok(raw) = api(addr, "GET", "/api/devices", None) {
        if let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&raw) {
            let active = list.iter().filter(|d| d["revoked"] != true).count();
            let revoked = list.len() - active;
            println!("  {} Devices       {active} active, {revoked} revoked", if active > 0 { "✓" } else { "-" });
        }
    }

    // 3. Connected agent hooks.
    println!();
    println!("Agents:");
    for st in install::status_all(addr) {
        let (mark, detail) = match (st.installed, st.untrusted) {
            (true, true) => ("!", "connected (trust once inside Codex)"),
            (true, false) => ("✓", "connected"),
            (false, _) => ("-", "not connected"),
        };
        let path = st.path.as_deref().map(|p| p.display().to_string()).unwrap_or_default();
        println!("  {mark} {:<13} {detail:<38} {path}", st.agent.label());
    }

    // 4. Linux systemd user service & linger check.
    #[cfg(target_os = "linux")]
    {
        println!();
        println!("Systemd (user):");
        let active = Command::new("systemctl")
            .args(["--user", "is-active", "--quiet", "towerd"])
            .status()
            .is_ok_and(|s| s.success());
        println!("  {} Service       {}", if active { "✓" } else { "-" }, if active { "active" } else { "inactive" });
        if let Ok(user) = std::env::var("USER") {
            let linger = Command::new("loginctl")
                .args(["show-user", &user, "-p", "Linger", "--value"])
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                .unwrap_or_default();
            println!(
                "  {} Linger        {}",
                if linger == "yes" { "✓" } else { "-" },
                if linger == "yes" { "enabled" } else { "disabled (`loginctl enable-linger $USER`)" }
            );
        }
    }

    Ok(())
}

fn list_devices(addr: &str) -> anyhow::Result<()> {
    let out = api(addr, "GET", "/api/devices", None)?;
    let devices: Vec<serde_json::Value> = serde_json::from_slice(&out)?;
    if devices.is_empty() {
        println!("No paired devices.");
        return Ok(());
    }
    for d in devices {
        let id = d["id"].as_str().unwrap_or("?");
        let name = d["name"].as_str().unwrap_or("?");
        let status = if d["revoked"] == true { "revoked" } else { "active" };
        let seen = d["last_seen_at"].as_str().unwrap_or("never");
        println!("{id}  {status:7}  {name}  (last seen: {seen})");
    }
    Ok(())
}

fn revoke_device(addr: &str, id: &str) -> anyhow::Result<()> {
    api(addr, "DELETE", &format!("/api/devices/{id}"), None)?;
    println!("revoked {id}");
    Ok(())
}

impl AgentArg {
    fn to_agent(self) -> Agent {
        match self {
            AgentArg::Claude => Agent::ClaudeCode,
            AgentArg::Codex => Agent::Codex,
            AgentArg::Opencode => Agent::OpenCode,
            AgentArg::Cursor => Agent::Cursor,
            AgentArg::Copilot => Agent::Copilot,
            AgentArg::Antigravity => Agent::Antigravity,
            AgentArg::Hermes => Agent::Hermes,
        }
    }
}

fn connect(addr: &str, agent: Option<AgentArg>, all: bool, status: bool, disconnect: bool) -> anyhow::Result<()> {
    if status || (!all && agent.is_none()) {
        for st in install::status_all(addr) {
            let state = match (st.installed, st.untrusted) {
                (true, true) => "connected (untrusted — trust in Codex)",
                (true, false) => "connected",
                (false, _) => "not connected",
            };
            let where_ = st
                .path
                .as_deref()
                .map(|p| p.display().to_string())
                .unwrap_or_else(|| "unknown path".into());
            println!("{:<13} {:<38} {}", st.agent.label(), state, where_);
        }
        return Ok(());
    }

    let targets: Vec<Agent> = if all {
        install::CONNECTABLE.to_vec()
    } else {
        vec![agent.unwrap().to_agent()]
    };
    let on = !disconnect;
    for a in targets {
        let Some(path) = install::config_path(a) else {
            eprintln!("{:<13} skipped (no HOME directory found)", a.label());
            continue;
        };
        install::set_connected(a, &path, addr, on)?;
        let verb = if on { "connected" } else { "disconnected" };
        println!("{:<13} {verb} ({})", a.label(), path.display());
        if on && install::is_untrusted(a, &path, addr) {
            println!("  note: trust the Winktower hook once inside Codex so it runs.");
        }
    }
    Ok(())
}

/// Build either a universal browser URL (`--browser`, default) or a native iOS deep link (`--ios`).
fn format_pair_link(ios: bool, reply: &serde_json::Value) -> anyhow::Result<String> {
    if ios {
        return reply["uri"]
            .as_str()
            .map(str::to_owned)
            .context("no pairing uri in the reply");
    }
    let tok = reply["token"].as_str().context("no pairing token in the reply")?;
    let base = reply["ts"]
        .as_str()
        .or_else(|| reply["lan"].as_str())
        .context("no reachable transport (Tailscale or LAN) in the reply")?;
    let name = reply["name"].as_str().unwrap_or("computer");
    let enc_name: String = name
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    Ok(format!("{}/pair?tok={tok}&name={enc_name}", base.trim_end_matches('/')))
}

/// Render a compact Unicode QR code using half-blocks (`▀`, `▄`, `█`, ` `).
fn render_qr(link: &str) -> anyhow::Result<String> {
    let qr = qrcode::QrCode::with_error_correction_level(link, qrcode::EcLevel::L)?;
    Ok(qr.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build())
}

/// Asks the running daemon for an ephemeral QR pairing session (works on Local Wi-Fi and/or Tailscale).
/// The local API token goes to curl on stdin, never in its arguments.
fn pair(addr: &str, name: &str, ios: bool, force_qr: bool, no_wait: bool) -> anyhow::Result<()> {
    use tower_core::tailnet::{self, Tailnet};
    let ts_url = match tailnet::check_addr(addr) {
        Tailnet::Ready { url } => Some(url),
        Tailnet::Public => {
            eprintln!("warning: Tailscale Funnel is on — Winktower is exposed to the internet (`tailscale funnel reset`).");
            None
        }
        _ => None,
    };

    // Snapshot existing devices so we can detect when the phone completes the exchange.
    let before: std::collections::HashSet<String> = api(addr, "GET", "/api/devices", None)
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<serde_json::Value>>(&b).ok())
        .into_iter()
        .flatten()
        .filter_map(|d| d["id"].as_str().map(str::to_owned))
        .collect();

    let body = serde_json::json!({ "name": name, "ts": ts_url }).to_string();
    let out = api(addr, "POST", "/api/pair/ephemeral", Some(&body))?;
    let reply: serde_json::Value = serde_json::from_slice(&out)?;
    let lan = reply["lan"].as_str();
    let ts = reply["ts"].as_str();

    if ts.is_none() && lan.is_none() {
        anyhow::bail!(
            "no reachable transport detected.\nStart `towerd serve` without `--no-lan` for local Wi-Fi, or run:\n  sudo tailscale serve --bg http://{addr}"
        );
    }

    let link = format_pair_link(ios, &reply)?;
    let show_qr = force_qr || std::io::stdout().is_terminal();
    if show_qr {
        println!("{}", render_qr(&link)?);
    }
    if ios {
        println!("Scan with your iPhone Camera (Winktower iOS app, pinned TLS):");
    } else {
        println!("Scan with your phone camera (iOS or Android browser — no app install needed):");
    }
    if let Some(l) = lan {
        println!("  Local Wi-Fi  {l} (pinned TLS)");
    }
    if let Some(t) = ts {
        println!("  Tailscale    {t}");
    }
    println!("  Link         {link}");
    if ios {
        if let Some(fp) = reply["fp"].as_str() {
            println!("  Cert SHA-256 {}…{}", &fp[..12.min(fp.len())], &fp[fp.len().saturating_sub(8)..]);
        }
    }
    println!();

    if no_wait {
        println!("Works once, for 3 minutes.");
        return Ok(());
    }

    let deadline = std::time::Instant::now() + tower_core::devices::EPHEMERAL_TTL;
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            println!("\rPairing link expired. Run `towerd pair` for a new one.      ");
            return Ok(());
        }
        let secs = deadline.duration_since(now).as_secs();
        print!("\rWaiting for device… expires in {:02}:{:02}  (Ctrl-C to cancel)", secs / 60, secs % 60);
        let _ = std::io::stdout().flush();

        if let Ok(b) = api(addr, "GET", "/api/devices", None) {
            if let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&b) {
                if let Some(new_dev) = list.iter().find(|d| {
                    d["revoked"] != true
                        && d["id"].as_str().is_some_and(|id| !before.contains(id))
                }) {
                    let dev_name = new_dev["name"].as_str().unwrap_or("Device");
                    let dev_id = new_dev["id"].as_str().unwrap_or("?");
                    println!("\rPaired! {dev_name} ({dev_id})                                  ");
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pair_link_formats_browser_and_ios() {
        let reply = serde_json::json!({
            "token": "tok_123",
            "uri": "winktower://pair?v=1&name=vps&ts=https%3A%2F%2Fvps.ts.net&tok=tok_123",
            "name": "my vps",
            "ts": "https://vps.ts.net",
            "lan": "https://192.168.1.5:47822",
        });
        assert_eq!(
            format_pair_link(false, &reply).unwrap(),
            "https://vps.ts.net/pair?tok=tok_123&name=my%20vps"
        );
        assert_eq!(
            format_pair_link(true, &reply).unwrap(),
            "winktower://pair?v=1&name=vps&ts=https%3A%2F%2Fvps.ts.net&tok=tok_123"
        );

        let lan_only = serde_json::json!({
            "token": "tok_456",
            "name": "box",
            "lan": "https://10.0.0.9:47822",
        });
        assert_eq!(
            format_pair_link(false, &lan_only).unwrap(),
            "https://10.0.0.9:47822/pair?tok=tok_456&name=box"
        );
    }

    #[test]
    fn render_qr_emits_unicode_blocks() {
        let out = render_qr("https://vps.ts.net/pair?tok=abc&name=vps").unwrap();
        assert!(out.contains('▀') || out.contains('▄') || out.contains('█'));
    }

    #[test]
    fn test_payload_and_decision_formatting() {
        let p = test_hook_payload("rm -rf ./build");
        assert_eq!(p["hook_event_name"], "PermissionRequest");
        assert_eq!(p["tool_name"], "Bash");
        assert_eq!(p["tool_input"]["command"], "rm -rf ./build");

        assert_eq!(
            format_test_decision(&serde_json::json!({ "hookSpecificOutput": { "decision": { "behavior": "allow" } } })),
            "Allowed!"
        );
        assert_eq!(
            format_test_decision(&serde_json::json!({ "hookSpecificOutput": { "decision": { "behavior": "deny", "message": "Dry run only" } } })),
            "Denied (reason: Dry run only)"
        );
        assert!(format_test_decision(&serde_json::json!({})).contains("ask"));
    }
}
