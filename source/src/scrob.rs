//! Watch sync with a scrob server (https://github.com/ellite/scrob, GPL-3.0), a self-hosted tracker of what's
//! been watched. Nothing of scrob's code is used: this is a client of its HTTP API, read from its source.
//!
//! The API is under `/api/proxy/` on the server's address. A TV signs in with a code (scrob's device sign-in:
//! the TV shows a short code, the person approves it on scrob's `/link` page), which gives an access token for
//! 24 hours and a refresh token that changes every time it's used. A personal API key, sent as `X-Api-Key`,
//! works too. The tokens stay on this TV: they're never synced or put in a backup.
//!
//! A workaround: scrob's web front end (`frontend/src/middleware.ts`) lets a
//! request reach the API only with its login cookie, on a few public paths, or when an `X-Api-Key` header is
//! present, and it doesn't check that header's value. A device token alone is redirected to `/login`. So with a
//! device token the TV also sends `X-Api-Key: tivicraft-device-token`; the back end checks the device token
//! first (`get_current_user_or_api_key`) and never uses that placeholder. If scrob starts checking the header
//! in its front end, sync stops with "the server didn't accept this API key" until this is changed.

use crate::util;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// The signed-in session of this TV, kept in the store but never synced or backed up.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Session {
    pub access: String,
    pub refresh: String,
    /// When the access token runs out, as a Unix time.
    pub expires: i64,
}

/// Where to reach the server and how to sign in. A session wins over the API key.
#[derive(Clone, Debug, Default)]
pub struct Auth {
    pub base: String,
    pub session: Option<Session>,
    pub api_key: String,
}

/// The server's address as typed, checked, without a trailing slash or the API's own path.
/// Plain `http://` is only allowed on the home network, as for the management server; a name without dots
/// (`http://server:7330`) is one the home network gives.
pub fn server_url(typed: &str) -> Result<String, String> {
    let trimmed = typed.trim().trim_end_matches('/');
    let trimmed = trimmed.strip_suffix("/api/proxy").unwrap_or(trimmed).trim_end_matches('/');
    if !util::is_web_url(trimmed) {
        return Err("the address must start with http:// or https://".into());
    }
    let host = util::url_host(trimmed).ok_or("that address can't be read")?;
    let home = util::is_private_host(&host) || !host.contains('.') || host.to_ascii_lowercase().ends_with(".lan") || host.to_ascii_lowercase().ends_with(".home.arpa");
    if trimmed.to_ascii_lowercase().starts_with("http://") && !home {
        return Err("over the internet the address must start with https://, to keep what you watch private".into());
    }
    Ok(trimmed.to_string())
}

fn api(base: &str, path: &str) -> String {
    format!("{base}/api/proxy{path}")
}

/// What `POST /auth/device/code` gives: the code to show, where to enter it, and how often to ask.
#[derive(Clone, Debug, Default)]
pub struct DeviceCode {
    pub device_code: String,
    pub user_code: String,
    pub link: String,
    pub link_with_code: String,
    pub interval: u64,
    pub expires_in: u64,
}

pub fn start_sign_in(base: &str, device_name: &str) -> Result<DeviceCode, String> {
    let body = json!({"client_name": format!("{} ({device_name})", util::APP_NAME), "scope": "write"}).to_string();
    let reply = util::post_body(&api(base, "/auth/device/code"), &[], "application/json", body.as_bytes()).map_err(|e| {
        if e.contains("error 404") {
            "that address doesn't answer like a scrob server, or its version is too old for signing in with a code".to_string()
        } else {
            e
        }
    })?;
    let text = |k: &str| reply.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let number = |k: &str, d: u64| reply.get(k).and_then(Value::as_u64).unwrap_or(d);
    let mut code = DeviceCode {
        device_code: text("device_code"),
        user_code: text("user_code"),
        link: text("verification_uri"),
        link_with_code: text("verification_uri_complete"),
        interval: number("interval", 5).clamp(1, 60),
        expires_in: number("expires_in", 900),
    };
    if code.device_code.is_empty() || code.user_code.is_empty() {
        return Err("the server didn't give a sign-in code".into());
    }
    // scrob builds its link from its own setting, which can still name localhost; then the address typed here is better.
    let wrong = |link: &str| util::url_host(link).map_or(true, |h| h == "localhost" || h.starts_with("127."));
    if wrong(&code.link) {
        code.link = format!("{base}/link");
        code.link_with_code = format!("{base}/link?code={}", util::percent_encode(&code.user_code));
    }
    if code.link_with_code.is_empty() {
        code.link_with_code = code.link.clone();
    }
    Ok(code)
}

/// One answer while waiting for the person to approve the code.
#[derive(Debug, PartialEq)]
pub enum Poll {
    Waiting,
    /// Asked too often: wait this many seconds longer between tries.
    SlowDown,
    Approved(Session),
    Denied,
    Expired,
}

pub fn poll_sign_in(base: &str, device_code: &str) -> Result<Poll, String> {
    let (status, reply) = util::post_form_status(
        &api(base, "/auth/device/token"),
        &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("device_code", device_code)],
    )?;
    if (200..300).contains(&status) {
        return session_from(&reply).map(Poll::Approved);
    }
    Ok(match reply.get("error").and_then(Value::as_str).unwrap_or("") {
        "authorization_pending" => Poll::Waiting,
        "slow_down" => Poll::SlowDown,
        "access_denied" => Poll::Denied,
        "expired_token" | "invalid_grant" => Poll::Expired,
        other => return Err(format!("the server refused the sign-in ({})", if other.is_empty() { status.to_string() } else { other.to_string() })),
    })
}

