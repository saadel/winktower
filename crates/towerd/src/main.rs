//! `towerd` — run Agent Tower without the tray (servers, SSH boxes, debugging),
//! and install/remove the hooks that point agents at it.

use std::path::PathBuf;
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
    match cli.cmd.unwrap_or(Cmd::Serve { approval_timeout: 590 }) {
        Cmd::Serve { approval_timeout } => serve(&cli.addr, approval_timeout).await,
        Cmd::Hooks { agent: AgentArg::Opencode, install: inst, uninstall } => {
            let resolve = |p: std::path::PathBuf| {
                if p.as_os_str() == "default" { install::opencode_plugin_path().unwrap_or(p) } else { p }
            };
            if let Some(path) = inst.map(resolve) {
                install::set_file(&path, install::OPENCODE_PLUGIN, true)?;
                println!("installed opencode plugin at {}", path.display());
            } else if let Some(path) = uninstall.map(resolve) {
                install::set_file(&path, install::OPENCODE_PLUGIN, false)?;
                println!("removed opencode plugin at {}", path.display());
            } else {
                print!("{}", install::OPENCODE_PLUGIN);
            }
            Ok(())
        }
        Cmd::Hooks { agent, install: inst, uninstall } => {
            let (hooks, slug) = match agent {
                AgentArg::Opencode => unreachable!("handled above"),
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

async fn serve(addr: &str, approval_timeout: u64) -> anyhow::Result<()> {
    let store = Store::new();
    store.devices.load(&tower_core::data_dir());
    let token_file = tower_core::data_dir().join(tower_core::devices::LOCAL_TOKEN_FILE);
    let cfg = server::Config {
        addr: addr.parse()?,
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
