//! Tells paired phones what they asked to hear about, through the Expo Push API. Uses the system `curl`
//! (the hooks already rely on it) rather than pulling in a TLS client.

use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use sad_web_push::{
    ContentEncoding, HyperWebPushClient, SubscriptionInfo, Urgency, VapidSignatureBuilder,
    WebPushClient, WebPushError, WebPushMessageBuilder,
};
use serde_json::{json, Value};
use tokio::io::AsyncWriteExt;
use tokio::sync::broadcast::error::RecvError;

use crate::devices::{write_private, WebPushSub};
use crate::model::TowerEvent;
use crate::store::Store;

pub const EXPO_PUSH_URL: &str = "https://exp.host/--/api/v2/push/send";
pub const VAPID_KEY_FILE: &str = "vapid-key.pem";
const BODY_CHARS: usize = 180;

/// Load the persisted P-256 VAPID private key (PKCS#8 PEM) from `dir`, or generate and save a
/// new one with owner-only (`0o600`) permissions so browser subscriptions stay valid across restarts.
pub fn load_or_generate_vapid_pem(dir: &Path) -> anyhow::Result<String> {
    let path = dir.join(VAPID_KEY_FILE);
    if let Ok(pem) = std::fs::read_to_string(&path) {
        if VapidSignatureBuilder::from_pem_no_sub(pem.as_bytes()).is_ok() {
            return Ok(pem);
        }
    }
    let kp = rcgen::KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
    let pem = kp.serialize_pem();
    write_private(&path, pem.as_bytes())?;
    Ok(pem)
}

/// Return the URL-safe base64 (unpadded) uncompressed P-256 public key for `applicationServerKey`.
pub fn vapid_public_key_b64(pem: &str) -> anyhow::Result<String> {
    let builder = VapidSignatureBuilder::from_pem_no_sub(pem.as_bytes())?;
    Ok(URL_SAFE_NO_PAD.encode(builder.get_public_key()))
}

/// Push requests, questions and finished turns to the devices that want them. Call inside a
/// tokio runtime.
pub fn spawn(store: Arc<Store>, url: String) {
    spawn_named(store, url, None);
}

/// Like [`spawn`], prefixing notification titles with `host` so multi-computer phones know where
/// each notification came from. Also dispatches self-hosted VAPID Web Push to paired browsers.
pub fn spawn_named(store: Arc<Store>, url: String, host: Option<String>) {
    let vapid_pem = load_or_generate_vapid_pem(&crate::data_dir()).ok();
    let wp_client = vapid_pem
        .as_ref()
        .and_then(|_| HyperWebPushClient::new().ok())
        .map(Arc::new);
    let mut rx = store.subscribe();
    tokio::spawn(async move {
        loop {
            let (to, web_to, title, body, data) = match rx.recv().await {
                Ok(TowerEvent::ApprovalRequested(a)) => {
                    let question = a.tool_label() == "question";
                    let want = |n: &crate::devices::Notify| if question { n.questions } else { n.requests };
                    (
                        store.devices.push_targets(want),
                        store.devices.web_push_targets(want),
                        title_with(host.as_deref(), &format!("{} {}", a.agent.label(), a.headline())),
                        a.summary,
                        json!({ "approval_id": a.id, "url": "/" }),
                    )
                }
                Ok(TowerEvent::Finished(s)) => (
                    store.devices.push_targets(|n| n.finished),
                    store.devices.web_push_targets(|n| n.finished),
                    title_with(host.as_deref(), &format!("{} finished in {}", s.agent.label(), s.project)),
                    s.last_message.unwrap_or_else(|| "Your turn.".into()),
                    json!({ "url": "/" }),
                ),
                Ok(_) | Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            if !to.is_empty() {
                tokio::spawn(send(store.clone(), url.clone(), messages(&to, &title, &body, &data), to));
            }
            if !web_to.is_empty() {
                if let (Some(ref client), Some(ref pem)) = (&wp_client, &vapid_pem) {
                    tokio::spawn(send_web_push(
                        store.clone(),
                        client.clone(),
                        pem.clone(),
                        web_to,
                        title,
                        body,
                    ));
                }
            }
        }
    });
}

async fn send_web_push(
    store: Arc<Store>,
    client: Arc<HyperWebPushClient>,
    vapid_pem: String,
    subs: Vec<WebPushSub>,
    title: String,
    text: String,
) {
    let mut body: String = text.chars().take(BODY_CHARS).collect();
    if body.len() < text.len() {
        body.push('…');
    }
    let payload = json!({ "title": title, "body": body, "url": "/" }).to_string();
    let Ok(partial) = VapidSignatureBuilder::from_pem_no_sub(vapid_pem.as_bytes()) else {
        return;
    };
    for sub in subs {
        let info = SubscriptionInfo::new(&sub.endpoint, &sub.keys.p256dh, &sub.keys.auth);
        let mut sig_builder = partial.clone().add_sub_info(&info);
        sig_builder.add_claim("sub", "mailto:noreply@winktower.local");
        let Ok(sig) = sig_builder.build() else {
            continue;
        };
        let mut builder = WebPushMessageBuilder::new(&info);
        builder.set_payload(ContentEncoding::Aes128Gcm, payload.as_bytes());
        builder.set_vapid_signature(sig);
        builder.set_urgency(Urgency::High);
        let Ok(msg) = builder.build() else {
            continue;
        };
        match client.send(msg).await {
            Ok(()) => {}
            Err(WebPushError::EndpointNotFound(_) | WebPushError::EndpointNotValid(_)) => {
                tracing::info!("pruning expired web push subscription: {}", sub.endpoint);
                store.devices.drop_web_push(&sub.endpoint);
            }
            Err(e) => tracing::warn!("web push failed: {e}"),
        }
    }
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

    #[test]
    fn vapid_keypair_generates_persists_and_encodes_public_key() {
        let dir = std::env::temp_dir().join(format!("wt-vapid-{}", uuid::Uuid::new_v4()));
        let pem1 = load_or_generate_vapid_pem(&dir).unwrap();
        let pem2 = load_or_generate_vapid_pem(&dir).unwrap();
        assert_eq!(pem1, pem2, "VAPID key must be reused across restarts");

        let pub_b64 = vapid_public_key_b64(&pem1).unwrap();
        let raw = URL_SAFE_NO_PAD.decode(&pub_b64).unwrap();
        assert_eq!(raw.len(), 65, "uncompressed P-256 public key is 65 bytes");
        assert_eq!(raw[0], 0x04);

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join(VAPID_KEY_FILE)).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::remove_dir_all(dir).ok();
    }
}
