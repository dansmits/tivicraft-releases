//! The Tivicraft management server: one settings document per TV, kept in step both ways, and a web page to
//! change any of them. Plain HTTP; put it behind a reverse proxy for HTTPS.
//!
//! People log in with a username and password. The administrator named in the server's settings can add
//! more accounts, each a manager (can change everything but accounts) or a viewer (can only look).

pub mod apk;
pub mod release;

use argon2::password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use argon2::Argon2;
use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, DefaultBodyLimit, Path, Query, State};
use axum::http::{header, HeaderMap, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use channelboard_proto::*;
use rand::Rng;
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::net::{IpAddr, SocketAddr};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_BODY: usize = 1024 * 1024;
const MAX_FAILED_CODES: u32 = 10;
const PAUSE: Duration = Duration::from_secs(60);
const SESSION_SECONDS: i64 = 7 * 24 * 3600;
const WAIT_SECONDS: u64 = 50;
const MIN_PASSWORD: usize = 8;
/// The most a speed test may download or upload from this server in one go.
const MAX_SPEED_DOWN: u64 = 1_000_000_000;
const MAX_SPEED_UP: usize = 30_000_000;
/// The largest app the administrator can upload.
const MAX_APK: usize = 300 * 1024 * 1024;
/// The uploaded app, kept beside the database.
const APK_FILE: &str = "tivicraft.apk";

#[derive(RustEmbed)]
#[folder = "web/"]
struct Web;
use rust_embed::RustEmbed;

pub struct AppState {
    db: Mutex<Connection>,
    changed: tokio::sync::watch::Sender<u64>,
    code_fails: Mutex<(u32, Option<Instant>)>,
    login_fails: Mutex<(u32, Option<Instant>)>,
    org: String,
    /// Where the uploaded app is kept: the database's folder.
    files: PathBuf,
    /// True for a database in memory, whose folder is a temporary one removed at the end.
    temporary: bool,
    /// The GitHub repository the app's releases are published to, `owner/name`; empty turns the check off.
    release_repo: String,
    /// The last look at that repository's latest release: `{checked, release, error}`, or null before the first.
    release: Mutex<Value>,
    /// Set while a release is being downloaded, so two presses don't download it twice at once.
    fetching: std::sync::atomic::AtomicBool,
}

impl AppState {
    /// Where to look for the app's releases (`CHANNELBOARD_RELEASE_REPO`); empty turns it off.
    pub fn set_release_repo(&mut self, repo: &str) {
        self.release_repo = repo.trim().to_string();
    }
}

impl Drop for AppState {
    fn drop(&mut self) {
        if self.temporary {
            let _ = std::fs::remove_dir_all(&self.files);
        }
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

fn sha(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    rand::thread_rng().fill(&mut buf[..]);
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

/// Compares in time that doesn't depend on where the texts first differ.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = (a.len() != b.len()) as u32;
    for i in 0..a.len().max(b.len()) {
        diff |= (*a.get(i).unwrap_or(&0) ^ *b.get(i).unwrap_or(&0)) as u32;
    }
    diff == 0
}

fn new_join_code() -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
    let mut rng = rand::thread_rng();
    (0..8).map(|_| ALPHABET[rng.gen_range(0..ALPHABET.len())] as char).collect()
}

fn hash_password(password: &str) -> Result<String, String> {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default().hash_password(password.as_bytes(), &salt).map(|h| h.to_string()).map_err(|e| e.to_string())
}

fn password_matches(password: &str, stored: &str) -> bool {
    PasswordHash::new(stored).is_ok_and(|parsed| Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok())
}

fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, String> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})")).map_err(|e| e.to_string())?;
    let names: Vec<String> = stmt.query_map([], |r| r.get::<_, String>(1)).map_err(|e| e.to_string())?.filter_map(Result::ok).collect();
    Ok(names.iter().any(|n| n == column))
}

fn add_column(conn: &Connection, table: &str, column: &str, decl: &str) -> Result<(), String> {
    if !has_column(conn, table, column)? {
        conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {decl}")).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Opens (or creates) the database. `admin_password`, when given, sets the password of the administrator
/// `admin_user` at every start, creating that account if needed: the way back in if it's forgotten.
pub fn build_state(db_path: &str, admin_user: &str, admin_password: Option<&str>, org: &str) -> Result<AppState, String> {
    let conn = if db_path == ":memory:" { Connection::open_in_memory() } else { Connection::open(db_path) }.map_err(|e| format!("can't open the database: {e}"))?;
    conn.execute_batch(
        "PRAGMA journal_mode=WAL;
         CREATE TABLE IF NOT EXISTS meta (k TEXT PRIMARY KEY, v TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS devices (id TEXT PRIMARY KEY, name TEXT, token_hash TEXT, model TEXT, version TEXT,
            last_seen INTEGER, revision INTEGER NOT NULL DEFAULT 0, status TEXT NOT NULL DEFAULT '{}',
            schema_hash TEXT NOT NULL DEFAULT '', actions TEXT NOT NULL DEFAULT '[]');
         CREATE TABLE IF NOT EXISTS entries (device_id TEXT, key TEXT, at INTEGER, rev INTEGER, value TEXT,
            PRIMARY KEY (device_id, key));
         CREATE TABLE IF NOT EXISTS schemas (hash TEXT PRIMARY KEY, json TEXT NOT NULL);
         CREATE TABLE IF NOT EXISTS sessions (hash TEXT PRIMARY KEY, expires INTEGER);
         CREATE TABLE IF NOT EXISTS log (at INTEGER, line TEXT);
         CREATE TABLE IF NOT EXISTS users (id TEXT PRIMARY KEY, username TEXT NOT NULL UNIQUE COLLATE NOCASE,
            hash TEXT NOT NULL, role TEXT NOT NULL, created INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS households (id TEXT PRIMARY KEY, name TEXT NOT NULL);",
    )
    .map_err(|e| e.to_string())?;
    // Columns added after the first version; an older database gets them here.
    add_column(&conn, "sessions", "user_id", "TEXT")?;
    add_column(&conn, "devices", "label", "TEXT NOT NULL DEFAULT ''")?;
    add_column(&conn, "devices", "household_id", "TEXT")?;
    add_column(&conn, "devices", "ip", "TEXT NOT NULL DEFAULT ''")?;
    add_column(&conn, "devices", "speed", "TEXT NOT NULL DEFAULT ''")?;
    add_column(&conn, "devices", "speed_asked", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(&conn, "devices", "update_asked", "INTEGER NOT NULL DEFAULT 0")?;
    add_column(&conn, "devices", "update_target", "INTEGER NOT NULL DEFAULT 0")?;
    // When automatic updates last sent this TV the app, so a TV that keeps not installing it isn't asked at every sync.
    add_column(&conn, "devices", "auto_tried", "INTEGER NOT NULL DEFAULT 0")?;
    // Sessions from before accounts belong to nobody.
    conn.execute("DELETE FROM sessions WHERE user_id IS NULL", []).map_err(|e| e.to_string())?;

    let admin_user = admin_user.trim();
    if admin_user.is_empty() {
        return Err("set CHANNELBOARD_ADMIN_USER to the administrator's username".into());
    }
    let existing: Option<String> = conn.query_row("SELECT id FROM users WHERE username = ?1", [admin_user], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if let Some(password) = admin_password {
        let hash = hash_password(password)?;
        match existing {
            Some(id) => conn.execute("UPDATE users SET hash = ?2, role = 'admin' WHERE id = ?1", params![id, hash]),
            None => conn.execute("INSERT INTO users (id, username, hash, role, created) VALUES (?1, ?2, ?3, 'admin', ?4)", params![random_hex(8), admin_user, hash, now_ms()]),
        }
        .map_err(|e| e.to_string())?;
    } else {
        // A database from before accounts: its one password becomes the administrator's.
        let old: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'admin_hash'", [], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        let users: i64 = conn.query_row("SELECT COUNT(*) FROM users", [], |r| r.get(0)).map_err(|e| e.to_string())?;
        if let (Some(hash), 0) = (old, users) {
            conn.execute("INSERT INTO users (id, username, hash, role, created) VALUES (?1, ?2, ?3, 'admin', ?4)", params![random_hex(8), admin_user, hash, now_ms()]).map_err(|e| e.to_string())?;
        }
    }
    conn.execute("DELETE FROM meta WHERE k = 'admin_hash'", []).map_err(|e| e.to_string())?;
    let admins: i64 = conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin'", [], |r| r.get(0)).map_err(|e| e.to_string())?;
    if admins == 0 {
        return Err("set CHANNELBOARD_ADMIN_PASSWORD: there is no administrator yet".into());
    }
    let code: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'join_code'", [], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
    if code.is_none() {
        conn.execute("INSERT INTO meta (k, v) VALUES ('join_code', ?1)", [new_join_code()]).map_err(|e| e.to_string())?;
    }
    let files = if db_path == ":memory:" {
        std::env::temp_dir().join(format!("channelboard-test-{}", random_hex(6)))
    } else {
        std::path::Path::new(db_path).parent().map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."))
    };
    std::fs::create_dir_all(&files).map_err(|e| format!("can't use the folder {}: {e}", files.display()))?;
    let (changed, _) = tokio::sync::watch::channel(0u64);
    Ok(AppState { db: Mutex::new(conn), changed, code_fails: Mutex::new((0, None)), login_fails: Mutex::new((0, None)), org: org.to_string(), files, temporary: db_path == ":memory:", release_repo: release::DEFAULT_REPO.to_string(), release: Mutex::new(Value::Null), fetching: Default::default() })
}

type Shared = Arc<AppState>;
type Reply = Result<Json<Value>, (StatusCode, String)>;
type Peer = Option<ConnectInfo<SocketAddr>>;

fn fail(code: StatusCode, text: &str) -> (StatusCode, String) {
    (code, text.to_string())
}

fn internal<E: std::fmt::Display>(e: E) -> (StatusCode, String) {
    // The details stay in the log; nothing in them is sent back.
    eprintln!("channelboard-server: {e}");
    (StatusCode::INTERNAL_SERVER_ERROR, "something went wrong".into())
}

pub fn router(state: Shared) -> Router {
    Router::new()
        .route("/api/v1/enroll", post(enroll))
        .route("/api/v1/sync", post(sync))
        .route("/api/v1/wait", get(wait))
        .route("/api/v1/hello", get(hello))
        .route("/api/v1/schema", put(put_schema))
        .route("/api/v1/leave", post(leave))
        .route("/api/v1/speedtest", post(speed_report))
        .route("/api/v1/speedtest/down", get(speed_down))
        .route("/api/v1/speedtest/up", post(speed_up))
        .route("/api/v1/app/apk", get(download_app))
        .route("/api/v1/app/info", get(app_for_device))
        .route("/api/v1/login", post(login))
        .route("/api/v1/logout", post(logout))
        .route("/api/v1/me", get(me))
        .route("/api/v1/password", post(change_own_password))
        .route("/api/v1/admin/devices", get(list_devices))
        .route("/api/v1/admin/devices/:id", get(get_device).patch(patch_device).delete(delete_device))
        .route("/api/v1/admin/devices/:id/config", axum::routing::patch(patch_config))
        .route("/api/v1/admin/devices/:id/copy", post(copy_config))
        .route("/api/v1/admin/devices/:id/action", post(device_action))
        .route("/api/v1/admin/devices/:id/speedtest", post(ask_speed_test))
        .route("/api/v1/admin/devices/:id/update", post(ask_update))
        .route("/api/v1/admin/devices/:id/move", post(ask_move))
        .route("/api/v1/admin/app", get(app_info).post(upload_app).delete(withdraw_app))
        .route("/api/v1/admin/app/release", get(release_info))
        .route("/api/v1/admin/app/auto", post(set_auto_update))
        .route("/api/v1/admin/app/release/check", post(check_release))
        .route("/api/v1/admin/app/release/install", post(install_release))
        .route("/api/v1/admin/households", post(new_household))
        .route("/api/v1/admin/households/:id", axum::routing::patch(rename_household).delete(delete_household))
        .route("/api/v1/admin/users", get(list_users).post(new_user))
        .route("/api/v1/admin/users/:id", axum::routing::patch(patch_user).delete(delete_user))
        .route("/api/v1/admin/join-code", get(get_join_code).post(new_code))
        .fallback(static_file)
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .with_state(state)
}

async fn static_file(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    match Web::get(path) {
        Some(file) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            ([(header::CONTENT_TYPE, mime.to_string()), (header::CACHE_CONTROL, "no-cache".to_string())], file.data.to_vec()).into_response()
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}

// --- Where a device connects from ---

fn is_private(ip: &IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local() || v4.is_unspecified() || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xc0) == 64),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_private(&IpAddr::V4(v4)),
            None => v6.is_loopback() || v6.is_unspecified() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        },
    }
}

/// The address a request came from. When it came through a proxy on the home network (a reverse proxy for
/// HTTPS), the address that proxy says it received it from. A proxy out on the internet isn't believed.
fn client_ip(peer: &Peer, headers: &HeaderMap) -> String {
    let direct = peer.as_ref().map(|ConnectInfo(a)| a.ip());
    let behind_proxy = direct.as_ref().is_none_or(is_private);
    if behind_proxy {
        let forwarded = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .or_else(|| headers.get("x-real-ip").and_then(|v| v.to_str().ok()))
            .and_then(|v| v.trim().parse::<IpAddr>().ok());
        if let Some(ip) = forwarded {
            return ip.to_string();
        }
    }
    direct.map(|ip| ip.to_canonical().to_string()).unwrap_or_default()
}

// --- Device side ---

struct DeviceRow {
    id: String,
    revision: u64,
}

fn bearer(headers: &HeaderMap) -> Option<String> {
    headers.get(header::AUTHORIZATION)?.to_str().ok()?.strip_prefix("Bearer ").map(|s| s.trim().to_string())
}

fn authenticate(conn: &Connection, headers: &HeaderMap) -> Result<DeviceRow, (StatusCode, String)> {
    let token = bearer(headers).ok_or_else(|| fail(StatusCode::UNAUTHORIZED, "no token"))?;
    let hash = sha(&token);
    let row: Option<(String, String, i64)> = conn
        .query_row("SELECT id, token_hash, revision FROM devices WHERE token_hash = ?1", [&hash], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .optional()
        .map_err(internal)?;
    match row {
        Some((id, stored, revision)) if same(&stored, &hash) => Ok(DeviceRow { id, revision: revision as u64 }),
        _ => Err(fail(StatusCode::UNAUTHORIZED, "unknown device")),
    }
}

fn paused(fails: &Mutex<(u32, Option<Instant>)>) -> bool {
    let mut f = fails.lock().unwrap();
    if let Some(since) = f.1 {
        if since.elapsed() < PAUSE {
            return true;
        }
        *f = (0, None);
    }
    false
}

fn note_failure(fails: &Mutex<(u32, Option<Instant>)>, limit: u32) {
    let mut f = fails.lock().unwrap();
    f.0 += 1;
    if f.0 >= limit {
        f.1 = Some(Instant::now());
    }
}

fn log_line(conn: &Connection, line: &str) {
    let _ = conn.execute("INSERT INTO log (at, line) VALUES (?1, ?2)", params![now_ms(), line]);
    let _ = conn.execute("DELETE FROM log WHERE at < ?1", [now_ms() - 30 * 24 * 3600 * 1000]);
}

async fn enroll(State(s): State<Shared>, peer: Peer, headers: HeaderMap, Json(req): Json<EnrollRequest>) -> Reply {
    if paused(&s.code_fails) {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "too many wrong codes; wait a minute"));
    }
    let conn = s.db.lock().unwrap();
    let code: String = conn.query_row("SELECT v FROM meta WHERE k = 'join_code'", [], |r| r.get(0)).map_err(internal)?;
    if !same(&code, req.code.trim()) {
        drop(conn);
        note_failure(&s.code_fails, MAX_FAILED_CODES);
        return Err(fail(StatusCode::FORBIDDEN, "wrong join code"));
    }
    *s.code_fails.lock().unwrap() = (0, None);
    let id = random_hex(8);
    let token = random_hex(32);
    let name = if req.device_name.trim().is_empty() { "Android TV".to_string() } else { req.device_name.trim().chars().take(60).collect() };
    conn.execute(
        "INSERT INTO devices (id, name, token_hash, model, version, last_seen, ip) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, name, sha(&token), req.model.chars().take(60).collect::<String>(), req.app_version.chars().take(30).collect::<String>(), now_ms(), client_ip(&peer, &headers)],
    )
    .map_err(internal)?;
    log_line(&conn, &format!("{name} joined"));
    Ok(Json(json!(EnrollReply { device_id: id, token, org_name: s.org.clone() })))
}

fn bump(conn: &Connection, device: &str) -> Result<u64, (StatusCode, String)> {
    conn.execute("UPDATE devices SET revision = revision + 1 WHERE id = ?1", [device]).map_err(internal)?;
    let r: i64 = conn.query_row("SELECT revision FROM devices WHERE id = ?1", [device], |r| r.get(0)).map_err(internal)?;
    Ok(r as u64)
}

fn load_entries(conn: &Connection, device: &str, since: u64) -> Result<Config, (StatusCode, String)> {
    let mut stmt = conn.prepare("SELECT key, at, value FROM entries WHERE device_id = ?1 AND rev > ?2").map_err(internal)?;
    let rows = stmt
        .query_map(params![device, since as i64], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?)))
        .map_err(internal)?;
    let mut out = Config::new();
    for row in rows {
        let (key, at, value) = row.map_err(internal)?;
        out.insert(key, Entry { at, value: value.and_then(|v| serde_json::from_str(&v).ok()) });
    }
    Ok(out)
}

