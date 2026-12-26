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
        let str_of = |k: &str| raw.get(k).and_then(Value::as_str);
        let event = str_of("hook_event_name").or_else(|| str_of("event"))?;
        let session_id = str_of("sessionId").or_else(|| str_of("session_id"))?.to_owned();
        let cwd = str_of("cwd").map(str::to_owned);
        let tool = str_of("toolName").or_else(|| str_of("tool_name")).map(str::to_owned);

        let kind = match event {
            "preToolUse" | "PreToolUse" => {
                let tool = tool?;
                let input = raw
                    .get("toolArgs")
                    .or_else(|| raw.get("tool_input"))
                    .map(|v| match v {
                        Value::String(s) => serde_json::from_str(s).unwrap_or_else(|_| v.clone()),
                        other => other.clone(),
                    })
                    .unwrap_or(Value::Null);
                HookKind::PermissionRequest { summary: summarize(&tool, &input), tool, input, suggestions: Vec::new() }
            }
            "postToolUse" | "PostToolUse" => HookKind::ToolEnd { tool: tool.unwrap_or_default() },
            "sessionStart" | "SessionStart" => HookKind::SessionStart,
            "userPromptSubmitted" | "UserPromptSubmit" => HookKind::Prompt,
            "sessionEnd" | "SessionEnd" => HookKind::SessionEnd,
            _ => return None,
        };
        Some(HookEvent { agent: Agent::Copilot, session_id, cwd, kind })
    }

    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "permissionDecision": "allow" }),
            Decision::Deny { message } => json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": message.as_deref().unwrap_or("The user denied this in Winktower."),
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
        assert_eq!(Copilot.render_decision(&Decision::Allow), json!({ "permissionDecision": "allow" }));
        assert_eq!(
            Copilot.render_decision(&Decision::Deny { message: Some("not safe".into()) }),
            json!({
                "permissionDecision": "deny",
                "permissionDecisionReason": "not safe",
            })
        );
        assert_eq!(Copilot.render_decision(&Decision::Ask), json!({}));

        // Copilot CLI camelCase schema (including stringified toolArgs).
        let camel = json!({
            "hook_event_name": "preToolUse",
            "sessionId": "cli-1",
            "cwd": "/repo",
            "toolName": "Bash",
            "toolArgs": "{\"command\":\"cargo test\"}"
        });
        let ev = Copilot.parse(&camel).unwrap();
        assert_eq!(ev.session_key(), "copilot:cli-1");
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref summary, .. } if summary == "cargo test"));

        // Lifecycle events.
        assert!(matches!(Copilot.parse(&json!({ "hook_event_name": "sessionStart", "sessionId": "cli-1" })).unwrap().kind, HookKind::SessionStart));
        assert!(matches!(Copilot.parse(&json!({ "hook_event_name": "userPromptSubmitted", "sessionId": "cli-1" })).unwrap().kind, HookKind::Prompt));
        assert!(matches!(Copilot.parse(&json!({ "hook_event_name": "postToolUse", "sessionId": "cli-1", "toolName": "Bash" })).unwrap().kind, HookKind::ToolEnd { .. }));
        assert!(matches!(Copilot.parse(&json!({ "hook_event_name": "sessionEnd", "sessionId": "cli-1" })).unwrap().kind, HookKind::SessionEnd));
    }
}