fn session_from(reply: &Value) -> Result<Session, String> {
    let access = reply.get("access_token").and_then(Value::as_str).unwrap_or("").to_string();
    let refresh = reply.get("refresh_token").and_then(Value::as_str).unwrap_or("").to_string();
    if access.is_empty() || refresh.is_empty() {
        return Err("the server's sign-in answer was missing its tokens".into());
    }
    let lasts = reply.get("expires_in").and_then(Value::as_i64).unwrap_or(3600).max(60);
    Ok(Session { access, refresh, expires: util::now_ts() + lasts })
}

/// Gets a fresh access token. The refresh token changes each time; the old one stops working at once, so the
/// new session must be saved before anything else uses it.
pub fn refresh(base: &str, session: &Session) -> Result<Session, String> {
    let (status, reply) = util::post_form_status(&api(base, "/auth/device/token"), &[("grant_type", "refresh_token"), ("refresh_token", &session.refresh)])?;
    if (200..300).contains(&status) {
        return session_from(&reply);
    }
    match reply.get("error").and_then(Value::as_str) {
        Some("invalid_grant") => Err(SIGNED_OUT.into()),
        _ => Err(format!("the server answered with error {status}")),
    }
}

/// Sent beside a device token so scrob's front end lets the request through (see the top of this file).
pub const DEVICE_PLACEHOLDER_KEY: &str = "tivicraft-device-token";

/// The error when the server no longer accepts this TV's sign-in (revoked, or its refresh token replaced).
pub const SIGNED_OUT: &str = "this TV's sign-in was refused; sign in again under Settings > Watch sync";

impl Auth {
    /// The headers to send, refreshing the session first when its token runs out within a minute.
    /// Returns the new session when it changed, for the caller to save.
    pub fn headers(&mut self) -> Result<(Vec<(&'static str, String)>, Option<Session>), String> {
        if let Some(session) = self.session.clone() {
            let (access, fresh) = if session.expires - 60 > util::now_ts() {
                (session.access, None)
            } else {
                let fresh = refresh(&self.base, &session)?;
                self.session = Some(fresh.clone());
                (fresh.access.clone(), Some(fresh))
            };
            return Ok((vec![("Authorization", format!("Bearer {access}")), ("X-Api-Key", DEVICE_PLACEHOLDER_KEY.to_string())], fresh));
        }
        if !self.api_key.trim().is_empty() {
            return Ok((vec![("X-Api-Key", self.api_key.trim().to_string())], None));
        }
        Err("not signed in to a scrob server".into())
    }

    /// Sends a request to the API. `body` goes as JSON. Answers with the reply and any new session to save.
    pub fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<(Value, Option<Session>), String> {
        let (headers, fresh) = self.headers()?;
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let text = body.map(|b| b.to_string());
        let (status, reply) = util::send_status(method, &api(&self.base, path), &headers, text.as_deref())?;
        match status {
            200..=299 => Ok((reply, fresh)),
            401 if self.session.is_some() => Err(SIGNED_OUT.into()),
            401 | 403 => Err("the server didn't accept this API key".into()),
            404 => Err(reply.get("detail").and_then(Value::as_str).map(|d| format!("not found: {d}")).unwrap_or_else(|| "the server doesn't know that request".into())),
            _ => Err(format!("the server answered with error {status}")),
        }
    }
}

/// What Test connection shows: how many movies and episodes the account has watched.
pub fn test(auth: &mut Auth) -> Result<(u64, Option<Session>), String> {
    let (reply, fresh) = auth.call("GET", "/history?page=1&page_size=1", None)?;
    let total = reply.get("total_results").and_then(Value::as_u64).ok_or("that address doesn't answer like a scrob server")?;
    Ok((total, fresh))
}

// --- Continue watching from scrob ---

/// A movie or episode part way through, as scrob's Continue watching gives it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Remote {
    pub movie: bool,
    /// The movie's TMDB id, or the show's for an episode.
    pub tmdb: Option<u64>,
    /// The movie's IMDb id, or the show's for an episode (looked up from the show's details).
    pub imdb: String,
    pub season: u32,
    pub episode: u32,
    /// The movie's or show's title.
    pub title: String,
    pub episode_title: String,
    pub poster: String,
    pub background: String,
    pub year: String,
    pub seconds: i64,
    pub runtime: u32,
    /// When scrob last saved the place, as a Unix time.
    pub updated: i64,
}

/// scrob writes times as UTC without a zone: "2026-11-24T02:54:25.067842".
pub fn parse_time(text: &str) -> Option<i64> {
    let (date, time) = text.split_once('T')?;
    let mut d = date.split('-').map(|p| p.parse::<i64>().ok());
    let (y, m, day) = (d.next()??, d.next()??, d.next()??);
    let time = time.trim_end_matches('Z');
    let time = time.split(['+']).next()?;
    let mut t = time.split(':');
    let (h, min) = (t.next()?.parse::<i64>().ok()?, t.next()?.parse::<i64>().ok()?);
    let sec = t.next().and_then(|s| s.split('.').next()).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    // Days from the civil date (Howard Hinnant's algorithm).
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + h * 3600 + min * 60 + sec)
}