/// Puts an entry in if it is newer. Returns whether anything changed.
fn put_entry(conn: &Connection, device: &str, key: &str, entry: &Entry, rev: u64) -> Result<bool, (StatusCode, String)> {
    let have: Option<i64> = conn.query_row("SELECT at FROM entries WHERE device_id = ?1 AND key = ?2", params![device, key], |r| r.get(0)).optional().map_err(internal)?;
    if have.is_some_and(|at| at >= entry.at) {
        return Ok(false);
    }
    let value = entry.value.as_ref().map(|v| v.to_string());
    conn.execute(
        "INSERT INTO entries (device_id, key, at, rev, value) VALUES (?1, ?2, ?3, ?4, ?5)
         ON CONFLICT(device_id, key) DO UPDATE SET at = ?3, rev = ?4, value = ?5",
        params![device, key, entry.at, rev as i64, value],
    )
    .map_err(internal)?;
    Ok(true)
}

fn valid_key(key: &str) -> bool {
    key.len() <= 300 && ["s:", "x:", "pl:", "ep:", "ad:", "hg:", "bg:"].iter().any(|p| key.starts_with(p))
}

async fn sync(State(s): State<Shared>, peer: Peer, headers: HeaderMap, Json(req): Json<SyncRequest>) -> Reply {
    let reply = {
        let conn = s.db.lock().unwrap();
        let dev = authenticate(&conn, &headers)?;
        let now = now_ms();
        let next = dev.revision + 1;
        let mut changed = false;
        for (key, mut entry) in req.changes {
            if !valid_key(&key) {
                continue;
            }
            entry.at = entry.at.min(now + 5000);
            changed |= put_entry(&conn, &dev.id, &key, &entry, next)?;
        }
        let revision = if changed { bump(&conn, &dev.id)? } else { dev.revision };
        let status = serde_json::to_string(&req.status).map_err(internal)?;
        conn.execute(
            "UPDATE devices SET last_seen = ?2, status = ?3, version = ?4, model = ?5, name = CASE WHEN ?6 = '' THEN name ELSE ?6 END, schema_hash = ?7, ip = ?8 WHERE id = ?1",
            params![dev.id, now, status, req.status.app_version.chars().take(30).collect::<String>(), req.status.model.chars().take(60).collect::<String>(), req.status.name.chars().take(60).collect::<String>(), req.schema_hash.chars().take(80).collect::<String>(), client_ip(&peer, &headers)],
        )
        .map_err(internal)?;
        // Once the TV runs the version it was sent, the request is done.
        conn.execute("UPDATE devices SET update_asked = 0, update_target = 0 WHERE id = ?1 AND update_target > 0 AND update_target <= ?2", params![dev.id, req.status.version_code]).map_err(internal)?;
        let need_schema = !req.schema_hash.is_empty()
            && conn.query_row("SELECT 1 FROM schemas WHERE hash = ?1", [&req.schema_hash], |_| Ok(())).optional().map_err(internal)?.is_none();
        let actions_text: String = conn.query_row("SELECT actions FROM devices WHERE id = ?1", [&dev.id], |r| r.get(0)).map_err(internal)?;
        let mut actions: Vec<Action> = serde_json::from_str(&actions_text).unwrap_or_default();
        if let Some(update) = auto_update_for(&conn, &dev.id, &req.status, &actions, now)? {
            actions.push(update);
        }
        if !actions.is_empty() {
            conn.execute("UPDATE devices SET actions = '[]' WHERE id = ?1", [&dev.id]).map_err(internal)?;
        }
        // A TV that says its update didn't install is no longer updating, so it can be sent again. Not while this
        // reply still carries the update: the problem it reports is then from an earlier try.
        if !req.status.update_problem.is_empty() && !actions.iter().any(|a| matches!(a, Action::UpdateApp { .. })) {
            conn.execute("UPDATE devices SET update_asked = 0, update_target = 0 WHERE id = ?1", [&dev.id]).map_err(internal)?;
        }
        let changes = load_entries(&conn, &dev.id, req.revision)?;
        SyncReply { revision, changes, need_schema, actions }
    };
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!(reply)))
}

#[derive(serde::Deserialize)]
struct WaitQuery {
    revision: u64,
}

async fn wait(State(s): State<Shared>, headers: HeaderMap, Query(q): Query<WaitQuery>) -> Reply {
    let mut rx = s.changed.subscribe();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(WAIT_SECONDS);
    loop {
        let revision = {
            let conn = s.db.lock().unwrap();
            authenticate(&conn, &headers)?.revision
        };
        if revision > q.revision {
            return Ok(Json(json!(WaitReply { revision })));
        }
        if tokio::time::timeout_at(deadline, rx.changed()).await.is_err() {
            return Ok(Json(json!(WaitReply { revision })));
        }
    }
}

/// Says which device a token belongs to. A TV asks this of a new server address before moving to it.
async fn hello(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    let dev = authenticate(&conn, &headers)?;
    Ok(Json(json!(HelloReply { device_id: dev.id })))
}

async fn put_schema(State(s): State<Shared>, headers: HeaderMap, Json(schema): Json<Schema>) -> Reply {
    let conn = s.db.lock().unwrap();
    authenticate(&conn, &headers)?;
    if schema.hash.is_empty() || schema.hash.len() > 80 {
        return Err(fail(StatusCode::BAD_REQUEST, "bad schema"));
    }
    conn.execute("INSERT OR REPLACE INTO schemas (hash, json) VALUES (?1, ?2)", params![schema.hash, serde_json::to_string(&schema).map_err(internal)?]).map_err(internal)?;
    Ok(Json(json!({"ok": true})))
}

