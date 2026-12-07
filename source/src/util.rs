//! Small shared helpers: web requests, safe addresses, file names.

use sha2::{Digest, Sha256};
use std::io::Read;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::OnceLock;
use std::time::Duration;

/// The name shown on screen. The app was called Channelboard until 2026-11-17.
pub const APP_NAME: &str = "Tivicraft";
/// The folder the app's settings, playlists and keys are kept in. It keeps the old name, so renaming the
/// app never loses them.
pub const STORE_NAME: &str = "Channelboard";
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");
pub const DEFAULT_UA: &str = concat!("Channelboard/", env!("CARGO_PKG_VERSION"));

pub const MB: u64 = 1024 * 1024;

pub fn now_ts() -> i64 {
    chrono::Utc::now().timestamp()
}

static ANDROID_FOLDERS: OnceLock<(Option<PathBuf>, Option<PathBuf>)> = OnceLock::new();

/// Android gives each app its own folders: one private, and one for files like recordings.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn set_android_folders(private: Option<PathBuf>, media: Option<PathBuf>) {
    let _ = ANDROID_FOLDERS.set((private, media));
}

/// The app's own folder for larger files, on a TV.
pub fn media_folder() -> Option<PathBuf> {
    let (private, media) = ANDROID_FOLDERS.get()?;
    media.clone().or_else(|| private.clone())
}

pub fn data_dir() -> PathBuf {
    let private = ANDROID_FOLDERS.get().and_then(|(private, _)| private.clone());
    let base = private.or_else(dirs::config_dir).unwrap_or_else(|| PathBuf::from("."));
    let dir = base.join(STORE_NAME);
    let _ = std::fs::create_dir_all(&dir);
    dir
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .redirects(5)
        .build()
}

/// Errors can contain addresses with passwords in them, so only the kind of
/// failure is ever shown or stored.
pub fn short_err(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("the server answered with error {code}"),
        ureq::Error::Transport(t) => format!("could not reach the server ({})", t.kind()),
    }
}

pub fn get_bytes(url: &str, headers: &[(&str, &str)], limit: u64) -> Result<Vec<u8>, String> {
    let mut req = agent().get(url);
    let mut has_ua = false;
    for (k, v) in headers {
        has_ua |= k.eq_ignore_ascii_case("user-agent");
        req = req.set(k, v);
    }
    if !has_ua {
        req = req.set("User-Agent", DEFAULT_UA);
    }
    let resp = req.call().map_err(short_err)?;
    let mut out = Vec::new();
    resp.into_reader()
        .take(limit)
        .read_to_end(&mut out)
        .map_err(|_| "the download was interrupted".to_string())?;
    Ok(maybe_gunzip(out, limit))
}

/// A download read as it arrives, unzipped on the way when it's gzip, so a large file is never held whole.
pub fn get_reader(url: &str, headers: &[(&str, &str)], limit: u64) -> Result<Box<dyn std::io::BufRead + Send>, String> {
    let mut req = agent().get(url);
    let mut has_ua = false;
    for (k, v) in headers {
        has_ua |= k.eq_ignore_ascii_case("user-agent");
        req = req.set(k, v);
    }
    if !has_ua {
        req = req.set("User-Agent", DEFAULT_UA);
    }
    let resp = req.call().map_err(short_err)?;
    Ok(maybe_gunzip_reader(Box::new(resp.into_reader().take(limit)), limit))
}

/// Unzips as it reads when the data starts like gzip; otherwise passes it through.
pub fn maybe_gunzip_reader(inner: Box<dyn Read + Send>, limit: u64) -> Box<dyn std::io::BufRead + Send> {
    use std::io::BufRead;
    let mut buffered = std::io::BufReader::with_capacity(256 * 1024, inner);
    let gzip = buffered.fill_buf().map(|head| head.len() > 2 && head[0] == 0x1f && head[1] == 0x8b).unwrap_or(false);
    if gzip {
        Box::new(std::io::BufReader::with_capacity(256 * 1024, flate2::read::GzDecoder::new(buffered).take(limit * 4)))
    } else {
        Box::new(buffered)
    }
}

