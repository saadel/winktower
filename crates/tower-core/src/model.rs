use std::collections::BTreeMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

/// A coding agent Winktower knows how to talk to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Agent {
    ClaudeCode,
    Codex,
    #[serde(rename = "opencode")]
    OpenCode,
    Cursor,
    Copilot,
    Antigravity,
    Hermes,
}

impl Agent {
    /// Stable id used in URLs (`/hooks/{slug}`) and session keys.
    pub fn slug(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "claude",
            Agent::Codex => "codex",
            Agent::OpenCode => "opencode",
            Agent::Cursor => "cursor",
            Agent::Copilot => "copilot",
            Agent::Antigravity => "antigravity",
            Agent::Hermes => "hermes",
        }
    }

    pub fn from_slug(s: &str) -> Option<Self> {
        match s {
            "claude" => Some(Agent::ClaudeCode),
            "codex" => Some(Agent::Codex),
            "opencode" => Some(Agent::OpenCode),
            "cursor" => Some(Agent::Cursor),
            "copilot" => Some(Agent::Copilot),
            "antigravity" => Some(Agent::Antigravity),
            "hermes" => Some(Agent::Hermes),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::OpenCode => "OpenCode",
            Agent::Cursor => "Cursor",
            Agent::Copilot => "GitHub Copilot",
            Agent::Antigravity => "Antigravity",
            Agent::Hermes => "Hermes",
        }
    }
}

/// What a session is doing, from the human's point of view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SessionState {
    /// The agent is thinking or running tools.
    Working,
    /// A permission request is waiting on you.
    NeedsApproval,
    /// The agent finished its turn and is waiting for your next prompt.
    WaitingForInput,
    /// The turn ended (Stop) — nothing is running.
    Done,
}

impl SessionState {
    /// Sort order for lists: what needs you first.
    pub fn priority(self) -> u8 {
        match self {
            SessionState::NeedsApproval => 0,
            SessionState::WaitingForInput => 1,
            SessionState::Working => 2,
            SessionState::Done => 3,
        }
    }
}

/// Longest closing message kept per session.
pub const MESSAGE_CHARS: usize = 500;

#[derive(Debug, Clone, Serialize)]
pub struct Session {
    /// `agent:session_id` — unique across agents.
    pub key: String,
    pub agent: Agent,
    pub session_id: String,
    pub cwd: Option<String>,
    /// Last path component of `cwd`, for display.
    pub project: String,
    pub state: SessionState,
    pub last_tool: Option<String>,
    /// How the agent ended its last turn, cut to [`MESSAGE_CHARS`]. Cleared by the next prompt.
    pub last_message: Option<String>,
    pub started_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A permission request held open until a human (or a timeout) decides.
/// Rough risk level shown as a subtle badge so dangerous commands stand out immediately.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Risk {
    #[default]
    Normal,
    Medium,
    High,
}