async fn leave(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        let dev = authenticate(&conn, &headers)?;
        remove_device(&conn, &dev.id)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

fn remove_device(conn: &Connection, id: &str) -> Result<(), (StatusCode, String)> {
    let name: Option<String> = conn.query_row("SELECT name FROM devices WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(internal)?;
    conn.execute("DELETE FROM entries WHERE device_id = ?1", [id]).map_err(internal)?;
    conn.execute("DELETE FROM devices WHERE id = ?1", [id]).map_err(internal)?;
    log_line(conn, &format!("{} left", name.unwrap_or_default()));
    Ok(())
}

// --- Speed tests: the TV measures, and these give it something to measure against and somewhere to report ---

#[derive(serde::Deserialize)]
struct DownQuery {
    #[serde(default)]
    bytes: u64,
}

static ZEROS: [u8; 64 * 1024] = [0; 64 * 1024];

async fn speed_down(State(s): State<Shared>, headers: HeaderMap, Query(q): Query<DownQuery>) -> Result<Response, (StatusCode, String)> {
    authenticate(&s.db.lock().unwrap(), &headers)?;
    let total = q.bytes.min(MAX_SPEED_DOWN);
    let chunk = ZEROS.len() as u64;
    let stream = futures_util::stream::iter((0..total.div_ceil(chunk)).map(move |i| {
        let n = (total - i * chunk).min(chunk) as usize;
        Ok::<_, std::convert::Infallible>(Bytes::from_static(&ZEROS[..n]))
    }));
    Ok(([(header::CONTENT_TYPE, "application/octet-stream".to_string()), (header::CONTENT_LENGTH, total.to_string()), (header::CACHE_CONTROL, "no-store".to_string())], Body::from_stream(stream)).into_response())
}

async fn speed_up(State(s): State<Shared>, headers: HeaderMap, body: Body) -> Reply {
    authenticate(&s.db.lock().unwrap(), &headers)?;
    let bytes = axum::body::to_bytes(body, MAX_SPEED_UP).await.map_err(|_| fail(StatusCode::PAYLOAD_TOO_LARGE, "too much"))?;
    Ok(Json(json!({"bytes": bytes.len()})))
}

async fn speed_report(State(s): State<Shared>, peer: Peer, headers: HeaderMap, Json(report): Json<SpeedReport>) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        let dev = authenticate(&conn, &headers)?;
        let mut report = report;
        report.at = now_ms();
        report.public_ip = report.public_ip.chars().take(45).collect();
        conn.execute("UPDATE devices SET speed = ?2, speed_asked = 0, ip = ?3 WHERE id = ?1", params![dev.id, serde_json::to_string(&report).map_err(internal)?, client_ip(&peer, &headers)]).map_err(internal)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

// --- People: accounts and sessions ---

#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Role {
    Viewer,
    Manager,
    Admin,
}

impl Role {
    fn parse(text: &str) -> Option<Role> {
        match text {
            "viewer" => Some(Role::Viewer),
            "manager" => Some(Role::Manager),
            "admin" => Some(Role::Admin),
            _ => None,
        }
    }
}

struct User {
    id: String,
    username: String,
    role: Role,
}

async fn login(State(s): State<Shared>, Json(body): Json<Value>) -> Result<Response, (StatusCode, String)> {
    if paused(&s.login_fails) {
        return Err(fail(StatusCode::TOO_MANY_REQUESTS, "too many tries; wait a minute"));
    }
    let username = body.get("username").and_then(Value::as_str).unwrap_or("").trim();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let conn = s.db.lock().unwrap();
    let row: Option<(String, String)> = conn.query_row("SELECT id, hash FROM users WHERE username = ?1", [username], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
    let user_id = match row {
        Some((id, stored)) if password_matches(password, &stored) => id,
        _ => {
            drop(conn);
            note_failure(&s.login_fails, 5);
            return Err(fail(StatusCode::UNAUTHORIZED, "wrong username or password"));
        }
    };
    *s.login_fails.lock().unwrap() = (0, None);
    let token = random_hex(32);
    let expires = now_ms() / 1000 + SESSION_SECONDS;
    conn.execute("DELETE FROM sessions WHERE expires < ?1", [now_ms() / 1000]).map_err(internal)?;
    conn.execute("INSERT INTO sessions (hash, expires, user_id) VALUES (?1, ?2, ?3)", params![sha(&token), expires, user_id]).map_err(internal)?;
    let cookie = format!("cb_session={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SESSION_SECONDS}");
    Ok(([(header::SET_COOKIE, cookie)], Json(json!({"ok": true}))).into_response())
}

fn session_token(headers: &HeaderMap) -> Option<String> {
    let cookies = headers.get(header::COOKIE)?.to_str().ok()?;
    cookies.split(';').filter_map(|c| c.trim().strip_prefix("cb_session=")).next().map(String::from)
}

/// The person logged in, refused unless their role is at least `least`.
fn require(conn: &Connection, headers: &HeaderMap, least: Role) -> Result<User, (StatusCode, String)> {
    let token = session_token(headers).ok_or_else(|| fail(StatusCode::UNAUTHORIZED, "log in first"))?;
    let row: Option<(String, String, String, i64)> = conn
        .query_row(
            "SELECT u.id, u.username, u.role, s.expires FROM sessions s JOIN users u ON u.id = s.user_id WHERE s.hash = ?1",
            [sha(&token)],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .map_err(internal)?;
    let user = match row {
        Some((id, username, role, expires)) if expires > now_ms() / 1000 => User { id, username, role: Role::parse(&role).unwrap_or(Role::Viewer) },
        _ => return Err(fail(StatusCode::UNAUTHORIZED, "log in first")),
    };
    if user.role < least {
        return Err(fail(StatusCode::FORBIDDEN, "your account can't do that"));
    }
    Ok(user)
}

async fn logout(State(s): State<Shared>, headers: HeaderMap) -> Result<Response, (StatusCode, String)> {
    if let Some(token) = session_token(&headers) {
        s.db.lock().unwrap().execute("DELETE FROM sessions WHERE hash = ?1", [sha(&token)]).map_err(internal)?;
    }
    Ok(([(header::SET_COOKIE, "cb_session=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0".to_string())], Json(json!({"ok": true}))).into_response())
}

fn role_name(role: Role) -> &'static str {
    match role {
        Role::Viewer => "viewer",
        Role::Manager => "manager",
        Role::Admin => "admin",
    }
}

async fn me(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    let user = require(&conn, &headers, Role::Viewer)?;
    Ok(Json(json!({"id": user.id, "username": user.username, "role": role_name(user.role), "org": s.org})))
}

fn check_new_password(password: &str) -> Result<(), (StatusCode, String)> {
    if password.chars().count() < MIN_PASSWORD {
        return Err(fail(StatusCode::BAD_REQUEST, "a password needs at least 8 characters"));
    }
    Ok(())
}

async fn change_own_password(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    let user = require(&conn, &headers, Role::Viewer)?;
    let current = body.get("current").and_then(Value::as_str).unwrap_or("");
    let new = body.get("new").and_then(Value::as_str).unwrap_or("");
    let stored: String = conn.query_row("SELECT hash FROM users WHERE id = ?1", [&user.id], |r| r.get(0)).map_err(internal)?;
    if !password_matches(current, &stored) {
        return Err(fail(StatusCode::FORBIDDEN, "the current password isn't right"));
    }
    check_new_password(new)?;
    conn.execute("UPDATE users SET hash = ?2 WHERE id = ?1", params![user.id, hash_password(new).map_err(internal)?]).map_err(internal)?;
    // Other places this account is logged in are logged out.
    let mine = sha(&session_token(&headers).unwrap_or_default());
    conn.execute("DELETE FROM sessions WHERE user_id = ?1 AND hash <> ?2", params![user.id, mine]).map_err(internal)?;
    Ok(Json(json!({"ok": true})))
}

async fn list_users(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Admin)?;
    let mut stmt = conn.prepare("SELECT id, username, role, created FROM users ORDER BY username COLLATE NOCASE").map_err(internal)?;
    let users: Vec<Value> = stmt
        .query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "username": r.get::<_, String>(1)?, "role": r.get::<_, String>(2)?, "created": r.get::<_, i64>(3)?})))
        .map_err(internal)?
        .filter_map(Result::ok)
        .collect();
    Ok(Json(json!({"users": users})))
}

fn valid_username(name: &str) -> bool {
    (2..=40).contains(&name.chars().count()) && name.chars().all(|c| c.is_alphanumeric() || "._-@".contains(c))
}

async fn new_user(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    let me = require(&conn, &headers, Role::Admin)?;
    let username = body.get("username").and_then(Value::as_str).unwrap_or("").trim().to_string();
    let password = body.get("password").and_then(Value::as_str).unwrap_or("");
    let role = body.get("role").and_then(Value::as_str).and_then(Role::parse).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "choose manager, viewer or administrator"))?;
    if !valid_username(&username) {
        return Err(fail(StatusCode::BAD_REQUEST, "a username is 2 to 40 letters, digits, dots, dashes or underscores"));
    }
    check_new_password(password)?;
    let taken: Option<i64> = conn.query_row("SELECT 1 FROM users WHERE username = ?1", [&username], |r| r.get(0)).optional().map_err(internal)?;
    if taken.is_some() {
        return Err(fail(StatusCode::CONFLICT, "that username is taken"));
    }
    let id = random_hex(8);
    conn.execute("INSERT INTO users (id, username, hash, role, created) VALUES (?1, ?2, ?3, ?4, ?5)", params![id, username, hash_password(password).map_err(internal)?, role_name(role), now_ms()]).map_err(internal)?;
    log_line(&conn, &format!("{} added the account {username}", me.username));
    Ok(Json(json!({"id": id})))
}

fn other_admins(conn: &Connection, except: &str) -> Result<i64, (StatusCode, String)> {
    conn.query_row("SELECT COUNT(*) FROM users WHERE role = 'admin' AND id <> ?1", [except], |r| r.get(0)).map_err(internal)
}

async fn patch_user(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    let me = require(&conn, &headers, Role::Admin)?;
    let role: Option<String> = conn.query_row("SELECT role FROM users WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(internal)?;
    let Some(old_role) = role else { return Err(fail(StatusCode::NOT_FOUND, "no such account")) };
    if let Some(new_role) = body.get("role").and_then(Value::as_str) {
        let new_role = Role::parse(new_role).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "choose manager, viewer or administrator"))?;
        if old_role == "admin" && new_role != Role::Admin && other_admins(&conn, &id)? == 0 {
            return Err(fail(StatusCode::CONFLICT, "there must always be an administrator"));
        }
        conn.execute("UPDATE users SET role = ?2 WHERE id = ?1", params![id, role_name(new_role)]).map_err(internal)?;
    }
    if let Some(password) = body.get("password").and_then(Value::as_str) {
        check_new_password(password)?;
        conn.execute("UPDATE users SET hash = ?2 WHERE id = ?1", params![id, hash_password(password).map_err(internal)?]).map_err(internal)?;
        if id != me.id {
            conn.execute("DELETE FROM sessions WHERE user_id = ?1", [&id]).map_err(internal)?;
        }
    }
    Ok(Json(json!({"ok": true})))
}

