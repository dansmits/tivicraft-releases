//! Reads a playlist straight from a Dispatcharr server through its own API (`/api/swagger/` on the server),
//! instead of through its M3U or Xtream outputs.
//!
//! Sign-in is a username and password (exchanged for a 30-minute token, enough for one load) or a personal
//! API key, sent as `X-API-Key`. Channels come from `/api/channels/channels/` page by page, with the names,
//! numbers, groups and logos as Dispatcharr shows them after its overrides. Each plays through Dispatcharr's
//! own stream proxy, `/proxy/ts/stream/<uuid>`.
//!
//! The guide is Dispatcharr's XMLTV output, `/output/epg`. It names each channel by its number, because the
//! guide ids Dispatcharr keeps aren't unique: its dummy guides give every "NBA 01: No Game Today" slot the
//! same id. So a channel's `tvg_id` here is its number, and its own guide id is kept in `provider_tvg_id`
//! for the Sports hub, which finds event channels by it ("teamarr-event-401909989").
//!
//! Movies and series come from `/api/vod/movies/` and `/api/vod/series/`, asked for one VOD category at a
//! time so each title gets its group (the lists themselves don't name it). Dispatcharr answers at most 100 a
//! page, so a large library is several hundred requests; a few run at once. Each title carries the provider's
//! TMDB id, which is how VOD finds the same title among the add-ons. Episodes are only known once Dispatcharr
//! has asked the provider (`/api/vod/series/<id>/provider-info/?include_episodes=true`), so they're fetched
//! when a show is opened. Movies and episodes play from `/proxy/vod/movie/<uuid>` and `/proxy/vod/episode/<uuid>`.

use crate::model::*;
use crate::playlist::{Loaded, ProviderEpisode};
use crate::util;
use serde_json::{json, Value};
use std::collections::HashMap;

/// A limit of this app's own, so a server that never stops answering "next" can't keep a load going.
const MAX_PAGES: u32 = 200;
const PAGE_SIZE: u32 = 500;

pub struct Login<'a> {
    pub server: &'a str,
    pub username: &'a str,
    pub password: &'a str,
    pub api_key: &'a str,
    /// A channel profile's name, to load only the channels it enables. Empty for every channel.
    pub profile: &'a str,
}

fn base_url(server: &str) -> String {
    let trimmed = server.trim().trim_end_matches('/');
    // People often paste the address of the API's own page.
    let trimmed = trimmed.strip_suffix("/api/swagger").unwrap_or(trimmed);
    trimmed.strip_suffix("/api").unwrap_or(trimmed).to_string()
}

