//! Reads the playlist types: M3U, Xtream Codes and Stalker Portal. Dispatcharr is in `dispatcharr.rs`.

use crate::model::*;
use crate::util::{self, MB};
use serde_json::Value;

const VIDEO_EXTS: [&str; 7] = ["mp4", "mkv", "avi", "mov", "wmv", "m4v", "webm"];

pub struct Loaded {
    pub channels: Vec<Channel>,
    pub vod: Vec<VodItem>,
    pub epg_url: String,
    pub expires: Option<i64>,
    pub max_connections: Option<i64>,
}

fn attrs(line: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let Some(eq) = line[i..].find("=\"") else { break };
        let eq = i + eq;
        let key_start = line[..eq]
            .rfind(|c: char| c.is_whitespace() || c == ',')
            .map(|p| p + 1)
            .unwrap_or(0);
        let value_start = eq + 2;
        let Some(end) = line[value_start..].find('"') else { break };
        out.push((
            line[key_start..eq].to_ascii_lowercase(),
            line[value_start..value_start + end].to_string(),
        ));
        i = value_start + end + 1;
    }
    out
}

fn attr<'a>(list: &'a [(String, String)], key: &str) -> &'a str {
    list.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str()).unwrap_or("")
}

/// The display name follows the last comma that isn't inside quotes.
fn extinf_name(line: &str) -> String {
    let mut quoted = false;
    let mut last = None;
    for (i, c) in line.char_indices() {
        match c {
            '"' => quoted = !quoted,
            ',' if !quoted => last = Some(i),
            _ => {}
        }
    }
    last.map(|i| line[i + 1..].trim().to_string()).unwrap_or_default()
}

fn path_of(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or("").to_ascii_lowercase()
}

fn classify(url: &str) -> Option<VodKind> {
    let path = path_of(url);
    if path.contains("/series/") {
        return Some(VodKind::Show);
    }
    if path.contains("/movie/") {
        return Some(VodKind::Movie);
    }
    let ext = path.rsplit('.').next().unwrap_or("");
    VIDEO_EXTS.contains(&ext).then_some(VodKind::Movie)
}

pub fn parse_m3u(text: &str, playlist_id: &str) -> Loaded {
    let mut channels = Vec::new();
    let mut vod = Vec::new();
    let mut epg_url = String::new();
    let mut info: Option<String> = None;
    let mut ext_group = String::new();

    for raw in text.lines() {
        let line = raw.trim().trim_start_matches('\u{feff}');
        if line.is_empty() {
            continue;
        }
        if line.starts_with("#EXTM3U") {
            let list = attrs(line);
            epg_url = [attr(&list, "url-tvg"), attr(&list, "x-tvg-url")]
                .iter()
                .find(|s| !s.is_empty())
                .map(|s| s.split(',').next().unwrap_or("").trim().to_string())
                .filter(|s| util::is_web_url(s))
                .unwrap_or_default();
        } else if line.starts_with("#EXTINF") {
            info = Some(line.to_string());
            ext_group.clear();
        } else if let Some(g) = line.strip_prefix("#EXTGRP:") {
            ext_group = g.trim().to_string();
        } else if line.starts_with('#') {
            continue;
        } else {
            let Some(inf) = info.take() else { continue };
            let list = attrs(&inf);
            let name = {
                let n = extinf_name(&inf);
                if n.is_empty() { attr(&list, "tvg-name").to_string() } else { n }
            };
            let group = match attr(&list, "group-title") {
                "" if ext_group.is_empty() => "Ungrouped".to_string(),
                "" => ext_group.clone(),
                g => g.to_string(),
            };
            let logo = attr(&list, "tvg-logo").to_string();
            if let Some(kind) = classify(line) {
                vod.push(VodItem {
                    id: format!("{playlist_id}:{}", util::sha256_hex(line)),
                    title: name,
                    group,
                    kind,
                    poster: logo,
                    url: line.to_string(),
                    playlist_id: playlist_id.to_string(),
                    ..Default::default()
                });
                continue;
            }
            let catchup_kind = match attr(&list, "catchup") {
                "" => attr(&list, "tvg-rec"),
                c => c,
            };
            let catchup_days = [attr(&list, "catchup-days"), attr(&list, "timeshift")]
                .iter()
                .find_map(|s| s.parse::<u32>().ok())
                .unwrap_or(0);
            let catchup = (!catchup_kind.is_empty() || catchup_days > 0).then(|| Catchup {
                kind: if catchup_kind.is_empty() { "default".into() } else { catchup_kind.into() },
                days: catchup_days.max(1),
                source: attr(&list, "catchup-source").to_string(),
                offset: 0,
            });
            let number = attr(&list, "tvg-chno")
                .parse()
                .unwrap_or(channels.len() as u32 + 1);
            channels.push(Channel {
                key: format!("{playlist_id}:{}", util::sha256_hex(&format!("{name}|{line}"))),
                name,
                number,
                group,
                logo,
                url: line.to_string(),
                tvg_id: attr(&list, "tvg-id").to_string(),
                provider_tvg_id: String::new(),
                catchup,
                playlist_id: playlist_id.to_string(),
            });
        }
    }
    Loaded { channels, vod, epg_url, expires: None, max_connections: None }
}

