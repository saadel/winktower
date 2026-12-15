//! Codex — command hooks only, so the hook is a `curl` that forwards stdin here.
//! Docs: https://developers.openai.com/codex/hooks
//!
//! UNTESTED against a live Codex: field names follow the docs (learn.chatgpt.com/docs/hooks),
//! which mirror Claude Code's. Codex rejects `updatedInput` / `updatedPermissions`, so we only
//! ever send a bare allow/deny.

use serde_json::Value;

use super::{permission_response, summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Codex;

impl Adapter for Codex {
    fn agent(&self) -> Agent {
        Agent::Codex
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
            "PostToolUse" => HookKind::ToolEnd { tool },
            "PermissionRequest" => HookKind::PermissionRequest {
                suggestions: Vec::new(),
                summary: summarize(&tool, &input),
                tool,
                input,
            },
            "Stop" => HookKind::Stop {
                message: raw.get("last_assistant_message").and_then(Value::as_str).map(str::to_owned),
            },
            "SessionEnd" => HookKind::SessionEnd,
            _ => HookKind::Other,
        };
        Some(HookEvent { agent: Agent::Codex, session_id, cwd, kind })
    }

    fn render_decision(&self, decision: &Decision) -> Value {
        permission_response(decision)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn permission_request_with_patch() {
        let raw = json!({
            "hook_event_name": "PermissionRequest", "session_id": "s1", "turn_id": "t1", "cwd": "/repo",
            "tool_name": "apply_patch",
            "tool_input": { "command": "*** Begin Patch\n*** Update File: src/a.rs\n@@\n*** Add File: src/b.rs\n*** End Patch" },
        });
        let ev = Codex.parse(&raw).unwrap();
        let HookKind::PermissionRequest { summary, .. } = ev.kind else { panic!() };
        assert_eq!(summary, "apply_patch src/a.rs, src/b.rs");
        let out = Codex.render_decision(&Decision::Deny { message: Some("no".into()) });
        assert_eq!(out["hookSpecificOutput"]["hookEventName"], "PermissionRequest");
        assert_eq!(out["hookSpecificOutput"]["decision"], json!({ "behavior": "deny", "message": "no" }));
        assert_eq!(Codex.render_decision(&Decision::Ask), json!({}));
    }
}
