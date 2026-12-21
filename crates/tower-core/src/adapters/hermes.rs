//! Hermes Agent (Nous Research): a Python plugin (`assets/hermes-plugin.py`, installed in
//! `~/.hermes/plugins/agent-tower/`) registers lifecycle and tool hooks and posts them here.
//! `pre_tool_call` fires for every matched tool call, so only mutating tools are sent for
//! approval; denying returns `{"action": "block", "message": ...}`.

use serde_json::{json, Value};

use super::{summarize, Adapter};
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct Hermes;

impl Adapter for Hermes {
    fn agent(&self) -> Agent {
        Agent::Hermes
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        let str_of = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
        let session_id = str_of("session_id")?;
        let cwd = str_of("cwd").filter(|c| !c.is_empty());
        let kind = match raw.get("hook_event_name")?.as_str()? {
            "on_session_open" | "on_session_start" => HookKind::SessionStart,
            "pre_llm_call" => HookKind::Prompt,
            "post_llm_call" => HookKind::Stop { message: str_of("message") },
            "on_session_end" => HookKind::Stop { message: None },
            "on_session_finalize" | "on_session_delete" => HookKind::SessionEnd,
            "post_tool_call" => HookKind::ToolEnd { tool: str_of("tool_name").unwrap_or_default() },
            "pre_tool_call" => {
                let tool = str_of("tool_name")?;
                let input = raw.get("tool_input").cloned().unwrap_or(Value::Null);
                let arg = |k: &str| input.get(k).and_then(Value::as_str);
                let summary = match tool.as_str() {
                    "terminal" => arg("command").map(str::to_owned),
                    "write_file" | "patch" | "edit_file" => arg("path").or(arg("file_path")).map(|p| format!("{tool} {p}")),
                    "execute_code" => arg("code").map(str::to_owned),
                    _ => None,
                }
                .unwrap_or_else(|| summarize(&tool, &input));
                HookKind::PermissionRequest { tool, input, summary, suggestions: Vec::new() }
            }
            _ => return None,
        };
        Some(HookEvent { agent: Agent::Hermes, session_id, cwd, kind })
    }

    /// Hermes blocks only on `{"action": "block", ...}`; an empty object lets the tool proceed.
    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Deny { message } => json!({
                "action": "block",
                "message": message.as_deref().unwrap_or("Denied from Winktower"),
            }),
            Decision::Allow | Decision::AllowAlways { .. } | Decision::Ask | Decision::Answer { .. } => json!({}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tool_and_lifecycle_events() {
        let raw = json!({
            "hook_event_name": "pre_tool_call",
            "session_id": "ses_42",
            "cwd": "/tmp/app",
            "tool_name": "terminal",
            "tool_input": { "command": "pytest" },
        });
        let ev = Hermes.parse(&raw).unwrap();
        assert_eq!(ev.session_key(), "hermes:ses_42");
        assert_eq!(ev.cwd.as_deref(), Some("/tmp/app"));
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref tool, ref summary, .. } if tool == "terminal" && summary == "pytest"));

        assert_eq!(
            Hermes.render_decision(&Decision::Deny { message: Some("no".into()) }),
            json!({ "action": "block", "message": "no" })
        );
        assert_eq!(Hermes.render_decision(&Decision::Allow), json!({}));
        assert_eq!(Hermes.render_decision(&Decision::Ask), json!({}));

        let kind = |name: &str| {
            Hermes
                .parse(&json!({ "hook_event_name": name, "session_id": "ses_42", "cwd": "/tmp/app", "message": "Done.", "tool_name": "terminal" }))
                .map(|e| e.kind)
        };
        assert!(matches!(kind("on_session_open"), Some(HookKind::SessionStart)));
        assert!(matches!(kind("on_session_start"), Some(HookKind::SessionStart)));
        assert!(matches!(kind("pre_llm_call"), Some(HookKind::Prompt)));
        assert!(matches!(kind("post_llm_call"), Some(HookKind::Stop { message: Some(m) }) if m == "Done."));
        assert!(matches!(kind("on_session_end"), Some(HookKind::Stop { message: None })));
        assert!(matches!(kind("post_tool_call"), Some(HookKind::ToolEnd { ref tool }) if tool == "terminal"));
        assert!(matches!(kind("on_session_finalize"), Some(HookKind::SessionEnd)));
        assert!(matches!(kind("on_session_delete"), Some(HookKind::SessionEnd)));
        assert!(kind("unknown").is_none());
    }
}
