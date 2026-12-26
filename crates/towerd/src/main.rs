//! `towerd` — run Winktower without the tray (servers, SSH boxes, debugging),
//! and install/remove the hooks that point agents at it.

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::Context;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use tower_core::{install, server, Store, TowerEvent};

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
    /// Pair a phone with the running daemon: prints a QR code, link, and live countdown.
    Pair {
        /// What the phone is called in `/api/devices`.
        #[arg(long, default_value = "")]
        name: String,
        /// Print the QR code and exit immediately instead of waiting for the phone.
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
        Cmd::Pair { name, no_wait } => pair(&cli.addr, &name, no_wait),
        Cmd::Devices => list_devices(&cli.addr),
        Cmd::Revoke { id } => revoke_device(&cli.addr, &id),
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
        Cmd::Hooks { agent, install: inst, uninstall } => {
            let (hooks, slug) = match agent {
                AgentArg::Opencode | AgentArg::Antigravity | AgentArg::Hermes => unreachable!("handled above"),
                AgentArg::Claude => (install::claude_hooks(&cli.addr), "claude"),
                AgentArg::Codex => (install::codex_hooks(&cli.addr), "codex"),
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

/// Asks the running daemon for an ephemeral QR pairing session (works on Local Wi-Fi and/or Tailscale).
/// The local API token goes to curl on stdin, never in its arguments.
fn pair(addr: &str, name: &str, no_wait: bool) -> anyhow::Result<()> {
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
    let uri = reply["uri"].as_str().context("no pairing uri in the reply")?;
    let lan = reply["lan"].as_str();
    let ts = reply["ts"].as_str();

    if ts.is_none() && lan.is_none() {
        anyhow::bail!(
            "no reachable transport detected.\nStart `towerd serve` without `--no-lan` for local Wi-Fi, or run:\n  sudo tailscale serve --bg http://{addr}"
        );
    }

    let qr = qrcode::QrCode::with_error_correction_level(uri, qrcode::EcLevel::L)?;
    println!("{}", qr.render::<qrcode::render::unicode::Dense1x2>().quiet_zone(true).build());
    println!("Scan with the Winktower app on your phone:");
    if let Some(l) = lan {
        println!("  Local Wi-Fi  {l} (pinned TLS)");
    }
    if let Some(t) = ts {
        println!("  Tailscale    {t}");
    }
    println!("  Link         {uri}");
    if let Some(fp) = reply["fp"].as_str() {
        println!("  Cert SHA-256 {}…{}", &fp[..12.min(fp.len())], &fp[fp.len().saturating_sub(8)..]);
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
        print!("\rWaiting for phone… expires in {:02}:{:02}  (Ctrl-C to cancel)", secs / 60, secs % 60);
        let _ = std::io::stdout().flush();

        if let Ok(b) = api(addr, "GET", "/api/devices", None) {
            if let Ok(list) = serde_json::from_slice::<Vec<serde_json::Value>>(&b) {
                if let Some(new_dev) = list.iter().find(|d| {
                    d["revoked"] != true
                        && d["id"].as_str().is_some_and(|id| !before.contains(id))
                }) {
                    let dev_name = new_dev["name"].as_str().unwrap_or("Phone");
                    let dev_id = new_dev["id"].as_str().unwrap_or("?");
                    println!("\rPaired! {dev_name} ({dev_id})                                  ");
                    return Ok(());
                }
            }
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}