async fn delete_user(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let conn = s.db.lock().unwrap();
    let me = require(&conn, &headers, Role::Admin)?;
    if id == me.id {
        return Err(fail(StatusCode::CONFLICT, "you can't remove your own account"));
    }
    let row: Option<(String, String)> = conn.query_row("SELECT username, role FROM users WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
    let Some((username, role)) = row else { return Err(fail(StatusCode::NOT_FOUND, "no such account")) };
    if role == "admin" && other_admins(&conn, &id)? == 0 {
        return Err(fail(StatusCode::CONFLICT, "there must always be an administrator"));
    }
    conn.execute("DELETE FROM sessions WHERE user_id = ?1", [&id]).map_err(internal)?;
    conn.execute("DELETE FROM users WHERE id = ?1", [&id]).map_err(internal)?;
    log_line(&conn, &format!("{} removed the account {username}", me.username));
    Ok(Json(json!({"ok": true})))
}

// --- Devices and households, for the web page ---

fn device_json(r: &rusqlite::Row) -> rusqlite::Result<Value> {
    let name: String = r.get("name")?;
    let label: String = r.get("label")?;
    let status: Value = serde_json::from_str(&r.get::<_, String>("status")?).unwrap_or(Value::Null);
    let speed: Value = serde_json::from_str(&r.get::<_, String>("speed")?).unwrap_or(Value::Null);
    let has = |feature: &str| status.get("features").and_then(Value::as_array).is_some_and(|f| f.iter().any(|x| x == feature));
    let can_speed_test = has(FEATURE_SPEED_TEST);
    let can_update = has(FEATURE_APP_UPDATE);
    let can_move = has(FEATURE_MOVE_SERVER);
    let ip: String = r.get("ip")?;
    let ip_private = ip.parse::<IpAddr>().is_ok_and(|a| is_private(&a));
    Ok(json!({
        "id": r.get::<_, String>("id")?,
        "name": if label.is_empty() { name.clone() } else { label.clone() },
        "label": label,
        "device_name": name,
        "household": r.get::<_, Option<String>>("household_id")?,
        "model": r.get::<_, Option<String>>("model")?.unwrap_or_default(),
        "version": r.get::<_, Option<String>>("version")?.unwrap_or_default(),
        "last_seen": r.get::<_, Option<i64>>("last_seen")?.unwrap_or(0),
        "status": status,
        "ip": ip,
        "ip_private": ip_private,
        "speed": speed,
        "speed_asked": r.get::<_, i64>("speed_asked")?,
        "can_speed_test": can_speed_test,
        "can_update": can_update,
        "version_code": status.get("version_code").and_then(Value::as_i64).unwrap_or(0),
        "version_name": status.get("version_name").and_then(Value::as_str).unwrap_or(""),
        "update_asked": r.get::<_, i64>("update_asked")?,
        "update_target": r.get::<_, i64>("update_target")?,
        "update_problem": status.get("update_problem").and_then(Value::as_str).unwrap_or(""),
        "can_move": can_move,
        "move_problem": status.get("move_problem").and_then(Value::as_str).unwrap_or(""),
    }))
}

const DEVICE_COLUMNS: &str = "id, name, label, household_id, model, version, last_seen, status, ip, speed, speed_asked, update_asked, update_target";

fn households(conn: &Connection) -> Result<Vec<Value>, (StatusCode, String)> {
    let mut stmt = conn.prepare("SELECT id, name FROM households ORDER BY name COLLATE NOCASE").map_err(internal)?;
    let rows = stmt.query_map([], |r| Ok(json!({"id": r.get::<_, String>(0)?, "name": r.get::<_, String>(1)?}))).map_err(internal)?;
    Ok(rows.filter_map(Result::ok).collect())
}

async fn list_devices(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    let user = require(&conn, &headers, Role::Viewer)?;
    let mut stmt = conn.prepare(&format!("SELECT {DEVICE_COLUMNS} FROM devices ORDER BY CASE WHEN label = '' THEN name ELSE label END COLLATE NOCASE")).map_err(internal)?;
    let devices: Vec<Value> = stmt.query_map([], device_json).map_err(internal)?.filter_map(Result::ok).collect();
    Ok(Json(json!({"devices": devices, "households": households(&conn)?, "org": s.org, "role": role_name(user.role), "app": app_meta(&conn)?, "auto_update": auto_update_on(&conn)?})))
}

async fn get_device(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Viewer)?;
    let row: Option<(Value, String)> = conn
        .query_row(&format!("SELECT {DEVICE_COLUMNS}, schema_hash FROM devices WHERE id = ?1"), [&id], |r| Ok((device_json(r)?, r.get("schema_hash")?)))
        .optional()
        .map_err(internal)?;
    let (mut device, schema_hash) = row.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?;
    let entries = load_entries(&conn, &id, 0)?;
    let mut shown = BTreeMap::new();
    for (key, e) in entries {
        if let Some(v) = &e.value {
            shown.insert(key.clone(), json!({"at": e.at, "value": masked(&key, v)}));
        }
    }
    let schema: Option<Value> = conn
        .query_row("SELECT json FROM schemas WHERE hash = ?1", [&schema_hash], |r| r.get::<_, String>(0))
        .optional()
        .map_err(internal)?
        .and_then(|j| serde_json::from_str(&j).ok());
    device["config"] = json!(shown);
    device["schema"] = schema.unwrap_or(Value::Null);
    Ok(Json(device))
}

/// Renames a device on this page (its own name on the TV stays as it is) or moves it to a household.
async fn patch_device(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    let exists: Option<i64> = conn.query_row("SELECT 1 FROM devices WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(internal)?;
    if exists.is_none() {
        return Err(fail(StatusCode::NOT_FOUND, "no such device"));
    }
    if let Some(label) = body.get("label").and_then(Value::as_str) {
        let label: String = label.trim().chars().take(60).collect();
        conn.execute("UPDATE devices SET label = ?2 WHERE id = ?1", params![id, label]).map_err(internal)?;
    }
    if let Some(household) = body.get("household") {
        let household = household.as_str().filter(|h| !h.is_empty());
        if let Some(h) = household {
            let known: Option<i64> = conn.query_row("SELECT 1 FROM households WHERE id = ?1", [h], |r| r.get(0)).optional().map_err(internal)?;
            if known.is_none() {
                return Err(fail(StatusCode::BAD_REQUEST, "no such household"));
            }
        }
        conn.execute("UPDATE devices SET household_id = ?2 WHERE id = ?1", params![id, household]).map_err(internal)?;
    }
    Ok(Json(json!({"ok": true})))
}

fn household_name(body: &Value) -> Result<String, (StatusCode, String)> {
    let name: String = body.get("name").and_then(Value::as_str).unwrap_or("").trim().chars().take(60).collect();
    if name.is_empty() {
        return Err(fail(StatusCode::BAD_REQUEST, "give the household a name"));
    }
    Ok(name)
}

async fn new_household(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    let id = random_hex(6);
    conn.execute("INSERT INTO households (id, name) VALUES (?1, ?2)", params![id, household_name(&body)?]).map_err(internal)?;
    Ok(Json(json!({"id": id})))
}

async fn rename_household(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    let n = conn.execute("UPDATE households SET name = ?2 WHERE id = ?1", params![id, household_name(&body)?]).map_err(internal)?;
    if n == 0 {
        return Err(fail(StatusCode::NOT_FOUND, "no such household"));
    }
    Ok(Json(json!({"ok": true})))
}

/// Removes a household; its devices stay, ungrouped.
async fn delete_household(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    conn.execute("UPDATE devices SET household_id = NULL WHERE household_id = ?1", [&id]).map_err(internal)?;
    conn.execute("DELETE FROM households WHERE id = ?1", [&id]).map_err(internal)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(serde::Deserialize)]
struct PatchBody {
    changes: BTreeMap<String, Option<Value>>,
}

fn apply_admin_change(conn: &Connection, device: &str, key: &str, value: Option<Value>, rev: u64) -> Result<bool, (StatusCode, String)> {
    if !valid_key(key) {
        return Err(fail(StatusCode::BAD_REQUEST, "unknown setting"));
    }
    let mut value = value;
    // The page never sees a secret, so what it sends back for one is "set" or empty: keep the stored value then.
    if let Some(v) = value.as_mut() {
        let old: Option<Value> = conn
            .query_row("SELECT value FROM entries WHERE device_id = ?1 AND key = ?2", params![device, key], |r| r.get::<_, Option<String>>(0))
            .optional()
            .map_err(internal)?
            .flatten()
            .and_then(|t| serde_json::from_str(&t).ok());
        if is_secret_key(key) && v.as_str() == Some("set") {
            match old {
                Some(o) => *v = o,
                None => return Ok(false),
            }
        } else if key.starts_with("pl:") {
            for path in ["/password".to_string(), format!("/options/{STALKER_PASSWORD}")] {
                if let Some(secret) = v.pointer_mut(&path).filter(|s| s.as_str() == Some("set")) {
                    *secret = old.as_ref().and_then(|o| o.pointer(&path)).cloned().unwrap_or(Value::String(String::new()));
                }
            }
        }
    }
    let at = now_ms();
    // A change made on the page is later than anything already stored, even with a skewed clock.
    let at = conn
        .query_row("SELECT at FROM entries WHERE device_id = ?1 AND key = ?2", params![device, key], |r| r.get::<_, i64>(0))
        .optional()
        .map_err(internal)?
        .map_or(at, |old| at.max(old + 1));
    put_entry(conn, device, key, &Entry { at, value }, rev)
}

async fn patch_config(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<PatchBody>) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        let revision: i64 = conn.query_row("SELECT revision FROM devices WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(internal)?.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?;
        let next = revision as u64 + 1;
        let mut changed = false;
        for (key, value) in body.changes {
            changed |= apply_admin_change(&conn, &id, &key, value, next)?;
        }
        if changed {
            bump(&conn, &id)?;
        }
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

#[derive(serde::Deserialize)]
struct CopyBody {
    to: Vec<String>,
    /// Key prefixes to copy, such as "s:", "pl:".
    parts: Vec<String>,
}

async fn copy_config(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<CopyBody>) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        let source = load_entries(&conn, &id, 0)?;
        for target in body.to.iter().filter(|t| **t != id) {
            let exists: Option<i64> = conn.query_row("SELECT 1 FROM devices WHERE id = ?1", [target], |r| r.get(0)).optional().map_err(internal)?;
            if exists.is_none() {
                continue;
            }
            let revision: i64 = conn.query_row("SELECT revision FROM devices WHERE id = ?1", [target], |r| r.get(0)).map_err(internal)?;
            let next = revision as u64 + 1;
            let mut changed = false;
            for (key, entry) in &source {
                // A key the source hasn't set never wipes one the target has (a TV signed in to scrob with a code
                // has no API key).
                let unset_secret = key.starts_with("x:") && entry.value.as_ref().and_then(|v| v.as_str()).map_or(true, str::is_empty);
                if body.parts.iter().any(|p| key.starts_with(p.as_str())) && !unset_secret {
                    changed |= apply_admin_change(&conn, target, key, entry.value.clone(), next)?;
                }
            }
            if changed {
                bump(&conn, target)?;
            }
        }
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

fn queue_action(conn: &Connection, id: &str, action: Action) -> Result<(), (StatusCode, String)> {
    let text: String = conn.query_row("SELECT actions FROM devices WHERE id = ?1", [id], |r| r.get(0)).optional().map_err(internal)?.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?;
    let mut list: Vec<Action> = serde_json::from_str(&text).unwrap_or_default();
    list.push(action);
    conn.execute("UPDATE devices SET actions = ?2 WHERE id = ?1", params![id, serde_json::to_string(&list).map_err(internal)?]).map_err(internal)?;
    bump(conn, id)?;
    Ok(())
}

async fn device_action(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(action): Json<Action>) -> Reply {
    if matches!(action, Action::SpeedTest { .. } | Action::UpdateApp { .. } | Action::MoveServer { .. }) {
        return Err(fail(StatusCode::BAD_REQUEST, "use the speed test, update or move button"));
    }
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        queue_action(&conn, &id, action)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

/// Asks a TV to measure its connection. Only TVs whose app says it can are asked, since an older app can't
/// read a sync reply with an action it doesn't know.
async fn ask_speed_test(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let target = body.get("target").and_then(Value::as_str).unwrap_or("both");
    if !["internet", "server", "both"].contains(&target) {
        return Err(fail(StatusCode::BAD_REQUEST, "choose internet, server or both"));
    }
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        let status: Option<String> = conn.query_row("SELECT status FROM devices WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(internal)?;
        let status: Status = serde_json::from_str(&status.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?).unwrap_or_default();
        if !status.features.iter().any(|f| f == FEATURE_SPEED_TEST) {
            return Err(fail(StatusCode::CONFLICT, "this TV's app is too old for speed tests; install the latest version on it"));
        }
        queue_action(&conn, &id, Action::SpeedTest { target: target.to_string() })?;
        conn.execute("UPDATE devices SET speed_asked = ?2 WHERE id = ?1", params![id, now_ms()]).map_err(internal)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

/// The address a TV is told to move to: http or https, a host, and nothing that can't be part of an address.
/// Whether plain http is allowed is the TV's to decide, since only it knows whether the host is on its network.
fn move_address(text: &str) -> Option<String> {
    let url = text.trim().trim_end_matches('/');
    let lower = url.to_ascii_lowercase();
    let rest = lower.strip_prefix("https://").or_else(|| lower.strip_prefix("http://"))?;
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    let ok = !host.is_empty() && !host.starts_with(':') && !host.contains('@') && url.len() <= 300 && !url.chars().any(|c| c.is_whitespace() || c.is_control());
    ok.then(|| url.to_string())
}

/// Tells a TV the management server's new address, for a server that is moving. Administrators only, since a TV
/// sent to a server that doesn't know it would stop syncing (it checks first, and stays put if not).
async fn ask_move(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>, Json(body): Json<Value>) -> Reply {
    let url = body.get("url").and_then(Value::as_str).and_then(move_address).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "type the new address, starting with https:// or http://"))?;
    {
        let conn = s.db.lock().unwrap();
        let me = require(&conn, &headers, Role::Admin)?;
        let row: Option<(String, String)> = conn.query_row("SELECT name, status FROM devices WHERE id = ?1", [&id], |r| Ok((r.get(0)?, r.get(1)?))).optional().map_err(internal)?;
        let (name, status) = row.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?;
        let status: Status = serde_json::from_str(&status).unwrap_or_default();
        if !status.features.iter().any(|f| f == FEATURE_MOVE_SERVER) {
            return Err(fail(StatusCode::CONFLICT, "this TV's app is too old to be moved; install the latest version on it"));
        }
        queue_action(&conn, &id, Action::MoveServer { url: url.clone() })?;
        log_line(&conn, &format!("{} asked {name} to move to {url}", me.username));
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true, "url": url})))
}