/// Classify a command/request summary for visual triage (never blocks or auto-approves).
pub fn classify_risk(text: &str) -> Risk {
    let s = text.to_ascii_lowercase();
    const HIGH: &[&str] = &[
        "rm -rf",
        "rm -fr",
        "rm -r ",
        "sudo ",
        "git push --force",
        "git push -f",
        "git reset --hard",
        "drop table",
        "truncate table",
        "delete from ",
        ".env",
        "/.ssh",
        "~/.ssh",
        "/etc/",
        "chmod 777",
        "mkfs",
        "dd if=",
    ];
    if HIGH.iter().any(|p| s.contains(p)) {
        return Risk::High;
    }
    const MEDIUM: &[&str] = &[
        "curl ",
        "wget ",
        "npm install",
        "npm i ",
        "npm ci",
        "pnpm add",
        "yarn add",
        "pip install",
        "cargo install",
        "brew install",
        "apt install",
        "apt-get install",
        "docker ",
        "git push",
        "ssh ",
    ];
    if MEDIUM.iter().any(|p| s.contains(p)) {
        return Risk::Medium;
    }
    Risk::Normal
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Approval {
    pub id: Uuid,
    pub session_key: String,
    pub agent: Agent,
    pub project: String,
    pub tool_name: String,
    /// One line a human can judge at a glance, e.g. the shell command.
    pub summary: String,
    pub tool_input: Value,
    pub created_at: DateTime<Utc>,
    /// What the agent offered for "don't ask again" (Claude's `permission_suggestions`: allow
    /// rules, directories, accept-edits mode). Empty when it offered none.
    #[serde(default)]
    pub suggestions: Vec<Value>,
    /// [`Approval::always_label`], sent along so remote UIs don't parse suggestions.
    #[serde(default)]
    pub always_label: Option<String>,
    /// Triage hint computed from the request summary.
    #[serde(default)]
    pub risk: Risk,
}

/// One question of Claude Code's `AskUserQuestion`.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Question {
    pub question: String,
    pub options: Vec<Choice>,
    #[serde(default)]
    pub multi_select: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Choice {
    pub label: String,
    #[serde(default)]
    pub description: String,
}

impl Approval {
    /// The tool's name, or what it means to a person when it isn't really a tool.
    pub fn tool_label(&self) -> &str {
        match (self.agent, self.tool_name.as_str()) {
            (Agent::ClaudeCode, "AskUserQuestion") => "question",
            (Agent::ClaudeCode, "ExitPlanMode") => "plan",
            (_, name) => name,
        }
    }

    /// `wants Bash`, `has a question`: follows the agent's name.
    pub fn headline(&self) -> String {
        match self.tool_label() {
            "question" => "has a question".into(),
            "plan" => "has a plan to approve".into(),
            tool => format!("wants {tool}"),
        }
    }

    /// The questions to answer, when this is Claude asking rather than a tool to approve.
    pub fn questions(&self) -> Vec<Question> {
        if self.tool_label() != "question" {
            return Vec::new();
        }
        self.tool_input.get("questions").and_then(|q| Vec::deserialize(q).ok()).unwrap_or_default()
    }

    /// What "Don't ask again" would change, in words, e.g. `Bash(npm test) in this project`
    /// or `edits in tower-demo for this session`; `None` if nothing is offered.
    pub fn always_label(&self) -> Option<String> {
        let str_of = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).map(str::to_owned);
        let parts: Vec<String> = self
            .suggestions
            .iter()
            .filter_map(|s| {
                let what = match str_of(s, "type")?.as_str() {
                    "addRules" => s
                        .get("rules")?
                        .as_array()?
                        .iter()
                        .filter_map(|r| {
                            let tool = str_of(r, "toolName")?;
                            Some(match str_of(r, "ruleContent") {
                                Some(c) if !c.is_empty() => format!("{tool}({c})"),
                                _ => tool,
                            })
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                    "addDirectories" => {
                        let dirs: Vec<String> = s
                            .get("directories")?
                            .as_array()?
                            .iter()
                            .filter_map(Value::as_str)
                            .map(|d| project_name(Some(d)))
                            .collect();
                        format!("access to {}", dirs.join(", "))
                    }
                    "setMode" if str_of(s, "mode").as_deref() == Some("acceptEdits") => "all edits".into(),
                    _ => return None,
                };
                let scope = match str_of(s, "destination").as_deref() {
                    Some("session") => " for this session",
                    Some("localSettings") | Some("projectSettings") => " in this project",
                    Some("userSettings") => " everywhere",
                    _ => "",
                };
                Some(format!("{what}{scope}"))
            })
            .collect();
        (!parts.is_empty()).then(|| parts.join("; "))
    }

    /// Everything the agent asked for, laid out to be read: the command or the edit first, then
    /// every other field, so nothing that gets approved is hidden.
    pub fn detail(&self) -> String {
        let mut out = String::new();
        write_detail(&self.tool_input, &mut out);
        if out.is_empty() { self.summary.clone() } else { visible(&out) }
    }

    /// Whether `summary` alone, at notification size, shows everything that would be approved.
    pub fn fits_notification(&self) -> bool {
        self.summary.chars().count() <= 140
            && self.summary.lines().count() <= 2
            && self.tool_input.as_object().is_some_and(|o| {
                o.get("command").and_then(Value::as_str) == Some(&self.summary)
                    && o.keys().all(|k| k == "command" || k == "description")
            })
    }
}

/// Spells out characters that could make a command look like a different one: control
/// characters, and the marks that reverse text direction.
pub(crate) fn visible(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '\n' | '\t' => c.to_string(),
            '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' => c.escape_unicode().to_string(),
            c if c.is_control() => c.escape_unicode().to_string(),
            c => c.to_string(),
        })
        .collect()
}

