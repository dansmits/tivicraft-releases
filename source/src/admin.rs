//! Remote administration, the device side. A person can join a Channelboard management server with its
//! address and a join code, and stays visibly marked as managed. The server keeps a copy of this device's
//! settings, playlists, guide sources and add-ons, and the two are kept in step both ways (see `sync.rs`).
//!
//! There is deliberately no way for the server to run commands, read files, see the screen or see what is
//! being watched. The only actions it can ask for are a fixed short list (see `channelboard_proto::Action`).

use crate::model::*;
use crate::util;
use channelboard_proto::{AppInfo, EnrollReply, EnrollRequest, HelloReply, Schema, SpeedReport, SpeedResult, SyncReply, SyncRequest, WaitReply};
use std::io::Read;
use std::time::Instant;

/// A change is sent within a couple of seconds, and a quiet device still reports in this often.
pub const HEARTBEAT_SECONDS: i64 = 300;
pub const FIRST_RETRY_SECONDS: i64 = 5;
pub const LAST_RETRY_SECONDS: i64 = 300;

/// Refuses to send a join code or a device token over the open internet unencrypted.
pub fn check_server_url(url: &str) -> Result<String, String> {
    let trimmed = url.trim().trim_end_matches('/').to_string();
    if !util::is_web_url(&trimmed) {
        return Err("the address must start with https://".into());
    }
    let host = util::url_host(&trimmed).ok_or("that address can't be read")?;
    if trimmed.to_ascii_lowercase().starts_with("http://") && !util::is_private_host(&host) {
        return Err("over the internet the address must start with https://, to keep your connection private".into());
    }
    Ok(trimmed)
}

fn bearer(state: &ManagedState) -> String {
    format!("Bearer {}", state.token)
}

pub fn enroll(server_url: &str, code: &str, device_name: &str, model: &str) -> Result<ManagedState, String> {
    let base = check_server_url(server_url)?;
    let body = serde_json::to_vec(&EnrollRequest {
        code: code.trim().to_string(),
        device_name: device_name.to_string(),
        model: model.to_string(),
        app_version: util::APP_VERSION.to_string(),
    })
    .map_err(|e| e.to_string())?;
    let value = util::post_body(&format!("{base}/api/v1/enroll"), &[], "application/json", &body)
        .map_err(|e| if e.contains("403") { "that join code isn't right".to_string() } else if e.contains("429") { "too many wrong codes; wait a minute".to_string() } else { e })?;
    let reply: EnrollReply = serde_json::from_value(value).map_err(|_| "the server gave an unexpected answer".to_string())?;
    if reply.token.is_empty() {
        return Err("the server gave an unexpected answer".into());
    }
    Ok(ManagedState { server_url: base, device_id: reply.device_id, token: reply.token, org_name: reply.org_name, ..Default::default() })
}

pub fn sync(state: &ManagedState, request: &SyncRequest) -> Result<SyncReply, String> {
    let body = serde_json::to_vec(request).map_err(|e| e.to_string())?;
    let value = util::post_body(&format!("{}/api/v1/sync", state.server_url), &[("Authorization", &bearer(state))], "application/json", &body)?;
    serde_json::from_value(value).map_err(|_| "the server gave an unexpected answer".to_string())
}

/// Holds for up to 50 seconds, and answers at once when the server has something newer than `revision`.
pub fn wait(state: &ManagedState, revision: u64) -> Result<u64, String> {
    let value = util::get_json(&format!("{}/api/v1/wait?revision={revision}", state.server_url), &[("Authorization", &bearer(state))])?;
    serde_json::from_value::<WaitReply>(value).map(|w| w.revision).map_err(|_| "the server gave an unexpected answer".to_string())
}

pub fn put_schema(state: &ManagedState, schema: &Schema) -> Result<(), String> {
    let body = serde_json::to_vec(schema).map_err(|e| e.to_string())?;
    let agent_headers = [("Authorization", bearer(state))];
    let url = format!("{}/api/v1/schema", state.server_url);
    util::put_body(&url, &[("Authorization", agent_headers[0].1.as_str())], "application/json", &body).map(|_| ())
}