pub fn get_text(url: &str, headers: &[(&str, &str)], limit: u64) -> Result<String, String> {
    let bytes = get_bytes(url, headers, limit)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

pub fn get_json(url: &str, headers: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let text = get_text(url, headers, 64 * MB)?;
    serde_json::from_str(&text).map_err(|_| "the server's answer wasn't valid JSON".to_string())
}

pub fn post_form(
    url: &str,
    headers: &[(&str, &str)],
    form: &[(&str, &str)],
) -> Result<serde_json::Value, String> {
    let mut req = agent().post(url).set("User-Agent", DEFAULT_UA);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.send_form(form).map_err(short_err)?;
    read_json(resp)
}

pub fn post_body(
    url: &str,
    headers: &[(&str, &str)],
    content_type: &str,
    body: &[u8],
) -> Result<serde_json::Value, String> {
    let mut req = agent()
        .post(url)
        .set("User-Agent", DEFAULT_UA)
        .set("Content-Type", content_type);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.send_bytes(body).map_err(short_err)?;
    read_json(resp)
}

pub fn put_body(
    url: &str,
    headers: &[(&str, &str)],
    content_type: &str,
    body: &[u8],
) -> Result<serde_json::Value, String> {
    let mut req = agent().put(url).set("User-Agent", DEFAULT_UA).set("Content-Type", content_type);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.send_bytes(body).map_err(short_err)?;
    read_json(resp)
}

/// A form post that answers with the status and the reply, error statuses included, for APIs whose errors
/// say what to do next (scrob's sign-in: "authorization_pending", "slow_down").
pub fn post_form_status(url: &str, form: &[(&str, &str)]) -> Result<(u16, serde_json::Value), String> {
    let req = agent().post(url).set("User-Agent", DEFAULT_UA);
    with_status(req.send_form(form))
}

/// Any method with an optional JSON body, answering with the status and the reply, error statuses included.
pub fn send_status(method: &str, url: &str, headers: &[(&str, &str)], json: Option<&str>) -> Result<(u16, serde_json::Value), String> {
    let mut req = agent().request(method, url).set("User-Agent", DEFAULT_UA);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let result = match json {
        Some(body) => req.set("Content-Type", "application/json").send_string(body),
        None => req.call(),
    };
    with_status(result)
}

fn with_status(result: Result<ureq::Response, ureq::Error>) -> Result<(u16, serde_json::Value), String> {
    match result {
        Ok(resp) => {
            let status = resp.status();
            Ok((status, read_json(resp).unwrap_or(serde_json::Value::Null)))
        }
        Err(ureq::Error::Status(status, resp)) => Ok((status, read_json(resp).unwrap_or(serde_json::Value::Null))),
        Err(e) => Err(short_err(e)),
    }
}

fn read_json(resp: ureq::Response) -> Result<serde_json::Value, String> {
    let mut out = Vec::new();
    resp.into_reader()
        .take(8 * MB)
        .read_to_end(&mut out)
        .map_err(|_| "the answer was interrupted".to_string())?;
    if out.is_empty() {
        return Ok(serde_json::Value::Null);
    }
    serde_json::from_slice(&out).map_err(|_| "the server's answer wasn't valid JSON".to_string())
}

/// Opens a long-running stream for recording.
pub fn open_stream(url: &str, ua: &str) -> Result<Box<dyn Read + Send>, String> {
    let resp = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(15))
        .timeout_read(Duration::from_secs(30))
        .redirects(5)
        .build()
        .get(url)
        .set("User-Agent", ua)
        .call()
        .map_err(short_err)?;
    Ok(Box::new(resp.into_reader()))
}

pub fn maybe_gunzip(bytes: Vec<u8>, limit: u64) -> Vec<u8> {
    if bytes.len() > 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut out = Vec::new();
        let decoder = flate2::read::GzDecoder::new(&bytes[..]);
        if decoder.take(limit * 4).read_to_end(&mut out).is_ok() {
            return out;
        }
    }
    bytes
}

