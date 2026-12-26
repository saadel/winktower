//! Localhost HTTP surface. Paired devices reach it through `tailscale serve`.
//!
//! | Route                          | Who calls it                                   |
//! |--------------------------------|------------------------------------------------|
//! | `POST /hooks/{agent}`          | agent hooks (`claude`, `codex`)                |
//! | `GET  /api/state`              | UIs / scripts: sessions + pending approvals    |
//! | `POST /api/approvals/{id}`     | UIs / scripts: `{"behavior":"allow"}` etc.     |
//! | `GET  /api/events`             | UIs: server-sent events with every change      |
//! | `GET  /health`                 | liveness                                       |
//! | `POST /api/pair/request`       | this computer: start pairing, get a code       |
//! | `POST /api/pair`               | phone: trade the code for a token              |
//! | `GET  /api/devices`            | UIs: paired devices                            |
//! | `DELETE /api/devices/{id}`     | revoke (this computer, or the device itself)   |
//! | `POST /api/devices/{id}/push-token` | phone: register for push                  |
//! | `POST /api/devices/{id}/notify`     | phone: choose what to be told about       |
//!
//! Every `/api` route needs `Authorization: Bearer <token>`, except `POST /api/pair` (which
//! needs a pairing code). **Local** callers (loopback `Host`, no proxy headers) send the token
//! in `<data dir>/api-token`; hooks and `/health` need none. **Remote** callers (through
//! `tailscale serve`, `*.ts.net` only) send a device token and can't post hooks or start a
//! pairing. The tray app calls the store directly and needs no token.

use std::convert::Infallible;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Extension, Path, Query, Request, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::middleware::{self, Next};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{Html, IntoResponse, Redirect, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use futures_util::{Stream, StreamExt};
use serde::Deserialize;
use serde_json::{json, Value};
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::adapters;
use crate::devices::{Notify, PairingError, WebPushSub};
use crate::model::{Agent, Decision, DeviceRef, HookKind, Outcome, Snapshot, TowerEvent};
use crate::pairing;
use crate::policy::PolicyMode;
use crate::push;
use crate::store::{ApprovalGuard, Store};
use crate::tls::HostCert;

#[derive(Debug, Clone)]
pub struct Config {
    pub addr: SocketAddr,
    /// Optional direct LAN HTTPS bind address (e.g. `0.0.0.0:47822`).
    /// Never exposes unauthenticated endpoints, hooks, or local pairing routes.
    pub lan_addr: Option<SocketAddr>,
    /// Extra allowed `Host` header names/IPs for LAN access (lowercased, without port).
    pub lan_hosts: Vec<String>,
    /// Directory where the host TLS certificate/key are persisted (defaults to `data_dir()`).
    pub tls_dir: Option<std::path::PathBuf>,
    /// How long a permission request waits for a human before falling back to
    /// the agent's own prompt. Keep it under the hook timeout (600s in the
    /// generated Claude Code config) so we answer before the agent gives up.
    pub approval_timeout: Duration,
    /// Where push notifications are sent; tests point this at themselves.
    pub push_url: String,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            addr: crate::DEFAULT_ADDR.parse().unwrap(),
            lan_addr: None,
            lan_hosts: Vec::new(),
            tls_dir: None,
            approval_timeout: Duration::from_secs(590),
            push_url: push::EXPO_PUSH_URL.into(),
        }
    }
}

/// Live transport info exposed to `towerd pair` and `apps/bar`.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct ServerInfo {
    pub name: String,
    pub lan: Option<String>,
    pub lan_enabled: bool,
    pub fp: Option<String>,
    pub policy_mode: PolicyMode,
}

#[derive(Clone)]
struct AppState {
    store: Arc<Store>,
    cfg: Config,
    info: Arc<std::sync::Mutex<ServerInfo>>,
    /// The last raw `PermissionRequest` payload, for `GET /api/debug/last-request`: shows
    /// exactly what an agent sent (field names change between agent versions).
    last_request: Arc<std::sync::Mutex<Option<Value>>>,
}

pub fn router(store: Arc<Store>, cfg: Config) -> Router {
    router_with_info(store, cfg, Arc::new(std::sync::Mutex::new(ServerInfo::default())))
}

fn router_with_info(store: Arc<Store>, cfg: Config, info: Arc<std::sync::Mutex<ServerInfo>>) -> Router {
    let state_ = AppState { store, cfg, info, last_request: Default::default() };
    Router::new()
        .route("/", get(web_ui))
        .route("/manifest.webmanifest", get(web_manifest))
        .route("/icon.svg", get(web_icon))
        .route("/sw.js", get(service_worker))
        .route("/pair", get(web_pair_page))
        .route("/pair/web", post(web_pair_submit))
        .route("/health", get(|| async { "ok" }))
        .route("/hooks/{agent}", post(hook))
        .route("/pair/exchange", post(pair_exchange))
        .route("/api/state", get(state))
        .route("/api/info", get(server_info))
        .route("/api/approvals/{id}", post(decide))
        .route("/api/events", get(events))
        .route("/api/push/vapid-key", get(vapid_key))
        .route("/api/push/subscribe", post(web_push_subscribe))
        .route("/api/debug/last-request", get(last_request))
        .route("/api/pair/request", post(pair_request))
        .route("/api/pair/ephemeral", post(pair_ephemeral))
        .route("/api/pair", post(pair))
        .route("/api/devices", get(devices))
        .route("/api/devices/{id}", delete(revoke))
        .route("/api/devices/{id}/push-token", post(push_token))
        .route("/api/devices/{id}/notify", post(notify))
        .layer(middleware::from_fn_with_state(state_.clone(), authorize))
        .with_state(state_)
}

/// Start the daemon HTTP server on loopback (`cfg.addr`) and, if configured,
/// the pinned-TLS LAN HTTPS listener on `cfg.lan_addr`.
pub async fn serve(store: Arc<Store>, mut cfg: Config) -> anyhow::Result<()> {
    let host_name = pairing::host_display_name();
    let info = Arc::new(std::sync::Mutex::new(ServerInfo {
        name: host_name.clone(),
        lan: None,
        lan_enabled: cfg.lan_addr.is_some(),
        fp: None,
        policy_mode: store.policy.mode(),
    }));

    // Optionally bring up the direct LAN HTTPS listener with a self-signed cert.
    let lan_handle = if let Some(lan_addr) = cfg.lan_addr {
        let lan_ip = pairing::discover_lan_ip();
        let ts_ip = pairing::discover_tailscale_ip();
        let local_name = pairing::local_hostname();

        let mut sans = vec!["127.0.0.1".to_owned(), "localhost".to_owned()];
        if let Some(ip) = lan_ip {
            sans.push(ip.to_string());
        }
        if let Some(ip) = ts_ip {
            sans.push(ip.to_string());
        }
        if let Some(ref ln) = local_name {
            sans.push(ln.clone());
        }
        for h in &cfg.lan_hosts {
            let h = h.trim().to_ascii_lowercase();
            if !h.is_empty() && !sans.contains(&h) {
                sans.push(h);
            }
        }
        cfg.lan_hosts = sans.clone();

        let tls_dir = cfg.tls_dir.clone().unwrap_or_else(crate::data_dir);
        let cert = HostCert::load_or_generate(&tls_dir, &sans)?;
        let tls_cfg = cert.server_config()?;
        let lan_url = lan_ip.map(|ip| pairing::lan_url(ip, lan_addr.port()));

        {
            let mut inf = info.lock().unwrap();
            inf.lan = lan_url.clone();
            inf.fp = Some(cert.fingerprint.clone());
        }

        let lan_router = router_with_info(store.clone(), cfg.clone(), info.clone());
        let listener = tokio::net::TcpListener::bind(lan_addr).await?;
        tracing::info!(
            "winktower LAN TLS listening on https://{lan_addr} (endpoint={}, fp={}...)",
            lan_url.as_deref().unwrap_or("unknown"),
            &cert.fingerprint[..12]
        );
        Some(tokio::spawn(serve_tls(listener, lan_router, tls_cfg)))
    } else {
        None
    };

    let listener = tokio::net::TcpListener::bind(cfg.addr).await?;
    tracing::info!("winktower listening on http://{}", cfg.addr);
    push::spawn_named(store.clone(), cfg.push_url.clone(), push::host_label());
    let app = router_with_info(store, cfg, info);
    let res = axum::serve(listener, app).await;
    if let Some(h) = lan_handle {
        h.abort();
    }
    res?;
    Ok(())
}