/// A title on the account's watchlist.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub movie: bool,
    pub tmdb: Option<u64>,
    pub imdb: String,
    pub title: String,
    pub year: String,
    pub poster: String,
    pub background: String,
}

/// The account's watchlist, in its order.
pub fn fetch_watchlist(auth: &mut Auth) -> Result<(Vec<Listed>, Option<Session>), String> {
    let (head, fresh) = auth.call("GET", "/lists/watchlist", None)?;
    let id = head.get("id").and_then(Value::as_u64).ok_or("scrob didn't name its watchlist")?;
    let (list, fresh2) = auth.call("GET", &format!("/lists/{id}"), None)?;
    let mut fresh = fresh2.or(fresh);
    let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut out: Vec<Listed> = list
        .get("items")
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(|i| i.get("media"))
                .filter(|m| matches!(m.get("type").and_then(Value::as_str), Some("movie") | Some("series")))
                .map(|m| Listed {
                    movie: text(m, "type") == "movie",
                    tmdb: m.get("tmdb_id").and_then(Value::as_u64),
                    imdb: text(m, "imdb_id"),
                    title: text(m, "title"),
                    year: text(m, "release_date").chars().take(4).collect(),
                    poster: text(m, "poster_path"),
                    background: text(m, "backdrop_path"),
                })
                .collect()
        })
        .unwrap_or_default();
    // A title added by TMDB id can be saved without its IMDb id, which this TV matches add-on titles by.
    for listed in out.iter_mut().filter(|l| l.imdb.is_empty()) {
        let (imdb, session) = imdb_of(auth, listed.movie, listed.tmdb);
        listed.imdb = imdb;
        fresh = session.or(fresh);
    }
    Ok((out, fresh))
}

/// A movie's or show's IMDb id from scrob's details of it, or empty.
fn imdb_of(auth: &mut Auth, movie: bool, tmdb: Option<u64>) -> (String, Option<Session>) {
    let Some(tmdb) = tmdb else { return (String::new(), None) };
    let path = if movie { format!("/media/movie/{tmdb}") } else { format!("/shows/{tmdb}") };
    match auth.call("GET", &path, None) {
        Ok((details, session)) => (details.get("imdb_id").and_then(Value::as_str).unwrap_or("").to_string(), session),
        Err(_) => (String::new(), None),
    }
}

/// The account's Continue watching, newest first. Episodes get their show's IMDb id from scrob's show details.
pub fn fetch_continue(auth: &mut Auth) -> Result<(Vec<Remote>, Option<Session>), String> {
    let (reply, mut fresh) = auth.call("GET", "/history/continue-watching?limit=20", None)?;
    let mut shows: std::collections::HashMap<u64, String> = Default::default();
    let mut out = Vec::new();
    for entry in reply.get("continue_watching").and_then(Value::as_array).cloned().unwrap_or_default() {
        let media = entry.get("media").cloned().unwrap_or(Value::Null);
        let text = |v: &Value, k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let number = |v: &Value, k: &str| v.get(k).and_then(Value::as_u64);
        let movie = text(&media, "type") == "movie";
        let mut remote = Remote {
            movie,
            seconds: entry.get("progress_seconds").and_then(Value::as_i64).unwrap_or(0),
            runtime: number(&media, "runtime").unwrap_or(0) as u32,
            updated: parse_time(&text(&entry, "watched_at")).unwrap_or(0),
            ..Default::default()
        };
        if movie {
            remote.tmdb = number(&media, "tmdb_id");
            remote.imdb = text(&media, "imdb_id");
            if remote.imdb.is_empty() {
                let (imdb, session) = imdb_of(auth, true, remote.tmdb);
                remote.imdb = imdb;
                fresh = session.or(fresh);
            }
            remote.title = text(&media, "title");
            remote.poster = text(&media, "poster_path");
            remote.background = text(&media, "backdrop_path");
            remote.year = text(&media, "release_date").chars().take(4).collect();
        } else {
            let Some(show) = number(&media, "show_tmdb_id") else { continue };
            remote.tmdb = Some(show);
            remote.season = number(&media, "season_number").unwrap_or(0) as u32;
            remote.episode = number(&media, "episode_number").unwrap_or(0) as u32;
            remote.title = text(&media, "show_title");
            remote.episode_title = text(&media, "title");
            remote.poster = text(&media, "show_poster_path");
            if !shows.contains_key(&show) {
                let imdb = match auth.call("GET", &format!("/shows/{show}"), None) {
                    Ok((details, session)) => {
                        fresh = session.or(fresh);
                        remote.background = text(&details, "backdrop_path");
                        remote.year = text(&details, "first_air_date").chars().take(4).collect();
                        text(&details, "imdb_id")
                    }
                    Err(_) => String::new(),
                };
                shows.insert(show, imdb);
            }
            remote.imdb = shows.get(&show).cloned().unwrap_or_default();
        }
        if remote.seconds > 0 {
            out.push(remote);
        }
    }
    Ok((out, fresh))
}

// --- Recommendations ---