fn write_detail(v: &Value, out: &mut String) {
    let Value::Object(map) = v else {
        if !v.is_null() {
            out.push_str(&v.as_str().map_or_else(|| format!("{v:#}"), str::to_owned));
        }
        return;
    };
    let rank = |k: &str| match k {
        "command" | "plan" => 0,
        "file_path" => 1,
        "old_string" => 2,
        "new_string" | "content" => 3,
        "edits" => 4,
        "description" => 6,
        _ => 5,
    };
    let mut fields: Vec<_> = map.iter().collect();
    fields.sort_by_key(|(k, _)| rank(k));
    for (k, v) in fields {
        if !out.is_empty() {
            out.push('\n');
        }
        let marked = |sign: &str, s: &str| s.lines().map(|l| format!("{sign} {l}")).collect::<Vec<_>>().join("\n");
        match (k.as_str(), v) {
            ("command" | "file_path" | "plan", Value::String(s)) => out.push_str(s),
            ("old_string", Value::String(s)) => out.push_str(&marked("-", s)),
            ("new_string" | "content", Value::String(s)) => out.push_str(&marked("+", s)),
            ("edits", Value::Array(edits)) => edits.iter().for_each(|e| write_detail(e, out)),
            (k, Value::String(s)) => out.push_str(&format!("{k}: {s}")),
            (k, v) => out.push_str(&format!("{k}: {v}")),
        }
    }
}

/// The answer sent back to the agent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "behavior", rename_all = "snake_case")]
pub enum Decision {
    Allow,
    /// Allow, and add the agent's suggested rules so it stops asking for this. The store fills
    /// `permissions` from the request; API callers send just `{"behavior":"allow_always"}`.
    AllowAlways {
        #[serde(default)]
        permissions: Vec<Value>,
    },
    Deny {
        #[serde(default)]
        message: Option<String>,
    },
    /// Answers to [`Approval::questions`]: question text → label(s) joined with ", ", or free text.
    /// With no answers: approve a plan (the store makes this out of `Allow`).
    Answer {
        answers: BTreeMap<String, String>,
        /// The request with the answers in it, for the agent. Filled by the store, never by callers.
        #[serde(skip)]
        input: Value,
    },
    /// Don't decide: let the agent show its own prompt (terminal, T3 Code, ...).
    Ask,
}

/// How a permission request ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Allowed,
    /// Allowed, plus a standing rule.
    AllowedAlways,
    /// Silently allowed by the local policy engine (`rules.toml`).
    AutoAllowed,
    /// A question was answered.
    Answered,
    Denied,
    /// Silently denied by the local policy engine (`rules.toml`).
    AutoDenied,
    /// Handed back to the agent's own prompt.
    Asked,
    /// Nobody answered in time; handed back to the agent.
    TimedOut,
    /// The agent stopped waiting (answered in the terminal, interrupted, exited).
    Withdrawn,
}

impl Outcome {
    pub fn of(decision: &Decision) -> Self {
        match decision {
            Decision::Allow => Outcome::Allowed,
            Decision::AllowAlways { .. } => Outcome::AllowedAlways,
            Decision::Answer { answers, .. } if answers.is_empty() => Outcome::Allowed,
            Decision::Answer { .. } => Outcome::Answered,
            Decision::Deny { .. } => Outcome::Denied,
            Decision::Ask => Outcome::Asked,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Outcome::Allowed => "Allowed",
            Outcome::AllowedAlways => "Allowed, don't ask again",
            Outcome::AutoAllowed => "Auto-allowed",
            Outcome::Answered => "Answered",
            Outcome::Denied => "Denied",
            Outcome::AutoDenied => "Auto-denied",
            Outcome::Asked => "Sent to agent",
            Outcome::TimedOut => "Timed out",
            Outcome::Withdrawn => "Withdrawn",
        }
    }
}

/// A finished permission request. `approval.tool_input` is dropped to keep history small.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub approval: Approval,
    pub outcome: Outcome,
    pub closed_at: DateTime<Utc>,
    /// The paired device that answered; `None` for this computer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<DeviceRef>,
}

/// Which paired device did something.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceRef {
    pub id: Uuid,
    pub name: String,
}

