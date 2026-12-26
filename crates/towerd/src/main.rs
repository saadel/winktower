//! `towerd` — run Winktower without the tray (servers, SSH boxes, debugging),
//! and install/remove the hooks that point agents at it.

use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

use anyhow::Context;
use std::time::Duration;

use clap::{Parser, Subcommand, ValueEnum};
use tower_core::{install, policy, server, Agent, PolicyEngine, PolicyMode, Store, TowerEvent};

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
    /// Manage the local auto-approve / guardrail policy (`rules.toml`).
    Policy {
        #[command(subcommand)]
        action: PolicyCmd,
    },
    /// Watch active sessions and answer approval requests interactively in the terminal.
    Watch,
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

#[derive(Subcommand)]
enum PolicyCmd {
    /// Write a well-commented starter `rules.toml` to `~/.config/winktower/rules.toml`.
    Init {
        /// Overwrite an existing `rules.toml`.
        #[arg(long, default_value_t = false)]
        force: bool,
    },
    /// Set the active policy mode (`ask`, `guardrail`, or `strict`).
    Mode {
        /// Mode to write into `rules.toml`.
        mode: PolicyModeArg,
    },
    /// Dry-run a command against the active policy rules and print which rule matched.
    Test {
        /// Command string to test.
        cmd: String,
        /// Agent slug to simulate (`claude`, `codex`, `opencode`, `cursor`, `copilot`, ...).
        #[arg(long, default_value = "claude")]
        agent: String,
        /// Tool name to simulate.
        #[arg(long, default_value = "Bash")]
        tool: String,
        /// Optional file path to include in `tool_input.file_path`.
        #[arg(long)]
        path: Option<String>,
    },
}

#[derive(Clone, Copy, ValueEnum)]
enum PolicyModeArg {
    Ask,
    Guardrail,
    Strict,
}