/// A row of titles scrob recommends: its heading and its titles (as the watchlist gives them).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Suggested {
    pub heading: String,
    pub titles: Vec<Listed>,
}

/// How many titles a recommendation row shows, and how many recently watched titles get a row.
const ROW_TITLES: usize = 12;
const SEED_TITLES: usize = 2;

fn listed_from(r: &Value) -> Option<Listed> {
    let text = |k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let kind = r.get("type").or_else(|| r.get("media_type")).and_then(Value::as_str).unwrap_or("");
    let movie = match kind {
        "movie" => true,
        "series" | "tv" => false,
        _ => return None,
    };
    Some(Listed {
        movie,
        tmdb: r.get("tmdb_id").and_then(Value::as_u64),
        imdb: text("imdb_id"),
        title: text("title"),
        year: text("release_date").chars().take(4).collect(),
        poster: text("poster_path"),
        background: text("backdrop_path"),
    })
}

/// "For you", then "Because you watched …" for the account's latest movies and shows. Titles already watched
/// are left out; each gets its IMDb id from scrob's details (remembered in `imdb_cache` between refreshes).
pub fn fetch_suggestions(auth: &mut Auth, imdb_cache: &mut std::collections::HashMap<String, String>) -> Result<(Vec<Suggested>, Option<Session>), String> {
    let mut fresh = None;
    let mut call = |auth: &mut Auth, path: &str| -> Result<Value, String> {
        let (v, s) = auth.call("GET", path, None)?;
        fresh = s.or(fresh.take());
        Ok(v)
    };
    let titles = |v: &Value| -> Vec<Listed> {
        v.get("results")
            .and_then(Value::as_array)
            .map(|list| list.iter().filter(|r| r.get("watched").and_then(Value::as_bool) != Some(true)).filter_map(listed_from).take(ROW_TITLES).collect())
            .unwrap_or_default()
    };
    let mut rows = Vec::new();
    if let Ok(v) = call(auth, "/media/for-you") {
        rows.push(Suggested { heading: "For you".into(), titles: titles(&v) });
    }
    // The latest distinct movies and shows in the history seed the other rows.
    let history = call(auth, "/history?page=1&page_size=30")?;
    let mut seeds: Vec<(bool, u64, String)> = Vec::new();
    for entry in history.get("results").and_then(Value::as_array).cloned().unwrap_or_default() {
        let media = entry.get("media").cloned().unwrap_or(Value::Null);
        let seed = match media.get("type").and_then(Value::as_str) {
            Some("movie") => media.get("tmdb_id").and_then(Value::as_u64).map(|t| (true, t, media.get("title").and_then(Value::as_str).unwrap_or("").to_string())),
            Some("episode") => media.get("show_tmdb_id").and_then(Value::as_u64).map(|t| (false, t, media.get("show_title").and_then(Value::as_str).unwrap_or("").to_string())),
            _ => None,
        };
        if let Some(seed) = seed.filter(|s| !s.2.is_empty()) {
            if !seeds.iter().any(|s| s.0 == seed.0 && s.1 == seed.1) {
                seeds.push(seed);
            }
        }
        if seeds.len() == SEED_TITLES {
            break;
        }
    }
    for (movie, tmdb, name) in seeds {
        let path = if movie { format!("/media/movie/{tmdb}/recommendations") } else { format!("/shows/{tmdb}/recommendations") };
        if let Ok(v) = call(auth, &path) {
            rows.push(Suggested { heading: format!("Because you watched {name}"), titles: titles(&v) });
        }
    }
    // Add-ons are asked for titles by IMDb id, which recommendations don't carry.
    for row in rows.iter_mut() {
        for t in row.titles.iter_mut().filter(|t| t.imdb.is_empty()) {
            let key = format!("{}:{}", if t.movie { "movie" } else { "tv" }, t.tmdb.unwrap_or(0));
            if let Some(found) = imdb_cache.get(&key) {
                t.imdb = found.clone();
                continue;
            }
            let (imdb, session) = imdb_of(auth, t.movie, t.tmdb);
            fresh = session.or(fresh.take());
            imdb_cache.insert(key, imdb.clone());
            t.imdb = imdb;
        }
        row.titles.retain(|t| !t.imdb.is_empty() || t.tmdb.is_some());
    }
    rows.retain(|r| !r.titles.is_empty());
    Ok((rows, fresh))
}

// --- Sending what the TV watches ---

/// A movie or episode as scrob is told about it. Ids that aren't known yet are looked up when it's sent.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Title {
    /// The app's own id for the movie or show (`VodItem.id`).
    pub item: String,
    pub movie: bool,
    /// The movie's TMDB id, or the show's for an episode.
    pub tmdb: Option<u64>,
    /// The movie's or show's IMDb id, when the title came from an add-on.
    pub imdb: String,
    pub name: String,
    pub year: Option<u32>,
    pub season: u32,
    pub episode: u32,
    /// Minutes, from the player, so scrob can tell how far along a title is.
    pub runtime: u32,
}