/// Before using a new address for the management server (after it moved), asks that address who this device is.
/// Only a server holding this device's data (the old one's data folder, copied over) knows its token, and it must
/// answer with the same device id. Gives the address as it will be stored.
pub fn check_new_server(state: &ManagedState, url: &str) -> Result<String, String> {
    let base = check_server_url(url)?;
    let value = util::get_json(&format!("{base}/api/v1/hello"), &[("Authorization", &bearer(state))]).map_err(|e| {
        if e.contains("401") {
            "that server doesn't know this device; copy the old server's data to it first".to_string()
        } else if e.contains("404") {
            "that isn't a Tivicraft management server, or it needs updating".to_string()
        } else {
            e
        }
    })?;
    let reply: HelloReply = serde_json::from_value(value).map_err(|_| "that isn't a Tivicraft management server".to_string())?;
    if reply.device_id != state.device_id {
        return Err("that server knows this device under another id".into());
    }
    Ok(base)
}

pub fn leave(state: &ManagedState) -> Result<(), String> {
    util::post_body(&format!("{}/api/v1/leave", state.server_url), &[("Authorization", &bearer(state))], "application/json", b"{}").map(|_| ())
}

/// Cloudflare's public speed test, the same one speed.cloudflare.com uses. It sees only this device's address.
const CLOUDFLARE: &str = "https://speed.cloudflare.com";
/// The download runs for this long.
const TEST_SECONDS: f64 = 5.0;
const MB: u64 = 1_000_000;

/// One way to reach a test server: where to download from, where to upload to, and the headers to send.
struct Target {
    /// One agent for the whole test, so its connection is reused and the handshake isn't counted as latency.
    agent: ureq::Agent,
    down: Box<dyn Fn(u64) -> String>,
    up: String,
    headers: Vec<(String, String)>,
    max_down: u64,
    max_up: u64,
}

impl Target {
    /// Downloads `bytes`, stopping early after `limit` seconds of data. Gives the bytes read, the seconds from the
    /// first byte to the last (so latency isn't counted), the whole time, and the address Cloudflare saw.
    fn get(&self, bytes: u64, limit: f64) -> Result<(u64, f64, f64, Option<String>), String> {
        let mut req = self.agent.get(&(self.down)(bytes));
        req = req.set("User-Agent", util::DEFAULT_UA);
        for (k, v) in &self.headers {
            req = req.set(k, v);
        }
        let start = Instant::now();
        let resp = req.call().map_err(util::short_err)?;
        let ip = resp.header("cf-meta-ip").map(String::from);
        let first = Instant::now();
        let mut buf = vec![0u8; 64 * 1024];
        let mut reader = resp.into_reader();
        let mut got = 0u64;
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got += n as u64,
                Err(_) => return Err("the download was interrupted".into()),
            }
            if first.elapsed().as_secs_f64() >= limit {
                break;
            }
        }
        Ok((got, first.elapsed().as_secs_f64(), start.elapsed().as_secs_f64(), ip))
    }

    fn post(&self, bytes: u64) -> Result<f64, String> {
        let body = vec![0u8; bytes as usize];
        let mut req = self.agent.post(&self.up).set("User-Agent", util::DEFAULT_UA).set("Content-Type", "application/octet-stream");
        for (k, v) in &self.headers {
            req = req.set(k, v);
        }
        let start = Instant::now();
        let resp = req.send_bytes(&body).map_err(util::short_err)?;
        let _ = resp.into_string();
        Ok(start.elapsed().as_secs_f64())
    }
}

fn mbps(bytes: u64, seconds: f64) -> f64 {
    if seconds <= 0.0 {
        return 0.0;
    }
    ((bytes as f64 * 8.0 / seconds / 1e6) * 10.0).round() / 10.0
}

fn measure(target: &Target, public_ip: &mut String) -> SpeedResult {
    let mut out = SpeedResult::default();
    // Latency: the quickest of a few empty downloads over the same connection.
    let mut best = f64::MAX;
    for _ in 0..5 {
        match target.get(0, TEST_SECONDS) {
            Ok((_, _, whole, ip)) => {
                best = best.min(whole);
                if let Some(ip) = ip {
                    *public_ip = ip;
                }
            }
            Err(e) => {
                out.error = e;
                return out;
            }
        }
    }
    out.ping_ms = (best * 1000.0).round();
    // Download: as much as arrives in TEST_SECONDS.
    match target.get(target.max_down, TEST_SECONDS) {
        Ok((bytes, secs, _, _)) => out.down_mbps = mbps(bytes, secs),
        Err(e) => out.error = format!("download: {e}"),
    }
    // Upload: a size can't be cut short, so grow it until one takes long enough to measure.
    let mut n = MB;
    let up = loop {
        match target.post(n) {
            Ok(secs) if secs >= 2.0 || n >= target.max_up => break Ok((n, secs)),
            Ok(secs) => n = ((n as f64 * (3.0 / secs.max(0.05)).clamp(2.0, 8.0)) as u64).min(target.max_up),
            Err(e) => break Err(e),
        }
    };
    match up {
        Ok((bytes, secs)) => out.up_mbps = mbps(bytes, secs),
        Err(e) if out.error.is_empty() => out.error = format!("upload: {e}"),
        Err(_) => {}
    }
    out
}

