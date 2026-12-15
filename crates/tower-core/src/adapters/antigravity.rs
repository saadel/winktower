//! Antigravity (App, CLI, IDE): a command hook named `agent-tower` in `~/.gemini/config/hooks.json`
//! pipes `PreToolUse` here through curl. Docs: https://antigravity.google/docs/hooks.
//! It fires for every matched tool call, so "hand back" answers `allow`, which Antigravity
//! documents as "delegate to the default policy"; our Allow is `auto_approve`.

use serde_json::{json, Value};

use super::{summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Antigravity;

impl Adapter for Antigravity {
    fn agent(&self) -> Agent {
        Agent::Antigravity
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        if raw.get("hookEventName")?.as_str()? != "PreToolUse" {
            return None;
        }
        let call = raw.get("toolCall")?;
        let name = call.get("name")?.as_str()?;
        let args = call.get("args").cloned().unwrap_or(Value::Null);
        let arg = |k: &str| args.get(k).and_then(Value::as_str);
        // Show commands and paths the way Claude's cards do.
        let summary = match name {
            "run_command" => arg("CommandLine").map(str::to_owned),
            "write_file" | "edit_file" => arg("Path").map(str::to_owned),
            "call_mcp_tool" => Some(format!("{}: {}", arg("ServerName").unwrap_or("MCP"), arg("ToolName").unwrap_or(""))),
            _ => None,
        }
        .unwrap_or_else(|| summarize(name, &args));
        let cwd = raw.get("cwd").and_then(Value::as_str).filter(|c| !c.is_empty())
            .or_else(|| raw.pointer("/workspacePaths/0").and_then(Value::as_str));
        Some(HookEvent {
            agent: Agent::Antigravity,
            session_id: raw.get("conversationId")?.as_str()?.to_owned(),
            cwd: cwd.map(str::to_owned),
            kind: HookKind::PermissionRequest { tool: name.to_owned(), input: args, summary, suggestions: Vec::new() },
        })
    }

    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "decision": "auto_approve" }),
            Decision::Deny { message } => json!({
                "decision": "deny",
                "reason": message.as_deref().unwrap_or("The user denied this in Agent Tower."),
            }),
            Decision::Ask | Decision::Answer { .. } => json!({ "decision": "allow" }),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_run_command() {
        let raw = json!({ "hookEventName": "PreToolUse", "conversationId": "ec33", "cwd": "", "workspacePaths": ["/w"],
                          "toolCall": { "id": "t1", "name": "run_command", "args": { "CommandLine": "npm test" } }, "stepIdx": 3 });
        let ev = Antigravity.parse(&raw).unwrap();
        assert_eq!(ev.session_key(), "antigravity:ec33");
        assert_eq!(ev.cwd.as_deref(), Some("/w"));
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref summary, .. } if summary == "npm test"));
        assert_eq!(Antigravity.render_decision(&Decision::Ask), json!({ "decision": "allow" }));
    }
}