impl Title {
    /// Events for the same title and episode replace each other in the queue.
    pub fn key(&self) -> String {
        if self.movie { self.item.clone() } else { format!("{}#{}:{}", self.item, self.season, self.episode) }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlayState {
    Playing,
    /// Also sent when playback stops part way, so scrob doesn't count the title watched once its running time
    /// has passed (it completes "playing" sessions by itself).
    Paused,
    Finished,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum Event {
    Play { title: Title, seconds: i64, state: PlayState },
    Watched { title: Title, on: bool },
    /// Added to or removed from My list, which is scrob's watchlist. For a show, season and episode are 0.
    List { title: Title, on: bool },
}

impl Event {
    /// The app's id for the movie or show this is about.
    pub fn title_item(&self) -> &str {
        &self.title().item
    }

    fn title(&self) -> &Title {
        match self {
            Event::Play { title, .. } | Event::Watched { title, .. } | Event::List { title, .. } => title,
        }
    }
}

/// An event waiting to be sent. Kept in the store, so changes made while the server is away go when it's back.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Queued {
    pub id: u64,
    pub at: i64,
    pub event: Event,
}

/// Drops older progress for a title when newer progress is queued: only where it's up to matters. A newer
/// My list change for a title replaces an older one the same way.
pub fn coalesce(queue: &mut Vec<Queued>, fresh: &Queued) {
    if let Event::List { title, .. } = &fresh.event {
        let key = title.key();
        queue.retain(|q| !matches!(&q.event, Event::List { title, .. } if title.key() == key));
        return;
    }
    if let Event::Play { state, .. } = &fresh.event {
        if *state != PlayState::Finished {
            let key = fresh.event.title().key();
            queue.retain(|q| !matches!(&q.event, Event::Play { state: PlayState::Playing | PlayState::Paused, title, .. } if title.key() == key));
        }
    }
}

pub enum Msg {
    Auth(Option<Auth>),
    Send(Queued),
}

pub enum Report {
    /// Sent, or dropped because scrob can't know the title: either way it leaves the queue.
    Done(u64),
    /// A refreshed sign-in to keep.
    Session(Session),
    /// The latest problem, for Settings > Watch sync. Empty once sending works again.
    Status(String),
}

const FIRST_RETRY: u64 = 5;
const LAST_RETRY: u64 = 300;

enum Failure {
    /// Try again later: the server or the network is away.
    Later(String),
    /// Give up on this event (scrob doesn't know the title, or refused it).
    Drop(String),
    SignedOut,
}

/// The sender: one thread that sends queued events in order, retrying with a growing wait, and remembers
/// scrob's ids and sessions while the app runs.
pub fn spawn_sender(report: impl Fn(Report) + Send + 'static) -> std::sync::mpsc::Sender<Msg> {
    let (tx, rx) = std::sync::mpsc::channel::<Msg>();
    std::thread::spawn(move || {
        let mut sender = Sender::default();
        let mut queue: std::collections::VecDeque<Queued> = Default::default();
        let mut wait = 0u64;
        let take = |msg: Msg, queue: &mut std::collections::VecDeque<Queued>, sender: &mut Sender| match msg {
            Msg::Auth(auth) => sender.set_auth(auth),
            Msg::Send(q) => {
                if !queue.iter().any(|old| old.id == q.id) {
                    queue.push_back(q);
                }
            }
        };
        loop {
            let ready = sender.auth.is_some() && !queue.is_empty();
            let msg = if !ready {
                match rx.recv() {
                    Ok(m) => Some(m),
                    Err(_) => return,
                }
            } else if wait > 0 {
                match rx.recv_timeout(std::time::Duration::from_secs(wait)) {
                    Ok(m) => Some(m),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        wait = 0;
                        None
                    }
                    Err(_) => return,
                }
            } else {
                rx.try_recv().ok()
            };
            if let Some(m) = msg {
                let was_signed_in = sender.auth.is_some();
                take(m, &mut queue, &mut sender);
                if !was_signed_in && sender.auth.is_some() {
                    wait = 0;
                }
                continue;
            }
            let Some(next) = queue.front().cloned() else { continue };
            // Newer progress for the same title makes this one pointless.
            if let Event::Play { state: PlayState::Playing | PlayState::Paused, .. } = &next.event {
                let key = next.event.title().key();
                if queue.iter().skip(1).any(|q| matches!(&q.event, Event::Play { title, .. } if title.key() == key)) {
                    queue.pop_front();
                    report(Report::Done(next.id));
                    continue;
                }
            }
            if let Event::List { title, .. } = &next.event {
                let key = title.key();
                if queue.iter().skip(1).any(|q| matches!(&q.event, Event::List { title, .. } if title.key() == key)) {
                    queue.pop_front();
                    report(Report::Done(next.id));
                    continue;
                }
            }
            match sender.send(&next.event, &report) {
                Ok(()) => {
                    queue.pop_front();
                    report(Report::Done(next.id));
                    if wait != 0 || sender.had_problem {
                        sender.had_problem = false;
                        report(Report::Status(String::new()));
                    }
                    wait = 0;
                }
                Err(Failure::Drop(why)) => {
                    queue.pop_front();
                    report(Report::Done(next.id));
                    report(Report::Status(format!("Skipped {}: {why}", next.event.title().name)));
                    sender.had_problem = true;
                }
                Err(Failure::Later(why)) => {
                    wait = if wait == 0 { FIRST_RETRY } else { (wait * 2).min(LAST_RETRY) };
                    report(Report::Status(format!("Waiting to send: {why}")));
                    sender.had_problem = true;
                }
                Err(Failure::SignedOut) => {
                    sender.auth = None;
                    report(Report::Status(capitalize_first(SIGNED_OUT)));
                    sender.had_problem = true;
                }
            }
        }
    });
    tx
}

fn capitalize_first(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

#[derive(Default)]
struct Sender {
    auth: Option<Auth>,
    had_problem: bool,
    /// Title key to scrob's TMDB id for the movie or episode, and the show's for an episode (None: not found).
    ids: std::collections::HashMap<String, Option<(u64, Option<u64>)>>,
    /// Title key to the session scrob gave it.
    sessions: std::collections::HashMap<String, String>,
    /// The account's watchlist, once asked for.
    watchlist: Option<u64>,
}

impl Sender {
    fn set_auth(&mut self, auth: Option<Auth>) {
        // A different server or account starts afresh.
        let same = match (&self.auth, &auth) {
            (Some(a), Some(b)) => a.base == b.base,
            _ => false,
        };
        if !same {
            self.ids.clear();
            self.sessions.clear();
            self.watchlist = None;
        }
        self.auth = auth;
    }

    /// Calls the API, keeping any refreshed sign-in, and sorts the answer into done, later, drop or signed out.
    fn call(&mut self, method: &str, path: &str, body: Option<&Value>, report: &impl Fn(Report)) -> Result<(u16, Value), Failure> {
        let auth = self.auth.as_mut().ok_or(Failure::SignedOut)?;
        let (headers, fresh) = match auth.headers() {
            Ok(h) => h,
            Err(e) if e == SIGNED_OUT => return Err(Failure::SignedOut),
            Err(e) => return Err(Failure::Later(e)),
        };
        if let Some(session) = fresh {
            report(Report::Session(session));
        }
        let headers: Vec<(&str, &str)> = headers.iter().map(|(k, v)| (*k, v.as_str())).collect();
        let text = body.map(|b| b.to_string());
        let (status, reply) = util::send_status(method, &api(&auth.base, path), &headers, text.as_deref()).map_err(Failure::Later)?;
        match status {
            401 if auth.session.is_some() => Err(Failure::SignedOut),
            401 | 403 => Err(Failure::SignedOut),
            500..=599 | 429 => Err(Failure::Later(format!("the server answered with error {status}"))),
            _ => Ok((status, reply)),
        }
    }

    fn get(&mut self, path: &str, report: &impl Fn(Report)) -> Result<Value, Failure> {
        match self.call("GET", path, None, report)? {
            (200..=299, v) => Ok(v),
            (status, _) => Err(Failure::Drop(format!("the server answered with error {status}"))),
        }
    }

    /// scrob's TMDB ids for a title: the movie's, or the episode's and its show's.
    fn ids(&mut self, title: &Title, report: &impl Fn(Report)) -> Result<(u64, Option<u64>), Failure> {
        let key = title.key();
        if let Some(found) = self.ids.get(&key) {
            return found.ok_or_else(|| Failure::Drop("not found on scrob".into()));
        }
        let found = self.look_up(title, report)?;
        self.ids.insert(key, found);
        found.ok_or_else(|| Failure::Drop("not found on scrob".into()))
    }

    fn look_up(&mut self, title: &Title, report: &impl Fn(Report)) -> Result<Option<(u64, Option<u64>)>, Failure> {
        let kind = if title.movie { "movie" } else { "series" };
        let mut tmdb = title.tmdb;
        // An add-on title's IMDb id gives its TMDB id through Cinemeta, exactly.
        if tmdb.is_none() && title.imdb.starts_with("tt") {
            tmdb = crate::stremio::fetch_meta(crate::vodmatch::CINEMETA, kind, &title.imdb).ok().and_then(|m| m.tmdb());
        }
        // Else scrob's own search, by name and year, both equal.
        if tmdb.is_none() {
            let Some(year) = title.year else { return Ok(None) };
            let path = format!("/media/search?q={}&type={kind}&year={year}", util::percent_encode(&title.name));
            let answer = self.get(&path, report)?;
            let want = crate::vodmatch::title_key(&title.name);
            let found: Vec<u64> = answer
                .get("results")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .filter(|r| r.get("title").and_then(Value::as_str).is_some_and(|t| crate::vodmatch::title_key(t) == want))
                        .filter(|r| {
                            let date = r.get("release_date").or_else(|| r.get("first_air_date")).and_then(Value::as_str).unwrap_or("");
                            crate::vodmatch::year_of(date).is_some_and(|y| y.abs_diff(year) <= 1)
                        })
                        .filter_map(|r| r.get("tmdb_id").and_then(Value::as_u64))
                        .collect()
                })
                .unwrap_or_default();
            if let [one] = found.as_slice() {
                tmdb = Some(*one);
            }
        }
        let Some(tmdb) = tmdb else { return Ok(None) };
        // A movie, or a whole show (My list): its own id is enough.
        if title.movie || (title.season == 0 && title.episode == 0) {
            return Ok(Some((tmdb, None)));
        }
        // An episode needs its own TMDB id, from the show's seasons.
        let show = self.get(&format!("/shows/{tmdb}"), report)?;
        let episode = show
            .get("seasons")
            .and_then(|s| s.get(format!("season_{}", title.season)))
            .and_then(Value::as_array)
            .and_then(|list| list.iter().find(|e| e.get("episode_number").and_then(Value::as_u64) == Some(title.episode as u64)))
            .and_then(|e| e.get("tmdb_id").and_then(Value::as_u64));
        Ok(episode.map(|e| (e, Some(tmdb))))
    }

