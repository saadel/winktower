//! One adapter per agent: raw hook JSON in, [`HookEvent`] out, and a
//! [`Decision`] rendered back into whatever that agent expects.

mod antigravity;
mod claude;
mod codex;
mod copilot;
mod cursor;
mod hermes;
mod opencode;

use serde_json::{json, Value};

use crate::model::{Agent, Decision, HookEvent};

pub trait Adapter: Send + Sync {
    fn agent(&self) -> Agent;
    /// `None` if the payload isn't something we understand.
    fn parse(&self, raw: &Value) -> Option<HookEvent>;
    /// The hook response body for a permission decision.
    fn render_decision(&self, decision: &Decision) -> Value;
}

pub fn for_agent(agent: Agent) -> &'static dyn Adapter {
    match agent {
        Agent::ClaudeCode => &claude::Claude,
        Agent::Codex => &codex::Codex,
        Agent::OpenCode => &opencode::OpenCode,
        Agent::Cursor => &cursor::Cursor,
        Agent::Copilot => &copilot::Copilot,
        Agent::Antigravity => &antigravity::Antigravity,
        Agent::Hermes => &hermes::Hermes,
    }
}

/// Claude Code and Codex share the `PermissionRequest` response shape.
pub(crate) fn permission_response(decision: &Decision) -> Value {
    match decision {
        Decision::Allow => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow" }
            }
        }),
        Decision::Answer { input, .. } => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow", "updatedInput": input }
            }
        }),
        Decision::AllowAlways { permissions } if !permissions.is_empty() => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": { "behavior": "allow", "updatedPermissions": permissions }
            }
        }),
        // Nothing to remember: a plain allow.
        Decision::AllowAlways { .. } => permission_response(&Decision::Allow),
        Decision::Deny { message } => json!({
            "hookSpecificOutput": {
                "hookEventName": "PermissionRequest",
                "decision": {
                    "behavior": "deny",
                    "message": message.as_deref().unwrap_or("Denied from Winktower")
                }
            }
        }),
        // No decision: the agent falls back to its own prompt.
        Decision::Ask => json!({}),
    }
}

/// A one-line, human-judgeable description of a tool call.
pub(crate) fn summarize(tool: &str, input: &Value) -> String {
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let line = match tool {
        "Bash" | "shell" | "exec_command" => s("command").map(str::to_owned),
        "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "Read" => {
            s("file_path").or(s("notebook_path")).map(|p| format!("{tool} {p}"))
        }
        "apply_patch" => s("command").map(patch_files).or(Some("apply_patch".into())),
        "ExitPlanMode" => s("plan").map(str::to_owned),
        "WebFetch" => s("url").map(|u| format!("fetch {u}")),
        "WebSearch" => s("query").map(|q| format!("search \"{q}\"")),
        "AskUserQuestion" => input.get("questions").and_then(Value::as_array).map(|qs| {
            qs.iter().filter_map(|q| q.get("question")?.as_str()).collect::<Vec<_>>().join("\n")
        }),
        _ => None,
    };
    let line = line.unwrap_or_else(|| {
        let compact = input.to_string();
        format!("{tool} {compact}")
    });
    truncate(&crate::model::visible(&line), 300)
}

/// `apply_patch src/a.rs, src/b.rs` from the patch's `*** Update/Add/Delete File:` lines.
fn patch_files(patch: &str) -> String {
    let files: Vec<&str> = patch.lines().filter_map(|l| l.strip_prefix("*** ")?.split_once(" File: ").map(|(_, f)| f.trim())).collect();
    if files.is_empty() { "apply_patch".into() } else { format!("apply_patch {}", files.join(", ")) }
}

fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_owned()
    } else {
        let cut: String = s.chars().take(max).collect();
        format!("{cut}…")
    }
}