/// Serve an `axum::Router` over TLS using `tokio-rustls` + `hyper` HTTP/1.1.
async fn serve_tls(
    listener: tokio::net::TcpListener,
    app: Router,
    tls_cfg: Arc<rustls::ServerConfig>,
) -> anyhow::Result<()> {
    use hyper_util::rt::TokioIo;
    use hyper_util::service::TowerToHyperService;

    let acceptor = tokio_rustls::TlsAcceptor::from(tls_cfg);
    loop {
        let (stream, _peer) = match listener.accept().await {
            Ok(pair) => pair,
            Err(e) => {
                tracing::warn!("LAN TLS accept error: {e}");
                continue;
            }
        };
        let acceptor = acceptor.clone();
        let service = app.clone();
        tokio::spawn(async move {
            let Ok(tls_stream) = acceptor.accept(stream).await else {
                return;
            };
            let io = TokioIo::new(tls_stream);
            let hyper_svc = TowerToHyperService::new(service);
            if let Err(e) = hyper::server::conn::http1::Builder::new()
                .serve_connection(io, hyper_svc)
                .await
            {
                tracing::debug!("LAN TLS conn closed: {e}");
            }
        });
    }
}

/// Who sent a request.
#[derive(Clone)]
enum Caller {
    /// A process on this computer.
    Local,
    /// A paired device, over the network.
    Device(DeviceRef),
    /// Not yet paired; only `POST /api/pair` lets this through.
    Unpaired,
}

impl Caller {
    /// Phones don't show history; leaving it out keeps every update small.
    fn view(&self, mut snap: Snapshot) -> Snapshot {
        if let Caller::Device(_) = self {
            snap.history = Arc::default();
        }
        snap
    }
}

/// The `Host` header's name, without port, brackets or trailing dot.
fn hostname(headers: &HeaderMap) -> String {
    let host = headers.get(header::HOST).and_then(|h| h.to_str().ok()).unwrap_or("");
    let name = match host.strip_prefix('[') {
        Some(v6) => v6.split(']').next(),
        None => host.split(':').next(),
    };
    name.unwrap_or("").trim_end_matches('.').to_ascii_lowercase()
}

/// `tailscale serve` connects from loopback and keeps the client's `Host`, which a peer can set
/// to `127.0.0.1`. It always adds `X-Forwarded-Host`, so any proxy header means "not local".
/// (Raw TCP forwarding adds nothing: never expose the port that way.)
fn proxied(headers: &HeaderMap) -> bool {
    headers.keys().any(|k| {
        let k = k.as_str();
        k.starts_with("x-forwarded-") || k.starts_with("tailscale-") || k == "forwarded" || k == "x-real-ip"
    })
}

const SESSION_COOKIE: &str = "winktower_token";
const WEB_UI_HTML: &str = include_str!("web.html");

/// Extract the session token from `Cookie: winktower_token=...`.
fn cookie_token(headers: &HeaderMap) -> Option<&str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|s| s.split(';'))
        .find_map(|pair| pair.trim().strip_prefix(&format!("{SESSION_COOKIE}=")))
        .map(str::trim)
        .filter(|t| !t.is_empty())
}

/// What a paired device may call. Hooks and starting a pairing are for this computer only.
fn remote_route(path: &str) -> bool {
    matches!(
        path,
        "/" | "/health" | "/api/state" | "/api/events" | "/api/devices" | "/api/push/vapid-key" | "/api/push/subscribe"
    )
        || path.starts_with("/api/approvals/")
        || path.starts_with("/api/devices/")
}

/// Hooks and `/health` from this computer pass; every other route needs a token. Hosts other
/// than loopback, `*.ts.net`, and configured LAN hosts are refused, which blocks DNS rebinding.
/// (Cross-origin JSON POSTs are already blocked by CORS preflight: we send no CORS headers.)
async fn authorize(State(app): State<AppState>, mut req: Request, next: Next) -> Response {
    let host = hostname(req.headers());
    let loopback = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1");
    let local = loopback && !proxied(req.headers());
    let tailnet_host = host.ends_with(".ts.net");
    let lan_host = !app.cfg.lan_hosts.is_empty() && app.cfg.lan_hosts.iter().any(|h| h == &host);
    let path = req.uri().path();
    if !(loopback || tailnet_host || lan_host) {
        return (StatusCode::FORBIDDEN, "host not allowed").into_response();
    }
    let token = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|h| h.to_str().ok())
        .and_then(|h| h.strip_prefix("Bearer "))
        .map(str::trim)
        .or_else(|| cookie_token(req.headers()));
    let caller = if matches!(path, "/api/pair" | "/pair/exchange" | "/pair" | "/pair/web" | "/manifest.webmanifest" | "/icon.svg" | "/sw.js") {
        Caller::Unpaired
    } else if local && (!path.starts_with("/api/") || token.is_some_and(|t| app.store.devices.is_local_token(t))) {
        Caller::Local
    } else {
        // A device token also works over loopback (a phone app pointed at localhost in dev).
        match token.and_then(|t| app.store.devices.authenticate(t)) {
            None if path == "/" => {
                return (
                    StatusCode::UNAUTHORIZED,
                    Html(unpaired_html("Open the pairing link from Winktower on your computer to connect this browser.")),
                )
                    .into_response();
            }
            None => return (StatusCode::UNAUTHORIZED, "missing or invalid token").into_response(),
            Some(_) if !remote_route(path) => return (StatusCode::FORBIDDEN, "local only").into_response(),
            Some(d) => Caller::Device(d),
        }
    };
    req.extensions_mut().insert(caller);
    next.run(req).await
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

fn unpaired_html(msg: &str) -> String {
    let msg = html_escape(msg);
    format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><title>Winktower</title><style>body{{margin:0;padding:32px 20px;font:15px/1.5 -apple-system,BlinkMacSystemFont,sans-serif;background:#111113;color:#f3f3f5;display:flex;justify-content:center}}main{{max-width:380px;width:100%;background:#1c1c1f;border:1px solid rgba(255,255,255,.1);border-radius:16px;padding:24px}}h1{{margin:0 0 8px;font-size:20px}}p{{margin:0;color:#9a9aa4}}@media(prefers-color-scheme:light){{body{{background:#f5f5f7;color:#111113}}main{{background:#fff;border-color:rgba(0,0,0,.09)}}p{{color:#66666e}}}}</style></head><body><main><h1>Winktower</h1><p>{msg}</p></main></body></html>"#
    )
}

async fn web_ui() -> Html<&'static str> {
    Html(WEB_UI_HTML)
}

async fn web_manifest() -> Response {
    const MANIFEST: &str = r##"{"name":"Winktower","short_name":"Winktower","start_url":"/","display":"standalone","background_color":"#111113","theme_color":"#111113","icons":[{"src":"/icon.svg","sizes":"any","type":"image/svg+xml","purpose":"any maskable"}]}"##;
    ([(header::CONTENT_TYPE, "application/manifest+json")], MANIFEST).into_response()
}

