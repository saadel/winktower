//! GitHub Copilot (CLI and VS Code agent): a command hook in `~/.copilot/hooks/agent-tower.json`
//! pipes the Claude-compatible `PreToolUse` payload (snake_case, Claude tool names) here.
//! Docs: https://docs.github.com/en/copilot/reference/hooks-reference. It fires before Copilot's
//! own rules, so "hand back" returns `{}` and Copilot's normal permission flow decides.

use serde_json::{json, Value};

use super::{summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Copilot;

impl Adapter for Copilot {
    fn agent(&self) -> Agent {
        Agent::Copilot
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        if raw.get("hook_event_name")?.as_str()? != "PreToolUse" {
            return None;
        }
        let tool = raw.get("tool_name")?.as_str()?.to_owned();
        let input = raw.get("tool_input").cloned().unwrap_or(Value::Null);
        Some(HookEvent {
            agent: Agent::Copilot,
            session_id: raw.get("session_id")?.as_str()?.to_owned(),
            cwd: raw.get("cwd").and_then(Value::as_str).map(str::to_owned),
            kind: HookKind::PermissionRequest { summary: summarize(&tool, &input), tool, input, suggestions: Vec::new() },
        })
    }

    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "permissionDecision": "allow" }),
            Decision::Deny { message } => json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": message.as_deref().unwrap_or("The user denied this in Agent Tower."),
            }),
            Decision::Ask | Decision::Answer { .. } => json!({}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pretooluse() {
        let raw = json!({ "hook_event_name": "PreToolUse", "session_id": "s1", "cwd": "/w",
                          "timestamp": "2026-12-11T10:00:00Z", "tool_name": "Bash", "tool_input": { "command": "ls" } });
        let ev = Copilot.parse(&raw).unwrap();
        assert_eq!(ev.session_key(), "copilot:s1");
        assert_eq!(
            Copilot.render_decision(&Decision::Deny { message: None })["permissionDecision"],
            "deny"
        );
        assert_eq!(Copilot.render_decision(&Decision::Ask), json!({}));
    }
}