fn base_url(server: &str) -> String {
    server.trim().trim_end_matches('/').to_string()
}

fn val_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn categories(v: &Value) -> std::collections::HashMap<String, String> {
    v.as_array()
        .map(|a| {
            a.iter()
                .map(|c| (val_str(c, "category_id"), val_str(c, "category_name")))
                .collect()
        })
        .unwrap_or_default()
}

/// The channel's id on an Xtream server: the last part of its address, without the
/// file ending. -1 when that isn't a number, which matches nothing.
fn stream_id_of(url: &str) -> i64 {
    let last = url.rsplit('/').next().unwrap_or(url);
    let stem = last.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(last);
    stem.parse().unwrap_or(-1)
}

/// Replay days for each stream id. A stream that doesn't list any counts as 0.
fn catchup_days(list: &Value) -> std::collections::HashMap<i64, u32> {
    list.as_array()
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    let id = val_str(row, "stream_id").parse().ok()?;
                    Some((id, val_str(row, "tv_archive_duration").parse().unwrap_or(0)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Xtream's replay: a channel has replay only if its stream lists more than 0 archive
/// days. Otherwise replay is off. An empty list means nothing is known, so nothing changes.
fn apply_catchup_days(
    channels: &mut [Channel],
    indices: &[usize],
    days: &std::collections::HashMap<i64, u32>,
    source_for: impl Fn(i64) -> String,
) {
    if days.is_empty() {
        return;
    }
    for &i in indices {
        let channel = &mut channels[i];
        let id = stream_id_of(&channel.url);
        channel.catchup = match days.get(&id).copied().unwrap_or(0) {
            0 => None,
            days => Some(Catchup { kind: "xc".into(), days, source: source_for(id), offset: 0 }),
        };
    }
}

/// The replay lookup is skipped when the playlist already gives any of these channels replay.
fn needs_replay_lookup(channels: &[Channel], indices: &[usize]) -> bool {
    !indices.iter().any(|&i| channels[i].catchup.as_ref().is_some_and(|c| c.days > 0))
}

/// The server and login inside one channel's address: server/[live/]user/password/id.
fn xtream_parts(url: &str) -> Option<(String, String, String)> {
    let (scheme, rest) = url.split_once("://")?;
    let mut pieces = rest.split('/');
    let host = pieces.next()?;
    let mut path: Vec<&str> = pieces.collect();
    if path.first() == Some(&"live") {
        path.remove(0);
    }
    if path.len() != 3 || stream_id_of(path[2]) < 0 {
        return None;
    }
    Some((format!("{scheme}://{host}"), path[0].to_string(), path[1].to_string()))
}

/// The account's end date and connection limit. No answer means the login check failed.
fn xtream_login(base: &str, u: &str, p: &str, ua: &str) -> Option<(Option<i64>, Option<i64>)> {
    let answer = util::get_json(&format!("{base}/player_api.php?username={u}&password={p}"), &[("User-Agent", ua)]).ok()?;
    let user = answer.get("user_info")?;
    Some((val_str(user, "exp_date").parse().ok(), val_str(user, "max_connections").parse().ok()))
}

/// The server and login inside an Xtream-style M3U address, still in their encoded form.
fn xtream_params_of(url: &str) -> Option<(String, String, String)> {
    let (path, query) = url.split_once('?')?;
    let base = path.strip_suffix("/get.php")?;
    let value = |name: &str| {
        query
            .split('&')
            .find_map(|pair| pair.strip_prefix(name)?.strip_prefix('='))
            .filter(|v| !v.is_empty())
            .map(str::to_string)
    };
    Some((base.to_string(), value("username")?, value("password")?))
}

/// Fills in an M3U from Xtream servers: group the channels by server,
/// check each login, keep the account details when there's only one server, then look up replay.
/// Any step that fails leaves the playlist as it was.
fn enrich_xtream_m3u(loaded: &mut Loaded, url: &str, ua: &str) {
    let mut servers: std::collections::BTreeMap<(String, String, String), Vec<usize>> = Default::default();
    for (i, channel) in loaded.channels.iter().enumerate() {
        if let Some(parts) = xtream_parts(&channel.url) {
            servers.entry(parts).or_default().push(i);
        }
    }
    if servers.is_empty() {
        if let Some(parts) = xtream_params_of(url) {
            servers.insert(parts, (0..loaded.channels.len()).collect());
        }
    }
    let single = servers.len() == 1;
    // A limit, so one odd playlist can't trigger endless logins.
    for ((base, u, p), indices) in servers.iter().take(8) {
        let Some((expires, max_connections)) = xtream_login(base, u, p, ua) else { continue };
        if single {
            loaded.expires = expires;
            loaded.max_connections = max_connections;
        }
        if !needs_replay_lookup(&loaded.channels, indices) {
            continue;
        }
        let address = format!("{base}/player_api.php?username={u}&password={p}&action=get_live_streams");
        if let Ok(list) = util::get_json(&address, &[("User-Agent", ua)]) {
            apply_catchup_days(&mut loaded.channels, indices, &catchup_days(&list), |id| {
                format!("{base}/timeshift/{u}/{p}/{{duration}}/{{start}}/{id}.ts")
            });
        }
    }
}

fn load_xtream(server: &str, user: &str, pass: &str, pid: &str, ua: &str, extension: &str) -> Result<Loaded, String> {
    let base = base_url(server);
    if !util::is_web_url(&base) {
        return Err("the server address must start with http:// or https://".into());
    }
    let (u, p) = (util::percent_encode(user), util::percent_encode(pass));
    let api = |action: &str| {
        util::get_json(
            &format!("{base}/player_api.php?username={u}&password={p}&action={action}"),
            &[("User-Agent", ua)],
        )
    };
    let live_cat = categories(&api("get_live_categories")?);
    let vod_cat = categories(&api("get_vod_categories").unwrap_or(Value::Null));
    let series_cat = categories(&api("get_series_categories").unwrap_or(Value::Null));
    let group = |map: &std::collections::HashMap<String, String>, v: &Value| {
        map.get(&val_str(v, "category_id")).cloned().unwrap_or_else(|| "Ungrouped".to_string())
    };

    let mut channels = Vec::new();
    let live = api("get_live_streams")?;
    for (i, s) in live.as_array().cloned().unwrap_or_default().iter().enumerate() {
        let id = val_str(s, "stream_id");
        channels.push(Channel {
            key: format!("{pid}:{id}"),
            name: val_str(s, "name"),
            number: val_str(s, "num").parse().unwrap_or(i as u32 + 1),
            group: group(&live_cat, s),
            logo: val_str(s, "stream_icon"),
            url: format!("{base}/live/{u}/{p}/{id}.{extension}"),
            tvg_id: val_str(s, "epg_channel_id"),
            provider_tvg_id: String::new(),
            catchup: None,
            playlist_id: pid.to_string(),
        });
    }
    let everyone: Vec<usize> = (0..channels.len()).collect();
    apply_catchup_days(&mut channels, &everyone, &catchup_days(&live), |id| {
        format!("{base}/timeshift/{u}/{p}/{{duration}}/{{start}}/{id}.ts")
    });

    let mut vod = Vec::new();
    for s in api("get_vod_streams").unwrap_or(Value::Null).as_array().cloned().unwrap_or_default() {
        let id = val_str(&s, "stream_id");
        let ext = match val_str(&s, "container_extension") {
            e if e.is_empty() => "mp4".to_string(),
            e => e,
        };
        vod.push(VodItem {
            id: format!("{pid}:m{id}"),
            title: val_str(&s, "name"),
            group: group(&vod_cat, &s),
            kind: VodKind::Movie,
            poster: val_str(&s, "stream_icon"),
            rating: val_str(&s, "rating"),
            url: format!("{base}/movie/{u}/{p}/{id}.{ext}"),
            playlist_id: pid.to_string(),
            tmdb_id: tmdb_of(&s),
            ..Default::default()
        });
    }
    for s in api("get_series").unwrap_or(Value::Null).as_array().cloned().unwrap_or_default() {
        vod.push(VodItem {
            id: format!("{pid}:s{}", val_str(&s, "series_id")),
            title: val_str(&s, "name"),
            group: group(&series_cat, &s),
            kind: VodKind::Show,
            poster: val_str(&s, "cover"),
            description: val_str(&s, "plot"),
            year: val_str(&s, "releaseDate"),
            rating: val_str(&s, "rating"),
            playlist_id: pid.to_string(),
            tmdb_id: tmdb_of(&s),
            ..Default::default()
        });
    }
    let (expires, max_connections) = xtream_login(&base, &u, &p, ua).unwrap_or((None, None));
    Ok(Loaded {
        channels,
        vod,
        expires,
        max_connections,
        epg_url: format!("{base}/xmltv.php?username={u}&password={p}"),
    })
}

/// The TMDB id many Xtream panels give with each movie and show, as "tmdb" or "tmdb_id", text or number.
fn tmdb_of(v: &Value) -> Option<u64> {
    ["tmdb", "tmdb_id"].iter().find_map(|k| val_str(v, k).trim().parse::<u64>().ok()).filter(|n| *n > 0)
}

/// One episode of a provider show.
#[derive(Clone, Debug, Default)]
pub struct ProviderEpisode {
    pub season: u32,
    pub number: u32,
    pub title: String,
    pub url: String,
}

pub fn xtream_episodes(
    server: &str,
    user: &str,
    pass: &str,
    series_id: &str,
) -> Result<Vec<ProviderEpisode>, String> {
    let base = base_url(server);
    let (u, p) = (util::percent_encode(user), util::percent_encode(pass));
    let info = util::get_json(
        &format!(
            "{base}/player_api.php?username={u}&password={p}&action=get_series_info&series_id={}",
            util::percent_encode(series_id)
        ),
        &[],
    )?;
    let mut out = Vec::new();
    if let Some(seasons) = info.get("episodes").and_then(Value::as_object) {
        for (season, list) in seasons {
            for e in list.as_array().cloned().unwrap_or_default() {
                let ext = val_str(&e, "container_extension");
                out.push(ProviderEpisode {
                    season: season.parse().unwrap_or(0),
                    number: val_str(&e, "episode_num").parse().unwrap_or(0),
                    title: val_str(&e, "title"),
                    url: format!("{base}/series/{u}/{p}/{}.{ext}", val_str(&e, "id")),
                });
            }
        }
    }
    out.sort_by_key(|e| (e.season, e.number));
    Ok(out)
}

// --- Stalker Portal ---

fn stalker_endpoint(portal: &str) -> String {
    let base = base_url(portal);
    if base.ends_with(".php") {
        base
    } else {
        format!("{}/portal.php", base.trim_end_matches("/c"))
    }
}

fn stalker_call(endpoint: &str, query: &str, mac: &str, token: &str) -> Result<Value, String> {
    let cookie = format!("mac={}; stb_lang=en; timezone=UTC", util::percent_encode(mac));
    let auth = format!("Bearer {token}");
    let url = format!("{endpoint}?{query}&JsHttpRequest=1-xml");
    let mut headers = vec![("Cookie", cookie.as_str())];
    if !token.is_empty() {
        headers.push(("Authorization", auth.as_str()));
    }
    let value = util::get_json(&url, &headers)?;
    Ok(value.get("js").cloned().unwrap_or(Value::Null))
}

/// The optional details a Stalker portal may ask for.
#[derive(Clone, Default)]
pub struct StalkerExtras {
    pub username: String,
    pub password: String,
    pub device_id: String,
    pub device_id2: String,
    pub serial: String,
}

impl StalkerExtras {
    pub fn of(playlist: &Playlist) -> StalkerExtras {
        let get = |name: &str| crate::options::playlist_opt(playlist, name);
        StalkerExtras {
            username: get("stalker_user"),
            password: get("stalker_pass"),
            device_id: get("device_id"),
            device_id2: get("device_id2"),
            serial: get("serial"),
        }
    }
}

fn stalker_token(endpoint: &str, mac: &str, extras: &StalkerExtras) -> Result<String, String> {
    let js = stalker_call(endpoint, "type=stb&action=handshake&token=", mac, "")?;
    let token = val_str(&js, "token");
    if token.is_empty() {
        return Err("the portal refused this device address".into());
    }
    let profile = format!(
        "type=stb&action=get_profile&sn={}&device_id={}&device_id2={}",
        util::percent_encode(&extras.serial),
        util::percent_encode(&extras.device_id),
        util::percent_encode(&extras.device_id2),
    );
    let _ = stalker_call(endpoint, &profile, mac, &token);
    if !extras.username.is_empty() {
        let login = format!("type=stb&action=do_auth&login={}&password={}", util::percent_encode(&extras.username), util::percent_encode(&extras.password));
        let _ = stalker_call(endpoint, &login, mac, &token);
    }
    Ok(token)
}

fn load_stalker(portal: &str, mac: &str, pid: &str, extras: &StalkerExtras) -> Result<Loaded, String> {
    let endpoint = stalker_endpoint(portal);
    if !util::is_web_url(&endpoint) {
        return Err("the portal address must start with http:// or https://".into());
    }
    let token = stalker_token(&endpoint, mac, extras)?;
    let genres = stalker_call(&endpoint, "type=itv&action=get_genres", mac, &token)?;
    let genre_names: std::collections::HashMap<String, String> = genres
        .as_array()
        .map(|a| a.iter().map(|g| (val_str(g, "id"), val_str(g, "title"))).collect())
        .unwrap_or_default();
    let list = stalker_call(&endpoint, "type=itv&action=get_all_channels", mac, &token)?;
    let rows = list.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
    let channels = rows
        .iter()
        .enumerate()
        .map(|(i, c)| Channel {
            key: format!("{pid}:{}", val_str(c, "id")),
            name: val_str(c, "name"),
            number: val_str(c, "number").parse().unwrap_or(i as u32 + 1),
            group: genre_names
                .get(&val_str(c, "tv_genre_id"))
                .cloned()
                .unwrap_or_else(|| "Ungrouped".to_string()),
            logo: val_str(c, "logo"),
            url: val_str(c, "cmd"),
            tvg_id: val_str(c, "xmltv_id"),
            provider_tvg_id: String::new(),
            catchup: None,
            playlist_id: pid.to_string(),
        })
        .collect();
    Ok(Loaded { channels, vod: Vec::new(), epg_url: String::new(), expires: None, max_connections: None })
}

/// Stalker hands out a short-lived address only when a channel is about to play.
pub fn stalker_stream(portal: &str, mac: &str, cmd: &str, extras: &StalkerExtras) -> Result<String, String> {
    let endpoint = stalker_endpoint(portal);
    let token = stalker_token(&endpoint, mac, extras)?;
    let js = stalker_call(
        &endpoint,
        &format!("type=itv&action=create_link&cmd={}", util::percent_encode(cmd)),
        mac,
        &token,
    )?;
    let raw = val_str(&js, "cmd");
    Ok(raw.rsplit(' ').next().unwrap_or("").to_string())
}

/// Loads a playlist and applies its own settings: what to include, and how catch-up works.
pub fn load(playlist: &Playlist, default_ua: &str) -> Result<Loaded, String> {
    let mut loaded = load_raw(playlist, default_ua)?;
    let get = |name: &str| crate::options::playlist_opt(playlist, name);
    if get("include_tv") == "0" {
        loaded.channels.clear();
    }
    if get("include_vod") == "0" {
        loaded.vod.clear();
    }
    apply_catchup(&mut loaded.channels, &get("catchup_type"), get("catchup_days").parse().ok(), crate::options::offset_seconds(&get("catchup_offset")));
    Ok(loaded)
}

/// The playlist's Catch-up page, applied over what the provider says about each channel.
pub fn apply_catchup(channels: &mut [Channel], kind: &str, days: Option<u32>, offset: i64) {
    for channel in channels.iter_mut() {
        match kind {
            "None" => channel.catchup = None,
            "Flussonic" => {
                if let Some(c) = channel.catchup.as_mut() {
                    c.kind = "flussonic".into();
                    c.source.clear();
                }
            }
            _ => {}
        }
        if let Some(c) = channel.catchup.as_mut() {
            if let Some(days) = days {
                c.days = days;
            }
            c.offset = offset;
        }
    }
}

fn load_raw(playlist: &Playlist, default_ua: &str) -> Result<Loaded, String> {
    let ua = if playlist.user_agent.is_empty() { default_ua } else { &playlist.user_agent };
    match &playlist.kind {
        PlaylistKind::M3u { url } => {
            let text = if util::is_web_url(url) {
                util::get_text(url, &[("User-Agent", ua)], 256 * MB)?
            } else if playlist.managed {
                return Err("an administrator's playlist must be a web address".into());
            } else {
                let bytes = std::fs::read(url.trim())
                    .map_err(|_| "that playlist file couldn't be opened".to_string())?;
                String::from_utf8_lossy(&util::maybe_gunzip(bytes, 256 * MB)).into_owned()
            };
            if !text.trim_start_matches('\u{feff}').trim_start().starts_with("#EXT") {
                return Err("that doesn't look like an M3U playlist".into());
            }
            let mut loaded = parse_m3u(&text, &playlist.id);
            if util::is_web_url(url) {
                enrich_xtream_m3u(&mut loaded, url, ua);
            }
            Ok(loaded)
        }
        PlaylistKind::Xtream { server, username, password } => {
            let extension = if crate::options::playlist_opt(playlist, "output") == "HLS" { "m3u8" } else { "ts" };
            load_xtream(server, username, password, &playlist.id, ua, extension)
        }
        PlaylistKind::Stalker { portal, mac } => load_stalker(portal, mac, &playlist.id, &StalkerExtras::of(playlist)),
        PlaylistKind::Dispatcharr { server, username, password, api_key } => {
            let profile = crate::options::playlist_opt(playlist, "profile");
            let login = crate::dispatcharr::Login { server, username, password, api_key, profile: &profile };
            crate::dispatcharr::load(&login, &playlist.id, ua)
        }
    }
}

/// True for playlists whose movies and shows are read on their own after the channels (`load_library`).
pub fn library_comes_later(playlist: &Playlist) -> bool {
    matches!(playlist.kind, PlaylistKind::Dispatcharr { .. })
}

/// The movies and shows of a playlist whose library comes after its channels.
pub fn load_library(playlist: &Playlist, ua: &str) -> Result<Vec<VodItem>, String> {
    match &playlist.kind {
        PlaylistKind::Dispatcharr { server, username, password, api_key } => {
            let login = crate::dispatcharr::Login { server, username, password, api_key, profile: "" };
            crate::dispatcharr::load_library(&login, &playlist.id, ua)
        }
        _ => Ok(Vec::new()),
    }
}

/// A provider show's episodes, from Xtream or Dispatcharr. None for playlists that list no episodes.
pub fn provider_episodes(playlist: &Playlist, series_id: &str, ua: &str) -> Option<Result<Vec<ProviderEpisode>, String>> {
    match &playlist.kind {
        PlaylistKind::Xtream { server, username, password } => Some(xtream_episodes(server, username, password, series_id)),
        PlaylistKind::Dispatcharr { server, username, password, api_key } => {
            let login = crate::dispatcharr::Login { server, username, password, api_key, profile: "" };
            Some(crate::dispatcharr::episodes(&login, series_id, ua))
        }
        _ => None,
    }
}

/// Builds the address that replays a past program, from the playlist's template.
pub fn catchup_url(channel: &Channel, program: &Program) -> Option<String> {
    let c = channel.catchup.as_ref()?;
    let shifted = Program { start: program.start + c.offset, ..program.clone() };
    let program = &shifted;
    let duration_min = ((program.stop - program.start).max(60) / 60).to_string();
    let start_fmt = chrono::DateTime::from_timestamp(program.start, 0)?;
    let stop_fmt = chrono::DateTime::from_timestamp(program.stop, 0)?;
    if c.kind == "xc" {
        let compact = start_fmt.format("%Y-%m-%d:%H-%M").to_string();
        return Some(c.source.replace("{duration}", &duration_min).replace("{start}", &compact));
    }
    let template = if !c.source.is_empty() {
        c.source.clone()
    } else if c.kind == "flussonic" || c.kind == "fs" {
        let base = channel.url.rsplit_once('/')?.0;
        format!("{base}/timeshift_abs-{{utc}}.m3u8")
    } else {
        let sep = if channel.url.contains('?') { '&' } else { '?' };
        format!("{}{sep}utc={{utc}}&lutc={{lutc}}", channel.url)
    };
    let filled = template
        .replace("${start}", &program.start.to_string())
        .replace("${end}", &program.stop.to_string())
        .replace("${timestamp}", &util::now_ts().to_string())
        .replace("${duration}", &(program.stop - program.start).to_string())
        .replace("{utc}", &program.start.to_string())
        .replace("{lutc}", &util::now_ts().to_string())
        .replace("{utcend}", &program.stop.to_string())
        .replace("{duration}", &duration_min)
        .replace("{Y}", &start_fmt.format("%Y").to_string())
        .replace("{m}", &start_fmt.format("%m").to_string())
        .replace("{d}", &start_fmt.format("%d").to_string())
        .replace("{H}", &start_fmt.format("%H").to_string())
        .replace("{M}", &start_fmt.format("%M").to_string())
        .replace("{S}", &start_fmt.format("%S").to_string())
        .replace("{stop}", &stop_fmt.timestamp().to_string());
    if filled.starts_with("http") {
        Some(filled)
    } else if filled.starts_with('?') || filled.starts_with('&') {
        let sep = if channel.url.contains('?') { '&' } else { '?' };
        Some(format!("{}{sep}{}", channel.url, &filled[1..]))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "#EXTM3U url-tvg=\"https://example.com/guide.xml.gz\"\n\
#EXTINF:-1 tvg-id=\"one.example\" tvg-logo=\"https://example.com/1.png\" group-title=\"News, World\" catchup=\"default\" catchup-days=\"3\",News, One\n\
https://example.com/live/1.m3u8\n\
#EXTINF:-1 group-title=\"Films\",A Film\n\
https://example.com/movie/u/p/5.mkv\n\
#EXTINF:-1,Plain\n\
#EXTGRP:Extras\n\
https://example.com/live/2.ts\n";

    #[test]
    fn reads_channels_films_and_guide_address() {
        let loaded = parse_m3u(SAMPLE, "p");
        assert_eq!(loaded.epg_url, "https://example.com/guide.xml.gz");
        assert_eq!(loaded.channels.len(), 2);
        assert_eq!(loaded.channels[0].name, "One");
        assert_eq!(loaded.channels[0].group, "News, World");
        assert_eq!(loaded.channels[0].tvg_id, "one.example");
        assert_eq!(loaded.channels[0].catchup.as_ref().unwrap().days, 3);
        assert_eq!(loaded.channels[1].group, "Extras");
        assert_eq!(loaded.vod.len(), 1);
        assert_eq!(loaded.vod[0].kind, VodKind::Movie);
    }

    fn xtream_channel(url: &str) -> Channel {
        Channel {
            url: url.into(),
            catchup: Some(Catchup { kind: "default".into(), days: 9, source: String::new(), offset: 0 }),
            ..Default::default()
        }
    }

    #[test]
    fn replay_needs_more_than_zero_archive_days() {
        let list: Value = serde_json::json!([
            {"stream_id": 101, "tv_archive_duration": "3"},
            {"stream_id": "102", "tv_archive_duration": 0},
            {"stream_id": 103},
        ]);
        let days = catchup_days(&list);
        let mut channels = vec![
            xtream_channel("http://s/live/u/p/101.ts"),
            xtream_channel("http://s/live/u/p/102.ts"),
            xtream_channel("http://s/live/u/p/103.m3u8"),
            xtream_channel("http://s/live/u/p/104"),
            xtream_channel("http://s/live/u/p/news.ts"),
        ];
        apply_catchup_days(&mut channels, &[0, 1, 2, 3, 4], &days, |id| format!("x/{id}"));
        let first = channels[0].catchup.as_ref().unwrap();
        assert_eq!((first.days, first.source.as_str(), first.kind.as_str()), (3, "x/101", "xc"));
        assert!(channels[1..].iter().all(|c| c.catchup.is_none()));
    }

    /// Tries a real account. Runs only on request, with its login in environment variables,
    /// so no login is ever stored in this project.
    #[test]
    #[ignore]
    fn live_xtream_account() {
        let (Ok(host), Ok(user), Ok(pass)) = (
            std::env::var("CB_XTREAM_HOST"),
            std::env::var("CB_XTREAM_USER"),
            std::env::var("CB_XTREAM_PASS"),
        ) else {
            println!("no test account set, skipped");
            return;
        };
        let loaded = load_xtream(&host, &user, &pass, "live", "Channelboard-test", "ts").unwrap();
        let replay = loaded.channels.iter().filter(|c| c.catchup.is_some()).count();
        let movies = loaded.vod.iter().filter(|v| v.kind == VodKind::Movie).count();
        println!(
            "xtream: {} channels, {replay} with replay, {movies} movies, {} shows",
            loaded.channels.len(),
            loaded.vod.len() - movies
        );
        assert!(!loaded.channels.is_empty());
        assert!(loaded.channels.iter().all(|c| util::is_safe_stream_url(&c.url)));
        let epg = crate::epg::fetch(&loaded.epg_url, 1).unwrap();
        let matched = loaded.channels.iter().filter(|c| epg.for_channel(&c.tvg_id, &c.name).is_some()).count();
        println!("guide: {} listings, {matched} channels matched", epg.programs.len());
        println!("account: expiry known {}, max connections {:?}", loaded.expires.is_some(), loaded.max_connections);
    }

    #[test]
    fn an_empty_replay_list_changes_nothing() {
        let mut channels = vec![xtream_channel("http://s/live/u/p/101.ts")];
        apply_catchup_days(&mut channels, &[0], &Default::default(), |_| String::new());
        assert_eq!(channels[0].catchup.as_ref().unwrap().days, 9);
    }

    #[test]
    fn a_playlist_with_replay_skips_the_lookup() {
        let with = vec![xtream_channel("http://s/u/p/1.ts")];
        let without = vec![Channel { url: "http://s/u/p/2.ts".into(), ..Default::default() }];
        assert!(!needs_replay_lookup(&with, &[0]));
        assert!(needs_replay_lookup(&without, &[0]));
    }

    #[test]
    fn channel_addresses_reveal_their_server() {
        let live = xtream_parts("http://s:80/live/a/b/12.ts").unwrap();
        assert_eq!(live, ("http://s:80".to_string(), "a".to_string(), "b".to_string()));
        assert!(xtream_parts("http://s:80/a/b/12").is_some());
        assert!(xtream_parts("http://s/news/index.m3u8").is_none());
    }

    #[test]
    fn xtream_style_addresses_are_recognised() {
        let parsed = xtream_params_of("http://s:80/get.php?username=a&password=b&type=m3u_plus").unwrap();
        assert_eq!(parsed, ("http://s:80".to_string(), "a".to_string(), "b".to_string()));
        assert!(xtream_params_of("http://s/list.m3u?username=a&password=b").is_none());
        assert!(xtream_params_of("http://s/get.php?username=a").is_none());
    }

    #[test]
    fn replay_address_fills_the_template() {
        let channel = Channel {
            url: "https://e.com/a.m3u8".into(),
            catchup: Some(Catchup { kind: "default".into(), days: 1, source: String::new(), offset: 0 }),
            ..Default::default()
        };
        let program = Program { start: 1000, stop: 4600, ..Default::default() };
        let url = catchup_url(&channel, &program).unwrap();
        assert!(url.starts_with("https://e.com/a.m3u8?utc=1000&lutc="));
    }
}
