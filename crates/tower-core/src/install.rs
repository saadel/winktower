//! Generate and merge hook config so agents report to the daemon.
//!
//! Every entry we write is recognizable by its URL containing `/hooks/<agent>`
//! on our address, so `uninstall` removes exactly what we added.

use std::path::{Path, PathBuf};

use anyhow::Context;
use serde_json::{json, Map, Value};

use crate::model::Agent;

/// Agents offered by one-click Connect (Mac Settings and `towerd connect`).
pub const CONNECTABLE: [Agent; 7] = [
    Agent::ClaudeCode,
    Agent::Codex,
    Agent::OpenCode,
    Agent::Cursor,
    Agent::Copilot,
    Agent::Antigravity,
    Agent::Hermes,
];

/// Status of one agent's hook wiring.
#[derive(Debug, Clone)]
pub struct AgentStatus {
    pub agent: Agent,
    pub path: Option<PathBuf>,
    pub installed: bool,
    pub untrusted: bool,
}

/// User home directory across Unix (`$HOME`) and Windows (`%USERPROFILE%`).
fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// The user-wide config file or plugin directory Connect writes for `agent`.
pub fn config_path(agent: Agent) -> Option<PathBuf> {
    match agent {
        Agent::OpenCode => opencode_plugin_path(),
        Agent::Copilot => copilot_hook_path(),
        Agent::Codex => codex_hook_path(),
        Agent::Cursor => home_dir().map(|h| h.join(".cursor/hooks.json")),
        Agent::Antigravity => home_dir().map(|h| h.join(".gemini/config/hooks.json")),
        Agent::Hermes => hermes_plugin_dir(),
        _ => home_dir().map(|h| h.join(".claude/settings.json")),
    }
}

/// True when `agent` is wired to `addr` at `path`.
pub fn is_connected(agent: Agent, path: &Path, addr: &str) -> bool {
    match agent {
        Agent::OpenCode | Agent::Copilot => path.exists(),
        Agent::Hermes => path.join("__init__.py").exists(),
        _ => is_installed(path, &marker(addr, agent.slug())),
    }
}

/// True when `agent` is installed at `path` but still needs manual trust (Codex).
pub fn is_untrusted(agent: Agent, path: &Path, addr: &str) -> bool {
    agent == Agent::Codex && !codex_trusts(path, &marker(addr, agent.slug()))
}

/// Connect (`on = true`) or disconnect (`on = false`) `agent` at `path`, targeting `addr`.
/// Idempotent and preserves existing user settings.
pub fn set_connected(agent: Agent, path: &Path, addr: &str, on: bool) -> anyhow::Result<()> {
    let m = marker(addr, agent.slug());
    match (agent, on) {
        (Agent::OpenCode, on) => set_file(path, &opencode_plugin(addr), on),
        (Agent::Copilot, on) => set_file(path, &copilot_hook_file(addr), on),
        (Agent::Hermes, on) => set_hermes_plugin(path, addr, on),
        (Agent::Antigravity, on) => {
            let hooks = on.then(|| antigravity_hooks(addr));
            set_entry(path, "agent-tower", hooks.as_ref())
        }
        (Agent::Codex, true) => install(path, &codex_hooks(addr), &m),
        (Agent::Cursor, true) => install(path, &cursor_hooks(addr), &m),
        (_, true) => install(path, &claude_hooks(addr), &m),
        (_, false) => uninstall(path, &m),
    }
}

/// Inspect connection status for all [`CONNECTABLE`] agents.
pub fn status_all(addr: &str) -> Vec<AgentStatus> {
    CONNECTABLE
        .iter()
        .map(|&agent| {
            let path = config_path(agent);
            let installed = path.as_deref().is_some_and(|p| is_connected(agent, p, addr));
            let untrusted = installed && path.as_deref().is_some_and(|p| is_untrusted(agent, p, addr));
            AgentStatus { agent, path, installed, untrusted }
        })
        .collect()
}

