//! Shared QR pairing protocol: URI encode/decode, LAN/hostname discovery.
//!
//! Compact URI format (v1):
//! `winktower://pair?v=1&name=<host>&ts=<ts_addr>&lan=<lan_addr>&tok=<ephemeral_token>&fp=<cert_sha256>`
//!
//! `ts` is omitted when Tailscale isn't active; `lan` is omitted when LAN mode is disabled.

use std::fmt;
use std::net::{Ipv4Addr, UdpSocket};
use std::process::Command;

/// Default port for the direct LAN HTTPS listener (separate from HTTP `127.0.0.1:47821`).
pub const DEFAULT_LAN_PORT: u16 = 47822;

/// URI scheme and host for pairing links.
pub const PAIR_SCHEME: &str = "winktower";
pub const PAIR_VERSION: u8 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PairUri {
    pub version: u8,
    pub name: String,
    pub ts: Option<String>,
    pub lan: Option<String>,
    pub tok: String,
    pub fp: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PairUriError {
    InvalidScheme,
    UnsupportedVersion(String),
    MissingToken,
    MissingEndpoint,
    InvalidFingerprint,
    InvalidEncoding,
}

impl fmt::Display for PairUriError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PairUriError::InvalidScheme => write!(f, "not a winktower://pair link"),
            PairUriError::UnsupportedVersion(v) => write!(f, "unsupported pairing version: {v}"),
            PairUriError::MissingToken => write!(f, "missing pairing token"),
            PairUriError::MissingEndpoint => write!(f, "pairing link has no ts or lan address"),
            PairUriError::InvalidFingerprint => write!(f, "invalid certificate fingerprint"),
            PairUriError::InvalidEncoding => write!(f, "invalid URL encoding"),
        }
    }
}

impl std::error::Error for PairUriError {}

impl PairUri {
    pub fn new(name: impl Into<String>, ts: Option<String>, lan: Option<String>, tok: impl Into<String>, fp: Option<String>) -> Self {
        Self {
            version: PAIR_VERSION,
            name: clean_host_name(&name.into()),
            ts: ts.filter(|s| !s.is_empty()),
            lan: lan.filter(|s| !s.is_empty()),
            tok: tok.into(),
            fp: fp.filter(|s| !s.is_empty()).map(|s| normalize_fp(&s)),
        }
    }

    pub fn encode(&self) -> String {
        let mut params = vec![
            format!("v={}", self.version),
            format!("name={}", pct_encode(&self.name)),
        ];
        if let Some(ts) = &self.ts {
            params.push(format!("ts={}", pct_encode(ts)));
        }
        if let Some(lan) = &self.lan {
            params.push(format!("lan={}", pct_encode(lan)));
        }
        params.push(format!("tok={}", pct_encode(&self.tok)));
        if let Some(fp) = &self.fp {
            params.push(format!("fp={}", pct_encode(fp)));
        }
        format!("{PAIR_SCHEME}://pair?{}", params.join("&"))
    }

    pub fn decode(input: &str) -> Result<Self, PairUriError> {
        let s = input.trim();
        let rest = s
            .strip_prefix("winktower://pair?")
            .or_else(|| s.strip_prefix("winktower://pair/?"))
            .ok_or(PairUriError::InvalidScheme)?;

        let mut version: Option<u8> = None;
        let mut name = String::new();
        let mut ts = None;
        let mut lan = None;
        let mut tok = None;
        let mut fp = None;

        for pair in rest.split('&').filter(|p| !p.is_empty()) {
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let val = pct_decode(v)?;
            match k {
                "v" => {
                    version = Some(val.parse::<u8>().map_err(|_| PairUriError::UnsupportedVersion(val.clone()))?);
                }
                "name" => name = clean_host_name(&val),
                "ts" if !val.is_empty() => ts = Some(val),
                "lan" if !val.is_empty() => lan = Some(val),
                "tok" if !val.is_empty() => tok = Some(val),
                "fp" if !val.is_empty() => fp = Some(normalize_fp(&val)),
                _ => {}
            }
        }

        let version = version.unwrap_or(PAIR_VERSION);
        if version != PAIR_VERSION {
            return Err(PairUriError::UnsupportedVersion(version.to_string()));
        }
        let tok = tok.ok_or(PairUriError::MissingToken)?;
        if ts.is_none() && lan.is_none() {
            return Err(PairUriError::MissingEndpoint);
        }
        if let Some(ref f) = fp {
            if f.len() != 64 || !f.chars().all(|c| c.is_ascii_hexdigit()) {
                return Err(PairUriError::InvalidFingerprint);
            }
        }

        Ok(Self { version, name, ts, lan, tok, fp })
    }
}