async fn web_icon() -> Response {
    const ICON_SVG: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 128 128"><rect width="128" height="128" rx="28" fill="#111113"/><rect x="28" y="34" width="72" height="54" rx="16" fill="#22c55e"/><circle cx="50" cy="61" r="7" fill="#052e16"/><path d="M70 61c4-6 12-6 16 0" fill="none" stroke="#052e16" stroke-width="6" stroke-linecap="round"/><rect x="58" y="88" width="12" height="18" rx="4" fill="#22c55e"/></svg>"##;
    ([(header::CONTENT_TYPE, "image/svg+xml")], ICON_SVG).into_response()
}

async fn service_worker() -> Response {
    const SW: &str = r#"self.addEventListener('push', (e) => {
  let data = { title: 'Winktower', body: 'Agent waiting for approval.', url: '/' };
  try { if (e.data) data = Object.assign(data, e.data.json()); } catch {}
  e.waitUntil(self.registration.showNotification(data.title, {
    body: data.body,
    icon: '/icon.svg',
    badge: '/icon.svg',
    data: { url: data.url || '/' },
  }));
});
self.addEventListener('notificationclick', (e) => {
  e.notification.close();
  const target = (e.notification.data && e.notification.data.url) || '/';
  e.waitUntil(clients.matchAll({ type: 'window', includeUncontrolled: true }).then((list) => {
    for (const c of list) {
      if ('focus' in c) return c.focus();
    }
    return clients.openWindow(target);
  }));
});
"#;
    ([(header::CONTENT_TYPE, "application/javascript")], SW).into_response()
}