// --- Automatic updates ---

/// How long automatic updates wait before sending a TV the app again when it didn't install it.
const AUTO_RETRY_MS: i64 = 12 * 3600 * 1000;

fn auto_update_on(conn: &Connection) -> Result<bool, (StatusCode, String)> {
    let v: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'auto_update'", [], |r| r.get(0)).optional().map_err(internal)?;
    Ok(v.as_deref() == Some("1"))
}

/// With automatic updates on, a TV older than the app this server holds is sent it, to install once idle. Only TVs
/// whose app can wait for that, at most every 12 hours, and not when it's already being sent one.
fn auto_update_for(conn: &Connection, id: &str, status: &Status, queued: &[Action], now: i64) -> Result<Option<Action>, (StatusCode, String)> {
    let can = |f: &str| status.features.iter().any(|x| x == f);
    if !auto_update_on(conn)? || !can(FEATURE_APP_UPDATE) || !can(FEATURE_AUTO_UPDATE) || queued.iter().any(|a| matches!(a, Action::UpdateApp { .. })) {
        return Ok(None);
    }
    let app = app_meta(conn)?;
    let Some(target) = app.get("version_code").and_then(Value::as_i64) else { return Ok(None) };
    if status.version_code <= 0 || status.version_code >= target {
        return Ok(None);
    }
    let (tried, asked, asked_for): (i64, i64, i64) =
        conn.query_row("SELECT auto_tried, update_asked, update_target FROM devices WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map_err(internal)?;
    if now - tried < AUTO_RETRY_MS || (asked_for == target && now - asked < AUTO_RETRY_MS) {
        return Ok(None);
    }
    conn.execute("UPDATE devices SET auto_tried = ?2, update_asked = ?2, update_target = ?3 WHERE id = ?1", params![id, now, target]).map_err(internal)?;
    Ok(Some(Action::UpdateApp {
        version_code: target,
        version_name: app.get("version_name").and_then(Value::as_str).unwrap_or("").to_string(),
        size: app.get("size").and_then(Value::as_u64).unwrap_or(0),
        sha256: app.get("sha256").and_then(Value::as_str).unwrap_or("").to_string(),
        when_idle: true,
    }))
}

/// Turns automatic updates on or off. Administrators only.
async fn set_auto_update(State(s): State<Shared>, headers: HeaderMap, Json(body): Json<Value>) -> Reply {
    let on = body.get("on").and_then(Value::as_bool).ok_or_else(|| fail(StatusCode::BAD_REQUEST, "say on or off"))?;
    {
        let conn = s.db.lock().unwrap();
        let me = require(&conn, &headers, Role::Admin)?;
        conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('auto_update', ?1)", [if on { "1" } else { "0" }]).map_err(internal)?;
        log_line(&conn, &format!("{} turned automatic updates {}", me.username, if on { "on" } else { "off" }));
    }
    Ok(Json(json!({"ok": true, "on": on})))
}

// --- App updates: the administrator uploads the app, and TVs are asked to install it ---

/// What the server knows about the uploaded app, or null when there is none.
fn app_meta(conn: &Connection) -> Result<Value, (StatusCode, String)> {
    let text: Option<String> = conn.query_row("SELECT v FROM meta WHERE k = 'app'", [], |r| r.get(0)).optional().map_err(internal)?;
    Ok(text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null))
}

async fn app_info(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Viewer)?;
    Ok(Json(json!({"app": app_meta(&conn)?})))
}

/// Takes a new app from the administrator. Only Tivicraft itself is accepted; Android later refuses it on a TV
/// unless it's signed with the same key as the app already there.
async fn upload_app(State(s): State<Shared>, headers: HeaderMap, body: Body) -> Reply {
    let user = require(&s.db.lock().unwrap(), &headers, Role::Admin)?;
    let bytes = axum::body::to_bytes(body, MAX_APK).await.map_err(|_| fail(StatusCode::PAYLOAD_TOO_LARGE, "that file is too big for an app"))?;
    let info = check_apk(&bytes)?;
    let meta = keep_app(&s, &bytes, &info, &user.username, None).await?;
    Ok(Json(json!({"app": meta})))
}

/// Reads an APK and makes sure it's Tivicraft.
fn check_apk(bytes: &[u8]) -> Result<apk::ApkInfo, (StatusCode, String)> {
    let info = apk::read(bytes).map_err(|e| fail(StatusCode::BAD_REQUEST, &format!("that isn't a Tivicraft app: {e}")))?;
    if info.package != APP_PACKAGE {
        return Err(fail(StatusCode::BAD_REQUEST, &format!("that's a different app ({}), not Tivicraft", info.package)));
    }
    Ok(info)
}

/// Makes a checked APK the server's app update, beside the database. `release` names the GitHub release it came
/// from, if it did.
async fn keep_app(s: &AppState, bytes: &[u8], info: &apk::ApkInfo, by: &str, release: Option<&str>) -> Result<Value, (StatusCode, String)> {
    let sha256: String = Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect();
    let partial = s.files.join(format!("{APK_FILE}.part"));
    tokio::fs::write(&partial, bytes).await.map_err(internal)?;
    tokio::fs::rename(&partial, s.files.join(APK_FILE)).await.map_err(internal)?;
    let mut meta = json!({"version_code": info.version_code, "version_name": info.version_name, "size": bytes.len(), "sha256": sha256, "uploaded": now_ms(), "uploaded_by": by});
    if let Some(tag) = release {
        meta["release"] = json!(tag);
    }
    let conn = s.db.lock().unwrap();
    conn.execute("INSERT INTO meta (k, v) VALUES ('app', ?1) ON CONFLICT(k) DO UPDATE SET v = ?1", [meta.to_string()]).map_err(internal)?;
    match release {
        Some(tag) => log_line(&conn, &format!("{by} took the app from GitHub release {tag}, version {}", info.version_name)),
        None => log_line(&conn, &format!("{by} uploaded the app, version {}", info.version_name)),
    }
    Ok(meta)
}

// --- The app's releases on GitHub: looked at every few hours, downloaded only when the administrator asks ---

fn release_reply(s: &AppState) -> Value {
    json!({"repo": s.release_repo, "last": s.release.lock().unwrap().clone()})
}

/// Looks up the latest release and remembers what was found (or why nothing was).
async fn look_for_release(s: &AppState) -> Result<release::Release, String> {
    let repo = s.release_repo.clone();
    if repo.is_empty() {
        return Err("no release repository is set (CHANNELBOARD_RELEASE_REPO)".into());
    }
    let found = tokio::task::spawn_blocking(move || release::fetch_latest(&repo)).await.unwrap_or_else(|e| Err(e.to_string()));
    let mut last = s.release.lock().unwrap();
    *last = match &found {
        Ok(r) => json!({"checked": now_ms(), "release": r.to_json(), "error": null}),
        // A failed look keeps the release found before, so the page still shows it.
        Err(e) => json!({"checked": now_ms(), "release": last.get("release").cloned().unwrap_or(Value::Null), "error": e}),
    };
    found
}

/// Looks for a new release now and then every few hours, while the server runs. Only the release's details are
/// read; the app itself is downloaded only when the administrator asks.
pub fn spawn_release_checks(state: Shared) {
    if state.release_repo.is_empty() {
        return;
    }
    tokio::spawn(async move {
        loop {
            if let Err(e) = look_for_release(&state).await {
                eprintln!("channelboard-server: looking for a new app release: {e}");
            }
            tokio::time::sleep(release::CHECK_EVERY).await;
        }
    });
}

async fn release_info(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    require(&s.db.lock().unwrap(), &headers, Role::Admin)?;
    Ok(Json(release_reply(&s)))
}

async fn check_release(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    require(&s.db.lock().unwrap(), &headers, Role::Admin)?;
    let _ = look_for_release(&s).await;
    Ok(Json(release_reply(&s)))
}

/// Downloads the latest release and makes it the app update, through the same checks as an upload. An older
/// version than the server's is only taken with `{"confirm": true}`; without it the reply says `"older": true`.
async fn install_release(State(s): State<Shared>, headers: HeaderMap, body: Option<Json<Value>>) -> Reply {
    let user = require(&s.db.lock().unwrap(), &headers, Role::Admin)?;
    let confirm = body.and_then(|Json(b)| b.get("confirm").and_then(Value::as_bool)).unwrap_or(false);
    use std::sync::atomic::Ordering;
    if s.fetching.swap(true, Ordering::SeqCst) {
        return Err(fail(StatusCode::CONFLICT, "the release is already downloading"));
    }
    struct Done<'a>(&'a std::sync::atomic::AtomicBool);
    impl Drop for Done<'_> {
        fn drop(&mut self) {
            self.0.store(false, Ordering::SeqCst);
        }
    }
    let _done = Done(&s.fetching);
    let found = look_for_release(&s).await.map_err(|e| fail(StatusCode::BAD_GATEWAY, &e))?;
    let r = found.clone();
    let bytes = tokio::task::spawn_blocking(move || release::download(&r, MAX_APK)).await.map_err(internal)?.map_err(|e| fail(StatusCode::BAD_GATEWAY, &e))?;
    if let Some(want) = &found.sha256 {
        let got: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
        if &got != want {
            return Err(fail(StatusCode::BAD_GATEWAY, "the download doesn't match the release's checksum"));
        }
    }
    take_release(&s, &bytes, &found.tag, &user.username, confirm).await
}

