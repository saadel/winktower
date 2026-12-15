//! Cursor (Grok Build Agents Window): command hooks in `~/.cursor/hooks.json` pipe
//! `beforeShellExecution` / `beforeMCPExecution` here through curl.
//! Docs: https://cursor.com/docs/hooks. These fire for every shell and MCP call, not only
//! the ones Cursor would ask about, so "hand back" answers `ask` and Cursor decides.

use serde_json::{json, Value};

use super::{summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Cursor;

impl Adapter for Cursor {
    fn agent(&self) -> Agent {
        Agent::Cursor
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        let str_of = |k: &str| raw.get(k).and_then(Value::as_str);
        let (tool, input) = match str_of("hook_event_name")? {
            // Claude's tool name, so the card shows the command as it does for Claude.
            "beforeShellExecution" => ("Bash".to_owned(), json!({ "command": str_of("command")? })),
            "beforeMCPExecution" => {
                let args = str_of("tool_input").and_then(|s| serde_json::from_str(s).ok()).unwrap_or(Value::Null);
                (format!("{}: {}", str_of("mcp_server_name").unwrap_or("MCP"), str_of("tool_name")?), args)
            }
            _ => return None,
        };
        let cwd = str_of("cwd").or_else(|| raw.pointer("/workspace_roots/0").and_then(Value::as_str));
        Some(HookEvent {
            agent: Agent::Cursor,
            session_id: str_of("conversation_id")?.to_owned(),
            cwd: cwd.map(str::to_owned),
            kind: HookKind::PermissionRequest { summary: summarize(&tool, &input), tool, input, suggestions: Vec::new() },
        })
    }

    /// Cursor blocks on an empty or malformed reply, so every answer names a permission.
    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "permission": "allow" }),
            Decision::Deny { message } => json!({
                "permission": "deny",
                "user_message": "Denied in Agent Tower",
                "agent_message": message.as_deref().unwrap_or("The user denied this in Agent Tower."),
            }),
            Decision::Ask | Decision::Answer { .. } => json!({ "permission": "ask" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_shell_and_mcp() {
        let shell = json!({ "hook_event_name": "beforeShellExecution", "conversation_id": "c1",
                            "command": "npm test", "cwd": "/w", "workspace_roots": ["/w"] });
        let ev = Cursor.parse(&shell).unwrap();
        assert_eq!(ev.session_key(), "cursor:c1");
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref summary, .. } if summary == "npm test"));

        let mcp = json!({ "hook_event_name": "beforeMCPExecution", "conversation_id": "c1", "workspace_roots": ["/w"],
                          "tool_name": "create_issue", "tool_input": "{\"title\":\"x\"}", "mcp_server_name": "linear" });
        let ev = Cursor.parse(&mcp).unwrap();
        assert_eq!(ev.cwd.as_deref(), Some("/w"));
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref tool, .. } if tool == "linear: create_issue"));

        assert_eq!(Cursor.render_decision(&Decision::Ask), json!({ "permission": "ask" }));
    }
}