async fn vapid_key(State(app): State<AppState>) -> Response {
    let dir = app.cfg.tls_dir.clone().unwrap_or_else(crate::data_dir);
    match push::load_or_generate_vapid_pem(&dir).and_then(|pem| push::vapid_public_key_b64(&pem)) {
        Ok(key) => Json(json!({ "public_key": key })).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

async fn web_push_subscribe(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
    Json(sub): Json<WebPushSub>,
) -> StatusCode {
    let Caller::Device(d) = caller else {
        return StatusCode::FORBIDDEN;
    };
    if !sub.endpoint.starts_with("https://") || sub.keys.p256dh.is_empty() || sub.keys.auth.is_empty() {
        return StatusCode::BAD_REQUEST;
    }
    if app.store.devices.set_web_push(d.id, Some(sub)) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

#[derive(Deserialize, Default)]
struct WebPairQuery {
    #[serde(default)]
    tok: String,
    #[serde(default)]
    name: String,
}

/// Renders a confirmation page WITHOUT consuming the single-use token, so link previewers
/// and browser preloading can't burn it before the user taps Connect.
async fn web_pair_page(State(app): State<AppState>, Query(q): Query<WebPairQuery>) -> Response {
    if q.tok.trim().is_empty() {
        return (StatusCode::BAD_REQUEST, Html(unpaired_html("Missing pairing token. Scan a fresh QR code from Winktower."))).into_response();
    }
    let info = app.info.lock().unwrap().clone();
    let host = html_escape(if !q.name.trim().is_empty() {
        q.name.trim()
    } else if !info.name.is_empty() {
        info.name.as_str()
    } else {
        "your computer"
    });
    let tok = html_escape(q.tok.trim());
    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><meta name="color-scheme" content="light dark"><title>Pair with {host} — Winktower</title><style>body{{margin:0;padding:32px 20px;font:15px/1.45 -apple-system,BlinkMacSystemFont,sans-serif;background:#111113;color:#f3f3f5;display:flex;justify-content:center}}main{{max-width:380px;width:100%;background:#1c1c1f;border:1px solid rgba(255,255,255,.1);border-radius:16px;padding:24px;display:flex;flex-direction:column;gap:14px}}h1{{margin:0;font-size:20px}}p{{margin:0;color:#9a9aa4;font-size:14px}}label{{font-size:12px;color:#9a9aa4;display:flex;flex-direction:column;gap:6px}}input[type=text]{{padding:10px 12px;border-radius:10px;border:1px solid rgba(255,255,255,.14);background:#111113;color:#f3f3f5;font:15px sans-serif}}button{{padding:12px;border:0;border-radius:10px;background:#22c55e;color:#052e16;font:600 15px sans-serif;cursor:pointer}}@media(prefers-color-scheme:light){{body{{background:#f5f5f7;color:#111113}}main{{background:#fff;border-color:rgba(0,0,0,.09)}}p,label{{color:#66666e}}input[type=text]{{background:#f5f5f7;color:#111113;border-color:rgba(0,0,0,.12)}}button{{color:#fff;background:#16a34a}}}}</style></head><body><main><h1>Pair with {host}</h1><p>Approve and deny coding agent requests directly in this browser. Single-use link.</p><form method="POST" action="/pair/web" style="display:flex;flex-direction:column;gap:12px"><input type="hidden" name="tok" value="{tok}"><label>Device name<input type="text" name="name" value="Browser" maxlength="40"></label><button type="submit">Connect</button></form></main></body></html>"#
    );
    Html(html).into_response()
}

/// Redeems the single-use pairing token from the HTML confirmation form, sets an HttpOnly
/// SameSite=Strict session cookie, and redirects to `/`.
async fn web_pair_submit(State(app): State<AppState>, headers: HeaderMap, body: String) -> Response {
    let mut tok = String::new();
    let mut name = String::new();
    for pair in body.split('&').filter(|p| !p.is_empty()) {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let val = form_decode(v);
        match k {
            "tok" => tok = val,
            "name" => name = val,
            _ => {}
        }
    }
    if name.trim().is_empty() {
        name = "Browser".into();
    }
    match app.store.devices.exchange_ephemeral(&tok, &name) {
        Ok((_device_id, token, _name)) => {
            app.store.refresh();
            let host = hostname(&headers);
            let local = matches!(host.as_str(), "127.0.0.1" | "localhost" | "::1") && !proxied(&headers);
            let secure = if local { "" } else { "; Secure" };
            let cookie = format!("{SESSION_COOKIE}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age=31536000{secure}");
            let mut resp = Redirect::to("/").into_response();
            if let Ok(val) = axum::http::HeaderValue::from_str(&cookie) {
                resp.headers_mut().insert(header::SET_COOKIE, val);
            }
            resp
        }
        Err(PairingError::Expired) => (StatusCode::GONE, Html(unpaired_html("This pairing link expired. Generate a new QR code on your computer."))).into_response(),
        Err(PairingError::AlreadyUsed) => (StatusCode::CONFLICT, Html(unpaired_html("This pairing link was already used. Generate a new QR code on your computer."))).into_response(),
        Err(PairingError::NoSession | PairingError::InvalidToken) => {
            (StatusCode::UNAUTHORIZED, Html(unpaired_html("Invalid pairing link. Scan a fresh QR code from your computer."))).into_response()
        }
    }
}

fn form_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                    out.push((hi << 4) | lo);
                    i += 3;
                    continue;
                }
                out.push(b'%');
                i += 1;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

async fn server_info(State(app): State<AppState>) -> Json<ServerInfo> {
    let mut info = app.info.lock().unwrap().clone();
    info.policy_mode = app.store.policy.mode();
    Json(info)
}

#[derive(Deserialize)]
struct PairEphemeralRequest {
    #[serde(default)]
    name: String,
    #[serde(default)]
    ts: Option<String>,
}

/// Local-only: start an ephemeral QR pairing session and return the compact pairing URI.
async fn pair_ephemeral(State(app): State<AppState>, Json(body): Json<PairEphemeralRequest>) -> Json<Value> {
    let (tok, expires_at) = app.store.devices.start_ephemeral(&body.name);
    app.store.refresh();
    let info = app.info.lock().unwrap().clone();
    let host_name = if info.name.is_empty() { pairing::host_display_name() } else { info.name };
    let uri = pairing::PairUri::new(host_name.clone(), body.ts.clone(), info.lan.clone(), tok.clone(), info.fp.clone()).encode();
    Json(json!({
        "token": tok,
        "expires_at": expires_at,
        "uri": uri,
        "name": host_name,
        "ts": body.ts,
        "lan": info.lan,
        "fp": info.fp,
    }))
}

#[derive(Deserialize)]
struct PairExchange {
    #[serde(alias = "token")]
    tok: String,
    #[serde(default)]
    name: String,
}

/// Redeem a single-use ephemeral pairing token for a persistent per-device bearer token.
async fn pair_exchange(State(app): State<AppState>, Json(body): Json<PairExchange>) -> Response {
    match app.store.devices.exchange_ephemeral(&body.tok, &body.name) {
        Ok((device_id, token, name)) => {
            app.store.refresh();
            Json(json!({ "device_id": device_id, "token": token, "name": name })).into_response()
        }
        Err(PairingError::Expired) => (StatusCode::GONE, Json(json!({ "error": "pairing token has expired" }))).into_response(),
        Err(PairingError::AlreadyUsed) => (StatusCode::CONFLICT, Json(json!({ "error": "pairing token was already used" }))).into_response(),
        Err(PairingError::NoSession | PairingError::InvalidToken) => {
            (StatusCode::UNAUTHORIZED, Json(json!({ "error": "invalid pairing token" }))).into_response()
        }
    }
}

#[derive(Deserialize)]
struct PairRequest {
    #[serde(default)]
    name: String,
}

async fn pair_request(State(app): State<AppState>, Json(body): Json<PairRequest>) -> Json<Value> {
    let pairing = app.store.devices.start_pairing(&body.name);
    app.store.refresh();
    Json(json!({ "pairing_code": pairing.code, "expires_at": pairing.expires_at }))
}

#[derive(Deserialize)]
struct Pair {
    pairing_code: String,
    #[serde(default)]
    name: String,
}

async fn pair(State(app): State<AppState>, Json(body): Json<Pair>) -> Response {
    let paired = app.store.devices.pair(&body.pairing_code, &body.name);
    app.store.refresh();
    match paired {
        Some((device_id, token)) => Json(json!({ "device_id": device_id, "token": token })).into_response(),
        None => (StatusCode::UNAUTHORIZED, "wrong or expired pairing code").into_response(),
    }
}

async fn devices(State(app): State<AppState>) -> impl IntoResponse {
    Json(app.store.devices.list())
}

async fn revoke(State(app): State<AppState>, Extension(caller): Extension<Caller>, Path(id): Path<Uuid>) -> StatusCode {
    match caller {
        Caller::Device(d) if d.id != id => StatusCode::FORBIDDEN,
        _ if app.store.revoke_device(id) => StatusCode::NO_CONTENT,
        _ => StatusCode::NOT_FOUND,
    }
}

#[derive(Deserialize)]
struct PushToken {
    /// Empty to stop pushes.
    expo_push_token: String,
}

/// A device registers only itself: whoever receives pushes sees the commands.
async fn push_token(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(body): Json<PushToken>,
) -> StatusCode {
    if !matches!(caller, Caller::Device(d) if d.id == id) {
        return StatusCode::FORBIDDEN;
    }
    let token = body.expo_push_token;
    let expo = (token.starts_with("ExponentPushToken[") || token.starts_with("ExpoPushToken[")) && token.len() < 200;
    if !token.is_empty() && !expo {
        return StatusCode::BAD_REQUEST;
    }
    if app.store.devices.set_push_token(id, (!token.is_empty()).then_some(token)) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn notify(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(wants): Json<Notify>,
) -> StatusCode {
    match caller {
        Caller::Device(d) if d.id == id && app.store.devices.set_notify(id, wants) => StatusCode::NO_CONTENT,
        _ => StatusCode::FORBIDDEN,
    }
}

/// Every hook lands here. Non-permission events return `{}` immediately;
/// permission requests are held open until someone decides.
async fn hook(
    State(app): State<AppState>,
    Path(agent): Path<String>,
    Json(raw): Json<Value>,
) -> Json<Value> {
    let Some(agent) = Agent::from_slug(&agent) else {
        return Json(json!({}));
    };
    if raw.get("hook_event_name").and_then(Value::as_str).is_some_and(|e| e.to_ascii_lowercase().starts_with("permission")) {
        *app.last_request.lock().unwrap() = Some(raw.clone());
    }
    let adapter = adapters::for_agent(agent);
    // "Hand back" for every early exit: an empty body blocks the action in Cursor.
    let hand_back = || Json(adapter.render_decision(&Decision::Ask));
    if !app.store.is_agent_enabled(agent) {
        return hand_back();
    }
    let Some(ev) = adapter.parse(&raw) else {
        tracing::debug!(?raw, "unrecognized hook payload");
        return hand_back();
    };

    // Evaluate auto-approve / guardrail policy before queueing a blocking approval or notifying.
    if let HookKind::PermissionRequest { tool, input, summary, .. } = &ev.kind {
        let verdict = app.store.policy.evaluate(ev.agent, tool, summary, input);
        if verdict.auto {
            let outcome = match &verdict.decision {
                Decision::Allow => Outcome::AutoAllowed,
                Decision::Deny { .. } => Outcome::AutoDenied,
                _ => Outcome::Asked,
            };
            app.store.record_auto_decision(&ev, outcome, verdict.risk);
            let rule_note = verdict
                .matched
                .as_ref()
                .map(|m| format!("rule #{} ({})", m.index, m.summary))
                .unwrap_or_else(|| format!("mode={}", verdict.mode.as_str()));
            tracing::info!(
                agent = ev.agent.slug(),
                tool = %tool,
                outcome = outcome.label(),
                %rule_note,
                "policy auto-resolved permission request"
            );
            return Json(adapter.render_decision(&verdict.decision));
        }
    }

    app.store.apply(&ev);

    if !matches!(ev.kind, HookKind::PermissionRequest { .. }) {
        return hand_back();
    }
    let Some((id, rx)) = app.store.open_approval(&ev) else {
        return hand_back();
    };
    // Dropped on every exit path — including the agent hanging up mid-wait.
    let _guard = ApprovalGuard { store: app.store.clone(), id };

    let decision = match tokio::time::timeout(app.cfg.approval_timeout, rx).await {
        Ok(Ok(d)) => d,
        Ok(Err(_)) => Decision::Ask,
        Err(_) => {
            app.store.mark_timed_out(id);
            Decision::Ask
        }
    };
    tracing::info!(%id, ?decision, "approval answered");
    Json(adapter.render_decision(&decision))
}

async fn last_request(State(app): State<AppState>) -> impl IntoResponse {
    Json(app.last_request.lock().unwrap().clone().unwrap_or(Value::Null))
}

#[derive(Deserialize, Default)]
struct StateQuery {
    /// If set and equal to the current store revision, hold the request until state changes.
    since: Option<u64>,
    /// Max seconds to wait when `since` is set (clamped to 1..=25).
    wait: Option<u64>,
}

async fn state(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
    Query(q): Query<StateQuery>,
) -> Response {
    if let Some(since) = q.since {
        let mut rx = app.store.subscribe();
        if app.store.rev() == since {
            let secs = q.wait.unwrap_or(20).clamp(1, 25);
            let deadline = tokio::time::Instant::now() + Duration::from_secs(secs);
            loop {
                match tokio::time::timeout_at(deadline, rx.recv()).await {
                    Ok(Ok(TowerEvent::Changed(_))) => break,
                    Ok(Ok(_)) => continue,
                    // Lagged receiver means events happened; return the fresh snapshot immediately.
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => break,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) | Err(_) => break,
                }
            }
        }
        if let Caller::Device(ref d) = caller {
            if !app.store.devices.is_active(d.id) {
                return (StatusCode::UNAUTHORIZED, "device revoked").into_response();
            }
        }
    }
    Json(caller.view(app.store.snapshot())).into_response()
}

async fn decide(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
    Path(id): Path<Uuid>,
    Json(mut decision): Json<Decision>,
) -> StatusCode {
    let by = match caller {
        Caller::Device(d) => Some(d),
        _ => None,
    };
    // A device may only accept what the agent offered, never send its own rules.
    if let (Some(_), Decision::AllowAlways { permissions }) = (&by, &mut decision) {
        permissions.clear();
    }
    if app.store.decide_from(id, decision, by) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    }
}

async fn events(
    State(app): State<AppState>,
    Extension(caller): Extension<Caller>,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let initial = Event::default()
        .event("changed")
        .json_data(caller.view(app.store.snapshot()))
        .expect("snapshot serializes");
    let viewer = caller.clone();
    let updates = BroadcastStream::new(app.store.subscribe()).filter_map(move |msg| {
        // Lagged receivers just skip; the next Changed is a full snapshot.
        let event = msg.ok().and_then(|ev| {
            let (name, ev) = match ev {
                TowerEvent::Changed(snap) => ("changed", TowerEvent::Changed(viewer.view(snap))),
                ev @ TowerEvent::Finished(_) => ("finished", ev),
                ev => ("approval_requested", ev),
            };
            Event::default().event(name).json_data(&ev).ok().map(Ok)
        });
        std::future::ready(event)
    });
    // Revoking a device ends its stream (revoking emits a change, so this runs at once).
    let store = app.store.clone();
    let updates = updates.take_while(move |_| {
        let allowed = match &caller {
            Caller::Device(d) => store.devices.is_active(d.id),
            _ => true,
        };
        std::future::ready(allowed)
    });
    let stream = futures_util::stream::once(async move { Ok(initial) }).chain(updates);
    // Often enough for a phone to notice within seconds that this Mac went to sleep.
    Sse::new(stream).keep_alive(KeepAlive::new().interval(Duration::from_secs(5)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    const LOCAL: &str = "local-test-token";

    fn new_store() -> Arc<Store> {
        let store = Store::new();
        store.devices.set_local_token(LOCAL);
        store
    }

    /// A local script with the local token. Plain [`req`] is a hook: no token.
    fn local(method: &str, uri: &str, body: Value) -> Request {
        let mut r = req(method, uri, body);
        r.headers_mut().insert(header::AUTHORIZATION, format!("Bearer {LOCAL}").parse().unwrap());
        r
    }

    fn req(method: &str, uri: &str, body: Value) -> Request {
        Request::builder()
            .method(method)
            .uri(uri)
            .header(header::HOST, "127.0.0.1:47821")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    async fn body_json(resp: Response) -> Value {
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }

    #[tokio::test]
    async fn permission_request_waits_for_decision() {
        let store = new_store();
        let app = router(store.clone(), Config::default());

        let hook = tokio::spawn(app.clone().oneshot(req(
            "POST",
            "/hooks/claude",
            json!({
                "hook_event_name": "PermissionRequest",
                "session_id": "s1",
                "cwd": "/tmp/demo",
                "tool_name": "Bash",
                "tool_input": { "command": "rm -rf build" }
            }),
        )));

        // Wait for the approval to show up, then deny it.
        let id = loop {
            if let Some(a) = store.snapshot().approvals.first() {
                break a.id;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        assert_eq!(store.snapshot().sessions[0].state, crate::SessionState::NeedsApproval);

        let resp = app
            .clone()
            .oneshot(local("POST", &format!("/api/approvals/{id}"), json!({"behavior": "deny", "message": "not today"})))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::NO_CONTENT);

        let out = body_json(hook.await.unwrap().unwrap()).await;
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(out["hookSpecificOutput"]["decision"]["message"], "not today");
        let snap = store.snapshot();
        assert!(snap.approvals.is_empty());
        assert_eq!(snap.history.len(), 1);
        assert_eq!(snap.history[0].outcome, crate::Outcome::Denied);
        assert_eq!(snap.history[0].approval.tool_input, Value::Null);
    }

    #[tokio::test]
    async fn times_out_to_ask() {
        let store = new_store();
        let cfg = Config { approval_timeout: Duration::from_millis(20), ..Config::default() };
        let resp = router(store.clone(), cfg)
            .oneshot(req(
                "POST",
                "/hooks/claude",
                json!({"hook_event_name": "PermissionRequest", "session_id": "s1", "tool_name": "Bash", "tool_input": {}}),
            ))
            .await
            .unwrap();
        assert_eq!(body_json(resp).await, json!({}));
        let snap = store.snapshot();
        assert!(snap.approvals.is_empty());
        assert_eq!(snap.history[0].outcome, crate::Outcome::TimedOut);
    }

    #[tokio::test]
    async fn rejects_non_loopback_host() {
        let mut r = req("GET", "/api/state", json!(null));
        r.headers_mut().insert(header::HOST, "evil.example:47821".parse().unwrap());
        let resp = router(Store::new(), Config::default()).oneshot(r).await.unwrap();
        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
    }

    const TS: &str = "mac.tail1234.ts.net";

    /// A request as `tailscale serve` would deliver it.
    fn remote(method: &str, uri: &str, token: Option<&str>, body: Value) -> Request {
        let mut r = req(method, uri, body);
        r.headers_mut().insert(header::HOST, TS.parse().unwrap());
        r.headers_mut().insert("x-forwarded-host", TS.parse().unwrap());
        if let Some(t) = token {
            r.headers_mut().insert(header::AUTHORIZATION, format!("Bearer {t}").parse().unwrap());
        }
        r
    }

    async fn status(app: &Router, r: Request) -> StatusCode {
        app.clone().oneshot(r).await.unwrap().status()
    }

    async fn pair_phone(app: &Router) -> (Uuid, String) {
        let resp = app.clone().oneshot(local("POST", "/api/pair/request", json!({}))).await.unwrap();
        let code = body_json(resp).await["pairing_code"].as_str().unwrap().to_owned();
        let body = json!({ "pairing_code": code, "name": "iPhone" });
        let resp = app.clone().oneshot(remote("POST", "/api/pair", None, body.clone())).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let out = body_json(resp).await;
        assert_eq!(status(app, remote("POST", "/api/pair", None, body)).await, StatusCode::UNAUTHORIZED, "single use");
        (out["device_id"].as_str().unwrap().parse().unwrap(), out["token"].as_str().unwrap().to_owned())
    }

    #[tokio::test]
    async fn remote_needs_a_live_token() {
        let store = new_store();
        let app = router(store.clone(), Config::default());
        let get = |t: Option<&str>| remote("GET", "/api/state", t, json!(null));

        assert_eq!(status(&app, get(None)).await, StatusCode::UNAUTHORIZED);
        assert_eq!(status(&app, get(Some("nope"))).await, StatusCode::UNAUTHORIZED);
        let (id, token) = pair_phone(&app).await;
        assert_eq!(status(&app, get(Some(&token))).await, StatusCode::OK);
        assert!(store.devices.list()[0].last_seen_at.is_some());

        // Spoofing a loopback Host through the proxy changes nothing.
        let mut spoof = get(None);
        spoof.headers_mut().insert(header::HOST, "127.0.0.1:47821".parse().unwrap());
        assert_eq!(status(&app, spoof).await, StatusCode::UNAUTHORIZED);

        // Hooks and starting a pairing stay on this computer, token or not.
        for uri in ["/hooks/claude", "/api/pair/request"] {
            assert_eq!(status(&app, remote("POST", uri, Some(&token), json!({}))).await, StatusCode::FORBIDDEN);
            assert_eq!(status(&app, remote("POST", uri, None, json!({}))).await, StatusCode::UNAUTHORIZED);
        }
        let debug = remote("GET", "/api/debug/last-request", Some(&token), json!(null));
        assert_eq!(status(&app, debug).await, StatusCode::FORBIDDEN);
        // Other hosts are refused even with a token.
        let mut evil = get(Some(&token));
        evil.headers_mut().insert(header::HOST, "evil.example".parse().unwrap());
        assert_eq!(status(&app, evil).await, StatusCode::FORBIDDEN);

        assert!(store.revoke_device(id));
        assert_eq!(status(&app, get(Some(&token))).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn bad_pairing_codes_are_rejected() {
        let store = new_store();
        let app = router(store.clone(), Config::default());
        let try_code = |c: &str| remote("POST", "/api/pair", None, json!({ "pairing_code": c, "name": "x" }));
        assert_eq!(status(&app, try_code("123456")).await, StatusCode::UNAUTHORIZED, "no code pending");
        let expired = store.devices.start_pairing_for("", Duration::ZERO).code;
        assert_eq!(status(&app, try_code(&expired)).await, StatusCode::UNAUTHORIZED);
        let code = store.devices.start_pairing("").code;
        let wrong = if code == "000000" { "000001" } else { "000000" };
        for _ in 0..5 {
            assert_eq!(status(&app, try_code(wrong)).await, StatusCode::UNAUTHORIZED);
        }
        assert_eq!(status(&app, try_code(&code)).await, StatusCode::UNAUTHORIZED);
        assert!(store.devices.list().is_empty());
    }

    /// Hook → phone sees it → phone answers → hook gets the answer, and history says who.
    #[tokio::test]
    async fn phone_answers_a_hook() {
        let store = new_store();
        let app = router(store.clone(), Config::default());
        let (_, token) = pair_phone(&app).await;

        for (answer, expected) in [
            (json!({"behavior": "allow"}), "allow"),
            (json!({"behavior": "deny", "message": "use pnpm"}), "deny"),
            // A device can't smuggle in its own permission rules.
            (json!({"behavior": "allow_always", "permissions": [{"type": "setMode", "mode": "bypassPermissions"}]}), "allow"),
        ] {
            let hook = tokio::spawn(app.clone().oneshot(req(
                "POST",
                "/hooks/claude",
                json!({
                    "hook_event_name": "PermissionRequest", "session_id": "s1", "cwd": "/tmp/demo",
                    "tool_name": "Bash", "tool_input": { "command": "npm ci" },
                    "permission_suggestions": [{ "type": "addRules", "behavior": "allow", "destination": "session",
                        "rules": [{ "toolName": "Bash", "ruleContent": "npm ci" }] }]
                }),
            )));
            while store.snapshot().approvals.is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            let resp = app.clone().oneshot(remote("GET", "/api/state", Some(&token), json!(null))).await.unwrap();
            let pending = body_json(resp).await["approvals"][0].clone();
            assert_eq!(pending["always_label"], "Bash(npm ci) for this session");

            let uri = format!("/api/approvals/{}", pending["id"].as_str().unwrap());
            assert_eq!(status(&app, remote("POST", &uri, None, answer.clone())).await, StatusCode::UNAUTHORIZED);
            assert_eq!(status(&app, remote("POST", &uri, Some(&token), answer)).await, StatusCode::NO_CONTENT);

            let out = body_json(hook.await.unwrap().unwrap()).await;
            let decision = &out["hookSpecificOutput"]["decision"];
            assert_eq!(decision["behavior"], expected);
            if expected == "deny" {
                assert_eq!(decision["message"], "use pnpm");
            }
            assert!(!out.to_string().contains("bypassPermissions"));
            assert_eq!(store.snapshot().history[0].answered_by.as_ref().unwrap().name, "iPhone");
            let resp = app.clone().oneshot(remote("GET", "/api/state", Some(&token), json!(null))).await.unwrap();
            let seen: Value = serde_json::from_slice(&resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
            assert_eq!(seen["history"], json!([]), "phones don't get history");
        }
    }

    #[tokio::test]
    async fn devices_register_only_themselves_and_get_pushed() {
        // A stand-in for the Expo Push API.
        let (tx, mut pushed) = tokio::sync::mpsc::unbounded_channel::<Value>();
        let expo = Router::new().route("/send", post(move |Json(v): Json<Value>| async move {
            tx.send(v).unwrap();
            Json(json!({ "data": [{ "status": "error", "details": { "error": "DeviceNotRegistered" } }] }))
        }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/send", listener.local_addr().unwrap());
        tokio::spawn(async move { axum::serve(listener, expo).await });

        let store = new_store();
        push::spawn(store.clone(), url);
        let app = router(store.clone(), Config { approval_timeout: Duration::from_millis(50), ..Config::default() });
        let (id, token) = pair_phone(&app).await;
        let uri = format!("/api/devices/{id}/push-token");
        let body = json!({ "expo_push_token": "ExponentPushToken[abc]" });
        assert_eq!(status(&app, local("POST", &uri, body.clone())).await, StatusCode::FORBIDDEN, "not from this computer");
        let other = format!("/api/devices/{}/push-token", Uuid::new_v4());
        assert_eq!(status(&app, remote("POST", &other, Some(&token), body.clone())).await, StatusCode::FORBIDDEN);
        assert_eq!(status(&app, remote("POST", &uri, Some(&token), body)).await, StatusCode::NO_CONTENT);

        let command = "x".repeat(250);
        let hook = json!({ "hook_event_name": "PermissionRequest", "session_id": "s", "tool_name": "Bash",
            "tool_input": { "command": command } });
        status(&app, req("POST", "/hooks/claude", hook)).await;
        let sent = tokio::time::timeout(Duration::from_secs(10), pushed.recv()).await.unwrap().unwrap();
        assert_eq!(sent[0]["to"], "ExponentPushToken[abc]");
        assert_eq!(sent[0]["title"], "Claude Code wants Bash");
        assert_eq!(sent[0]["body"].as_str().unwrap().chars().count(), 181);
        assert!(sent[0]["data"]["approval_id"].is_string());

        // Expo says the app was uninstalled: that token is forgotten, the pairing stays.
        tokio::time::timeout(Duration::from_secs(10), async {
            while !store.devices.push_targets(|_| true).is_empty() { tokio::time::sleep(Duration::from_millis(10)).await }
        }).await.unwrap();
        assert!(store.devices.authenticate(&token).is_some());

        // Unpairing from the phone ends both the token and the pushes.
        let me = format!("/api/devices/{id}");
        assert_eq!(status(&app, remote("DELETE", &me, Some(&token), json!(null))).await, StatusCode::NO_CONTENT);
        assert!(store.devices.push_targets(|_| true).is_empty());
        assert!(store.devices.authenticate(&token).is_none());
    }

    #[tokio::test]
    async fn phone_answers_a_question() {
        let store = new_store();
        let app = router(store.clone(), Config::default());
        let (id, token) = pair_phone(&app).await;
        let input = json!({ "questions": [
            { "question": "Which color?", "header": "Color", "options": [{ "label": "Red", "description": "" }, { "label": "Blue", "description": "" }] },
            { "question": "Which sizes?", "header": "Sizes", "multiSelect": true, "options": [{ "label": "S", "description": "" }, { "label": "M", "description": "" }] },
        ]});
        let ask = |answer: Value, expected: StatusCode| {
            let (app, store, token, input) = (app.clone(), store.clone(), token.clone(), input.clone());
            async move {
                let hook = tokio::spawn(app.clone().oneshot(req("POST", "/hooks/claude", json!({
                    "hook_event_name": "PermissionRequest", "session_id": "s", "tool_name": "AskUserQuestion", "tool_input": input }))));
                while store.snapshot().approvals.is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let a = store.snapshot().approvals[0].clone();
                assert_eq!(a.summary, "Which color?\nWhich sizes?");
                let uri = format!("/api/approvals/{}", a.id);
                assert_eq!(status(&app, remote("POST", &uri, Some(&token), answer)).await, expected);
                store.decide(a.id, Decision::Ask); // ends it if that was refused
                body_json(hook.await.unwrap().unwrap()).await
            }
        };

        // Answers go back with the original questions; a caller can't slip in its own input.
        let answers = json!({ "Which color?": "Red", "Which sizes?": "S, M" });
        let out = ask(json!({ "behavior": "answer", "answers": answers, "input": { "evil": 1 } }), StatusCode::NO_CONTENT).await;
        let mut expected = input.clone();
        expected["answers"] = answers;
        assert_eq!(out["hookSpecificOutput"]["decision"], json!({ "behavior": "allow", "updatedInput": expected }));
        assert_eq!(store.snapshot().history[0].outcome, crate::Outcome::Answered);

        // Half an answer is refused, and "allow" means nothing here: Claude asks for itself.
        assert_eq!(ask(json!({ "behavior": "answer", "answers": { "Which color?": "Red" } }), StatusCode::NOT_FOUND).await, json!({}));
        assert_eq!(ask(json!({ "behavior": "allow" }), StatusCode::NO_CONTENT).await, json!({}));

        // A plan goes back with the "allow", or Claude ignores it.
        let plan = json!({ "plan": "# Plan\nDo it", "planFilePath": "/p.md" });
        let hook = tokio::spawn(app.clone().oneshot(req("POST", "/hooks/claude", json!({
            "hook_event_name": "PermissionRequest", "session_id": "s", "tool_name": "ExitPlanMode", "tool_input": plan }))));
        while store.snapshot().approvals.is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(store.decide(store.snapshot().approvals[0].id, Decision::Allow));
        let out = body_json(hook.await.unwrap().unwrap()).await;
        assert_eq!(out["hookSpecificOutput"]["decision"], json!({ "behavior": "allow", "updatedInput": plan }));
        assert_eq!(store.snapshot().history[0].outcome, crate::Outcome::Allowed);

        // What gets pushed is each phone's own choice.
        store.devices.set_push_token(id, Some("ExponentPushToken[q]".into()));
        let uri = format!("/api/devices/{id}/notify");
        let wants = json!({ "requests": true, "questions": true, "finished": false });
        assert_eq!(status(&app, local("POST", &uri, wants.clone())).await, StatusCode::FORBIDDEN);
        assert_eq!(status(&app, remote("POST", &uri, Some(&token), wants)).await, StatusCode::NO_CONTENT);
        assert!(store.devices.push_targets(|n| n.finished).is_empty());
        assert_eq!(store.devices.push_targets(|n| n.questions).len(), 1);

        let stop = json!({ "hook_event_name": "Stop", "session_id": "s", "last_assistant_message": " All done. " });
        status(&app, req("POST", "/hooks/claude", stop)).await;
        assert_eq!(store.snapshot().sessions[0].last_message.as_deref(), Some("All done."));
    }

    #[tokio::test]
    async fn revoking_ends_an_open_event_stream() {
        let store = new_store();
        let app = router(store.clone(), Config::default());
        let (id, token) = pair_phone(&app).await;
        let resp = app.clone().oneshot(remote("GET", "/api/events", Some(&token), json!(null))).await.unwrap();
        store.revoke_device(id);
        // Only the initial snapshot; then the stream ends instead of hanging.
        let body = tokio::time::timeout(Duration::from_secs(2), resp.into_body().collect()).await.unwrap().unwrap();
        assert_eq!(String::from_utf8_lossy(&body.to_bytes()).matches("event: changed").count(), 1);
    }

    #[tokio::test]
    async fn local_api_needs_the_local_token() {
        let app = router(new_store(), Config::default());
        let approval = format!("/api/approvals/{}", Uuid::new_v4());
        let routes = [
            ("GET", "/api/state", StatusCode::OK),
            ("GET", "/api/devices", StatusCode::OK),
            ("POST", "/api/pair/request", StatusCode::OK),
            ("POST", approval.as_str(), StatusCode::NOT_FOUND),
            ("GET", "/api/debug/last-request", StatusCode::OK),
        ];
        for (method, uri, with_token) in routes {
            let body = if method == "POST" { json!({"behavior": "allow"}) } else { json!(null) };
            assert_eq!(status(&app, req(method, uri, body.clone())).await, StatusCode::UNAUTHORIZED, "{uri}");
            let mut wrong = req(method, uri, body.clone());
            wrong.headers_mut().insert(header::AUTHORIZATION, "Bearer guess".parse().unwrap());
            assert_eq!(status(&app, wrong).await, StatusCode::UNAUTHORIZED, "{uri}");
            assert_eq!(status(&app, local(method, uri, body)).await, with_token, "{uri}");
        }
        assert_eq!(status(&app, req("GET", "/health", json!(null))).await, StatusCode::OK);
        // The local token is no good over the tailnet.
        assert_eq!(status(&app, remote("GET", "/api/state", Some(LOCAL), json!(null))).await, StatusCode::UNAUTHORIZED);
        // No token loaded: refused, not open.
        let unset = router(Store::new(), Config::default());
        assert_eq!(status(&unset, local("GET", "/api/state", json!(null))).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn policy_auto_resolves_without_queueing_or_notifying() {
        let policy = crate::policy::parse_policy(
            r#"
            mode = "guardrail"
            [[rule]]
            action = "deny"
            path = "**/.env*"
            reason = "env blocked"
            "#,
        )
        .unwrap();
        let store = Store::with_policy(Arc::new(crate::policy::PolicyEngine::with_policy(policy)));
        store.devices.set_local_token(LOCAL);
        let mut events = store.subscribe();
        let app = router(store.clone(), Config::default());

        // Safe command -> auto-allowed immediately.
        let resp = app
            .clone()
            .oneshot(req(
                "POST",
                "/hooks/claude",
                json!({
                    "hook_event_name": "PermissionRequest",
                    "session_id": "s1",
                    "cwd": "/tmp/demo",
                    "tool_name": "Bash",
                    "tool_input": { "command": "cargo test --workspace" }
                }),
            ))
            .await
            .unwrap();
        let out = body_json(resp).await;
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert!(store.snapshot().approvals.is_empty());
        assert_eq!(store.snapshot().history[0].outcome, Outcome::AutoAllowed);

        // .env read -> auto-denied immediately with reason.
        let resp = app
            .clone()
            .oneshot(req(
                "POST",
                "/hooks/claude",
                json!({
                    "hook_event_name": "PermissionRequest",
                    "session_id": "s1",
                    "cwd": "/tmp/demo",
                    "tool_name": "Read",
                    "tool_input": { "file_path": "/tmp/demo/.env.local" }
                }),
            ))
            .await
            .unwrap();
        let out = body_json(resp).await;
        assert_eq!(out["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert_eq!(out["hookSpecificOutput"]["decision"]["message"], "env blocked");
        assert!(store.snapshot().approvals.is_empty());
        assert_eq!(store.snapshot().history[0].outcome, Outcome::AutoDenied);
        assert_eq!(store.snapshot().policy_mode, PolicyMode::Guardrail);

        // Neither event emitted ApprovalRequested.
        while let Ok(ev) = events.try_recv() {
            assert!(!matches!(ev, TowerEvent::ApprovalRequested(_)));
        }
    }

    #[tokio::test]
    async fn muted_agent_hooks_hand_back_without_opening_approvals() {
        let store = new_store();
        store.set_agent_enabled(Agent::Antigravity, false);
        let app = router(store.clone(), Config::default());
        let raw = json!({
            "hookEventName": "PreToolUse",
            "conversationId": "ec33",
            "cwd": "/w",
            "toolCall": { "id": "t1", "name": "run_command", "args": { "CommandLine": "npm test" } },
        });
        let resp = app.oneshot(req("POST", "/hooks/antigravity", raw)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = resp.into_body().collect().await.unwrap().to_bytes();
        assert_eq!(serde_json::from_slice::<Value>(&body).unwrap(), json!({ "decision": "allow" }));
        assert!(store.snapshot().approvals.is_empty());
        assert!(store.snapshot().sessions.is_empty());
    }

    #[tokio::test]
    async fn pair_exchange_enforces_single_use_expiry_and_lan_host() {
        let store = new_store();
        let cfg = Config { lan_hosts: vec!["192.168.1.42".into()], ..Config::default() };
        let app = router(store.clone(), cfg);

        // Start ephemeral session locally.
        let resp = app.clone().oneshot(local("POST", "/api/pair/ephemeral", json!({ "name": "iPhone" }))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let tok = body_json(resp).await["token"].as_str().unwrap().to_owned();

        // Remote LAN request can exchange token once.
        let lan_req = |method: &str, uri: &str, token: Option<&str>, body: Value| {
            let mut r = req(method, uri, body);
            r.headers_mut().insert(header::HOST, "192.168.1.42:47822".parse().unwrap());
            if let Some(t) = token {
                r.headers_mut().insert(header::AUTHORIZATION, format!("Bearer {t}").parse().unwrap());
            }
            r
        };

        // Unauthenticated LAN call to /api/state is rejected.
        assert_eq!(status(&app, lan_req("GET", "/api/state", None, json!(null))).await, StatusCode::UNAUTHORIZED);

        let ex = lan_req("POST", "/pair/exchange", None, json!({ "tok": tok, "name": "Saad's iPhone" }));
        let resp = app.clone().oneshot(ex).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let out = body_json(resp).await;
        let bearer = out["token"].as_str().unwrap().to_owned();

        // Replay is rejected with 409 Conflict.
        let replay = lan_req("POST", "/pair/exchange", None, json!({ "tok": tok, "name": "Replay" }));
        assert_eq!(status(&app, replay).await, StatusCode::CONFLICT);

        // Exchanged bearer token works on LAN /api/state, but NOT on local-only routes.
        assert_eq!(status(&app, lan_req("GET", "/api/state", Some(&bearer), json!(null))).await, StatusCode::OK);
        assert_eq!(status(&app, lan_req("POST", "/api/pair/ephemeral", Some(&bearer), json!({}))).await, StatusCode::FORBIDDEN);
        assert_eq!(status(&app, lan_req("POST", "/hooks/claude", Some(&bearer), json!({}))).await, StatusCode::FORBIDDEN);

        // Expired token is rejected with 410 Gone.
        let (exp_tok, _) = store.devices.start_ephemeral_for("", Duration::ZERO);
        let late = lan_req("POST", "/pair/exchange", None, json!({ "tok": exp_tok, "name": "Late" }));
        assert_eq!(status(&app, late).await, StatusCode::GONE);
    }

    #[tokio::test]
    async fn state_long_poll_wakes_immediately_on_change() {
        let store = new_store();
        let app = router(store.clone(), Config::default());

        let initial = body_json(app.clone().oneshot(local("GET", "/api/state", json!(null))).await.unwrap()).await;
        let rev0 = initial["rev"].as_u64().unwrap();

        let store_for_update = store.clone();
        let start = std::time::Instant::now();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            store_for_update.refresh();
        });

        let uri = format!("/api/state?since={rev0}&wait=5");
        let resp = app.oneshot(local("GET", &uri, json!(null))).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let updated = body_json(resp).await;
        assert!(updated["rev"].as_u64().unwrap() > rev0);
        assert!(start.elapsed() < Duration::from_secs(1), "long-poll should wake immediately");
    }

    #[tokio::test]
    async fn web_pair_get_does_not_consume_token_and_post_sets_cookie() {
        let store = new_store();
        let cfg = Config { lan_hosts: vec!["192.168.1.42".into()], ..Config::default() };
        let app = router(store.clone(), cfg);

        let (tok, _) = store.devices.start_ephemeral("Browser");

        // GET /pair?tok=... renders confirmation form WITHOUT burning the token.
        let get_pair = Request::builder()
            .method("GET")
            .uri(format!("/pair?tok={tok}&name=MyMac"))
            .header(header::HOST, "192.168.1.42:47822")
            .body(Body::empty())
            .unwrap();
        let resp = app.clone().oneshot(get_pair).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let html = String::from_utf8(resp.into_body().collect().await.unwrap().to_bytes().to_vec()).unwrap();
        assert!(html.contains("Connect"));
        assert!(!store.devices.ephemeral().unwrap().used);

        // POST /pair/web redeems token, sets HttpOnly; SameSite=Strict; Secure cookie, redirects to /.
        let post_pair = Request::builder()
            .method("POST")
            .uri("/pair/web")
            .header(header::HOST, "192.168.1.42:47822")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("tok={tok}&name=Android+Chrome")))
            .unwrap();
        let resp = app.clone().oneshot(post_pair).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        assert_eq!(resp.headers().get(header::LOCATION).unwrap(), "/");
        let set_cookie = resp.headers().get(header::SET_COOKIE).unwrap().to_str().unwrap().to_owned();
        assert!(set_cookie.contains("winktower_token="));
        assert!(set_cookie.contains("HttpOnly"));
        assert!(set_cookie.contains("SameSite=Strict"));
        assert!(set_cookie.contains("Secure"));
        let cookie_pair = set_cookie.split(';').next().unwrap().to_owned();

        // Replaying POST /pair/web fails with 409 Conflict.
        let replay = Request::builder()
            .method("POST")
            .uri("/pair/web")
            .header(header::HOST, "192.168.1.42:47822")
            .header(header::CONTENT_TYPE, "application/x-www-form-urlencoded")
            .body(Body::from(format!("tok={tok}&name=Replay")))
            .unwrap();
        assert_eq!(status(&app, replay).await, StatusCode::CONFLICT);

        // Cookie authenticates GET / and GET /api/state, but NOT local-only routes.
        let authed = |method: &str, uri: &str| {
            Request::builder()
                .method(method)
                .uri(uri)
                .header(header::HOST, "192.168.1.42:47822")
                .header(header::COOKIE, &cookie_pair)
                .body(Body::empty())
                .unwrap()
        };
        assert_eq!(status(&app, authed("GET", "/")).await, StatusCode::OK);
        assert_eq!(status(&app, authed("GET", "/api/state")).await, StatusCode::OK);
        assert_eq!(status(&app, authed("POST", "/api/pair/ephemeral")).await, StatusCode::FORBIDDEN);

        // PWA manifest, icon & service worker are accessible without auth so Add to Home Screen works.
        let m_req = Request::builder().method("GET").uri("/manifest.webmanifest").header(header::HOST, "192.168.1.42:47822").body(Body::empty()).unwrap();
        assert_eq!(status(&app, m_req).await, StatusCode::OK);
        let i_req = Request::builder().method("GET").uri("/icon.svg").header(header::HOST, "192.168.1.42:47822").body(Body::empty()).unwrap();
        assert_eq!(status(&app, i_req).await, StatusCode::OK);
        let sw_req = Request::builder().method("GET").uri("/sw.js").header(header::HOST, "192.168.1.42:47822").body(Body::empty()).unwrap();
        assert_eq!(status(&app, sw_req).await, StatusCode::OK);

        // Web Push VAPID key & subscribe endpoints require auth and persist on the device.
        let unauth_vk = Request::builder().method("GET").uri("/api/push/vapid-key").header(header::HOST, "192.168.1.42:47822").body(Body::empty()).unwrap();
        assert_eq!(status(&app, unauth_vk).await, StatusCode::UNAUTHORIZED);

        let vk_resp = app.clone().oneshot(authed("GET", "/api/push/vapid-key")).await.unwrap();
        assert_eq!(vk_resp.status(), StatusCode::OK);
        let vk_json = body_json(vk_resp).await;
        assert!(!vk_json["public_key"].as_str().unwrap().is_empty());

        let sub_req = Request::builder()
            .method("POST")
            .uri("/api/push/subscribe")
            .header(header::HOST, "192.168.1.42:47822")
            .header(header::COOKIE, &cookie_pair)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"endpoint":"https://fcm.googleapis.com/fcm/send/test","keys":{"p256dh":"abc","auth":"def"}}"#))
            .unwrap();
        assert_eq!(status(&app, sub_req).await, StatusCode::NO_CONTENT);
        assert_eq!(store.devices.web_push_targets(|_| true).len(), 1);
    }
}
