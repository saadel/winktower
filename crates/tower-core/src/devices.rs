//! Paired remote devices: pairing codes, bearer tokens (stored hashed), push tokens.
//! A device token can approve tool calls, i.e. run commands on this machine.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::model::DeviceRef;

/// In the data dir: the token local scripts (`towerd`'s curl hints) send to `/api`.
pub const LOCAL_TOKEN_FILE: &str = "api-token";
pub const PAIRING_TTL: Duration = Duration::from_secs(300);
/// Ephemeral QR pairing token TTL (3 minutes).
pub const EPHEMERAL_TTL: Duration = Duration::from_secs(180);
/// Wrong guesses before a code is thrown away.
const MAX_ATTEMPTS: u8 = 5;

/// Browser Web Push subscription (RFC 8030 / W3C Push API).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushSub {
    pub endpoint: String,
    pub keys: WebPushKeys,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebPushKeys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Device {
    id: Uuid,
    name: String,
    token_hash: String,
    created_at: DateTime<Utc>,
    last_seen_at: Option<DateTime<Utc>>,
    revoked: bool,
    #[serde(default)]
    push_token: Option<String>,
    #[serde(default)]
    web_push: Option<WebPushSub>,
    #[serde(default)]
    notify: Notify,
}

/// What a phone wants to be told about. Everything, until it says otherwise.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notify {
    pub requests: bool,
    pub questions: bool,
    pub finished: bool,
}

impl Default for Notify {
    fn default() -> Self {
        Self { requests: true, questions: true, finished: true }
    }
}

/// A device as UIs see it: no secrets.
#[derive(Debug, Clone, Serialize)]
pub struct DeviceInfo {
    pub id: Uuid,
    pub name: String,
    pub created_at: DateTime<Utc>,
    pub last_seen_at: Option<DateTime<Utc>>,
    pub revoked: bool,
    pub notify: Notify,
}

#[derive(Debug, Clone)]
pub struct Pairing {
    pub code: String,
    pub expires_at: DateTime<Utc>,
    name: String,
    attempts_left: u8,
}

#[derive(Debug, Clone)]
pub struct EphemeralSession {
    pub token_hash: String,
    pub expires_at: DateTime<Utc>,
    pub used: bool,
    pub name: String,
    pub redeemed_by: Option<DeviceRef>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PairingError {
    NoSession,
    Expired,
    AlreadyUsed,
    InvalidToken,
}

impl std::fmt::Display for PairingError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PairingError::NoSession => write!(f, "no active pairing session"),
            PairingError::Expired => write!(f, "pairing token has expired"),
            PairingError::AlreadyUsed => write!(f, "pairing token was already used"),
            PairingError::InvalidToken => write!(f, "invalid pairing token"),
        }
    }
}

#[derive(Default)]
struct Inner {
    devices: Vec<Device>,
    pairing: Option<Pairing>,
    ephemeral: Option<EphemeralSession>,
    /// `None` keeps everything in memory (tests, headless scenes).
    path: Option<PathBuf>,
    /// Hash of the local API token. Until it's set, local `/api` calls are refused.
    local: Option<String>,
}

#[derive(Default)]
pub struct Devices(Mutex<Inner>);