fn val_str(v: &Value, key: &str) -> String {
    match v.get(key) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// The value Dispatcharr shows after its overrides ("effective_name"), or the plain one.
fn effective(v: &Value, key: &str) -> String {
    let e = val_str(v, &format!("effective_{key}"));
    if e.is_empty() { val_str(v, key) } else { e }
}

/// A channel number as Dispatcharr writes it in its guide: "7501" for 7501.0, "2.5" stays "2.5".
pub fn number_text(raw: &str) -> String {
    match raw.trim().parse::<f64>() {
        Ok(n) if n.fract() == 0.0 && n.abs() < 1e12 => format!("{}", n as i64),
        Ok(n) => format!("{n}"),
        Err(_) => raw.trim().to_string(),
    }
}

fn auth_header(login: &Login, base: &str, ua: &str) -> Result<(&'static str, String), String> {
    if !login.api_key.trim().is_empty() {
        return Ok(("X-API-Key", login.api_key.trim().to_string()));
    }
    if login.username.trim().is_empty() {
        return Err("enter a username and password, or an API key".into());
    }
    let body = json!({"username": login.username.trim(), "password": login.password}).to_string();
    let reply = util::post_body(&format!("{base}/api/accounts/token/"), &[("User-Agent", ua)], "application/json", body.as_bytes())
        .map_err(|e| match e.as_str() {
            _ if e.contains("error 401") || e.contains("error 400") => "Dispatcharr didn't accept that username and password".to_string(),
            _ if e.contains("error 404") => "that address doesn't answer like a Dispatcharr server".to_string(),
            _ => e,
        })?;
    let token = val_str(&reply, "access");
    if token.is_empty() {
        return Err("Dispatcharr didn't give a sign-in token".into());
    }
    Ok(("Authorization", format!("Bearer {token}")))
}

/// The server's answer for a page of a list: either DRF's `{count, next, results}` or a plain array.
fn page_items(page: &Value) -> (Vec<Value>, bool) {
    match page {
        Value::Array(items) => (items.clone(), false),
        Value::Object(o) => {
            let items = o.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
            let more = o.get("next").is_some_and(|n| n.as_str().is_some_and(|s| !s.is_empty()));
            (items, more)
        }
        _ => (Vec::new(), false),
    }
}

/// Turns Dispatcharr's channels into this app's. Hidden channels are left out, as Dispatcharr's own outputs do.
pub fn channels_from(items: &[Value], groups: &HashMap<String, String>, base: &str, pid: &str) -> Vec<Channel> {
    let mut out = Vec::new();
    for (i, c) in items.iter().enumerate() {
        if c.get("hidden_from_output").and_then(Value::as_bool) == Some(true) {
            continue;
        }
        let uuid = val_str(c, "uuid");
        if uuid.is_empty() || !uuid.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-') {
            continue;
        }
        let number = number_text(&effective(c, "channel_number"));
        let group_id = effective(c, "channel_group_id");
        let logo_id = effective(c, "logo_id");
        out.push(Channel {
            key: format!("{pid}:{uuid}"),
            name: effective(c, "name"),
            number: number.parse::<f64>().ok().filter(|n| *n >= 0.0).map(|n| n as u32).unwrap_or(i as u32 + 1),
            group: groups.get(&group_id).cloned().unwrap_or_else(|| "Default".to_string()),
            logo: if logo_id.is_empty() { String::new() } else { format!("{base}/api/channels/logos/{logo_id}/cache/") },
            url: format!("{base}/proxy/ts/stream/{uuid}"),
            tvg_id: number,
            provider_tvg_id: effective(c, "tvg_id"),
            catchup: None,
            playlist_id: pid.to_string(),
        });
    }
    out
}

pub fn load(login: &Login, pid: &str, ua: &str) -> Result<Loaded, String> {
    let base = base_url(login.server);
    if !util::is_web_url(&base) {
        return Err("the server address must start with http:// or https://".into());
    }
    let (name, value) = auth_header(login, &base, ua)?;
    let headers = [("User-Agent", ua), (name, value.as_str())];
    let get = |path: &str| {
        util::get_json(&format!("{base}{path}"), &headers).map_err(|e| {
            if e.contains("error 403") {
                // A Streamer account signs in, but Dispatcharr keeps its channel lists for Standard users and up.
                "this Dispatcharr account can't list channels: it needs to be a Standard user or an admin".to_string()
            } else if e.contains("error 401") {
                if login.api_key.trim().is_empty() {
                    "Dispatcharr refused this account".to_string()
                } else {
                    "Dispatcharr didn't accept that API key".to_string()
                }
            } else {
                e
            }
        })
    };

    let mut profile_query = String::new();
    let mut epg_url = format!("{base}/output/epg");
    let profile = login.profile.trim();
    if !profile.is_empty() {
        let profiles = get("/api/channels/profiles/")?;
        let (list, _) = page_items(&profiles);
        let found = list.iter().find(|p| val_str(p, "name").eq_ignore_ascii_case(profile));
        let Some(found) = found else { return Err(format!("Dispatcharr has no channel profile named \"{profile}\"")) };
        profile_query = format!("&channel_profile_id={}", val_str(found, "id"));
        epg_url = format!("{base}/output/epg/{}", util::percent_encode(&val_str(found, "name")));
    }

    let mut groups = HashMap::new();
    for g in page_items(&get("/api/channels/groups/")?).0 {
        groups.insert(val_str(&g, "id"), val_str(&g, "name"));
    }

    let mut items = Vec::new();
    for page in 1..=MAX_PAGES {
        let answer = get(&format!("/api/channels/channels/?page={page}&page_size={PAGE_SIZE}&ordering=channel_number{profile_query}"))?;
        let (list, more) = page_items(&answer);
        let empty = list.is_empty();
        items.extend(list);
        if !more || empty {
            break;
        }
    }
    let channels = channels_from(&items, &groups, &base, pid);
    if channels.is_empty() {
        return Err("Dispatcharr has no channels for this account".into());
    }
    // How many streams this account may play at once, when Dispatcharr sets a limit.
    let max_connections = get("/api/accounts/users/me/").ok().and_then(|me| me.get("stream_limit").and_then(Value::as_i64)).filter(|n| *n > 0);
    // Movies and shows take minutes on a large library, so they're read afterwards by `load_library`.
    Ok(Loaded { channels, vod: Vec::new(), epg_url, expires: None, max_connections })
}

