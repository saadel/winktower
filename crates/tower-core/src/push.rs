//! Tells paired phones what they asked to hear about, through the Expo Push API. Uses the system `curl`
//! (the hooks already rely on it) rather than pulling in a TLS client.

use std::process::Stdio;
use std::sync::Arc;

use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast::error::RecvError;

use crate::model::TowerEvent;
use crate::store::Store;

pub const EXPO_PUSH_URL: &str = "https://exp.host/--/api/v2/push/send";
const BODY_CHARS: usize = 180;

/// Push requests, questions and finished turns to the devices that want them. Call inside a
/// tokio runtime.
pub fn spawn(store: Arc<Store>, url: String) {
    spawn_named(store, url, None);
}

/// Like [`spawn`], prefixing notification titles with `host` so multi-computer phones know where
/// each notification came from.
pub fn spawn_named(store: Arc<Store>, url: String, host: Option<String>) {
    let mut rx = store.subscribe();
    tokio::spawn(async move {
        loop {
            let (to, title, body, data) = match rx.recv().await {
                Ok(TowerEvent::ApprovalRequested(a)) => {
                    let question = a.tool_label() == "question";
                    (
                        store.devices.push_targets(|n| if question { n.questions } else { n.requests }),
                        title_with(host.as_deref(), &format!("{} {}", a.agent.label(), a.headline())),
                        a.summary,
                        json!({ "approval_id": a.id }),
                    )
                }
                Ok(TowerEvent::Finished(s)) => (
                    store.devices.push_targets(|n| n.finished),
                    title_with(host.as_deref(), &format!("{} finished in {}", s.agent.label(), s.project)),
                    s.last_message.unwrap_or_else(|| "Your turn.".into()),
                    json!({}),
                ),
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            if !to.is_empty() {
                tokio::spawn(send(store.clone(), url.clone(), messages(&to, &title, &body, &data), to));
            }
        }
    });
}

/// Short name of this computer for notification titles (`TOWER_NAME` or `hostname`).
pub fn host_label() -> Option<String> {
    let raw = std::env::var("TOWER_NAME").ok().filter(|s| !s.trim().is_empty()).or_else(|| {
        let out = std::process::Command::new("hostname").output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).into_owned())
    })?;
    let name = raw.trim().split('.').next()?.trim();
    (!name.is_empty()).then(|| name.chars().take(32).collect())
}

fn title_with(host: Option<&str>, base: &str) -> String {
    match host.filter(|h| !h.is_empty()) {
        Some(h) => format!("{h} · {base}"),
        None => base.to_owned(),
    }
}

/// One message per device. No action buttons: answering needs the app, unlocked.
fn messages(to: &[String], title: &str, text: &str, data: &Value) -> Value {
    let mut body: String = text.chars().take(BODY_CHARS).collect();
    if body.len() < text.len() {
        body.push('…');
    }
    to.iter()
        .map(|to| {
            json!({
                "to": to,
                "title": title,
                "body": body,
                "data": data,
                "sound": "default",
                "priority": "high",
                "channelId": "approvals",
            })
        })
        .collect()
}

async fn send(store: Arc<Store>, url: String, messages: Value, to: Vec<String>) {
    // The body goes over stdin so commands don't show up in the process list.
    let child = tokio::process::Command::new("curl")
        .args(["-sS", "--fail-with-body", "--max-time", "10", "-H", "Content-Type: application/json", "--data-binary", "@-"])
        .arg(&url)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let result = async {
        let mut child = child?;
        if let Some(mut stdin) = child.stdin.take() {
            stdin.write_all(messages.to_string().as_bytes()).await?;
        }
        child.wait_with_output().await
    };
    match result.await {
        Ok(out) => {
            let reply = String::from_utf8_lossy(&out.stdout);
            if !out.status.success() || reply.contains("\"error\"") {
                tracing::warn!("push failed: {reply}{}", String::from_utf8_lossy(&out.stderr));
            }
            // Tickets come back in message order.
            let tickets: Value = serde_json::from_str(&reply).unwrap_or_default();
            for (token, ticket) in to.iter().zip(tickets["data"].as_array().into_iter().flatten()) {
                if ticket["details"]["error"] == "DeviceNotRegistered" {
                    store.devices.drop_push_token(token);
                }
            }
        }
        Err(e) => tracing::warn!("push failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn title_includes_host_when_present() {
        assert_eq!(title_with(None, "Claude Code wants Bash"), "Claude Code wants Bash");
        assert_eq!(title_with(Some("vps"), "Claude Code wants Bash"), "vps · Claude Code wants Bash");
    }
}