pub fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Addresses that came from a playlist, an add-on or a debrid service are
/// untrusted. Only real media addresses reach a player, so one can't smuggle
/// in a player option or a local file.
pub fn is_safe_stream_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if url.chars().any(|c| c.is_control() || c == ' ') {
        return false;
    }
    ["http://", "https://", "rtmp://", "rtmps://", "rtsp://", "udp://", "rtp://", "mms://"]
        .iter()
        .any(|scheme| lower.starts_with(scheme))
}

pub fn is_web_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    (lower.starts_with("http://") || lower.starts_with("https://"))
        && !url.chars().any(|c| c.is_control() || c == ' ')
}

/// The host part of an address, without user, port or path.
pub fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host_port = authority.rsplit('@').next()?;
    if let Some(stripped) = host_port.strip_prefix('[') {
        return stripped.split(']').next().map(str::to_string);
    }
    Some(host_port.split(':').next()?.to_string())
}

pub fn is_private_host(host: &str) -> bool {
    if host.eq_ignore_ascii_case("localhost") || host.to_ascii_lowercase().ends_with(".local") {
        return true;
    }
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

pub fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    let trimmed = cleaned.trim().trim_matches('.');
    let short: String = trimmed.chars().take(80).collect();
    if short.is_empty() {
        "recording".to_string()
    } else {
        short
    }
}

pub fn sha256_hex(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn random_token(bytes: usize) -> String {
    use rand::RngCore;
    let mut buf = vec![0u8; bytes];
    rand::rngs::OsRng.fill_bytes(&mut buf);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Lower-case letters and digits only, for comparing channel and team names.
pub fn normalize_name(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(|c| c.to_lowercase())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_stream_addresses_are_refused() {
        assert!(is_safe_stream_url("https://example.com/a.m3u8"));
        assert!(is_safe_stream_url("udp://239.0.0.1:1234"));
        assert!(!is_safe_stream_url("--script=evil.lua"));
        assert!(!is_safe_stream_url("file:///c:/secret.txt"));
        assert!(!is_safe_stream_url("https://a b"));
    }

    #[test]
    fn hosts_are_read_and_classified() {
        assert_eq!(url_host("https://u:p@a.example:8080/x?y=1").unwrap(), "a.example");
        assert!(is_private_host("192.168.1.20"));
        assert!(is_private_host("localhost"));
        assert!(!is_private_host("8.8.8.8"));
        assert!(!is_private_host("admin.example.com"));
    }

    #[test]
    fn file_names_are_cleaned() {
        assert_eq!(sanitize_filename("..\\..\\a:b"), "_.._a_b");
        assert_eq!(sanitize_filename("..."), "recording");
    }
}

/// One saved file that may be written from several threads. Each save takes a ticket on the thread that
/// took the copy being saved, so a slow write of an older copy never replaces a newer one.
pub struct SaveSlot {
    next: std::sync::atomic::AtomicU64,
    written: std::sync::Mutex<u64>,
}

impl SaveSlot {
    pub const fn new() -> SaveSlot {
        SaveSlot { next: std::sync::atomic::AtomicU64::new(0), written: std::sync::Mutex::new(0) }
    }

    pub fn ticket(&self) -> u64 {
        self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1
    }

    /// Writes beside the file first, so a crash can't leave half a file.
    pub fn write<T: serde::Serialize + ?Sized>(&self, ticket: u64, path: &std::path::Path, value: &T) {
        let mut written = self.written.lock().unwrap_or_else(|e| e.into_inner());
        if ticket <= *written {
            return;
        }
        // Written as it's made rather than built up as text first, which for the guide would be another 90 MB.
        let tmp = path.with_extension("tmp");
        let wrote = std::fs::File::create(&tmp).ok().is_some_and(|file| {
            let mut out = std::io::BufWriter::with_capacity(256 * 1024, file);
            serde_json::to_writer(&mut out, value).is_ok() && std::io::Write::flush(&mut out).is_ok()
        });
        if wrote && std::fs::rename(&tmp, path).is_ok() {
            *written = ticket;
        }
    }
}
