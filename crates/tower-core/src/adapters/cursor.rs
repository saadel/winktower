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
        let cwd = str_of("cwd").or_else(|| raw.pointer("/workspace_roots/0").and_then(Value::as_str));
        let session_id = str_of("conversation_id").or_else(|| str_of("session_id"))?.to_owned();
        let kind = match str_of("hook_event_name")? {
            // Claude's tool name, so the card shows the command as it does for Claude.
            "beforeShellExecution" => {
                let (tool, input) = ("Bash".to_owned(), json!({ "command": str_of("command")? }));
                HookKind::PermissionRequest { summary: summarize(&tool, &input), tool, input, suggestions: Vec::new() }
            }
            "beforeMCPExecution" => {
                let args = str_of("tool_input")
                    .and_then(|s| serde_json::from_str(s).ok())
                    .or_else(|| raw.get("tool_input").cloned())
                    .unwrap_or(Value::Null);
                let tool = format!("{}: {}", str_of("mcp_server_name").unwrap_or("MCP"), str_of("tool_name")?);
                HookKind::PermissionRequest { summary: summarize(&tool, &args), tool, input: args, suggestions: Vec::new() }
            }
            "sessionStart" => HookKind::SessionStart,
            "beforeSubmitPrompt" => HookKind::Prompt,
            "stop" => HookKind::Stop {
                message: str_of("last_assistant_message")
                    .or_else(|| str_of("message"))
                    .map(str::to_owned),
            },
            _ => return None,
        };
        Some(HookEvent {
            agent: Agent::Cursor,
            session_id,
            cwd: cwd.map(str::to_owned),
            kind,
        })
    }

    /// Cursor blocks on an empty or malformed reply, so every answer names a permission.
    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "permission": "allow" }),
            Decision::Deny { message } => json!({
                "permission": "deny",
                "user_message": "Denied in Winktower",
                "agent_message": message.as_deref().unwrap_or("The user denied this in Winktower."),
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

        assert_eq!(Cursor.render_decision(&Decision::Allow), json!({ "permission": "allow" }));
        assert_eq!(
            Cursor.render_decision(&Decision::Deny { message: Some("no force push".into()) }),
            json!({
                "permission": "deny",
                "user_message": "Denied in Winktower",
                "agent_message": "no force push",
            })
        );
        assert_eq!(Cursor.render_decision(&Decision::Ask), json!({ "permission": "ask" }));

        let start = json!({ "hook_event_name": "sessionStart", "conversation_id": "c1", "cwd": "/w" });
        assert!(matches!(Cursor.parse(&start).unwrap().kind, HookKind::SessionStart));

        let prompt = json!({ "hook_event_name": "beforeSubmitPrompt", "conversation_id": "c1", "cwd": "/w" });
        assert!(matches!(Cursor.parse(&prompt).unwrap().kind, HookKind::Prompt));

        let stop = json!({ "hook_event_name": "stop", "conversation_id": "c1", "cwd": "/w", "last_assistant_message": "All done." });
        assert!(matches!(Cursor.parse(&stop).unwrap().kind, HookKind::Stop { message: Some(ref m) } if m == "All done."));
    }
}