/// Everything the UI needs to draw itself.
#[derive(Debug, Clone, Serialize, Default)]
pub struct Snapshot {
    /// Monotonic state counter used by long-poll clients (`GET /api/state?since=<rev>`).
    #[serde(default)]
    pub rev: u64,
    pub sessions: Vec<Session>,
    pub approvals: Vec<Approval>,
    /// Newest first. Shared, so a snapshot per hook event doesn't copy it.
    pub history: Arc<Vec<HistoryEntry>>,
    /// Active auto-approve / guardrail policy mode (`ask`, `guardrail`, `strict`).
    #[serde(default)]
    pub policy_mode: crate::policy::PolicyMode,
}

/// Broadcast to UIs whenever something changes.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TowerEvent {
    Changed(Snapshot),
    ApprovalRequested(Approval),
    /// An agent ended its turn.
    Finished(Session),
}

/// An agent-neutral hook event, produced by an adapter.
#[derive(Debug, Clone)]
pub struct HookEvent {
    pub agent: Agent,
    pub session_id: String,
    pub cwd: Option<String>,
    pub kind: HookKind,
}

#[derive(Debug, Clone)]
pub enum HookKind {
    SessionStart,
    Prompt,
    ToolStart { tool: String },
    ToolEnd { tool: String },
    PermissionRequest { tool: String, input: Value, summary: String, suggestions: Vec<Value> },
    WaitingForInput,
    Stop { message: Option<String> },
    SessionEnd,
    Other,
}

impl HookEvent {
    pub fn session_key(&self) -> String {
        format!("{}:{}", self.agent.slug(), self.session_id)
    }
}

pub fn project_name(cwd: Option<&str>) -> String {
    cwd.and_then(|c| std::path::Path::new(c).file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "unknown".into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn detail_hides_nothing() {
        let detail = |v: &Value| {
            let mut out = String::new();
            write_detail(v, &mut out);
            out
        };
        assert_eq!(
            detail(&json!({ "description": "clean", "command": "rm -rf a\nls", "dangerouslyDisableSandbox": true })),
            "rm -rf a\nls\ndangerouslyDisableSandbox: true\ndescription: clean"
        );
        assert_eq!(
            detail(&json!({ "file_path": "/a.rs", "edits": [{ "new_string": "b\nc", "old_string": "a" }], "replace_all": true })),
            "/a.rs\n\n- a\n+ b\n+ c\nreplace_all: true"
        );
        assert_eq!(visible("ls\u{202e}\r\n\tx"), "ls\\u{202e}\\u{d}\n\tx");
    }

    #[test]
    fn only_a_request_shown_whole_fits_a_notification() {
        let fits = |tool: &str, input: Value| {
            Approval {
                id: Uuid::nil(), session_key: String::new(), agent: Agent::ClaudeCode, project: String::new(),
                tool_name: tool.into(), summary: crate::adapters::summarize(tool, &input), tool_input: input,
                created_at: Utc::now(), suggestions: Vec::new(), always_label: None, risk: Risk::Normal,
            }
            .fits_notification()
        };
        assert!(fits("Bash", json!({ "command": "npm test", "description": "Run tests" })));
        assert!(!fits("Bash", json!({ "command": "npm test", "dangerouslyDisableSandbox": true })));
        assert!(!fits("Bash", json!({ "command": format!("echo {}; rm -rf ~", "x".repeat(140)) })));
        assert!(!fits("Bash", json!({ "command": "echo hi\n\n\nrm -rf ~" })));
        assert!(!fits("Bash", json!({ "command": "ls \u{202e}x" })));
        assert!(!fits("Write", json!({ "file_path": "/a", "content": "b" })));
    }

    #[test]
    fn risk_classifier_flags_dangerous_and_network_commands() {
        assert_eq!(classify_risk("rm -rf ./build"), Risk::High);
        assert_eq!(classify_risk("sudo systemctl restart nginx"), Risk::High);
        assert_eq!(classify_risk("git push --force origin main"), Risk::High);
        assert_eq!(classify_risk("DROP TABLE users;"), Risk::High);
        assert_eq!(classify_risk("cat ~/.ssh/id_ed25519"), Risk::High);
        assert_eq!(classify_risk("Read .env.production"), Risk::High);
        assert_eq!(classify_risk("npm install zod"), Risk::Medium);
        assert_eq!(classify_risk("curl https://example.com"), Risk::Medium);
        assert_eq!(classify_risk("git push origin feat/ui"), Risk::Medium);
        assert_eq!(classify_risk("cargo test --workspace"), Risk::Normal);
        assert_eq!(classify_risk("Read src/main.rs"), Risk::Normal);
    }
}