/// Claude Code events we subscribe to.
const CLAUDE_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Notification",
    "Stop",
    "SessionEnd",
];

/// Codex events we subscribe to.
const CODEX_EVENTS: &[&str] = &[
    "SessionStart",
    "UserPromptSubmit",
    "PreToolUse",
    "PostToolUse",
    "PermissionRequest",
    "Stop",
    "SessionEnd",
];

/// `hooks` object for Claude Code settings.json. Uses native HTTP hooks — no
/// helper binary. If the daemon isn't running the hook fails open and Claude
/// behaves as if it weren't installed.
pub fn claude_hooks(addr: &str) -> Value {
    let url = format!("http://{addr}/hooks/claude");
    let mut hooks = Map::new();
    for ev in CLAUDE_EVENTS {
        // Only permission requests block; everything else should be instant.
        let timeout = if *ev == "PermissionRequest" { 600 } else { 5 };
        hooks.insert(
            ev.to_string(),
            json!([{ "matcher": "", "hooks": [{ "type": "http", "url": url, "timeout": timeout }] }]),
        );
    }
    Value::Object(hooks)
}

/// `hooks` object for Codex's `~/.codex/hooks.json` (Claude-format events, command hooks only).
/// Codex caps `SessionEnd` at 3 s; only `PermissionRequest` waits for a decision.
pub fn codex_hooks(addr: &str) -> Value {
    let cmd = curl_hook(addr, "codex", "{}");
    let mut hooks = Map::new();
    for ev in CODEX_EVENTS {
        let timeout = if *ev == "PermissionRequest" { 600 } else { 3 };
        hooks.insert(
            ev.to_string(),
            json!([{ "matcher": "", "hooks": [{ "type": "command", "command": cmd, "timeout": timeout }] }]),
        );
    }
    Value::Object(hooks)
}

/// Where Codex loads user hooks from (`$CODEX_HOME/hooks.json`, default `~/.codex/hooks.json`).
pub fn codex_hook_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("CODEX_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".codex")))?;
    Some(home.join("hooks.json"))
}

/// Whether Codex has been told to trust our permission hook in `hooks_json`; it skips hooks
/// until then. Codex keeps that next to it, in config.toml, under `"<file>:<event>:<group>:<hook>"`.
pub fn codex_trusts(hooks_json: &Path, marker: &str) -> bool {
    let groups = read_json(hooks_json).unwrap_or_default();
    let ours = groups["hooks"]["PermissionRequest"].as_array().and_then(|g| g.iter().position(|g| is_ours(g, marker)));
    let config = std::fs::read_to_string(hooks_json.with_file_name("config.toml")).unwrap_or_default();
    ours.is_some_and(|i| {
        let key = format!("hooks.state.\"{}:permission_request:{i}:0\"]", hooks_json.display());
        config.split("\n[").any(|t| t.trim_start_matches('[').starts_with(&key) && t.contains("trusted_hash") && !t.contains("enabled = false"))
    })
}

/// The curl pipe for agents that only run command hooks: our marker URL, a wait longer than
/// our 590 s hand-back, and `fallback` printed when Winktower is down or errors.
fn curl_hook(addr: &str, slug: &str, fallback: &str) -> String {
    format!(
        "curl -sf --max-time 600 -X POST -H 'Content-Type: application/json' \
         --data-binary @- http://{addr}/hooks/{slug} || echo '{fallback}'"
    )
}

