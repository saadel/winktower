//! Winktower core.
//!
//! Coding agents (Claude Code, Codex, ...) call into the daemon through their hook
//! systems. An [`adapters::Adapter`] turns each agent's raw hook payload into a
//! [`model::HookEvent`]; the [`store::Store`] keeps live session state and the
//! approvals that are waiting on a human; [`server`] exposes it all over HTTP on
//! localhost. Both the headless `towerd` binary and the tray app embed this crate.

pub mod adapters;
pub mod devices;
pub mod install;
pub mod model;
pub mod pairing;
pub mod policy;
pub mod push;
pub mod server;
pub mod store;
pub mod tailnet;
pub mod tls;

pub use model::{Agent, Approval, Choice, Decision, DeviceRef, HistoryEntry, Outcome, Question, Risk, Session, SessionState, Snapshot, TowerEvent};
pub use policy::{PolicyEngine, PolicyMode};
pub use store::Store;

/// Default address the daemon listens on. Loopback only.
pub const DEFAULT_ADDR: &str = "127.0.0.1:47821";

/// Where settings, history and paired devices are saved. Keeps the app's first name, as do the
/// bundle ids and hook files: renaming them would lose pairings and connections.
pub fn data_dir() -> std::path::PathBuf {
    use std::path::PathBuf;
    let base = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    if cfg!(target_os = "macos") {
        base.join("Library/Application Support/Agent Tower")
    } else if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or(base).join("Agent Tower")
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| base.join(".local/share"))
            .join("agent-tower")
    }
}
