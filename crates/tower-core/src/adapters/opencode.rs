//! OpenCode 2.x: a plugin (`assets/opencode-plugin.js`, in OpenCode's plugin folder) posts its
//! `ctx.permission.hook("evaluate")` calls here when a request would prompt the user.
//! It also reports turns as `session.started`, `.finished` and `.ended`.
//! Plugin API: `@opencode/plugin` v2 (`Context.permission.hook`, `Context.event`).

use serde_json::{Value, json};

use super::Adapter;
use crate::model::{Agent, Decision, HookEvent, HookKind};

pub struct OpenCode;

impl Adapter for OpenCode {
    fn agent(&self) -> Agent {
        Agent::OpenCode
    }

    fn parse(&self, raw: &Value) -> Option<HookEvent> {
        let str_of = |k: &str| raw.get(k).and_then(Value::as_str).map(str::to_owned);
        let turn = match raw.get("hook_event_name")?.as_str()? {
            "permission.evaluate" => None,
            "session.started" => Some(HookKind::Prompt),
            "session.finished" => Some(HookKind::Stop { message: str_of("message") }),
            "session.ended" => Some(HookKind::SessionEnd),
            _ => return None,
        };
        if let Some(kind) = turn {
            return Some(HookEvent { agent: Agent::OpenCode, session_id: str_of("sessionID")?, cwd: str_of("cwd"), kind });
        }
        let p = raw.get("permission")?;
        let tool = p.get("action").and_then(Value::as_str).unwrap_or("permission").to_owned();
        let resources: Vec<&str> = p.get("resources").and_then(Value::as_array).map(|r| r.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
        let summary = if resources.is_empty() { tool.clone() } else { resources.join(" ") };
        Some(HookEvent {
            agent: Agent::OpenCode,
            session_id: p.get("sessionID")?.as_str()?.to_owned(),
            cwd: str_of("cwd"),
            kind: HookKind::PermissionRequest {
                tool,
                input: p.get("metadata").cloned().unwrap_or(Value::Null),
                summary,
                suggestions: Vec::new(),
            },
        })
    }

    /// The plugin reads `decision.behavior` (and `message` for a deny). OpenCode's evaluate hook
    /// takes allow / deny / ask, so "don't ask again" is a plain allow.
    fn render_decision(&self, decision: &Decision) -> Value {
        match decision {
            Decision::Allow | Decision::AllowAlways { .. } => json!({ "decision": { "behavior": "allow" } }),
            Decision::Deny { message } => json!({ "decision": { "behavior": "deny", "message": message } }),
            Decision::Ask | Decision::Answer { .. } => json!({}),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_evaluate_and_renders() {
        let raw = json!({
            "hook_event_name": "permission.evaluate", "cwd": "/tmp/web",
            "permission": { "sessionID": "ses_1", "action": "shell", "resources": ["npm test"], "metadata": {} }
        });
        let ev = OpenCode.parse(&raw).unwrap();
        assert_eq!(ev.session_key(), "opencode:ses_1");
        assert!(matches!(ev.kind, HookKind::PermissionRequest { ref summary, ref tool, .. } if summary == "npm test" && tool == "shell"));

        assert_eq!(
            OpenCode.render_decision(&Decision::Deny { message: Some("use pnpm".into()) }),
            json!({ "decision": { "behavior": "deny", "message": "use pnpm" } })
        );
        assert_eq!(OpenCode.render_decision(&Decision::Ask), json!({}));
    }

    #[test]
    fn parses_turns() {
        let kind = |name: &str| OpenCode.parse(&json!({ "hook_event_name": name, "cwd": "/tmp/web", "sessionID": "ses_1", "message": "Done." })).map(|ev| ev.kind);
        assert!(matches!(kind("session.started"), Some(HookKind::Prompt)));
        assert!(matches!(kind("session.finished"), Some(HookKind::Stop { message: Some(m) }) if m == "Done."));
        assert!(matches!(kind("session.ended"), Some(HookKind::SessionEnd)));
        assert!(kind("session.other").is_none());
    }
}