/// `hooks` object for Cursor's `~/.cursor/hooks.json`: shell and MCP calls plus session
/// lifecycle events. `failClosed` blocks on a crash instead of running the command; Winktower
/// down still means `ask`.
pub fn cursor_hooks(addr: &str) -> Value {
    let gate = json!([{ "command": curl_hook(addr, "cursor", r#"{"permission":"ask"}"#), "timeout": 600, "failClosed": true }]);
    let info = json!([{ "command": curl_hook_short(addr, "cursor", "{}"), "timeout": 5 }]);
    json!({
        "beforeShellExecution": gate,
        "beforeMCPExecution": gate,
        "sessionStart": info,
        "beforeSubmitPrompt": info,
        "stop": info,
    })
}

fn curl_hook_short(addr: &str, slug: &str, fallback: &str) -> String {
    format!(
        "curl -sf --max-time 5 -X POST -H 'Content-Type: application/json' \
         --data-binary @- http://{addr}/hooks/{slug} || echo '{fallback}'"
    )
}

/// Copilot CLI drop-in hook file (`${COPILOT_HOME:-~/.copilot}/hooks/winktower.json`).
/// Uses camelCase lifecycle events (`preToolUse`, `postToolUse`, `sessionStart`, `sessionEnd`,
/// `userPromptSubmitted`) so Copilot CLI tracks sessions and asks Winktower on tool use.
pub fn copilot_hook_file(addr: &str) -> String {
    let info = json!([{ "type": "command", "bash": curl_hook_short(addr, "copilot", "{}"), "timeoutSec": 5 }]);
    let doc = json!({
        "version": 1,
        "hooks": {
            "preToolUse": [{
                "type": "command",
                "matcher": "Bash|Write|Edit|WebFetch",
                "bash": curl_hook(addr, "copilot", "{}"),
                "timeoutSec": 600,
            }],
            "postToolUse": info,
            "sessionStart": info,
            "sessionEnd": info,
            "userPromptSubmitted": info,
        }
    });
    serde_json::to_string_pretty(&doc).unwrap() + "\n"
}

/// Where Copilot loads user hooks from (`$COPILOT_HOME/hooks/winktower.json`, default `~/.copilot/hooks/winktower.json`).
pub fn copilot_hook_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("COPILOT_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".copilot")))?;
    Some(home.join("hooks/winktower.json"))
}

/// Antigravity's `hooks.json` maps hook names to events; ours is the `agent-tower` entry.
/// Tools that change things only; reads and searches are left to Antigravity.
pub fn antigravity_hooks(addr: &str) -> Value {
    json!({ "PreToolUse": [{
        "matcher": "run_command|write_file|edit_file|call_mcp_tool|mcp_.*",
        "hooks": [{ "type": "command", "command": curl_hook(addr, "antigravity", r#"{"decision":"allow"}"#), "timeout": 600 }],
    }] })
}

/// Set (or remove) one top-level `name` entry of a JSON file, keeping the rest. `.bak` as `install`.
pub fn set_entry(path: &Path, name: &str, value: Option<&Value>) -> anyhow::Result<()> {
    let mut doc = read_json(path)?;
    let obj = doc.as_object_mut().context("file is not a JSON object")?;
    match value {
        Some(v) => obj.insert(name.to_owned(), v.clone()),
        None => obj.remove(name),
    };
    write_json(path, &doc)
}

fn is_ours(entry: &Value, marker: &str) -> bool {
    entry.to_string().contains(marker)
}

/// Merge our hooks into a settings file (created if missing). Idempotent.
/// Writes a `.bak` copy of the previous file first. Cursor's file also needs `"version": 1`.
pub fn install(settings_path: &Path, ours: &Value, marker: &str) -> anyhow::Result<()> {
    let mut doc = read_json(settings_path)?;
    let obj = doc.as_object_mut().context("settings file is not a JSON object")?;
    if ours.get("beforeShellExecution").is_some() {
        obj.entry("version").or_insert(json!(1));
    }
    let hooks = obj.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().context("`hooks` is not an object")?;
    for (event, groups) in ours.as_object().unwrap() {
        let list = hooks.entry(event.clone()).or_insert_with(|| json!([]));
        let list = list.as_array_mut().context("hook event is not an array")?;
        list.retain(|g| !is_ours(g, marker));
        list.extend(groups.as_array().unwrap().iter().cloned());
    }
    write_json(settings_path, &doc)
}

/// Remove every hook entry we added. Leaves the rest of the file alone.
pub fn uninstall(settings_path: &Path, marker: &str) -> anyhow::Result<()> {
    let mut doc = read_json(settings_path)?;
    if let Some(hooks) = doc.get_mut("hooks").and_then(Value::as_object_mut) {
        for list in hooks.values_mut() {
            if let Some(list) = list.as_array_mut() {
                list.retain(|g| !is_ours(g, marker));
            }
        }
        hooks.retain(|_, v| v.as_array().map_or(true, |a| !a.is_empty()));
    }
    write_json(settings_path, &doc)
}

/// Whether a settings file has our hooks (by `marker`). Missing or unreadable means no.
pub fn is_installed(settings_path: &Path, marker: &str) -> bool {
    std::fs::read_to_string(settings_path).is_ok_and(|s| s.contains(marker))
}

/// The OpenCode plugin, written as a file into OpenCode's plugin folder.
pub const OPENCODE_PLUGIN: &str = include_str!("../assets/opencode-plugin.js");

/// The OpenCode plugin pointed at `addr`.
pub fn opencode_plugin(addr: &str) -> String {
    OPENCODE_PLUGIN.replace(crate::DEFAULT_ADDR, addr)
}

/// Where OpenCode loads user plugins from (`$XDG_CONFIG_HOME/opencode/plugins`).
pub fn opencode_plugin_path() -> Option<std::path::PathBuf> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| if cfg!(windows) { std::env::var_os("APPDATA").map(std::path::PathBuf::from) } else { None })
        .or_else(|| home_dir().map(|h| h.join(".config")))?;
    Some(config.join("opencode/plugins/agent-tower.js"))
}

/// Bring an installed OpenCode plugin up to this version. Does nothing if it isn't connected.
pub fn update_opencode_plugin() -> anyhow::Result<()> {
    match opencode_plugin_path() {
        Some(p) if std::fs::read_to_string(&p).is_ok_and(|old| old != OPENCODE_PLUGIN) => set_file(&p, OPENCODE_PLUGIN, true),
        _ => Ok(()),
    }
}

/// The Hermes plugin manifest and Python entrypoint, written into `~/.hermes/plugins/agent-tower/`.
pub const HERMES_PLUGIN_YAML: &str = include_str!("../assets/hermes-plugin.yaml");
pub const HERMES_PLUGIN_PY: &str = include_str!("../assets/hermes-plugin.py");

/// The Hermes plugin Python entrypoint pointed at `addr`.
pub fn hermes_plugin(addr: &str) -> String {
    HERMES_PLUGIN_PY.replace(crate::DEFAULT_ADDR, addr)
}

/// Where Hermes loads user plugins from (`$HERMES_HOME/plugins`, default `~/.hermes/plugins`).
pub fn hermes_plugin_dir() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HERMES_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| home_dir().map(|h| h.join(".hermes")))?;
    Some(home.join("plugins/agent-tower"))
}

/// Install (or remove) the Hermes plugin folder (`plugin.yaml` + `__init__.py`).
/// When targeting the default plugin dir, also enables/disables it via `hermes plugins`
/// since Hermes plugins are opt-in and hot-reload into the running gateway.
pub fn set_hermes_plugin(dir: &Path, addr: &str, on: bool) -> anyhow::Result<()> {
    let yaml = dir.join("plugin.yaml");
    let py = dir.join("__init__.py");
    let is_default = hermes_plugin_dir().as_deref() == Some(dir);
    if !on && is_default {
        run_hermes_plugins(&["disable", "agent-tower"]);
    }
    set_file(&yaml, HERMES_PLUGIN_YAML, on)?;
    set_file(&py, &hermes_plugin(addr), on)?;
    if on && is_default {
        run_hermes_plugins(&["enable", "agent-tower"]);
    }
    if !on {
        let _ = std::fs::remove_dir(dir);
    }
    Ok(())
}

fn run_hermes_plugins(args: &[&str]) {
    let bin = home_dir()
        .map(|h| h.join(".local/bin/hermes"))
        .filter(|p| p.exists())
        .unwrap_or_else(|| std::path::PathBuf::from("hermes"));
    let _ = std::process::Command::new(bin).arg("plugins").args(args).status();
}

/// Install (or remove) a file that is wholly ours: the OpenCode plugin, Copilot's hook file.
pub fn set_file(path: &Path, contents: &str, on: bool) -> anyhow::Result<()> {
    if on {
        std::fs::create_dir_all(path.parent().context("path has no folder")?)?;
        std::fs::write(path, contents).with_context(|| format!("writing {}", path.display()))
    } else {
        match std::fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
            _ => Ok(()),
        }
    }
}

/// Text that identifies our entries in a settings file.
pub fn marker(addr: &str, agent_slug: &str) -> String {
    format!("{addr}/hooks/{agent_slug}")
}

fn read_json(path: &Path) -> anyhow::Result<Value> {
    match std::fs::read_to_string(path) {
        Ok(s) if s.trim().is_empty() => Ok(json!({})),
        Ok(s) => serde_json::from_str(&s).with_context(|| format!("parsing {}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

fn write_json(path: &Path, doc: &Value) -> anyhow::Result<()> {
    if path.exists() {
        let bak = path.with_extension("json.bak");
        if !bak.exists() {
            std::fs::copy(path, &bak).with_context(|| format!("backing up to {}", bak.display()))?;
        }
    } else if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let text = serde_json::to_string_pretty(doc)? + "\n";
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, text).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, path).with_context(|| format!("replacing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_idempotent_and_uninstall_is_clean() {
        let dir = std::env::temp_dir().join(format!("tower-install-{}", uuid::Uuid::new_v4()));
        let path = dir.join("settings.json");
        std::fs::create_dir_all(&dir).unwrap();
        // A user hook that must survive.
        std::fs::write(
            &path,
            r#"{"theme":"dark","model":"opus","hooks":{"Stop":[{"matcher":"","hooks":[{"type":"command","command":"say done"}]}]}}"#,
        )
        .unwrap();

        let addr = "127.0.0.1:47821";
        let m = marker(addr, "claude");
        install(&path, &claude_hooks(addr), &m).unwrap();
        install(&path, &claude_hooks(addr), &m).unwrap();
        let doc = read_json(&path).unwrap();
        assert_eq!(doc.as_object().unwrap().keys().collect::<Vec<_>>(), ["theme", "model", "hooks"], "order kept");
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2, "user hook + ours, once");
        assert_eq!(doc["hooks"]["PermissionRequest"].as_array().unwrap().len(), 1);

        uninstall(&path, &m).unwrap();
        let doc = read_json(&path).unwrap();
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 1);
        assert!(doc["hooks"].get("PermissionRequest").is_none());

        // Cursor's flat entries, merged into a file that has a user hook already.
        let cursor = dir.join("hooks.json");
        std::fs::write(&cursor, r#"{"hooks":{"beforeShellExecution":[{"command":"./mine.sh"}]}}"#).unwrap();
        let m = marker(addr, "cursor");
        install(&cursor, &cursor_hooks(addr), &m).unwrap();
        install(&cursor, &cursor_hooks(addr), &m).unwrap();
        let doc = read_json(&cursor).unwrap();
        assert_eq!(doc["version"], 1);
        assert_eq!(doc["hooks"]["beforeShellExecution"].as_array().unwrap().len(), 2);
        uninstall(&cursor, &m).unwrap();
        assert_eq!(read_json(&cursor).unwrap()["hooks"]["beforeShellExecution"][0]["command"], "./mine.sh");

        let agy = dir.join("agy.json");
        std::fs::write(&agy, r#"{"mine":{"Stop":[]}}"#).unwrap();
        set_entry(&agy, "agent-tower", Some(&antigravity_hooks(addr))).unwrap();
        assert!(is_installed(&agy, &marker(addr, "antigravity")));
        set_entry(&agy, "agent-tower", None).unwrap();
        assert_eq!(read_json(&agy).unwrap(), json!({ "mine": { "Stop": [] } }));

        // Codex: ours is the second group here, and only ours counts.
        let codex = dir.join("codex/hooks.json");
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        std::fs::write(&codex, r#"{"hooks":{"PermissionRequest":[{"hooks":[{"type":"command","command":"mine"}]}]}}"#).unwrap();
        let m = marker(addr, "codex");
        install(&codex, &codex_hooks(addr), &m).unwrap();
        let trust = |i: u8, more: &str| {
            let state = format!("model = \"x\"\n\n[hooks.state.\"{}:permission_request:{i}:0\"]\ntrusted_hash = \"sha256:1\"\n{more}\n[other]\n", codex.display());
            std::fs::write(codex.with_file_name("config.toml"), state).unwrap();
            codex_trusts(&codex, &m)
        };
        assert!(!codex_trusts(&codex, &m), "no config yet");
        assert!(!trust(0, ""), "someone else's hook");
        assert!(trust(1, ""));
        assert!(!trust(1, "enabled = false"));

        let copilot: Value = serde_json::from_str(&copilot_hook_file(addr)).unwrap();
        assert!(copilot["hooks"]["preToolUse"][0]["bash"].as_str().unwrap().contains(&marker(addr, "copilot")));
        assert!(opencode_plugin("127.0.0.1:48000").contains("http://127.0.0.1:48000/hooks/opencode"));

        let hermes = dir.join("hermes/plugins/agent-tower");
        set_hermes_plugin(&hermes, "127.0.0.1:48000", true).unwrap();
        assert!(hermes.join("plugin.yaml").exists());
        assert!(std::fs::read_to_string(hermes.join("__init__.py")).unwrap().contains("http://127.0.0.1:48000/hooks/hermes"));
        set_hermes_plugin(&hermes, "127.0.0.1:48000", false).unwrap();
        assert!(!hermes.exists());

        // Backup keeps the pre-Winktower file across repeated connect/disconnect calls.
        let bak_dir = dir.join("bak");
        let cfg = bak_dir.join("settings.json");
        std::fs::create_dir_all(&bak_dir).unwrap();
        let original = r#"{"original":true}"#;
        std::fs::write(&cfg, original).unwrap();
        let m = marker(addr, "claude");
        install(&cfg, &claude_hooks(addr), &m).unwrap();
        install(&cfg, &claude_hooks(addr), &m).unwrap();
        uninstall(&cfg, &m).unwrap();
        assert_eq!(std::fs::read_to_string(bak_dir.join("settings.json.bak")).unwrap(), original);
        assert!(!bak_dir.join("settings.json.tmp").exists());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn connect_helper_is_idempotent_and_preserves_settings() {
        let dir = std::env::temp_dir().join(format!("wt-connect-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let addr = "127.0.0.1:47821";

        // Claude Code: preserves existing keys and stays single-entry when run twice.
        let claude = dir.join("claude-settings.json");
        std::fs::write(&claude, r#"{"theme":"dark","hooks":{"Stop":[{"hooks":[{"type":"command","command":"keep"}]}]}}"#).unwrap();
        set_connected(Agent::ClaudeCode, &claude, addr, true).unwrap();
        set_connected(Agent::ClaudeCode, &claude, addr, true).unwrap();
        assert!(is_connected(Agent::ClaudeCode, &claude, addr));
        let doc = read_json(&claude).unwrap();
        assert_eq!(doc["theme"], "dark");
        assert_eq!(doc["hooks"]["Stop"].as_array().unwrap().len(), 2);
        set_connected(Agent::ClaudeCode, &claude, addr, false).unwrap();
        assert!(!is_connected(Agent::ClaudeCode, &claude, addr));
        assert_eq!(read_json(&claude).unwrap()["hooks"]["Stop"].as_array().unwrap().len(), 1);

        // Antigravity: preserves sibling entries.
        let agy = dir.join("agy-hooks.json");
        std::fs::write(&agy, r#"{"other":{"Stop":[]}}"#).unwrap();
        set_connected(Agent::Antigravity, &agy, addr, true).unwrap();
        assert!(is_connected(Agent::Antigravity, &agy, addr));
        set_connected(Agent::Antigravity, &agy, addr, false).unwrap();
        assert!(!is_connected(Agent::Antigravity, &agy, addr));
        assert_eq!(read_json(&agy).unwrap(), json!({ "other": { "Stop": [] } }));

        // OpenCode plugin file.
        let oc = dir.join("opencode/agent-tower.js");
        set_connected(Agent::OpenCode, &oc, "127.0.0.1:49000", true).unwrap();
        assert!(is_connected(Agent::OpenCode, &oc, "127.0.0.1:49000"));
        assert!(std::fs::read_to_string(&oc).unwrap().contains("127.0.0.1:49000"));
        set_connected(Agent::OpenCode, &oc, "127.0.0.1:49000", false).unwrap();
        assert!(!is_connected(Agent::OpenCode, &oc, "127.0.0.1:49000"));

        // Hermes plugin folder.
        let hermes = dir.join("hermes/agent-tower");
        set_connected(Agent::Hermes, &hermes, addr, true).unwrap();
        assert!(is_connected(Agent::Hermes, &hermes, addr));
        set_connected(Agent::Hermes, &hermes, addr, false).unwrap();
        assert!(!is_connected(Agent::Hermes, &hermes, addr));

        // Codex: reports untrusted until config.toml trusts it.
        let codex = dir.join("codex/hooks.json");
        set_connected(Agent::Codex, &codex, addr, true).unwrap();
        assert!(is_connected(Agent::Codex, &codex, addr));
        assert!(is_untrusted(Agent::Codex, &codex, addr));
        set_connected(Agent::Codex, &codex, addr, false).unwrap();
        assert!(!is_connected(Agent::Codex, &codex, addr));

        // Cursor: merges cleanly with existing user hooks and includes lifecycle events.
        let cursor = dir.join("cursor/hooks.json");
        std::fs::create_dir_all(cursor.parent().unwrap()).unwrap();
        std::fs::write(&cursor, r#"{"version":1,"hooks":{"beforeShellExecution":[{"command":"./user.sh"}]}}"#).unwrap();
        set_connected(Agent::Cursor, &cursor, addr, true).unwrap();
        set_connected(Agent::Cursor, &cursor, addr, true).unwrap();
        assert!(is_connected(Agent::Cursor, &cursor, addr));
        let doc = read_json(&cursor).unwrap();
        assert_eq!(doc["hooks"]["beforeShellExecution"].as_array().unwrap().len(), 2);
        assert!(doc["hooks"]["sessionStart"].is_array());
        assert!(doc["hooks"]["stop"].is_array());
        set_connected(Agent::Cursor, &cursor, addr, false).unwrap();
        assert!(!is_connected(Agent::Cursor, &cursor, addr));
        assert_eq!(read_json(&cursor).unwrap()["hooks"]["beforeShellExecution"][0]["command"], "./user.sh");

        // Copilot CLI: drop-in winktower.json file with camelCase lifecycle hooks.
        let copilot = dir.join("copilot/hooks/winktower.json");
        set_connected(Agent::Copilot, &copilot, addr, true).unwrap();
        assert!(is_connected(Agent::Copilot, &copilot, addr));
        let cdoc = read_json(&copilot).unwrap();
        assert_eq!(cdoc["version"], 1);
        assert!(cdoc["hooks"]["preToolUse"].is_array());
        assert!(cdoc["hooks"]["sessionStart"].is_array());
        assert!(cdoc["hooks"]["userPromptSubmitted"].is_array());
        set_connected(Agent::Copilot, &copilot, addr, false).unwrap();
        assert!(!is_connected(Agent::Copilot, &copilot, addr));

        std::fs::remove_dir_all(dir).ok();
    }
}