/// The movies and shows, read after the channels so the guide isn't kept waiting.
pub fn load_library(login: &Login, pid: &str, ua: &str) -> Result<Vec<VodItem>, String> {
    let base = base_url(login.server);
    let (name, value) = auth_header(login, &base, ua)?;
    let headers = [("User-Agent", ua), (name, value.as_str())];
    let get = |path: &str| util::get_json(&format!("{base}{path}"), &headers);
    load_vod(&get, &base, pid)
}

/// How many category lists are asked for at once.
const VOD_WORKERS: usize = 6;

/// Every movie and series in the categories Dispatcharr has turned on, each in its category's group.
fn load_vod<F>(get: &F, base: &str, pid: &str) -> Result<Vec<VodItem>, String>
where
    F: Fn(&str) -> Result<Value, String> + Sync,
{
    let categories = page_items(&get("/api/vod/categories/")?).0;
    let jobs: Vec<(VodKind, String)> = categories
        .iter()
        .filter(|c| c.get("m3u_accounts").and_then(Value::as_array).is_some_and(|a| a.iter().any(|m| m.get("enabled").and_then(Value::as_bool) != Some(false))))
        .filter_map(|c| {
            let kind = match val_str(c, "category_type").as_str() {
                "movie" => VodKind::Movie,
                "series" => VodKind::Show,
                _ => return None,
            };
            Some((kind, val_str(c, "name")))
        })
        .filter(|(_, name)| !name.is_empty())
        .collect();
    let queue = std::sync::Mutex::new(jobs.into_iter().enumerate().collect::<Vec<_>>());
    let found = std::sync::Mutex::new(Vec::<(usize, VodKind, String, Vec<Value>)>::new());
    std::thread::scope(|scope| {
        for _ in 0..VOD_WORKERS {
            scope.spawn(|| loop {
                let Some((order, (kind, name))) = queue.lock().unwrap().pop() else { break };
                let list = if kind == VodKind::Movie { "movies" } else { "series" };
                let mut items = Vec::new();
                for page in 1..=MAX_PAGES {
                    let path = format!("/api/vod/{list}/?category={}&page={page}&page_size=100", util::percent_encode(&name));
                    let Ok(answer) = get(&path) else { break };
                    let (more_items, more) = page_items(&answer);
                    let empty = more_items.is_empty();
                    items.extend(more_items);
                    if !more || empty {
                        break;
                    }
                }
                found.lock().unwrap().push((order, kind, name, items));
            });
        }
    });
    let mut found = found.into_inner().unwrap();
    found.sort_by_key(|(order, ..)| *order);
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for (_, kind, group, items) in found {
        for v in items {
            let id = val_str(&v, "id");
            if id.is_empty() || !seen.insert((kind == VodKind::Movie, id.clone())) {
                continue;
            }
            if let Some(item) = vod_item(&v, kind, &group, base, pid) {
                out.push(item);
            }
        }
    }
    Ok(out)
}