/// Normalize a SHA-256 hex fingerprint: lowercase, strip colons/spaces.
pub fn normalize_fp(fp: &str) -> String {
    fp.chars().filter(|c| *c != ':' && !c.is_whitespace()).flat_map(|c| c.to_lowercase()).collect()
}

fn clean_host_name(name: &str) -> String {
    let trimmed = name.trim().chars().filter(|c| !c.is_control()).take(40).collect::<String>();
    if trimmed.is_empty() { "computer".into() } else { trimmed }
}

/// Legacy v0 pairing link (`winktower://pair?code=...&url=...`), kept for older clients.
pub fn legacy_pair_link(code: &str, url: &str) -> String {
    format!("{PAIR_SCHEME}://pair?code={code}&url={}", pct_encode(url))
}

/// RFC 3986 unreserved characters are left unescaped; everything else is `%XX`.
fn pct_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => out.push(b as char),
            _ => {
                out.push('%');
                out.push(hex_upper(b >> 4));
                out.push(hex_upper(b & 0x0f));
            }
        }
    }
    out
}

fn hex_upper(n: u8) -> char {
    match n {
        0..=9 => (b'0' + n) as char,
        10..=15 => (b'A' + (n - 10)) as char,
        _ => unreachable!(),
    }
}

fn pct_decode(s: &str) -> Result<String, PairUriError> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(PairUriError::InvalidEncoding);
                }
                let hi = from_hex(bytes[i + 1]).ok_or(PairUriError::InvalidEncoding)?;
                let lo = from_hex(bytes[i + 2]).ok_or(PairUriError::InvalidEncoding)?;
                out.push((hi << 4) | lo);
                i += 3;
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
    String::from_utf8(out).map_err(|_| PairUriError::InvalidEncoding)
}

fn from_hex(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// True if `ip` is in Tailscale's CGNAT range `100.64.0.0/10`.
pub fn is_tailscale_ip(ip: Ipv4Addr) -> bool {
    let oct = ip.octets();
    oct[0] == 100 && (64..=127).contains(&oct[1])
}

/// Discover the primary non-loopback LAN IPv4 address.
/// Uses a non-sending UDP connect trick first, then falls back to OS interface queries
/// if the default route points through Tailscale (`100.64.0.0/10`) or fails.
pub fn discover_lan_ip() -> Option<Ipv4Addr> {
    if let Ok(sock) = UdpSocket::bind("0.0.0.0:0") {
        if sock.connect("8.8.8.8:80").is_ok() {
            if let Ok(addr) = sock.local_addr() {
                if let std::net::IpAddr::V4(ip) = addr.ip() {
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !is_tailscale_ip(ip) {
                        return Some(ip);
                    }
                }
            }
        }
    }

    // Fallback: macOS `ipconfig getifaddr` on common Wi-Fi/Ethernet interfaces.
    #[cfg(target_os = "macos")]
    for iface in ["en0", "en1", "en2"] {
        if let Ok(out) = Command::new("ipconfig").args(["getifaddr", iface]).output() {
            if out.status.success() {
                if let Ok(ip) = String::from_utf8_lossy(&out.stdout).trim().parse::<Ipv4Addr>() {
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !is_tailscale_ip(ip) {
                        return Some(ip);
                    }
                }
            }
        }
    }

    // Fallback: Linux `hostname -I`.
    #[cfg(target_os = "linux")]
    if let Ok(out) = Command::new("hostname").arg("-I").output() {
        if out.status.success() {
            for tok in String::from_utf8_lossy(&out.stdout).split_whitespace() {
                if let Ok(ip) = tok.parse::<Ipv4Addr>() {
                    if !ip.is_loopback() && !ip.is_unspecified() && !ip.is_link_local() && !is_tailscale_ip(ip) {
                        return Some(ip);
                    }
                }
            }
        }
    }

    None
}

/// Return the Tailscale IPv4 address if available.
pub fn discover_tailscale_ip() -> Option<Ipv4Addr> {
    if let Ok(out) = Command::new("tailscale").args(["ip", "-4"]).output() {
        if out.status.success() {
            if let Some(first) = String::from_utf8_lossy(&out.stdout).lines().next() {
                if let Ok(ip) = first.trim().parse::<Ipv4Addr>() {
                    return Some(ip);
                }
            }
        }
    }
    None
}

/// Friendly short name for this computer.
pub fn host_display_name() -> String {
    #[cfg(target_os = "macos")]
    if let Ok(out) = Command::new("scutil").args(["--get", "ComputerName"]).output() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !s.is_empty() {
            return clean_host_name(&s);
        }
    }
    #[cfg(target_os = "windows")]
    if let Ok(s) = std::env::var("COMPUTERNAME") {
        if !s.trim().is_empty() {
            return clean_host_name(&s);
        }
    }
    #[cfg(not(target_os = "windows"))]
    if let Ok(out) = Command::new("hostname").arg("-s").output() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if !s.is_empty() {
            return clean_host_name(&s);
        }
    }
    "computer".into()
}