/// The part of taking a release that doesn't need GitHub, so tests can run it.
async fn take_release(s: &AppState, bytes: &[u8], tag: &str, by: &str, confirm: bool) -> Reply {
    let info = check_apk(bytes)?;
    let held = app_meta(&s.db.lock().unwrap())?;
    let held_code = held.get("version_code").and_then(Value::as_i64);
    let held_name = held.get("version_name").and_then(Value::as_str).unwrap_or("").to_string();
    match release::decide(held_code, info.version_code, confirm) {
        release::Decision::Same => Ok(Json(json!({"same": true, "app": held}))),
        release::Decision::Older => Ok(Json(json!({"older": true, "release_version": info.version_name, "release_code": info.version_code, "held_version": held_name, "held_code": held_code}))),
        release::Decision::Take => {
            let meta = keep_app(s, bytes, &info, by, Some(tag)).await?;
            Ok(Json(json!({"app": meta})))
        }
    }
}

async fn withdraw_app(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Admin)?;
        conn.execute("DELETE FROM meta WHERE k = 'app'", []).map_err(internal)?;
        conn.execute("UPDATE devices SET update_asked = 0, update_target = 0", []).map_err(internal)?;
    }
    let _ = tokio::fs::remove_file(s.files.join(APK_FILE)).await;
    Ok(Json(json!({"ok": true})))
}

async fn download_app(State(s): State<Shared>, headers: HeaderMap) -> Result<Response, (StatusCode, String)> {
    authenticate(&s.db.lock().unwrap(), &headers)?;
    let bytes = tokio::fs::read(s.files.join(APK_FILE)).await.map_err(|_| fail(StatusCode::NOT_FOUND, "no app uploaded"))?;
    Ok(([(header::CONTENT_TYPE, "application/vnd.android.package-archive".to_string()), (header::CACHE_CONTROL, "no-store".to_string())], bytes).into_response())
}

/// What app this server holds, for a TV checking for updates itself (Settings > About). 404 when there is none.
async fn app_for_device(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    authenticate(&conn, &headers)?;
    let app = app_meta(&conn)?;
    if app.get("version_code").and_then(Value::as_i64).is_none() {
        return Err(fail(StatusCode::NOT_FOUND, "no app uploaded"));
    }
    Ok(Json(json!(AppInfo {
        version_code: app.get("version_code").and_then(Value::as_i64).unwrap_or(0),
        version_name: app.get("version_name").and_then(Value::as_str).unwrap_or("").to_string(),
        size: app.get("size").and_then(Value::as_u64).unwrap_or(0),
        sha256: app.get("sha256").and_then(Value::as_str).unwrap_or("").to_string(),
    })))
}