/// One of Dispatcharr's movies or series as this app's title.
pub fn vod_item(v: &Value, kind: VodKind, group: &str, base: &str, pid: &str) -> Option<VodItem> {
    let id = val_str(v, "id");
    let uuid = val_str(v, "uuid");
    if id.is_empty() || (kind == VodKind::Movie && (uuid.is_empty() || !uuid.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-'))) {
        return None;
    }
    let logo = v.get("logo").cloned().unwrap_or(Value::Null);
    let poster = match (val_str(&logo, "url"), val_str(&logo, "cache_url")) {
        (url, _) if util::is_web_url(&url) => url,
        (_, cache) if cache.starts_with('/') => format!("{base}{cache}"),
        (_, cache) => cache,
    };
    let props = v.get("custom_properties").cloned().unwrap_or(Value::Null);
    let background = props.get("backdrop_path").and_then(|b| b.as_array().and_then(|a| a.first()).or(Some(b))).and_then(Value::as_str).unwrap_or("").to_string();
    let genres = val_str(v, "genre").split(['/', ',']).map(str::trim).filter(|g| !g.is_empty()).map(str::to_string).collect();
    Some(VodItem {
        id: format!("{pid}:{}{id}", if kind == VodKind::Movie { "m" } else { "s" }),
        title: val_str(v, "name").trim().to_string(),
        group: group.to_string(),
        kind,
        poster,
        description: val_str(v, "description"),
        year: val_str(v, "year"),
        rating: val_str(v, "rating"),
        url: if kind == VodKind::Movie { format!("{base}/proxy/vod/movie/{uuid}") } else { String::new() },
        playlist_id: pid.to_string(),
        background: if util::is_web_url(&background) { background } else { String::new() },
        genres,
        tmdb_id: val_str(v, "tmdb_id").trim().parse::<u64>().ok().filter(|n| *n > 0),
        ..Default::default()
    })
}

/// A Dispatcharr series' episodes. Dispatcharr asks the provider for them the first time, which can take a while.
pub fn episodes(login: &Login, series_id: &str, ua: &str) -> Result<Vec<ProviderEpisode>, String> {
    let base = base_url(login.server);
    if !series_id.chars().all(|c| c.is_ascii_digit()) || series_id.is_empty() {
        return Err("this show's id isn't one Dispatcharr gave".into());
    }
    let (name, value) = auth_header(login, &base, ua)?;
    let info = util::get_json(&format!("{base}/api/vod/series/{series_id}/provider-info/?include_episodes=true"), &[("User-Agent", ua), (name, value.as_str())])?;
    Ok(episodes_from(&info, &base))
}

pub fn episodes_from(info: &Value, base: &str) -> Vec<ProviderEpisode> {
    let mut out = Vec::new();
    let lists: Vec<Value> = match info.get("episodes") {
        Some(Value::Object(seasons)) => seasons.values().flat_map(|l| l.as_array().cloned().unwrap_or_default()).collect(),
        Some(Value::Array(list)) => list.clone(),
        _ => Vec::new(),
    };
    for e in lists {
        let uuid = val_str(&e, "uuid");
        if uuid.is_empty() || !uuid.chars().all(|ch| ch.is_ascii_hexdigit() || ch == '-') {
            continue;
        }
        let title = val_str(&e, "title");
        // "Example Show (2021) - S01E01 - Pilot": the episode's own name is the last part.
        let short = title.rsplit(" - ").next().unwrap_or(&title).trim().to_string();
        out.push(ProviderEpisode {
            season: val_str(&e, "season_number").parse().unwrap_or(0),
            number: val_str(&e, "episode_number").parse().unwrap_or(0),
            title: short,
            url: format!("{base}/proxy/vod/episode/{uuid}"),
        });
    }
    out.sort_by_key(|e| (e.season, e.number));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_read_as_dispatcharr_writes_them() {
        assert_eq!(number_text("7501.0"), "7501");
        assert_eq!(number_text("7501"), "7501");
        assert_eq!(number_text("2.5"), "2.5");
        assert_eq!(number_text(""), "");
    }

    #[test]
    fn vod_titles_read_as_dispatcharr_gives_them() {
        let movie = json!({"id": 11404, "uuid": "24c0bca5-c62e-4304-8798-c30e8a01b1a4", "name": "Example.Movie.1997",
            "year": 1997, "rating": "7.8", "tmdb_id": "2118", "imdb_id": null,
            "logo": {"url": "https://image.tmdb.org/t/p/w600_and_h900_bestv2/poster.jpg", "cache_url": "/api/vod/vodlogos/101/cache/"}});
        let item = vod_item(&movie, VodKind::Movie, "Movies", "http://server:9191", "p1").unwrap();
        assert_eq!(item.id, "p1:m11404");
        assert_eq!(item.url, "http://server:9191/proxy/vod/movie/24c0bca5-c62e-4304-8798-c30e8a01b1a4");
        assert_eq!(item.tmdb_id, Some(2118));
        assert_eq!(item.year, "1997");
        assert!(item.poster.starts_with("https://image.tmdb.org/"));
        let series = json!({"id": 3501, "uuid": "24459a3b-f958-4e53-ba72-18acd2a23931", "name": "Example Show (2021)",
            "genre": "Comedy / Drama", "tmdb_id": "133727", "custom_properties": {"backdrop_path": ["https://image.tmdb.org/t/p/w1280/x.jpg"]}});
        let show = vod_item(&series, VodKind::Show, "Apple", "http://server:9191", "p1").unwrap();
        assert_eq!(show.id, "p1:s3501");
        assert_eq!(show.genres, vec!["Comedy", "Drama"]);
        assert_eq!(show.background, "https://image.tmdb.org/t/p/w1280/x.jpg");
        let info = json!({"episodes": {"1": [{"uuid": "87fd99ec-5eb9-42e2-87b4-b3d207dc7e0e", "title": "Example Show (2021) - S01E01 - Pilot",
            "season_number": 1, "episode_number": 1}]}});
        let list = episodes_from(&info, "http://server:9191");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Pilot");
        assert_eq!(list[0].url, "http://server:9191/proxy/vod/episode/87fd99ec-5eb9-42e2-87b4-b3d207dc7e0e");
    }

    #[test]
    fn the_api_page_address_is_trimmed_to_the_server() {
        assert_eq!(base_url("http://server:9191/api/swagger/"), "http://server:9191");
        assert_eq!(base_url("http://server:9191/"), "http://server:9191");
        assert_eq!(base_url(" https://d.example/api "), "https://d.example");
    }

    #[test]
    fn channels_follow_the_overrides_and_skip_hidden_ones() {
        let groups = HashMap::from([("7".to_string(), "🏀 NBA League Pass".to_string())]);
        let items = vec![
            json!({"id": 1, "uuid": "d77eb96d-90ee-48c1-9397-f0ef48fbeae0", "name": "Old", "effective_name": "Hornets @ Hawks",
                   "channel_number": 7501.0, "channel_group_id": 7, "tvg_id": "teamarr-event-401909305", "logo_id": 25271}),
            json!({"id": 2, "uuid": "0f356945-342f-4a9c-ae35-4c3154154dfd", "name": "Hidden", "channel_number": 2, "hidden_from_output": true}),
            json!({"id": 3, "uuid": "../../etc", "name": "Bad", "channel_number": 3}),
            json!({"id": 4, "uuid": "ef1011cc-9047-4c58-865c-fde47888f268", "name": "PBS", "effective_channel_number": "5.5", "channel_group_id": 99}),
        ];
        let got = channels_from(&items, &groups, "http://server:9191", "p");
        assert_eq!(got.len(), 2);
        let first = &got[0];
        assert_eq!(first.name, "Hornets @ Hawks");
        assert_eq!((first.number, first.tvg_id.as_str()), (7501, "7501"));
        assert_eq!(first.provider_tvg_id, "teamarr-event-401909305");
        assert_eq!(first.group, "🏀 NBA League Pass");
        assert_eq!(first.url, "http://server:9191/proxy/ts/stream/d77eb96d-90ee-48c1-9397-f0ef48fbeae0");
        assert_eq!(first.logo, "http://server:9191/api/channels/logos/25271/cache/");
        assert_eq!(first.key, "p:d77eb96d-90ee-48c1-9397-f0ef48fbeae0");
        assert_eq!((got[1].number, got[1].tvg_id.as_str(), got[1].group.as_str()), (5, "5.5", "Default"));
    }

    #[test]
    fn pages_are_read_in_both_shapes() {
        let (items, more) = page_items(&json!({"count": 3, "next": "http://x/?page=2", "results": [{}, {}]}));
        assert_eq!((items.len(), more), (2, true));
        let (items, more) = page_items(&json!({"count": 2, "next": null, "results": [{}]}));
        assert_eq!((items.len(), more), (1, false));
        let (items, more) = page_items(&json!([{}, {}, {}]));
        assert_eq!((items.len(), more), (3, false));
    }

    /// Tries a real Dispatcharr. Runs only on request, with its sign-in in environment variables, so none is
    /// stored in this project: CB_DISPATCHARR_URL, and CB_DISPATCHARR_KEY or CB_DISPATCHARR_USER and _PASS.
    #[test]
    #[ignore]
    fn live_dispatcharr() {
        let Ok(server) = std::env::var("CB_DISPATCHARR_URL") else {
            println!("no server set, skipped");
            return;
        };
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let (username, password, api_key, profile) = (var("CB_DISPATCHARR_USER"), var("CB_DISPATCHARR_PASS"), var("CB_DISPATCHARR_KEY"), var("CB_DISPATCHARR_PROFILE"));
        let login = Login { server: &server, username: &username, password: &password, api_key: &api_key, profile: &profile };
        let started = std::time::Instant::now();
        let loaded = load(&login, "live", "Channelboard-test").unwrap();
        println!("channels loaded in {:.1}s", started.elapsed().as_secs_f32());
        let started = std::time::Instant::now();
        let vod = load_library(&login, "live", "Channelboard-test").unwrap();
        let movies = vod.iter().filter(|v| v.kind == VodKind::Movie).count();
        let with_tmdb = vod.iter().filter(|v| v.tmdb_id.is_some()).count();
        let vod_groups: std::collections::BTreeSet<_> = vod.iter().map(|v| v.group.as_str()).collect();
        println!("vod loaded in {:.1}s: {movies} movies, {} shows, {} groups, {with_tmdb} with a TMDB id", started.elapsed().as_secs_f32(), vod.len() - movies, vod_groups.len());
        assert!(vod.iter().filter(|v| v.kind == VodKind::Movie).all(|v| util::is_safe_stream_url(&v.url)));
        if let Some(show) = vod.iter().find(|v| v.kind == VodKind::Show) {
            let id = show.id.rsplit(":s").next().unwrap();
            let list = episodes(&login, id, "Channelboard-test").unwrap();
            println!("  {}: {} episodes, first {:?}", show.title, list.len(), list.first().map(|e| (e.season, e.number, &e.title)));
        }
        let groups: std::collections::BTreeSet<_> = loaded.channels.iter().map(|c| c.group.as_str()).collect();
        let events = loaded.channels.iter().filter(|c| c.provider_tvg_id.starts_with("teamarr-event-")).count();
        println!("dispatcharr: {} channels in {} groups, {events} event channels, limit {:?}", loaded.channels.len(), groups.len(), loaded.max_connections);
        for c in loaded.channels.iter().take(3) {
            println!("  {} {} [{}] {}", c.number, c.name, c.group, c.url);
        }
        assert!(loaded.channels.iter().all(|c| util::is_safe_stream_url(&c.url)));
        let epg = crate::epg::fetch(&loaded.epg_url, 0).unwrap();
        let matched = loaded.channels.iter().filter(|c| epg.for_channel(&c.tvg_id, "").is_some()).count();
        println!("guide: {} channels listed, {matched} matched by number", epg.programs.len());
    }
}