/// mDNS `.local` hostname, if resolvable.
pub fn local_hostname() -> Option<String> {
    #[cfg(target_os = "macos")]
    if let Ok(out) = Command::new("scutil").args(["--get", "LocalHostName"]).output() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase();
        if !s.is_empty() {
            return Some(format!("{s}.local"));
        }
    }
    if let Ok(out) = Command::new("hostname").arg("-s").output() {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_ascii_lowercase();
        if !s.is_empty() && s != "localhost" {
            return Some(format!("{s}.local"));
        }
    }
    None
}

/// Build the LAN HTTPS base URL for a given IPv4 address and port.
pub fn lan_url(ip: Ipv4Addr, port: u16) -> String {
    format!("https://{ip}:{port}")
}

#[cfg(test)]
mod tests {
    use super::*;

    const FP: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    #[test]
    fn qr_uri_round_trip_full() {
        let orig = PairUri::new(
            "Saad's MacBook Pro",
            Some("https://mac.tail1234.ts.net".into()),
            Some("https://192.168.1.42:47822".into()),
            "tok_abc123",
            Some(FP.into()),
        );
        let encoded = orig.encode();
        assert!(encoded.starts_with("winktower://pair?v=1&"));
        assert!(encoded.contains("&ts="));
        assert!(encoded.contains("&lan="));
        assert!(encoded.contains("&tok=tok_abc123"));
        assert!(encoded.contains(&format!("&fp={FP}")));
        let decoded = PairUri::decode(&encoded).unwrap();
        assert_eq!(decoded, orig);
    }

    #[test]
    fn qr_uri_omits_absent_transports() {
        let lan_only = PairUri::new("Mac", None, Some("https://192.168.1.10:47822".into()), "t1", Some(FP.into()));
        let enc = lan_only.encode();
        assert!(!enc.contains("ts="));
        assert!(enc.contains("lan="));
        assert_eq!(PairUri::decode(&enc).unwrap(), lan_only);

        let ts_only = PairUri::new("vps", Some("https://vps.tail1.ts.net".into()), None, "t2", None);
        let enc = ts_only.encode();
        assert!(enc.contains("ts="));
        assert!(!enc.contains("lan="));
        assert!(!enc.contains("fp="));
        assert_eq!(PairUri::decode(&enc).unwrap(), ts_only);
    }

    #[test]
    fn qr_uri_rejects_invalid_inputs() {
        assert_eq!(PairUri::decode("https://evil.test?v=1&tok=x&lan=https://1.2.3.4"), Err(PairUriError::InvalidScheme));
        assert_eq!(PairUri::decode("winktower://pair?v=2&tok=x&lan=https://1.2.3.4"), Err(PairUriError::UnsupportedVersion("2".into())));
        assert_eq!(PairUri::decode("winktower://pair?v=1&lan=https://1.2.3.4"), Err(PairUriError::MissingToken));
        assert_eq!(PairUri::decode("winktower://pair?v=1&tok=abc"), Err(PairUriError::MissingEndpoint));
        assert_eq!(PairUri::decode("winktower://pair?v=1&tok=abc&lan=https://1.2.3.4&fp=nothex"), Err(PairUriError::InvalidFingerprint));
    }

    #[test]
    fn tailscale_ip_range() {
        assert!(is_tailscale_ip("100.64.0.1".parse().unwrap()));
        assert!(is_tailscale_ip("100.100.100.100".parse().unwrap()));
        assert!(!is_tailscale_ip("192.168.1.42".parse().unwrap()));
        assert!(!is_tailscale_ip("10.0.0.5".parse().unwrap()));
    }
}