impl Devices {
    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.0.lock().unwrap()
    }

    /// Read saved devices and the local API token (created if missing) from `dir`, and save
    /// there from now on. An unreadable devices file means no device is trusted.
    pub fn load(&self, dir: &Path) {
        let path = dir.join("devices.json");
        let mut inner = self.lock();
        match local_token(dir) {
            Ok(token) => inner.local = Some(hash(&token)),
            Err(e) => tracing::error!("no local API token, local /api calls will be refused: {e}"),
        }
        match std::fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice(&bytes) {
                Ok(devices) => inner.devices = devices,
                Err(e) => tracing::error!("ignoring unreadable {}: {e}", path.display()),
            },
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => tracing::error!("can't read {}: {e}", path.display()),
        }
        inner.path = Some(path);
    }

    pub fn set_local_token(&self, token: &str) {
        self.lock().local = Some(hash(token));
    }

    pub fn is_local_token(&self, token: &str) -> bool {
        self.lock().local.as_deref() == Some(hash(token).as_str())
    }

    /// A fresh 6-digit code; replaces any pending one.
    pub fn start_pairing(&self, name: &str) -> Pairing {
        self.start_pairing_for(name, PAIRING_TTL)
    }

    pub(crate) fn start_pairing_for(&self, name: &str, ttl: Duration) -> Pairing {
        let pairing = Pairing {
            // The low 32 bits of a v4 UUID are all random.
            code: format!("{:06}", Uuid::new_v4().as_u128() as u32 % 1_000_000),
            expires_at: Utc::now() + ttl,
            name: clean_name(name),
            attempts_left: MAX_ATTEMPTS,
        };
        self.lock().pairing = Some(pairing.clone());
        pairing
    }

    /// The code still waiting to be used.
    pub fn pairing(&self) -> Option<Pairing> {
        self.lock().pairing.clone().filter(|p| Utc::now() < p.expires_at)
    }

    /// Start a cryptographically random, single-use ephemeral QR pairing session (3-min TTL).
    pub fn start_ephemeral(&self, name: &str) -> (String, DateTime<Utc>) {
        self.start_ephemeral_for(name, EPHEMERAL_TTL)
    }

    pub fn start_ephemeral_for(&self, name: &str, ttl: Duration) -> (String, DateTime<Utc>) {
        let token = new_token();
        let expires_at = Utc::now() + ttl;
        self.lock().ephemeral = Some(EphemeralSession {
            token_hash: hash(&token),
            expires_at,
            used: false,
            name: clean_name(name),
            redeemed_by: None,
        });
        (token, expires_at)
    }

    /// Current ephemeral session (including redeemed state so UIs can show "Paired!").
    pub fn ephemeral(&self) -> Option<EphemeralSession> {
        self.lock().ephemeral.clone()
    }

    /// Redeem an ephemeral single-use pairing token for a persistent per-device bearer token.
    pub fn exchange_ephemeral(&self, token: &str, device_name: &str) -> Result<(Uuid, String, String), PairingError> {
        let mut inner = self.lock();
        let session = inner.ephemeral.as_mut().ok_or(PairingError::NoSession)?;
        if session.used {
            return Err(PairingError::AlreadyUsed);
        }
        if Utc::now() >= session.expires_at {
            return Err(PairingError::Expired);
        }
        if !ct_eq_hex(&session.token_hash, &hash(token.trim())) {
            return Err(PairingError::InvalidToken);
        }
        session.used = true;
        let fallback = session.name.clone();
        let name = [clean_name(device_name), fallback]
            .into_iter()
            .find(|n| !n.is_empty())
            .unwrap_or_else(|| "iPhone".into());
        let id = Uuid::new_v4();
        let bearer = new_token();
        session.redeemed_by = Some(DeviceRef { id, name: name.clone() });
        inner.devices.push(Device {
            id,
            name: name.clone(),
            token_hash: hash(&bearer),
            created_at: Utc::now(),
            last_seen_at: Some(Utc::now()),
            revoked: false,
            push_token: None,
            web_push: None,
            notify: Notify::default(),
        });
        save(&inner);
        Ok((id, bearer, name))
    }

    /// Trade a code for a new device and its token. The token is returned only here.
    pub fn pair(&self, code: &str, name: &str) -> Option<(Uuid, String)> {
        let mut inner = self.lock();
        let pairing = inner.pairing.as_mut().filter(|p| Utc::now() < p.expires_at)?;
        if pairing.code != code {
            pairing.attempts_left -= 1;
            if pairing.attempts_left == 0 {
                inner.pairing = None;
            }
            return None;
        }
        let fallback = inner.pairing.take().map(|p| p.name).unwrap_or_default();
        let name = [clean_name(name), fallback].into_iter().find(|n| !n.is_empty()).unwrap_or_else(|| "Phone".into());
        let token = new_token();
        let id = Uuid::new_v4();
        inner.devices.push(Device {
            id,
            name,
            token_hash: hash(&token),
            created_at: Utc::now(),
            last_seen_at: None,
            revoked: false,
            push_token: None,
            web_push: None,
            notify: Notify::default(),
        });
        save(&inner);
        Some((id, token))
    }

    /// The non-revoked device holding `token`; records that it was seen.
    pub fn authenticate(&self, token: &str) -> Option<DeviceRef> {
        let hash = hash(token);
        let mut inner = self.lock();
        let device = inner.devices.iter_mut().find(|d| !d.revoked && d.token_hash == hash)?;
        let now = Utc::now();
        // Phones poll every few seconds: only write the file once a minute.
        let stale = device.last_seen_at.is_none_or(|t| (now - t).num_seconds() >= 60);
        if stale {
            device.last_seen_at = Some(now);
        }
        let found = DeviceRef { id: device.id, name: device.name.clone() };
        if stale {
            save(&inner);
        }
        Some(found)
    }

    pub fn is_active(&self, id: Uuid) -> bool {
        self.lock().devices.iter().any(|d| d.id == id && !d.revoked)
    }

    pub fn list(&self) -> Vec<DeviceInfo> {
        self.lock()
            .devices
            .iter()
            .map(|d| DeviceInfo {
                id: d.id,
                name: d.name.clone(),
                created_at: d.created_at,
                last_seen_at: d.last_seen_at,
                revoked: d.revoked,
                notify: d.notify,
            })
            .collect()
    }

    pub(crate) fn revoke(&self, id: Uuid) -> bool {
        self.update(id, |d| {
            d.revoked = true;
            d.push_token = None;
            d.web_push = None;
        })
    }

    pub(crate) fn set_web_push(&self, id: Uuid, sub: Option<WebPushSub>) -> bool {
        let mut inner = self.lock();
        if let Some(ref s) = sub {
            inner
                .devices
                .iter_mut()
                .filter(|d| d.web_push.as_ref().is_some_and(|w| w.endpoint == s.endpoint))
                .for_each(|d| d.web_push = None);
        }
        let Some(d) = inner.devices.iter_mut().find(|d| d.id == id && !d.revoked) else {
            return false;
        };
        d.web_push = sub;
        save(&inner);
        true
    }

    /// Push service reported 404/410 for this subscription: prune it automatically.
    pub(crate) fn drop_web_push(&self, endpoint: &str) {
        let mut inner = self.lock();
        inner
            .devices
            .iter_mut()
            .filter(|d| d.web_push.as_ref().is_some_and(|w| w.endpoint == endpoint))
            .for_each(|d| d.web_push = None);
        save(&inner);
    }

    /// Browser Web Push subscriptions of devices that want this kind of news.
    pub(crate) fn web_push_targets(&self, wants: impl Fn(&Notify) -> bool) -> Vec<WebPushSub> {
        self.lock()
            .devices
            .iter()
            .filter(|d| !d.revoked && wants(&d.notify))
            .filter_map(|d| d.web_push.clone())
            .collect()
    }

    pub(crate) fn set_push_token(&self, id: Uuid, token: Option<String>) -> bool {
        let mut inner = self.lock();
        // One phone, one registration: re-pairing must not push twice.
        if token.is_some() {
            inner.devices.iter_mut().filter(|d| d.push_token == token).for_each(|d| d.push_token = None);
        }
        let Some(d) = inner.devices.iter_mut().find(|d| d.id == id && !d.revoked) else { return false };
        d.push_token = token;
        save(&inner);
        true
    }

    /// Expo said the app is gone from that phone: stop pushing to it.
    pub(crate) fn drop_push_token(&self, token: &str) {
        let mut inner = self.lock();
        inner.devices.iter_mut().filter(|d| d.push_token.as_deref() == Some(token)).for_each(|d| d.push_token = None);
        save(&inner);
    }

    pub(crate) fn set_notify(&self, id: Uuid, notify: Notify) -> bool {
        self.update(id, |d| d.notify = notify)
    }

    /// Push tokens of the devices that want this kind of news.
    pub(crate) fn push_targets(&self, wants: impl Fn(&Notify) -> bool) -> Vec<String> {
        self.lock().devices.iter().filter(|d| !d.revoked && wants(&d.notify)).filter_map(|d| d.push_token.clone()).collect()
    }

    fn update(&self, id: Uuid, f: impl FnOnce(&mut Device)) -> bool {
        let mut inner = self.lock();
        let Some(d) = inner.devices.iter_mut().find(|d| d.id == id) else { return false };
        f(d);
        save(&inner);
        true
    }
}