impl From<PolicyModeArg> for PolicyMode {
    fn from(v: PolicyModeArg) -> Self {
        match v {
            PolicyModeArg::Ask => PolicyMode::Ask,
            PolicyModeArg::Guardrail => PolicyMode::Guardrail,
            PolicyModeArg::Strict => PolicyMode::Strict,
        }
    }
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
        Cmd::Policy { action } => match action {
            PolicyCmd::Init { force } => {
                let path = policy::default_policy_path();
                policy::init_policy_file(&path, force)?;
                println!("wrote starter policy to {}", path.display());
                Ok(())
            }
            PolicyCmd::Mode { mode } => {
                let path = policy::resolve_policy_path();
                let m: PolicyMode = mode.into();
                policy::set_mode_in_file(&path, m)?;
                println!("set policy mode to {} ({})", m.label(), path.display());
                Ok(())
            }
            PolicyCmd::Test { cmd, agent, tool, path } => {
                let rules_path = policy::resolve_policy_path();
                let engine = PolicyEngine::from_path(rules_path.clone());
                let out = format_policy_test(&engine, &rules_path, &agent, &tool, &cmd, path.as_deref())?;
                println!("{out}");
                Ok(())
            }
        },
        Cmd::Watch => watch(&cli.addr),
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

#[derive(Debug, PartialEq, Eq)]
enum WatchAction {
    Allow,
    AllowAlways,
    Deny(Option<String>),
    Expand,
    Quit,
    Skip,
}

const QUICK_DENY: &[&str] = &["Explain first", "Dry run only", "Ask before editing"];

fn parse_watch_action(input: &str, can_always: bool) -> WatchAction {
    let s = input.trim();
    match s.to_ascii_lowercase().as_str() {
        "" | "y" | "yes" => WatchAction::Allow,
        "a" | "always" if can_always => WatchAction::AllowAlways,
        "e" | "expand" => WatchAction::Expand,
        "q" | "quit" => WatchAction::Quit,
        "n" | "no" => WatchAction::Deny(None),
        "1" => WatchAction::Deny(Some(QUICK_DENY[0].into())),
        "2" => WatchAction::Deny(Some(QUICK_DENY[1].into())),
        "3" => WatchAction::Deny(Some(QUICK_DENY[2].into())),
        _ => WatchAction::Skip,
    }
}

fn format_approval_block(a: &serde_json::Value, color: bool) -> String {
    let agent = a["agent"].as_str().unwrap_or("agent");
    let project = a["project"].as_str().unwrap_or("project");
    let tool = a["tool_name"].as_str().unwrap_or("tool");
    let summary = a["summary"].as_str().unwrap_or("");
    let badge = match a["risk"].as_str() {
        Some("high") if color => " \x1b[31m[HIGH RISK]\x1b[0m",
        Some("high") => " [HIGH RISK]",
        Some("medium") if color => " \x1b[33m[MEDIUM]\x1b[0m",
        Some("medium") => " [MEDIUM]",
        _ => "",
    };
    let head = if color {
        format!("\x1b[1m{project}\x1b[0m · {agent} · {tool}{badge}")
    } else {
        format!("{project} · {agent} · {tool}{badge}")
    };
    format!("{head}\n  {summary}")
}

fn watch(addr: &str) -> anyhow::Result<()> {
    let color = std::io::stdout().is_terminal();
    let interactive = std::io::stdin().is_terminal();
    let mut rev: Option<u64> = None;
    let mut seen_sessions = String::new();
    let stdin = std::io::stdin();

    println!("Watching Winktower at http://{addr} (Ctrl-C or q to quit)");
    loop {
        let path = match rev {
            Some(r) => format!("/api/state?since={r}&wait=20"),
            None => "/api/state".into(),
        };
        let raw = api(addr, "GET", &path, None)?;
        let snap: serde_json::Value = serde_json::from_slice(&raw)?;
        rev = snap["rev"].as_u64();

        if let Some(sessions) = snap["sessions"].as_array() {
            let line = sessions
                .iter()
                .map(|s| format!("{}({})", s["project"].as_str().unwrap_or("?"), s["state"].as_str().unwrap_or("?")))
                .collect::<Vec<_>>()
                .join(", ");
            if !line.is_empty() && line != seen_sessions {
                println!("Sessions: {line}");
                seen_sessions = line;
            }
        }

        let Some(approvals) = snap["approvals"].as_array() else { continue };
        for a in approvals {
            let Some(id) = a["id"].as_str() else { continue };
            let can_always = a["always_label"].as_str().is_some_and(|s| !s.is_empty());
            println!("\n{}", format_approval_block(a, color));
            if !interactive {
                continue;
            }
            loop {
                let always_hint = if can_always { " / [a]lways" } else { "" };
                print!("[y/Enter] allow{always_hint} / [n] deny / [1-3] quick-deny / [e] expand / [q] quit: ");
                let _ = std::io::stdout().flush();
                let mut buf = String::new();
                if stdin.read_line(&mut buf)? == 0 {
                    return Ok(());
                }
                match parse_watch_action(&buf, can_always) {
                    WatchAction::Allow => {
                        api(addr, "POST", &format!("/api/approvals/{id}"), Some(r#"{"behavior":"allow"}"#))?;
                        println!("  -> allowed");
                        break;
                    }
                    WatchAction::AllowAlways => {
                        api(addr, "POST", &format!("/api/approvals/{id}"), Some(r#"{"behavior":"allow_always"}"#))?;
                        println!("  -> allowed always");
                        break;
                    }
                    WatchAction::Deny(preset) => {
                        let msg = match preset {
                            Some(m) => Some(m),
                            None => {
                                print!("  Reason (optional, or 1={} / 2={} / 3={}): ", QUICK_DENY[0], QUICK_DENY[1], QUICK_DENY[2]);
                                let _ = std::io::stdout().flush();
                                let mut r = String::new();
                                stdin.read_line(&mut r)?;
                                match r.trim() {
                                    "" => None,
                                    "1" => Some(QUICK_DENY[0].into()),
                                    "2" => Some(QUICK_DENY[1].into()),
                                    "3" => Some(QUICK_DENY[2].into()),
                                    other => Some(other.to_owned()),
                                }
                            }
                        };
                        let body = match msg {
                            Some(m) => serde_json::json!({ "behavior": "deny", "message": m }).to_string(),
                            None => r#"{"behavior":"deny"}"#.into(),
                        };
                        api(addr, "POST", &format!("/api/approvals/{id}"), Some(&body))?;
                        println!("  -> denied");
                        break;
                    }
                    WatchAction::Expand => {
                        println!("{}", serde_json::to_string_pretty(&a["tool_input"]).unwrap_or_default());
                    }
                    WatchAction::Quit => return Ok(()),
                    WatchAction::Skip => continue,
                }
            }
        }
    }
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

fn format_policy_test(
    engine: &PolicyEngine,
    rules_path: &std::path::Path,
    agent_slug: &str,
    tool: &str,
    cmd: &str,
    file_path: Option<&str>,
) -> anyhow::Result<String> {
    let agent = Agent::from_slug(agent_slug)
        .ok_or_else(|| anyhow::anyhow!("unknown agent slug {agent_slug:?}"))?;
    let mut input = serde_json::json!({ "command": cmd });
    if let Some(fp) = file_path {
        input["file_path"] = serde_json::json!(fp);
    }
    let verdict = engine.evaluate(agent, tool, cmd, &input);
    let risk = match verdict.risk {
        tower_core::Risk::Normal => "normal",
        tower_core::Risk::Medium => "medium",
        tower_core::Risk::High => "high",
    };
    let decision = match &verdict.decision {
        tower_core::Decision::Allow if verdict.auto => "AUTO-ALLOW",
        tower_core::Decision::Deny { .. } if verdict.auto => "AUTO-DENY",
        _ => "ASK",
    };
    let matched = match &verdict.matched {
        Some(m) => {
            let reason = m
                .reason
                .as_deref()
                .map(|r| format!("  reason: {r}"))
                .unwrap_or_default();
            format!("rule #{} ({} — {}){reason}", m.index, m.action.as_str(), m.summary)
        }
        None => format!("no rule matched (mode = {})", verdict.mode.as_str()),
    };
    let src = if rules_path.exists() {
        rules_path.display().to_string()
    } else {
        format!("{} (missing; using default Ask mode)", rules_path.display())
    };
    Ok(format!(
        "Decision: {decision}\nMode:     {}\nRisk:     {risk}\nMatch:    {matched}\nRules:    {src}",
        verdict.mode.label()
    ))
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

    // 2. Active policy mode.
    let policy_path = policy::resolve_policy_path();
    let local_mode = PolicyEngine::from_path(policy_path.clone()).mode();
    let mode_detail = if policy_path.exists() {
        format!("{} ({})", local_mode.label(), policy_path.display())
    } else {
        format!("{} (default; run `towerd policy init`)", local_mode.label())
    };
    println!("  ✓ Policy        {mode_detail}");

    // 3. Paired devices.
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

    #[test]
    fn watch_formats_and_parses_actions() {
        let a = serde_json::json!({
            "project": "web",
            "agent": "claude",
            "tool_name": "Bash",
            "risk": "high",
            "summary": "rm -rf ./build",
        });
        let plain = format_approval_block(&a, false);
        assert!(plain.contains("[HIGH RISK]"));
        assert!(plain.contains("rm -rf ./build"));
        assert!(format_approval_block(&a, true).contains("\x1b[31m"));

        assert_eq!(parse_watch_action("", false), WatchAction::Allow);
        assert_eq!(parse_watch_action("y\n", false), WatchAction::Allow);
        assert_eq!(parse_watch_action("a", false), WatchAction::Skip);
        assert_eq!(parse_watch_action("a", true), WatchAction::AllowAlways);
        assert_eq!(parse_watch_action("n", true), WatchAction::Deny(None));
        assert_eq!(parse_watch_action("1", false), WatchAction::Deny(Some("Explain first".into())));
        assert_eq!(parse_watch_action("2", false), WatchAction::Deny(Some("Dry run only".into())));
        assert_eq!(parse_watch_action("3", false), WatchAction::Deny(Some("Ask before editing".into())));
        assert_eq!(parse_watch_action("e", false), WatchAction::Expand);
        assert_eq!(parse_watch_action("q", false), WatchAction::Quit);
    }

    #[test]
    fn policy_test_output_reports_rule_and_guardrail_verdicts() {
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("wt-cli-policy-{}-{stamp}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("rules.toml");
        policy::init_policy_file(&path, true).unwrap();
        let engine = PolicyEngine::from_path(path.clone());

        let allow = format_policy_test(&engine, &path, "claude", "Bash", "cargo test --workspace", None).unwrap();
        assert!(allow.contains("Decision: AUTO-ALLOW"));
        assert!(allow.contains("Mode:     Guardrail"));
        assert!(allow.contains("rule #5"));

        let deny = format_policy_test(&engine, &path, "claude", "Bash", "cat .env", None).unwrap();
        assert!(deny.contains("Decision: AUTO-DENY"));
        assert!(deny.contains("rule #1"));
        assert!(deny.contains(".env files are protected"));

        let ask = format_policy_test(&engine, &path, "claude", "Bash", "sudo apt update", None).unwrap();
        assert!(ask.contains("Decision: ASK"));
        assert!(ask.contains("Risk:     high"));

        policy::set_mode_in_file(&path, PolicyMode::Strict).unwrap();
        let strict_engine = PolicyEngine::from_path(path.clone());
        assert_eq!(strict_engine.mode(), PolicyMode::Strict);
        let strict_unmatched = format_policy_test(&strict_engine, &path, "claude", "Bash", "ls -la", None).unwrap();
        assert!(strict_unmatched.contains("Decision: ASK"));
        assert!(strict_unmatched.contains("Mode:     Strict"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