/// Asks a TV to update itself to the uploaded app. Only TVs whose app can, and that run an older version.
async fn ask_update(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        let app = app_meta(&conn)?;
        let target = app.get("version_code").and_then(Value::as_i64).ok_or_else(|| fail(StatusCode::CONFLICT, "upload the app first"))?;
        let status: Option<String> = conn.query_row("SELECT status FROM devices WHERE id = ?1", [&id], |r| r.get(0)).optional().map_err(internal)?;
        let status: Status = serde_json::from_str(&status.ok_or_else(|| fail(StatusCode::NOT_FOUND, "no such device"))?).unwrap_or_default();
        if !status.features.iter().any(|f| f == FEATURE_APP_UPDATE) {
            return Err(fail(StatusCode::CONFLICT, "this TV's app can't update itself yet; install the latest version on it once by hand"));
        }
        if status.version_code >= target {
            return Err(fail(StatusCode::CONFLICT, "this TV already has this version or a newer one"));
        }
        let action = Action::UpdateApp {
            version_code: target,
            version_name: app.get("version_name").and_then(Value::as_str).unwrap_or("").to_string(),
            size: app.get("size").and_then(Value::as_u64).unwrap_or(0),
            sha256: app.get("sha256").and_then(Value::as_str).unwrap_or("").to_string(),
            when_idle: false,
        };
        queue_action(&conn, &id, action)?;
        conn.execute("UPDATE devices SET update_asked = ?2, update_target = ?3 WHERE id = ?1", params![id, now_ms(), target]).map_err(internal)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

async fn delete_device(State(s): State<Shared>, headers: HeaderMap, Path(id): Path<String>) -> Reply {
    {
        let conn = s.db.lock().unwrap();
        require(&conn, &headers, Role::Manager)?;
        remove_device(&conn, &id)?;
    }
    s.changed.send_modify(|n| *n += 1);
    Ok(Json(json!({"ok": true})))
}

async fn get_join_code(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    let code: String = conn.query_row("SELECT v FROM meta WHERE k = 'join_code'", [], |r| r.get(0)).map_err(internal)?;
    Ok(Json(json!({"code": code})))
}

async fn new_code(State(s): State<Shared>, headers: HeaderMap) -> Reply {
    let conn = s.db.lock().unwrap();
    require(&conn, &headers, Role::Manager)?;
    let code = new_join_code();
    conn.execute("UPDATE meta SET v = ?1 WHERE k = 'join_code'", [&code]).map_err(internal)?;
    Ok(Json(json!({"code": code})))
}


#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    struct Client {
        app: Router,
    }

    impl Client {
        async fn call(&self, method: &str, uri: &str, auth: Option<(&str, &str)>, body: Value) -> (StatusCode, Value, HeaderMap) {
            let mut req = Request::builder().method(method).uri(uri).header("content-type", "application/json");
            if let Some((k, v)) = auth {
                req = req.header(k, v);
            }
            let resp = self.app.clone().oneshot(req.body(Body::from(body.to_string())).unwrap()).await.unwrap();
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null), headers)
        }
    }

    fn setup() -> (Client, Shared) {
        let state = Arc::new(build_state(":memory:", "admin", Some("password1"), "Test").unwrap());
        (Client { app: router(state.clone()) }, state)
    }

    async fn admin_cookie(c: &Client) -> String {
        cookie_for(c, "admin", "password1").await
    }

    async fn cookie_for(c: &Client, user: &str, password: &str) -> String {
        let (st, _, h) = c.call("POST", "/api/v1/login", None, json!({"username": user, "password": password})).await;
        assert_eq!(st, StatusCode::OK);
        h.get(header::SET_COOKIE).unwrap().to_str().unwrap().split(';').next().unwrap().to_string()
    }

    fn code(state: &Shared) -> String {
        state.db.lock().unwrap().query_row("SELECT v FROM meta WHERE k = 'join_code'", [], |r| r.get(0)).unwrap()
    }

    async fn join(c: &Client, state: &Shared) -> (String, String) {
        let (st, v, _) = c.call("POST", "/api/v1/enroll", None, json!({"code": code(state), "device_name": "Den", "model": "Shield", "app_version": "0.1.0"})).await;
        assert_eq!(st, StatusCode::OK);
        (v["device_id"].as_str().unwrap().into(), format!("Bearer {}", v["token"].as_str().unwrap()))
    }

    #[test]
    fn it_refuses_to_start_without_a_password() {
        assert!(build_state(":memory:", "admin", None, "x").is_err());
    }

    #[tokio::test]
    async fn wrong_password_and_wrong_token_are_refused() {
        let (c, state) = setup();
        let (st, _, _) = c.call("POST", "/api/v1/login", None, json!({"username": "admin", "password": "nope"})).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let (st, _, _) = c.call("GET", "/api/v1/admin/devices", None, Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let (st, _, _) = c.call("POST", "/api/v1/sync", Some(("authorization", "Bearer nope")), json!({})).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let _ = state;
    }

    #[tokio::test]
    async fn join_code_locks_out_after_ten_wrong_tries() {
        let (c, state) = setup();
        for _ in 0..10 {
            let (st, _, _) = c.call("POST", "/api/v1/enroll", None, json!({"code": "WRONG"})).await;
            assert_eq!(st, StatusCode::FORBIDDEN);
        }
        let (st, _, _) = c.call("POST", "/api/v1/enroll", None, json!({"code": code(&state)})).await;
        assert_eq!(st, StatusCode::TOO_MANY_REQUESTS);
    }

    #[tokio::test]
    async fn changes_flow_both_ways_and_the_latest_wins() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;

        // The device reports a setting.
        let (st, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({
            "revision": 0, "schema_hash": "h1",
            "changes": {"s:panels_timeout": {"at": 1000, "value": "5"}, "x:debrid_key": {"at": 1000, "value": "SECRETKEY"}},
            "status": {"name": "Den", "app_version": "0.1.0", "playlist_count": 2}
        })).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(reply["need_schema"], json!(true));
        let rev1 = reply["revision"].as_u64().unwrap();
        assert!(rev1 >= 1);

        // The page sees it, with the secret hidden everywhere.
        let (_, detail, _) = c.call("GET", &format!("/api/v1/admin/devices/{id}"), Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(detail["config"]["s:panels_timeout"]["value"], json!("5"));
        assert_eq!(detail["config"]["x:debrid_key"]["value"], json!("set"));
        assert!(!detail.to_string().contains("SECRETKEY"));
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert!(!list.to_string().contains("SECRETKEY"));

        // The page changes it; the device gets it on its next sync.
        let (st, _, _) = c.call("PATCH", &format!("/api/v1/admin/devices/{id}/config"), Some(("cookie", &cookie)), json!({"changes": {"s:panels_timeout": "9"}})).await;
        assert_eq!(st, StatusCode::OK);
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"revision": rev1, "changes": {}})).await;
        assert_eq!(reply["changes"]["s:panels_timeout"]["value"], json!("9"));
        assert!(reply["revision"].as_u64().unwrap() > rev1);

        // An older change from the device doesn't undo the page's.
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"revision": 0, "changes": {"s:panels_timeout": {"at": 1500, "value": "3"}}})).await;
        assert_eq!(reply["changes"]["s:panels_timeout"]["value"], json!("9"));

        // Sending "set" back for a secret keeps the stored secret.
        c.call("PATCH", &format!("/api/v1/admin/devices/{id}/config"), Some(("cookie", &cookie)), json!({"changes": {"x:debrid_key": "set", "s:theme": "Dark"}})).await;
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"revision": 0, "changes": {}})).await;
        assert_eq!(reply["changes"]["x:debrid_key"]["value"], json!("SECRETKEY"));
        assert_eq!(reply["changes"]["s:theme"]["value"], json!("Dark"));
    }

    #[tokio::test]
    async fn a_playlist_of_any_type_reaches_the_tv_and_keeps_its_passwords_hidden() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        let patch = format!("/api/v1/admin/devices/{id}/config");
        let sent = json!({
            "pl:a": {"name": "A", "kind": "xtream", "url": "http://a.example", "username": "u", "password": "HIDDEN1"},
            "pl:b": {"name": "B", "kind": "stalker", "portal": "http://b.example/c", "mac": "00:1A:79:00:00:01", "password": "", "options": {"stalker_user": "u", "stalker_pass": "HIDDEN2"}},
            "pl:c": {"name": "C", "kind": "dispatcharr", "url": "http://c.example:9191", "username": "", "password": "HIDDEN3", "options": {"profile": "Den"}}
        });
        let (st, _, _) = c.call("PATCH", &patch, Some(("cookie", &cookie)), json!({"changes": sent})).await;
        assert_eq!(st, StatusCode::OK);
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"revision": 0, "changes": {}})).await;
        for key in ["pl:a", "pl:b", "pl:c"] {
            assert_eq!(reply["changes"][key]["value"], sent[key]);
        }
        let (_, detail, _) = c.call("GET", &format!("/api/v1/admin/devices/{id}"), Some(("cookie", &cookie)), Value::Null).await;
        assert!(!detail.to_string().contains("HIDDEN"));

        // Saving what the page was shown, with a new name, keeps every stored password.
        let mut changes = serde_json::Map::new();
        for key in ["pl:a", "pl:b", "pl:c"] {
            let mut v = detail["config"][key]["value"].clone();
            v["name"] = json!("New");
            changes.insert(key.into(), v);
        }
        c.call("PATCH", &patch, Some(("cookie", &cookie)), json!({"changes": changes})).await;
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"revision": 0, "changes": {}})).await;
        for key in ["pl:a", "pl:b", "pl:c"] {
            let mut want = sent[key].clone();
            want["name"] = json!("New");
            assert_eq!(reply["changes"][key]["value"], want);
        }
    }

    #[tokio::test]
    async fn actions_are_delivered_once_and_leaving_removes_the_device() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/action"), Some(("cookie", &cookie)), json!({"do": "message", "text": "hi"})).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/action"), Some(("cookie", &cookie)), json!({"do": "run_shell"})).await;
        assert!(st.is_client_error());
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({})).await;
        assert_eq!(reply["actions"][0]["text"], json!("hi"));
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({})).await;
        assert_eq!(reply["actions"], json!([]));
        let (st, _, _) = c.call("POST", "/api/v1/leave", Some(("authorization", &auth)), json!({})).await;
        assert_eq!(st, StatusCode::OK);
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(list["devices"], json!([]));
        let (st, _, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({})).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn wait_answers_at_once_when_something_is_newer() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        c.call("PATCH", &format!("/api/v1/admin/devices/{id}/config"), Some(("cookie", &cookie)), json!({"changes": {"s:a": "1"}})).await;
        let (st, v, _) = c.call("GET", "/api/v1/wait?revision=0", Some(("authorization", &auth)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        assert!(v["revision"].as_u64().unwrap() >= 1);
    }

    #[tokio::test]
    async fn copying_to_another_device_works() {
        let (c, state) = setup();
        let (a, _) = join(&c, &state).await;
        let (b, auth_b) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        c.call("PATCH", &format!("/api/v1/admin/devices/{a}/config"), Some(("cookie", &cookie)), json!({"changes": {"s:theme": "Dark", "ad:https://x/manifest.json": {"enabled": true}}})).await;
        c.call("POST", &format!("/api/v1/admin/devices/{a}/copy"), Some(("cookie", &cookie)), json!({"to": [b], "parts": ["s:"]})).await;
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth_b)), json!({})).await;
        assert_eq!(reply["changes"]["s:theme"]["value"], json!("Dark"));
        assert!(reply["changes"].get("ad:https://x/manifest.json").is_none());
    }

    #[tokio::test]
    async fn watch_sync_copies_on_its_own_and_an_unset_key_wipes_nothing() {
        let (c, state) = setup();
        let (a, _) = join(&c, &state).await;
        let (b, auth_b) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        c.call("PATCH", &format!("/api/v1/admin/devices/{b}/config"), Some(("cookie", &cookie)), json!({"changes": {"x:scrob_key": "B-KEY"}})).await;
        c.call("PATCH", &format!("/api/v1/admin/devices/{a}/config"), Some(("cookie", &cookie)), json!({"changes": {"s:scrob_url": "http://server:7330", "s:scrob_recs": "1", "x:scrob_key": "", "s:theme": "Dark"}})).await;
        c.call("POST", &format!("/api/v1/admin/devices/{a}/copy"), Some(("cookie", &cookie)), json!({"to": [b], "parts": ["s:scrob_", "x:scrob_"]})).await;
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth_b)), json!({})).await;
        assert_eq!(reply["changes"]["s:scrob_url"]["value"], json!("http://server:7330"));
        assert_eq!(reply["changes"]["x:scrob_key"]["value"], json!("B-KEY"));
        assert!(reply["changes"].get("s:theme").is_none());
    }

    #[tokio::test]
    async fn accounts_have_roles_and_only_the_administrator_manages_them() {
        let (c, state) = setup();
        let (id, _) = join(&c, &state).await;
        let admin = admin_cookie(&c).await;
        let (st, _, _) = c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "helper", "password": "short", "role": "manager"})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        let (st, v, _) = c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "helper", "password": "helper-pass", "role": "manager"})).await;
        assert_eq!(st, StatusCode::OK);
        let helper_id = v["id"].as_str().unwrap().to_string();
        let (st, _, _) = c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "Helper", "password": "helper-pass", "role": "viewer"})).await;
        assert_eq!(st, StatusCode::CONFLICT);
        c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "looker", "password": "looker-pass", "role": "viewer"})).await;

        let helper = cookie_for(&c, "helper", "helper-pass").await;
        let looker = cookie_for(&c, "looker", "looker-pass").await;
        // A manager changes settings but not accounts.
        let (st, _, _) = c.call("PATCH", &format!("/api/v1/admin/devices/{id}/config"), Some(("cookie", &helper)), json!({"changes": {"s:theme": "Dark"}})).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _, _) = c.call("GET", "/api/v1/admin/users", Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        // A viewer only looks.
        let (st, _, _) = c.call("GET", &format!("/api/v1/admin/devices/{id}"), Some(("cookie", &looker)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _, _) = c.call("PATCH", &format!("/api/v1/admin/devices/{id}/config"), Some(("cookie", &looker)), json!({"changes": {"s:theme": "Blue"}})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (st, _, _) = c.call("GET", "/api/v1/admin/join-code", Some(("cookie", &looker)), Value::Null).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (_, me, _) = c.call("GET", "/api/v1/me", Some(("cookie", &looker)), Value::Null).await;
        assert_eq!(me["role"], json!("viewer"));

        // The last administrator can't be demoted or removed; removing an account logs it out.
        let (_, me, _) = c.call("GET", "/api/v1/me", Some(("cookie", &admin)), Value::Null).await;
        let admin_id = me["id"].as_str().unwrap();
        let (st, _, _) = c.call("PATCH", &format!("/api/v1/admin/users/{admin_id}"), Some(("cookie", &admin)), json!({"role": "viewer"})).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _, _) = c.call("DELETE", &format!("/api/v1/admin/users/{admin_id}"), Some(("cookie", &admin)), Value::Null).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _, _) = c.call("DELETE", &format!("/api/v1/admin/users/{helper_id}"), Some(("cookie", &admin)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        let (st, _, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn changing_your_own_password_needs_the_current_one() {
        let (c, _state) = setup();
        let admin = admin_cookie(&c).await;
        let (st, _, _) = c.call("POST", "/api/v1/password", Some(("cookie", &admin)), json!({"current": "wrong", "new": "another-pass"})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (st, _, _) = c.call("POST", "/api/v1/password", Some(("cookie", &admin)), json!({"current": "password1", "new": "another-pass"})).await;
        assert_eq!(st, StatusCode::OK);
        cookie_for(&c, "admin", "another-pass").await;
    }

    #[test]
    fn an_old_database_keeps_its_password_for_the_administrator() {
        let path = std::env::temp_dir().join(format!("cb-test-{}.db", random_hex(4)));
        let p = path.to_str().unwrap();
        {
            let conn = Connection::open(p).unwrap();
            conn.execute_batch("CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT NOT NULL); CREATE TABLE sessions (hash TEXT PRIMARY KEY, expires INTEGER);").unwrap();
            conn.execute("INSERT INTO meta (k, v) VALUES ('admin_hash', ?1)", [hash_password("old-password").unwrap()]).unwrap();
            conn.execute("INSERT INTO sessions (hash, expires) VALUES ('x', 99999999999)", []).unwrap();
        }
        let state = build_state(p, "admin", None, "x").unwrap();
        let conn = state.db.lock().unwrap();
        let hash: String = conn.query_row("SELECT hash FROM users WHERE username = 'admin' AND role = 'admin'", [], |r| r.get(0)).unwrap();
        assert!(password_matches("old-password", &hash));
        let sessions: i64 = conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0)).unwrap();
        assert_eq!(sessions, 0);
        drop(conn);
        let _ = std::fs::remove_file(&path);
    }

    #[tokio::test]
    async fn devices_get_names_and_households() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        let (_, h, _) = c.call("POST", "/api/v1/admin/households", Some(("cookie", &cookie)), json!({"name": "Grandma's"})).await;
        let hid = h["id"].as_str().unwrap().to_string();
        let (st, _, _) = c.call("PATCH", &format!("/api/v1/admin/devices/{id}"), Some(("cookie", &cookie)), json!({"label": "Living room", "household": hid})).await;
        assert_eq!(st, StatusCode::OK);
        // The TV's own name, sent at every sync, doesn't undo the name given here.
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "SHIELD"}})).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(list["devices"][0]["name"], json!("Living room"));
        assert_eq!(list["devices"][0]["device_name"], json!("SHIELD"));
        assert_eq!(list["devices"][0]["household"], json!(hid));
        assert_eq!(list["households"][0]["name"], json!("Grandma's"));
        // Removing the household leaves the device ungrouped.
        c.call("DELETE", &format!("/api/v1/admin/households/{hid}"), Some(("cookie", &cookie)), Value::Null).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(list["devices"][0]["household"], Value::Null);
        assert_eq!(list["households"], json!([]));
    }

    #[test]
    fn the_address_comes_from_a_home_proxy_but_not_from_the_internet() {
        let mut h = HeaderMap::new();
        h.insert("x-forwarded-for", "203.0.113.9, 198.51.100.7".parse().unwrap());
        let home: Peer = Some(ConnectInfo("192.168.1.5:5000".parse().unwrap()));
        let outside: Peer = Some(ConnectInfo("198.51.100.1:5000".parse().unwrap()));
        assert_eq!(client_ip(&home, &h), "198.51.100.7");
        assert_eq!(client_ip(&outside, &h), "198.51.100.1");
        assert_eq!(client_ip(&home, &HeaderMap::new()), "192.168.1.5");
        assert!(is_private(&"100.64.1.1".parse().unwrap()));
        assert!(!is_private(&"8.8.8.8".parse().unwrap()));
    }

    #[tokio::test]
    async fn a_tv_is_told_a_new_address_only_by_an_administrator_and_only_if_it_can_move() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        // The TV asks a server who it is before moving there; a stranger's token gets nothing.
        let (st, hello, _) = c.call("GET", "/api/v1/hello", Some(("authorization", &auth)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(hello["device_id"], json!(id));
        let (st, _, _) = c.call("GET", "/api/v1/hello", Some(("authorization", "Bearer nope")), Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        // With no app uploaded, a TV checking for updates is told there's none here.
        let (st, _, _) = c.call("GET", "/api/v1/app/info", Some(("authorization", &auth)), Value::Null).await;
        assert_eq!(st, StatusCode::NOT_FOUND);

        let url = format!("/api/v1/admin/devices/{id}/move");
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den"}})).await;
        let (st, _, _) = c.call("POST", &url, Some(("cookie", &cookie)), json!({"url": "https://tv.example.com"})).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/action"), Some(("cookie", &cookie)), json!({"do": "move_server", "url": "https://tv.example.com"})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        let status = json!({"status": {"name": "Den", "features": ["move_server"]}});
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), status.clone()).await;
        for bad in ["", "tv.example.com", "ftp://tv.example.com", "https://", "https://a b.example.com", "https://u:p@tv.example.com"] {
            let (st, _, _) = c.call("POST", &url, Some(("cookie", &cookie)), json!({"url": bad})).await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{bad}");
        }
        let (st, _, _) = c.call("POST", &url, None, json!({"url": "http://192.168.1.10:8787"})).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        c.call("POST", "/api/v1/admin/users", Some(("cookie", &cookie)), json!({"username": "helper", "password": "helper-pass", "role": "manager"})).await;
        let manager = cookie_for(&c, "helper", "helper-pass").await;
        let (st, _, _) = c.call("POST", &url, Some(("cookie", &manager)), json!({"url": "http://192.168.1.10:8787"})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (st, v, _) = c.call("POST", &url, Some(("cookie", &cookie)), json!({"url": " http://192.168.1.10:8787/ "})).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(v["url"], json!("http://192.168.1.10:8787"));
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), status).await;
        assert_eq!(reply["actions"][0], json!({"do": "move_server", "url": "http://192.168.1.10:8787"}));

        // A move the TV turned down shows on the page.
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den", "features": ["move_server"], "move_problem": "that server doesn't know this TV"}})).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(list["devices"][0]["can_move"], json!(true));
        assert_eq!(list["devices"][0]["move_problem"], json!("that server doesn't know this TV"));
    }

    #[tokio::test]
    async fn automatic_updates_reach_tvs_that_can_wait_and_not_too_often() {
        let (c, state) = setup();
        let (_, auth) = join(&c, &state).await;
        let admin = admin_cookie(&c).await;
        {
            let conn = state.db.lock().unwrap();
            conn.execute("INSERT OR REPLACE INTO meta (k, v) VALUES ('app', ?1)", [json!({"version_code": 500, "version_name": "new", "size": 10, "sha256": "ab"}).to_string()]).unwrap();
        }
        let sync = |status: Value| c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": status}));
        let ready = json!({"name": "Den", "version_code": 400, "features": ["app_update", "auto_update"]});
        // Off by default.
        let (_, reply, _) = sync(ready.clone()).await;
        assert_eq!(reply["actions"], json!([]));
        // Only the administrator turns it on.
        c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "helper", "password": "helper-pass", "role": "manager"})).await;
        let helper = cookie_for(&c, "helper", "helper-pass").await;
        let (st, _, _) = c.call("POST", "/api/v1/admin/app/auto", Some(("cookie", &helper)), json!({"on": true})).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (st, _, _) = c.call("POST", "/api/v1/admin/app/auto", Some(("cookie", &admin)), json!({"on": true})).await;
        assert_eq!(st, StatusCode::OK);
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(list["auto_update"], json!(true));
        // A TV whose app can't wait for an idle moment isn't sent it.
        let (_, reply, _) = sync(json!({"name": "Den", "version_code": 400, "features": ["app_update"]})).await;
        assert_eq!(reply["actions"], json!([]));
        // One that can is sent it once, to install when idle.
        let (_, reply, _) = sync(ready.clone()).await;
        assert_eq!(reply["actions"][0]["do"], json!("update_app"));
        assert_eq!(reply["actions"][0]["when_idle"], json!(true));
        assert_eq!(reply["actions"][0]["version_code"], json!(500));
        // Not again at the next sync, even after it reports it didn't install.
        let (_, reply, _) = sync(json!({"name": "Den", "version_code": 400, "features": ["app_update", "auto_update"], "update_problem": "cancelled"})).await;
        assert_eq!(reply["actions"], json!([]));
        // Up to date: nothing.
        {
            let conn = state.db.lock().unwrap();
            conn.execute("UPDATE devices SET auto_tried = 0, update_asked = 0", []).unwrap();
        }
        let (_, reply, _) = sync(json!({"name": "Den", "version_code": 500, "features": ["app_update", "auto_update"]})).await;
        assert_eq!(reply["actions"], json!([]));
        // After 12 hours an older TV is tried again.
        let (_, reply, _) = sync(ready).await;
        assert_eq!(reply["actions"][0]["when_idle"], json!(true));
    }

    #[tokio::test]
    async fn speed_tests_go_only_to_tvs_that_can_run_them() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let cookie = admin_cookie(&c).await;
        // An app that doesn't say it can is never sent the action, which it couldn't read.
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den"}})).await;
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/speedtest"), Some(("cookie", &cookie)), json!({"target": "both"})).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/action"), Some(("cookie", &cookie)), json!({"do": "speed_test", "target": "both"})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);

        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den", "features": ["speed_test"]}})).await;
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/speedtest"), Some(("cookie", &cookie)), json!({"target": "both"})).await;
        assert_eq!(st, StatusCode::OK);
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den", "features": ["speed_test"]}})).await;
        assert_eq!(reply["actions"][0], json!({"do": "speed_test", "target": "both"}));

        // The TV measures against this server, then reports.
        let (st, _, _) = c.call("GET", "/api/v1/speedtest/down?bytes=200000", None, Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);
        let req = Request::builder().uri("/api/v1/speedtest/down?bytes=200000").header("authorization", &auth).body(Body::empty()).unwrap();
        let resp = c.app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.into_body().collect().await.unwrap().to_bytes().len(), 200000);
        let req = Request::builder().method("POST").uri("/api/v1/speedtest/up").header("authorization", &auth).body(Body::from(vec![0u8; 3_000_000])).unwrap();
        let resp = c.app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        c.call("POST", "/api/v1/speedtest", Some(("authorization", &auth)), json!({"internet": {"down_mbps": 250.5, "up_mbps": 20.0, "ping_ms": 12.0}, "public_ip": "203.0.113.9"})).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &cookie)), Value::Null).await;
        assert_eq!(list["devices"][0]["speed"]["internet"]["down_mbps"], json!(250.5));
        assert_eq!(list["devices"][0]["speed"]["public_ip"], json!("203.0.113.9"));
        assert_eq!(list["devices"][0]["speed_asked"], json!(0));
        assert_eq!(list["devices"][0]["can_speed_test"], json!(true));
    }

    #[tokio::test]
    async fn the_app_is_uploaded_by_the_administrator_and_offered_to_older_tvs() {
        let (c, state) = setup();
        let (id, auth) = join(&c, &state).await;
        let admin = admin_cookie(&c).await;
        c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "helper", "password": "helper-pass", "role": "manager"})).await;
        let helper = cookie_for(&c, "helper", "helper-pass").await;
        let upload = |cookie: String, body: Vec<u8>| {
            let app = c.app.clone();
            async move {
                let req = Request::builder().method("POST").uri("/api/v1/admin/app").header("cookie", cookie).body(Body::from(body)).unwrap();
                app.oneshot(req).await.unwrap().status()
            }
        };
        assert_eq!(upload(admin.clone(), b"not an app".to_vec()).await, StatusCode::BAD_REQUEST);
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../android/build/outputs/apk/debug/channelboard-tv-debug.apk");
        let Ok(apk) = std::fs::read(path) else { return };
        // Only the administrator uploads.
        assert_eq!(upload(helper.clone(), apk.clone()).await, StatusCode::FORBIDDEN);
        assert_eq!(upload(admin.clone(), apk.clone()).await, StatusCode::OK);
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &helper)), Value::Null).await;
        let target = list["app"]["version_code"].as_i64().unwrap();
        assert_eq!(list["app"]["size"], json!(apk.len()));

        // An app that can't update itself isn't asked; one that can and is older is.
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den", "version_code": 0}})).await;
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/update"), Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let status = json!({"name": "Den", "version_code": target - 1, "features": ["app_update"]});
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": status})).await;
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/update"), Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": status})).await;
        assert_eq!(reply["actions"][0]["do"], json!("update_app"));
        assert_eq!(reply["actions"][0]["version_code"], json!(target));
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &admin)), Value::Null).await;
        assert!(list["devices"][0]["update_asked"].as_i64().unwrap() > 0);

        // A TV checking for itself sees what the server holds; a stranger doesn't.
        let (st, info, _) = c.call("GET", "/api/v1/app/info", Some(("authorization", &auth)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(info["version_code"], json!(target));
        assert_eq!(info["size"], json!(apk.len()));
        assert_eq!(info["sha256"].as_str().unwrap().len(), 64);
        let (st, _, _) = c.call("GET", "/api/v1/app/info", None, Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // The TV downloads exactly what was uploaded.
        let req = Request::builder().uri("/api/v1/app/apk").header("authorization", &auth).body(Body::empty()).unwrap();
        let got = c.app.clone().oneshot(req).await.unwrap().into_body().collect().await.unwrap().to_bytes();
        assert_eq!(got.len(), apk.len());
        let (st, _, _) = c.call("GET", "/api/v1/app/apk", None, Value::Null).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED);

        // A TV that reports its update didn't install stops "Updating" and can be sent it again.
        let failed = json!({"name": "Den", "version_code": target - 1, "features": ["app_update"], "update_problem": "Allow Tivicraft to install apps"});
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": failed})).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &admin)), Value::Null).await;
        assert_eq!(list["devices"][0]["update_asked"], json!(0));
        assert_eq!(list["devices"][0]["update_problem"], json!("Allow Tivicraft to install apps"));
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/update"), Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        // The sync that carries the update again still reports the old problem; that doesn't cancel it.
        let (_, reply, _) = c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": failed})).await;
        assert_eq!(reply["actions"][0]["do"], json!("update_app"));
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &admin)), Value::Null).await;
        assert!(list["devices"][0]["update_asked"].as_i64().unwrap() > 0);

        // Once it runs the new version, the request is done, and it isn't asked again.
        c.call("POST", "/api/v1/sync", Some(("authorization", &auth)), json!({"status": {"name": "Den", "version_code": target, "features": ["app_update"]}})).await;
        let (_, list, _) = c.call("GET", "/api/v1/admin/devices", Some(("cookie", &admin)), Value::Null).await;
        assert_eq!(list["devices"][0]["update_asked"], json!(0));
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/update"), Some(("cookie", &helper)), Value::Null).await;
        assert_eq!(st, StatusCode::CONFLICT);
        let (st, _, _) = c.call("POST", &format!("/api/v1/admin/devices/{id}/action"), Some(("cookie", &admin)), json!({"do": "update_app", "version_code": 1, "version_name": "", "size": 1, "sha256": ""})).await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn only_the_administrator_sees_and_takes_releases() {
        let (c, _state) = setup();
        let admin = admin_cookie(&c).await;
        c.call("POST", "/api/v1/admin/users", Some(("cookie", &admin)), json!({"username": "helper", "password": "helper-pass", "role": "manager"})).await;
        let helper = cookie_for(&c, "helper", "helper-pass").await;
        for (method, uri) in [("GET", "/api/v1/admin/app/release"), ("POST", "/api/v1/admin/app/release/check"), ("POST", "/api/v1/admin/app/release/install")] {
            let (st, _, _) = c.call(method, uri, Some(("cookie", &helper)), Value::Null).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{uri}");
        }
        let (st, v, _) = c.call("GET", "/api/v1/admin/app/release", Some(("cookie", &admin)), Value::Null).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(v["repo"], json!(release::DEFAULT_REPO));
        assert_eq!(v["last"], Value::Null);
    }

    #[tokio::test]
    async fn a_release_replaces_an_older_app_but_an_older_release_needs_confirming() {
        let (_c, state) = setup();
        assert!(take_release(&state, b"not an app", "v1", "admin", false).await.is_err());
        let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../android/build/outputs/apk/debug/channelboard-tv-debug.apk");
        let Ok(apk) = std::fs::read(path) else { return };
        let code = apk::read(&apk).unwrap().version_code;
        let held = |state: &Shared| app_meta(&state.db.lock().unwrap()).unwrap();

        // No app yet: taken.
        let Json(v) = take_release(&state, &apk, "v2026.12.03", "admin", false).await.unwrap();
        assert_eq!(v["app"]["version_code"], json!(code));
        assert_eq!(held(&state)["release"], json!("v2026.12.03"));
        // The same version again: nothing changes.
        let Json(v) = take_release(&state, &apk, "v2026.12.04", "admin", false).await.unwrap();
        assert_eq!(v["same"], json!(true));
        assert_eq!(held(&state)["release"], json!("v2026.12.03"));

        // The server holds something newer (as if uploaded by hand): asked first, taken only when confirmed.
        let newer = json!({"version_code": code + 10, "version_name": "newer", "size": 1, "sha256": "", "uploaded": 0, "uploaded_by": "admin"});
        state.db.lock().unwrap().execute("UPDATE meta SET v = ?1 WHERE k = 'app'", [newer.to_string()]).unwrap();
        let Json(v) = take_release(&state, &apk, "v2026.12.03", "admin", false).await.unwrap();
        assert_eq!(v["older"], json!(true));
        assert_eq!(v["held_version"], json!("newer"));
        assert_eq!(held(&state)["version_code"], json!(code + 10));
        let Json(v) = take_release(&state, &apk, "v2026.12.03", "admin", true).await.unwrap();
        assert_eq!(v["app"]["version_code"], json!(code));
        assert_eq!(held(&state)["version_code"], json!(code));
    }
}