/// Two v4 UUIDs: 244 bits from the OS random generator.
fn new_token() -> String {
    format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple())
}

/// The saved local token, or a new one (also when the file is empty or cut short).
fn local_token(dir: &Path) -> std::io::Result<String> {
    let path = dir.join(LOCAL_TOKEN_FILE);
    match std::fs::read_to_string(&path) {
        Ok(t) if t.trim().len() >= 32 => return Ok(t.trim().to_owned()),
        Ok(_) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    let token = new_token();
    write_private(&path, token.as_bytes())?;
    Ok(token)
}

fn hash(token: &str) -> String {
    Sha256::digest(token.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn ct_eq_hex(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

/// Shown in the tray and in history, so no control characters and not too long.
fn clean_name(name: &str) -> String {
    name.trim().chars().filter(|c| !c.is_control()).take(40).collect()
}

fn save(inner: &Inner) {
    let Some(path) = &inner.path else { return };
    if let Err(e) = write_private(path, &serde_json::to_vec_pretty(&inner.devices).unwrap_or_default()) {
        tracing::error!("couldn't save {}: {e}", path.display());
    }
}

/// Owner-only, via a temp file and rename.
pub fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(&tmp)?.write_all(bytes)?;
    std::fs::rename(tmp, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn codes_are_single_use_expiring_and_rate_limited() {
        let d = Devices::default();
        let code = d.start_pairing("").code;
        assert_eq!(code.len(), 6);
        assert!(d.pair(&code, "iPhone").is_some());
        assert!(d.pair(&code, "iPhone").is_none(), "reused");

        let expired = d.start_pairing_for("", Duration::ZERO).code;
        assert!(d.pair(&expired, "x").is_none());
        assert!(d.pairing().is_none());

        let code = d.start_pairing("").code;
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..MAX_ATTEMPTS {
            assert!(d.pair(wrong, "x").is_none());
        }
        assert!(d.pair(&code, "x").is_none(), "invalidated after too many guesses");
    }

    #[test]
    fn saved_hashed_and_revocable() {
        let dir = std::env::temp_dir().join(format!("at-devices-{}", Uuid::new_v4()));
        let path = dir.join("devices.json");
        let d = Devices::default();
        d.load(&dir);
        let local = std::fs::read_to_string(dir.join(LOCAL_TOKEN_FILE)).unwrap();
        assert!(d.is_local_token(&local) && !d.is_local_token("guess"));
        let code = d.start_pairing("").code;
        let (id, token) = d.pair(&code, "iPhone").unwrap();
        assert!(!std::fs::read_to_string(&path).unwrap().contains(&token), "only the hash is stored");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for f in [LOCAL_TOKEN_FILE, "devices.json"] {
                let mode = std::fs::metadata(dir.join(f)).unwrap().permissions().mode();
                assert_eq!(mode & 0o777, 0o600, "{f}");
            }
        }

        let reloaded = Devices::default();
        reloaded.load(&dir);
        assert!(reloaded.is_local_token(&local), "same local token after a restart");
        assert_eq!(reloaded.authenticate(&token).unwrap().name, "iPhone");
        assert!(reloaded.revoke(id));
        assert!(reloaded.authenticate(&token).is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn ephemeral_tokens_are_single_use_and_expiring() {
        let d = Devices::default();
        assert_eq!(d.exchange_ephemeral("any", "iPhone").unwrap_err(), PairingError::NoSession);

        let (tok, _) = d.start_ephemeral("");
        assert!(tok.len() >= 64);
        assert_eq!(d.exchange_ephemeral("wrong-token", "iPhone").unwrap_err(), PairingError::InvalidToken);

        let (id, bearer, name) = d.exchange_ephemeral(&tok, "Saad's iPhone").unwrap();
        assert_eq!(name, "Saad's iPhone");
        assert_eq!(d.authenticate(&bearer).unwrap().id, id);

        // Replay must fail explicitly as AlreadyUsed.
        assert_eq!(d.exchange_ephemeral(&tok, "Replay").unwrap_err(), PairingError::AlreadyUsed);
        assert_eq!(d.list().len(), 1);

        // Expired session must fail explicitly as Expired.
        let (exp_tok, _) = d.start_ephemeral_for("", Duration::ZERO);
        assert_eq!(d.exchange_ephemeral(&exp_tok, "Late").unwrap_err(), PairingError::Expired);
    }
}
