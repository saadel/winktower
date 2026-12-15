//! Claude Code — hooks POST here directly via `type: "http"` hooks.
//! Docs: https://code.claude.com/docs/en/hooks

use serde_json::Value;

use super::{permission_response, summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Claude;

impl Adapter for Claude {
    fn agent(&self) -> Agent {
        Agent::ClaudeCode
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        let event = raw.get("hook_event_name")?.as_str()?;
        let session_id = raw.get("session_id")?.as_str()?.to_owned();
        let cwd = raw.get("cwd").and_then(Value::as_str).map(str::to_owned);
        let tool = raw.get("tool_name").and_then(Value::as_str).unwrap_or("").to_owned();
        let input = raw.get("tool_input").cloned().unwrap_or(Value::Null);

        let kind = match event {
            "SessionStart" => HookKind::SessionStart,
            "UserPromptSubmit" => HookKind::Prompt,
            "PreToolUse" => HookKind::ToolStart { tool },
            "PostToolUse" | "PostToolUseFailure" => HookKind::ToolEnd { tool },
            "PermissionRequest" => HookKind::PermissionRequest {
                summary: summarize(&tool, &input),
                suggestions: allow_suggestions(raw),
                tool,
                input,
            },
            "Notification" => match raw.get("notification_type").and_then(Value::as_str) {
                Some("idle_prompt") => HookKind::WaitingForInput,
                _ => HookKind::Other,
            },
            "Stop" => HookKind::Stop {
                message: raw.get("last_assistant_message").and_then(Value::as_str).map(str::to_owned),
            },
            "SessionEnd" => HookKind::SessionEnd,
            _ => HookKind::Other,
        };
        Some(HookEvent { agent: Agent::ClaudeCode, session_id, cwd, kind })
    }

    fn render_decision(&self, decision: &Decision) -> Value {
        permission_response(decision)
    }
}

/// The entries of `permission_suggestions` that "Don't ask again" may echo back as
/// `updatedPermissions`: allow rules, extra directories, and the accept-edits mode — what
/// Claude's own "Yes, and don't ask again" offers. Never deny/remove rules or bypass mode.
fn allow_suggestions(raw: &Value) -> Vec<Value> {
    let str_of = |s: &Value, k: &str| s.get(k).and_then(Value::as_str).map(str::to_owned);
    raw.get("permission_suggestions")
        .and_then(Value::as_array)
        .map(|all| {
            all.iter()
                .filter(|s| match str_of(s, "type").as_deref() {
                    Some("addRules") => str_of(s, "behavior").as_deref() == Some("allow"),
                    Some("addDirectories") => true,
                    Some("setMode") => str_of(s, "mode").as_deref() == Some("acceptEdits"),
                    _ => false,
                })
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_permission_request() {
        let raw = json!({
            "hook_event_name": "PermissionRequest",
            "session_id": "abc",
            "cwd": "/tmp/my-app",
            "tool_name": "Bash",
            "tool_input": { "command": "npm test" }
        });
        let ev = Claude.parse(&raw).unwrap();
        assert_eq!(ev.session_key(), "claude:abc");
        match ev.kind {
            HookKind::PermissionRequest { summary, .. } => assert_eq!(summary, "npm test"),
            other => panic!("unexpected {other:?}"),
        }
    }

    #[test]
    fn renders_decisions() {
        let allow = Claude.render_decision(&Decision::Allow);
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");
        let deny = Claude.render_decision(&Decision::Deny { message: Some("no".into()) });
        assert_eq!(deny["hookSpecificOutput"]["decision"]["message"], "no");
        assert_eq!(Claude.render_decision(&Decision::Ask), json!({}));
    }

    #[test]
    fn always_allow_echoes_suggestions() {
        let suggestion = json!({
            "type": "addRules",
            "rules": [{ "toolName": "Bash", "ruleContent": "npm test" }],
            "behavior": "allow",
            "destination": "localSettings"
        });
        let raw = json!({
            "hook_event_name": "PermissionRequest", "session_id": "abc",
            "tool_name": "Bash", "tool_input": { "command": "npm test" },
            "permission_suggestions": [
                suggestion,
                { "type": "setMode", "mode": "acceptEdits", "destination": "session" },
                { "type": "setMode", "mode": "bypassPermissions", "destination": "session" },
                { "type": "addRules", "rules": [{ "toolName": "Bash" }], "behavior": "deny", "destination": "session" }
            ]
        });
        let HookKind::PermissionRequest { suggestions, .. } = Claude.parse(&raw).unwrap().kind else { panic!() };
        // Bypass mode and deny rules are never offered.
        assert_eq!(suggestions.len(), 2);

        let out = Claude.render_decision(&Decision::AllowAlways { permissions: suggestions.clone() });
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert_eq!(out["hookSpecificOutput"]["decision"]["updatedPermissions"], json!(suggestions));
    }
}