/// Runs the speed test the server asked for and sends back the result. Takes up to about half a minute.
pub fn speed_test(state: &ManagedState, which: &str) -> Result<(), String> {
    let mut report = SpeedReport::default();
    if which == "internet" || which == "both" {
        let cf = Target {
            agent: util::agent(),
            down: Box::new(|n| format!("{CLOUDFLARE}/__down?bytes={n}")),
            up: format!("{CLOUDFLARE}/__up"),
            headers: Vec::new(),
            // Cloudflare refuses 100 MB or more.
            max_down: 99 * MB,
            max_up: 25 * MB,
        };
        report.internet = Some(measure(&cf, &mut report.public_ip));
    }
    if which == "server" || which == "both" {
        let base = state.server_url.clone();
        let server = Target {
            agent: util::agent(),
            down: Box::new(move |n| format!("{base}/api/v1/speedtest/down?bytes={n}")),
            up: format!("{}/api/v1/speedtest/up", state.server_url),
            headers: vec![("Authorization".into(), bearer(state))],
            max_down: 1000 * MB,
            max_up: 25 * MB,
        };
        let mut ignored = String::new();
        report.server = Some(measure(&server, &mut ignored));
    }
    report.at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    let body = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
    util::post_body(&format!("{}/api/v1/speedtest", state.server_url), &[("Authorization", &bearer(state))], "application/json", &body).map(|_| ())
}

/// The app the server holds, for Settings > About's update check. None when it holds none.
pub fn server_app(state: &ManagedState) -> Result<Option<AppInfo>, String> {
    match util::get_json(&format!("{}/api/v1/app/info", state.server_url), &[("Authorization", &bearer(state))]) {
        Ok(value) => serde_json::from_value(value).map(Some).map_err(|_| "the server gave an unexpected answer".to_string()),
        // No app uploaded, or a server from before this check: look elsewhere.
        Err(e) if e.contains("404") => Ok(None),
        Err(e) => Err(e),
    }
}

/// Downloads the app update the server holds into this app's own folder, checking its size and SHA-256 against
/// what the server announced. Gives the file's path.
pub fn download_update(state: &ManagedState, size: u64, sha256: &str) -> Result<String, String> {
    download_checked(&format!("{}/api/v1/app/apk", state.server_url), &[("Authorization", &bearer(state))], size, sha256)
}

/// Downloads an app update to this app's own folder, refusing it unless its size and SHA-256 are as announced.
pub fn download_checked(url: &str, headers: &[(&str, &str)], size: u64, sha256: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Write;
    let mut req = util::agent().get(url).set("User-Agent", util::DEFAULT_UA);
    for (k, v) in headers {
        req = req.set(k, v);
    }
    let resp = req.call().map_err(util::short_err)?;
    let path = util::data_dir().join("update.apk");
    let mut file = std::fs::File::create(&path).map_err(|_| "couldn't save the update".to_string())?;
    let mut reader = resp.into_reader().take(size + 1);
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 64 * 1024];
    let mut got = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|_| "the download was interrupted".to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|_| "couldn't save the update (is the TV's storage full?)".to_string())?;
        got += n as u64;
    }
    drop(file);
    let digest: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if got != size || !digest.eq_ignore_ascii_case(sha256) {
        let _ = std::fs::remove_file(&path);
        return Err("the downloaded update doesn't match what the server announced".into());
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Stops being managed. Settings, playlists and add-ons stay exactly as they are.
pub fn forget(store: &mut Store) {
    store.managed = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_addresses_are_refused_over_the_internet() {
        assert!(check_server_url("http://admin.example.com").is_err());
        assert!(check_server_url("https://admin.example.com/").is_ok());
        assert!(check_server_url("http://192.168.1.4:8787").is_ok());
        assert!(check_server_url("ftp://192.168.1.4").is_err());
    }
}