    fn start(&mut self, title: &Title, ids: (u64, Option<u64>), report: &impl Fn(Report)) -> Result<String, Failure> {
        let mut body = json!({"tmdb_id": ids.0, "media_type": if title.movie { "movie" } else { "episode" }, "title": title.name});
        if title.runtime > 0 {
            body["runtime"] = json!(title.runtime);
        }
        if let Some(show) = ids.1 {
            body["show_tmdb_id"] = json!(show);
            body["season_number"] = json!(title.season);
            body["episode_number"] = json!(title.episode);
        }
        match self.call("POST", "/history/session/start", Some(&body), report)? {
            (200..=299, reply) => reply.get("session_key").and_then(Value::as_str).map(str::to_string).ok_or_else(|| Failure::Drop("scrob didn't start a session".into())),
            (status, _) => Err(Failure::Drop(format!("scrob refused to start it (error {status})"))),
        }
    }

    fn send(&mut self, event: &Event, report: &impl Fn(Report)) -> Result<(), Failure> {
        let title = event.title().clone();
        let ids = self.ids(&title, report)?;
        match event {
            Event::Play { seconds, state, .. } => {
                let key = title.key();
                for attempt in 0..2 {
                    let session = match self.sessions.get(&key) {
                        Some(s) => s.clone(),
                        None => {
                            let s = self.start(&title, ids, report)?;
                            self.sessions.insert(key.clone(), s.clone());
                            s
                        }
                    };
                    let word = if *state == PlayState::Paused { "paused" } else { "playing" };
                    let path = format!("/history/session/{}", util::percent_encode(&session));
                    match self.call("PATCH", &path, Some(&json!({"progress_seconds": seconds.max(&0), "state": word})), report)? {
                        (200..=299, _) => {}
                        // scrob ended the session itself (it completes them, or another device replaced it): start again.
                        (404, _) if attempt == 0 => {
                            self.sessions.remove(&key);
                            continue;
                        }
                        (status, _) => return Err(Failure::Drop(format!("scrob refused the progress (error {status})"))),
                    }
                    if *state == PlayState::Finished {
                        self.sessions.remove(&key);
                        match self.call("POST", &format!("{path}/complete"), None, report)? {
                            (200..=299, _) | (404, _) => {}
                            (status, _) => return Err(Failure::Drop(format!("scrob refused to finish it (error {status})"))),
                        }
                    }
                    return Ok(());
                }
                Ok(())
            }
            Event::List { on, .. } => {
                let list = match self.watchlist {
                    Some(id) => id,
                    None => {
                        let id = self.get("/lists/watchlist", report)?.get("id").and_then(Value::as_u64).ok_or_else(|| Failure::Later("scrob didn't name its watchlist".into()))?;
                        self.watchlist = Some(id);
                        id
                    }
                };
                let media_type = if title.movie { "movie" } else { "series" };
                if *on {
                    return match self.call("POST", &format!("/lists/{list}/items"), Some(&json!({"tmdb_id": ids.0, "media_type": media_type})), report)? {
                        // Already on the list is as good as added.
                        (200..=299, _) | (400, _) | (409, _) => Ok(()),
                        (status, _) => Err(Failure::Drop(format!("scrob refused to add it to the watchlist (error {status})"))),
                    };
                }
                let items = self.get(&format!("/lists/{list}"), report)?;
                let found = items.get("items").and_then(Value::as_array).and_then(|list| {
                    list.iter().find(|i| {
                        let media = i.get("media").cloned().unwrap_or(Value::Null);
                        media.get("tmdb_id").and_then(Value::as_u64) == Some(ids.0) && media.get("type").and_then(Value::as_str) == Some(media_type)
                    })
                });
                let Some(item) = found.and_then(|i| i.get("id").and_then(Value::as_u64)) else { return Ok(()) };
                match self.call("DELETE", &format!("/lists/{list}/items/{item}"), None, report)? {
                    (200..=299, _) | (404, _) => Ok(()),
                    (status, _) => Err(Failure::Drop(format!("scrob refused to remove it from the watchlist (error {status})"))),
                }
            }
            Event::Watched { on, .. } => {
                let media_type = if title.movie { "movie" } else { "episode" };
                // A title marked watched while its session is still open (paused part way) ends that session,
                // so it doesn't stay in scrob's Now Playing.
                if *on {
                    if let Some(session) = self.sessions.remove(&title.key()) {
                        let _ = self.call("DELETE", &format!("/history/session/{}", util::percent_encode(&session)), None, report)?;
                    }
                }
                let answer = if *on {
                    let mut body = json!({"tmdb_id": ids.0, "media_type": media_type});
                    if let Some(show) = ids.1 {
                        body["series_tmdb_id"] = json!(show);
                        body["season_number"] = json!(title.season);
                        body["episode_number"] = json!(title.episode);
                    }
                    self.call("POST", "/history", Some(&body), report)?
                } else {
                    self.call("DELETE", &format!("/history/item?tmdb_id={}&media_type={media_type}", ids.0), None, report)?
                };
                match answer {
                    // Unmarking something scrob never had marked is fine.
                    (200..=299, _) | (404, _) => Ok(()),
                    (status, _) => Err(Failure::Drop(format!("scrob refused the watched mark (error {status})"))),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_are_checked() {
        assert_eq!(server_url("http://server:7330/").unwrap(), "http://server:7330");
        assert_eq!(server_url("http://server:7330/api/proxy").unwrap(), "http://server:7330");
        assert_eq!(server_url("http://192.168.1.10:7330").unwrap(), "http://192.168.1.10:7330");
        assert_eq!(server_url("https://scrob.example.com").unwrap(), "https://scrob.example.com");
        assert!(server_url("http://scrob.example.com").is_err());
        assert!(server_url("server:7330").is_err());
    }

    fn play(item: &str, seconds: i64, state: PlayState) -> Queued {
        let title = Title { item: item.into(), movie: true, name: item.into(), ..Default::default() };
        Queued { id: seconds as u64, at: 0, event: Event::Play { title, seconds, state } }
    }

    #[test]
    fn newer_progress_replaces_older() {
        let mut queue = vec![play("a", 60, PlayState::Playing), play("b", 70, PlayState::Playing), Queued { id: 1, at: 0, event: Event::Watched { title: Title { item: "a".into(), movie: true, ..Default::default() }, on: true } }];
        let fresh = play("a", 120, PlayState::Paused);
        coalesce(&mut queue, &fresh);
        assert_eq!(queue.len(), 2);
        assert!(queue.iter().all(|q| !matches!(&q.event, Event::Play { title, .. } if title.item == "a")));
        // A finish never replaces anything, and is never replaced.
        let mut queue = vec![play("a", 60, PlayState::Finished)];
        coalesce(&mut queue, &play("a", 10, PlayState::Playing));
        assert_eq!(queue.len(), 1);
    }

    #[test]
    fn scrob_times_are_read_as_utc() {
        assert_eq!(parse_time("1970-01-01T00:00:00"), Some(0));
        assert_eq!(parse_time("2026-11-24T02:54:25.067842"), Some(1795488865));
        assert_eq!(parse_time("2000-02-29T12:00:00Z"), Some(951825600));
        assert_eq!(parse_time("nonsense"), None);
    }

    #[test]
    fn a_newer_list_change_replaces_an_older_one() {
        let show = Title { item: "tt5".into(), movie: false, ..Default::default() };
        let mut queue = vec![Queued { id: 1, at: 0, event: Event::List { title: show.clone(), on: true } }];
        coalesce(&mut queue, &Queued { id: 2, at: 0, event: Event::List { title: show, on: false } });
        assert!(queue.is_empty());
    }

    #[test]
    fn episodes_have_their_own_key() {
        let ep = |e| Title { item: "tt1".into(), movie: false, season: 1, episode: e, ..Default::default() };
        assert_ne!(ep(1).key(), ep(2).key());
    }

    #[test]
    fn sign_in_answers_are_read() {
        let reply = json!({"access_token": "a", "refresh_token": "r", "expires_in": 86400, "token_type": "bearer"});
        let session = session_from(&reply).unwrap();
        assert_eq!((session.access.as_str(), session.refresh.as_str()), ("a", "r"));
        assert!(session.expires > util::now_ts() + 80000);
        assert!(session_from(&json!({"access_token": "a"})).is_err());
    }

    #[test]
    fn a_fresh_session_is_used_without_refreshing() {
        let mut auth = Auth { base: "http://nowhere.invalid".into(), session: Some(Session { access: "tok".into(), refresh: "r".into(), expires: util::now_ts() + 3600 }), api_key: "k".into() };
        let (headers, fresh) = auth.headers().unwrap();
        assert_eq!(headers[0], ("Authorization", "Bearer tok".to_string()));
        // The placeholder, not the real key, goes beside a device token.
        assert_eq!(headers[1], ("X-Api-Key", DEVICE_PLACEHOLDER_KEY.to_string()));
        assert!(fresh.is_none());
        let mut by_key = Auth { base: "http://x".into(), session: None, api_key: " k ".into() };
        assert_eq!(by_key.headers().unwrap().0, vec![("X-Api-Key", "k".to_string())]);
    }

    /// Reads a scrob server with the key in `~/.scrob-test.env` (`SCROB_URL`, `SCROB_API_KEY`). Read-only.
    #[test]
    #[ignore]
    fn live_scrob() {
        let (Ok(url), Ok(key)) = (std::env::var("SCROB_URL"), std::env::var("SCROB_API_KEY")) else {
            println!("no server set, skipped");
            return;
        };
        let mut auth = Auth { base: server_url(&url).unwrap(), session: None, api_key: key };
        let (total, _) = test(&mut auth).unwrap();
        println!("scrob: {total} watched");
        let (rows, _) = fetch_suggestions(&mut auth, &mut Default::default()).unwrap();
        for row in &rows {
            println!("{}: {}", row.heading, row.titles.iter().map(|t| format!("{} [{}]", t.title, t.imdb)).collect::<Vec<_>>().join(", "));
        }
        let (next_up, _) = auth.call("GET", "/history/next-up", None).unwrap();
        println!("next up: {}", next_up.get("next_up").and_then(Value::as_array).map_or(0, |a| a.len()));
    }
}
