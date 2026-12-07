//! Reads Stremio add-ons from their public JSON manifests.

use crate::util;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

/// Add-ons are written by many people, so a null or an oddly typed field gets its
/// empty value rather than making the whole answer unreadable.
fn lenient<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + serde::de::DeserializeOwned,
{
    let value = Value::deserialize(d)?;
    Ok(serde_json::from_value(value).unwrap_or_default())
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct CatalogExtra {
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(rename = "isRequired")]
    #[serde(deserialize_with = "lenient")]
    pub is_required: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Catalog {
    #[serde(rename = "type")]
    #[serde(deserialize_with = "lenient")]
    pub kind: String,
    #[serde(deserialize_with = "lenient")]
    pub id: String,
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(deserialize_with = "lenient")]
    pub extra: Vec<CatalogExtra>,
    #[serde(rename = "extraRequired")]
    #[serde(deserialize_with = "lenient")]
    pub extra_required: Vec<String>,
    #[serde(rename = "extraSupported")]
    #[serde(deserialize_with = "lenient")]
    pub extra_supported: Vec<String>,
}

impl Catalog {
    pub fn needs_input(&self) -> bool {
        !self.extra_required.is_empty() || self.extra.iter().any(|e| e.is_required)
    }
    pub fn supports_search(&self) -> bool {
        self.extra.iter().any(|e| e.name == "search")
            || self.extra_supported.iter().any(|e| e == "search")
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Manifest {
    #[serde(deserialize_with = "lenient")]
    pub id: String,
    #[serde(deserialize_with = "lenient")]
    pub version: String,
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(deserialize_with = "lenient")]
    pub description: String,
    #[serde(deserialize_with = "lenient")]
    pub logo: String,
    #[serde(deserialize_with = "lenient")]
    pub resources: Vec<Value>,
    #[serde(deserialize_with = "lenient")]
    pub types: Vec<String>,
    #[serde(deserialize_with = "lenient")]
    pub catalogs: Vec<Catalog>,
    #[serde(rename = "idPrefixes")]
    #[serde(deserialize_with = "lenient")]
    pub id_prefixes: Option<Vec<String>>,
}

impl Manifest {
    /// Follows the protocol's rule: a resource can narrow the add-on's own types and prefixes.
    pub fn supports(&self, resource: &str, kind: &str, id: &str) -> bool {
        for r in &self.resources {
            match r {
                Value::String(name) if name == resource => {
                    return self.types.iter().any(|t| t == kind) && prefix_ok(&self.id_prefixes, id);
                }
                Value::Object(o) if o.get("name").and_then(Value::as_str) == Some(resource) => {
                    let types: Vec<String> = o
                        .get("types")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
                        .unwrap_or_else(|| self.types.clone());
                    let prefixes = o
                        .get("idPrefixes")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|t| t.as_str().map(str::to_string)).collect())
                        .or_else(|| self.id_prefixes.clone());
                    return types.iter().any(|t| t == kind) && prefix_ok(&prefixes, id);
                }
                _ => {}
            }
        }
        false
    }
}

fn prefix_ok(prefixes: &Option<Vec<String>>, id: &str) -> bool {
    match prefixes {
        Some(list) => list.iter().any(|p| id.starts_with(p.as_str())),
        None => true,
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Video {
    #[serde(deserialize_with = "lenient")]
    pub id: String,
    #[serde(deserialize_with = "lenient")]
    pub title: String,
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(deserialize_with = "lenient")]
    pub season: u32,
    #[serde(deserialize_with = "lenient")]
    pub episode: u32,
    #[serde(deserialize_with = "lenient")]
    pub number: u32,
    #[serde(deserialize_with = "lenient")]
    pub overview: String,
    #[serde(deserialize_with = "lenient")]
    pub released: String,
    #[serde(deserialize_with = "lenient")]
    pub thumbnail: String,
}

impl Video {
    pub fn label(&self) -> String {
        if !self.title.is_empty() {
            self.title.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            format!("Episode {}", self.episode_no())
        }
    }
    pub fn episode_no(&self) -> u32 {
        self.episode.max(self.number)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Meta {
    #[serde(deserialize_with = "lenient")]
    pub id: String,
    #[serde(rename = "type")]
    #[serde(deserialize_with = "lenient")]
    pub kind: String,
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(deserialize_with = "lenient")]
    pub poster: String,
    #[serde(deserialize_with = "lenient")]
    pub description: String,
    #[serde(rename = "releaseInfo")]
    pub release_info: Value,
    #[serde(rename = "imdbRating")]
    pub rating: Value,
    #[serde(deserialize_with = "lenient")]
    pub videos: Vec<Video>,
    #[serde(deserialize_with = "lenient")]
    pub background: String,
    #[serde(deserialize_with = "lenient")]
    pub logo: String,
    #[serde(deserialize_with = "lenient")]
    pub genres: Vec<String>,
    #[serde(deserialize_with = "lenient")]
    pub runtime: String,
    /// The title's TMDB id, which Cinemeta gives as `moviedb_id`.
    pub moviedb_id: Value,
    /// Trailers on YouTube: Cinemeta lists them both ways.
    #[serde(deserialize_with = "lenient")]
    pub trailers: Vec<Trailer>,
    #[serde(rename = "trailerStreams")]
    #[serde(deserialize_with = "lenient")]
    pub trailer_streams: Vec<TrailerStream>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Trailer {
    /// The YouTube video id.
    #[serde(deserialize_with = "lenient")]
    pub source: String,
    #[serde(rename = "type")]
    #[serde(deserialize_with = "lenient")]
    pub kind: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct TrailerStream {
    #[serde(rename = "ytId")]
    #[serde(deserialize_with = "lenient")]
    pub yt_id: String,
}

/// A YouTube video id as YouTube makes them: 11 letters, digits, '-' or '_'.
pub fn is_youtube_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

impl Meta {
    /// The first trailer on YouTube, preferring one marked "Trailer" over teasers and clips.
    pub fn trailer(&self) -> Option<String> {
        let marked = self.trailers.iter().filter(|t| t.kind.is_empty() || t.kind.eq_ignore_ascii_case("trailer")).map(|t| &t.source);
        let others = self.trailer_streams.iter().map(|t| &t.yt_id).chain(self.trailers.iter().map(|t| &t.source));
        marked.chain(others).find(|id| is_youtube_id(id)).cloned()
    }

    pub fn tmdb(&self) -> Option<u64> {
        match &self.moviedb_id {
            Value::Number(n) => n.as_u64(),
            Value::String(s) => s.trim().parse().ok(),
            _ => None,
        }
        .filter(|n| *n > 0)
    }
}

pub fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Stream {
    #[serde(deserialize_with = "lenient")]
    pub name: String,
    #[serde(deserialize_with = "lenient")]
    pub title: String,
    #[serde(deserialize_with = "lenient")]
    pub description: String,
    #[serde(deserialize_with = "lenient")]
    pub url: String,
    #[serde(rename = "infoHash")]
    #[serde(deserialize_with = "lenient")]
    pub info_hash: String,
    #[serde(rename = "fileIdx")]
    #[serde(deserialize_with = "lenient")]
    pub file_idx: Option<u32>,
    #[serde(rename = "ytId")]
    #[serde(deserialize_with = "lenient")]
    pub yt_id: String,
    #[serde(rename = "externalUrl")]
    #[serde(deserialize_with = "lenient")]
    pub external_url: String,
    #[serde(deserialize_with = "lenient")]
    pub sources: Vec<String>,
    #[serde(rename = "behaviorHints")]
    pub hints: Value,
    #[serde(skip)]
    pub addon: String,
    /// The provider's own copy, listed first on the sources page. Plays without debrid.
    #[serde(default)]
    pub provider: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamKind {
    Direct,
    NeedsDebrid,
    External,
    Unsupported,
}

impl Stream {
    pub fn kind(&self) -> StreamKind {
        if util::is_safe_stream_url(&self.url) {
            StreamKind::Direct
        } else if is_valid_hash(&self.info_hash) {
            StreamKind::NeedsDebrid
        } else if util::is_web_url(&self.external_url) {
            StreamKind::External
        } else if !self.yt_id.is_empty() {
            StreamKind::External
        } else {
            StreamKind::Unsupported
        }
    }

    pub fn external_address(&self) -> Option<String> {
        if util::is_web_url(&self.external_url) {
            return Some(self.external_url.clone());
        }
        if !self.yt_id.is_empty() && self.yt_id.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
            return Some(format!("https://www.youtube.com/watch?v={}", self.yt_id));
        }
        None
    }

    pub fn label(&self) -> String {
        let main = if !self.name.is_empty() { self.name.as_str() } else { self.addon.as_str() };
        let extra = if !self.description.is_empty() { &self.description } else { &self.title };
        format!("{main} — {}", extra.replace('\n', " "))
    }

    pub fn filename(&self) -> String {
        self.hints.get("filename").and_then(Value::as_str).unwrap_or("").to_string()
    }
}

pub fn is_valid_hash(hash: &str) -> bool {
    (hash.len() == 40 && hash.chars().all(|c| c.is_ascii_hexdigit()))
        || (hash.len() == 32 && hash.chars().all(|c| c.is_ascii_alphanumeric()))
}

/// Accepts https, http and stremio:// addresses, with or without the file name.
pub fn manifest_url(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    let web = match trimmed.strip_prefix("stremio://") {
        Some(rest) => format!("https://{rest}"),
        None => trimmed.to_string(),
    };
    if !util::is_web_url(&web) {
        return Err("enter the add-on's address, starting with https:// or stremio://".into());
    }
    let path_only = web.split(['?', '#']).next().unwrap_or("");
    Ok(if path_only.ends_with("/manifest.json") {
        web
    } else {
        format!("{}/manifest.json", web.trim_end_matches('/'))
    })
}

pub fn base_url(manifest_url: &str) -> String {
    let path_only = manifest_url.split(['?', '#']).next().unwrap_or(manifest_url);
    path_only.trim_end_matches("/manifest.json").to_string()
}

pub fn fetch_manifest(url: &str) -> Result<Manifest, String> {
    let text = util::get_text(url, &[], 4 * util::MB)?;
    let manifest: Manifest =
        serde_json::from_str(&text).map_err(|_| "that address isn't a Stremio add-on manifest".to_string())?;
    if manifest.id.is_empty() || manifest.version.is_empty() || manifest.resources.is_empty() {
        return Err("that manifest is missing its id, version or resources".into());
    }
    Ok(manifest)
}

/// Path segments are encoded, so an id from one add-on can't redirect a request.
pub fn catalog_url(base: &str, kind: &str, id: &str, extra: &[(&str, String)]) -> String {
    let (kind, id) = (util::percent_encode(kind), util::percent_encode(id));
    if extra.is_empty() {
        format!("{base}/catalog/{kind}/{id}.json")
    } else {
        let parts: Vec<String> = extra
            .iter()
            .map(|(k, v)| format!("{k}={}", util::percent_encode(v)))
            .collect();
        format!("{base}/catalog/{kind}/{id}/{}.json", parts.join("&"))
    }
}

pub fn fetch_catalog(
    base: &str,
    kind: &str,
    id: &str,
    extra: &[(&str, String)],
) -> Result<Vec<Meta>, String> {
    let value = util::get_json(&catalog_url(base, kind, id, extra), &[])?;
    let metas = value.get("metas").cloned().unwrap_or(Value::Null);
    serde_json::from_value(metas).map_err(|_| "the add-on's catalog couldn't be read".to_string())
}

pub fn fetch_meta(base: &str, kind: &str, id: &str) -> Result<Meta, String> {
    let url = format!("{base}/meta/{}/{}.json", util::percent_encode(kind), util::percent_encode(id));
    let value = util::get_json(&url, &[])?;
    serde_json::from_value(value.get("meta").cloned().unwrap_or(Value::Null))
        .map_err(|_| "the add-on's details couldn't be read".to_string())
}

/// Many add-ons only offer catalogs and sources, and leave a show's episode list to the public
/// title-details services Stremio itself uses. Only the title's id is sent to them.
pub fn public_meta_bases(id: &str) -> &'static [&'static str] {
    if id.starts_with("tt") {
        &["https://v3-cinemeta.strem.io"]
    } else if id.starts_with("kitsu:") {
        &["https://anime-kitsu.strem.fun"]
    } else {
        &[]
    }
}

/// Puts episodes in order and makes sure each has an id the sources can be asked for.
pub fn tidy_videos(meta: &mut Meta, title_id: &str) {
    for video in meta.videos.iter_mut() {
        if video.id.is_empty() {
            video.id = format!("{title_id}:{}:{}", video.season, video.episode_no());
        }
    }
    meta.videos.sort_by_key(|v| (v.season, v.episode_no()));
}

/// The season to open first: the earliest real one, or the specials if that's all there is.
pub fn first_season(videos: &[Video]) -> Option<u32> {
    videos
        .iter()
        .map(|v| v.season)
        .filter(|s| *s > 0)
        .min()
        .or_else(|| videos.iter().map(|v| v.season).min())
}

/// `id` is the title's id, or `id:season:episode` for an episode; its colons are part of the protocol.
/// The subtitles an add-on knows for a title: each one's address and language. Only web addresses are kept.
pub fn fetch_subtitles(base: &str, kind: &str, id: &str) -> Result<Vec<(String, String)>, String> {
    let encoded: Vec<String> = id.split(':').map(util::percent_encode).collect();
    let url = format!("{base}/subtitles/{}/{}.json", util::percent_encode(kind), encoded.join(":"));
    let value = util::get_json(&url, &[])?;
    Ok(value
        .get("subtitles")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let address = s.get("url").and_then(Value::as_str)?.to_string();
            let lang = s.get("lang").and_then(Value::as_str).unwrap_or("").to_string();
            util::is_web_url(&address).then_some((address, lang))
        })
        .collect())
}

pub fn fetch_streams(base: &str, kind: &str, id: &str) -> Result<Vec<Stream>, String> {
    let encoded: Vec<String> = id.split(':').map(util::percent_encode).collect();
    let url = format!("{base}/stream/{}/{}.json", util::percent_encode(kind), encoded.join(":"));
    let value = util::get_json(&url, &[])?;
    serde_json::from_value(value.get("streams").cloned().unwrap_or(Value::Null))
        .map_err(|_| "the add-on's stream list couldn't be read".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_trailer_is_a_youtube_id_marked_trailer_first() {
        let meta: Meta = serde_json::from_str(r#"{"id":"tt1","type":"movie","name":"A",
            "trailers":[{"source":"bad id!","type":"Trailer"},{"source":"clipclip_01","type":"Clip"},{"source":"cdx31ak4KbQ","type":"Trailer"}],
            "trailerStreams":[{"title":"A","ytId":"JE9z-gy4De4"}]}"#).unwrap();
        assert_eq!(meta.trailer().as_deref(), Some("cdx31ak4KbQ"));
        let only_streams: Meta = serde_json::from_str(r#"{"id":"tt2","trailerStreams":[{"ytId":"nWHUjuJ8zxE"}]}"#).unwrap();
        assert_eq!(only_streams.trailer().as_deref(), Some("nWHUjuJ8zxE"));
        let odd: Meta = serde_json::from_str(r#"{"id":"tt3","trailers":"none","trailerStreams":[{"ytId":"<script>x</s"}]}"#).unwrap();
        assert_eq!(odd.trailer(), None);
    }

    const MANIFEST: &str = r#"{"id":"org.example.addon","version":"1.0.0","name":"Example",
      "resources":["catalog",{"name":"stream","types":["movie"],"idPrefixes":["tt"]}],
      "types":["movie","series"],
      "catalogs":[{"type":"movie","id":"top","name":"Top","extra":[{"name":"search"}]},
                  {"type":"movie","id":"found","extra":[{"name":"search","isRequired":true}]}]}"#;

    #[test]
    fn manifest_rules_are_followed() {
        let m: Manifest = serde_json::from_str(MANIFEST).unwrap();
        assert!(m.supports("stream", "movie", "tt0133093"));
        assert!(!m.supports("stream", "series", "tt0133093"));
        assert!(!m.supports("stream", "movie", "kitsu:1"));
        assert!(m.supports("catalog", "series", "any"));
        assert!(!m.supports("meta", "movie", "tt1"));
        assert!(m.catalogs[0].supports_search());
        assert!(m.catalogs[1].needs_input());
        assert!(!m.catalogs[0].needs_input());
    }

    #[test]
    fn addresses_are_normalised() {
        assert_eq!(
            manifest_url("stremio://addon.example/cfg/manifest.json").unwrap(),
            "https://addon.example/cfg/manifest.json"
        );
        assert_eq!(manifest_url("https://a.example/").unwrap(), "https://a.example/manifest.json");
        assert!(manifest_url("file:///c:/x").is_err());
        assert_eq!(base_url("https://a.example/cfg/manifest.json"), "https://a.example/cfg");
    }

    #[test]
    fn request_paths_are_encoded() {
        assert_eq!(
            catalog_url("https://a.example", "movie", "top/../x", &[("search", "a b".to_string())]),
            "https://a.example/catalog/movie/top%2F..%2Fx/search=a%20b.json"
        );
    }

    #[test]
    fn odd_values_dont_break_a_catalog() {
        let text = r#"{"id":"tt1","type":"movie","name":"A","poster":null,"description":5,
            "videos":[{"id":"tt1:1:1","season":"x","episode":2,"title":null}]}"#;
        let meta: Meta = serde_json::from_str(text).unwrap();
        assert_eq!(meta.name, "A");
        assert_eq!(meta.poster, "");
        assert_eq!(meta.videos[0].episode, 2);
    }

    /// Asks a real public add-on. Run on request with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_addon_can_be_read() {
        let url = manifest_url("https://v3-cinemeta.strem.io").unwrap();
        let manifest = fetch_manifest(&url).unwrap();
        assert!(manifest.supports("meta", "series", "tt0944947"));
        let base = base_url(&url);
        let movies = fetch_catalog(&base, "movie", "top", &[]).unwrap();
        assert!(!movies.is_empty() && !movies[0].name.is_empty());
        let found = fetch_catalog(&base, "movie", "top", &[("search", "matrix".to_string())]).unwrap();
        assert!(!found.is_empty());
        let show = fetch_meta(&base, "series", "tt0944947").unwrap();
        assert!(show.videos.iter().any(|v| v.season == 1 && v.episode_no() == 1));
    }

    /// Shows how a real add-on describes its shows, without printing its private address.
    #[test]
    #[ignore]
    fn live_personal_addon_shows() {
        let Ok(address) = std::env::var("CB_ADDON") else {
            println!("no test add-on set, skipped");
            return;
        };
        let url = manifest_url(&address).unwrap();
        let manifest = fetch_manifest(&url).unwrap();
        let base = base_url(&url);
        let names: Vec<String> = manifest
            .resources
            .iter()
            .map(|r| match r {
                Value::String(s) => s.clone(),
                other => other.to_string().chars().take(120).collect(),
            })
            .collect();
        println!("resources: {names:?}");
        println!("prefixes: {:?}", manifest.id_prefixes);
        for catalog in manifest.catalogs.iter().filter(|c| c.kind == "series" && !c.needs_input()).take(4) {
            let Ok(items) = fetch_catalog(&base, &catalog.kind, &catalog.id, &[]) else {
                println!("catalog failed");
                continue;
            };
            let Some(first) = items.first() else { continue };
            let id: String = first.id.chars().take(14).collect();
            println!(
                "catalog {}: {} items, first id {id}, videos in catalog {}, addon meta {}, addon stream {}",
                catalog.id,
                items.len(),
                first.videos.len(),
                manifest.supports("meta", "series", &first.id),
                manifest.supports("stream", "series", &first.id)
            );
            match fetch_meta(&base, "series", &first.id) {
                Ok(meta) => println!("  add-on meta: {} videos", meta.videos.len()),
                Err(e) => println!("  add-on meta failed: {e}"),
            }
            let public = public_meta_bases(&first.id).first().expect("a public source for this id");
            let mut meta = fetch_meta(public, "series", &first.id).unwrap();
            tidy_videos(&mut meta, &first.id);
            let season = first_season(&meta.videos).expect("a season");
            let episode = meta.videos.iter().find(|v| v.season == season).expect("an episode");
            let streams = fetch_streams(&base, "series", &episode.id).unwrap();
            let playable = streams.iter().filter(|s| s.kind() != StreamKind::Unsupported).count();
            println!(
                "  public meta: {} videos, opens season {season}, its first episode has {} sources, {playable} playable",
                meta.videos.len(),
                streams.len()
            );
            assert!(!meta.videos.is_empty());
        }
        let anime = fetch_meta(public_meta_bases("kitsu:1")[0], "series", "kitsu:1");
        println!("  anime details: {:?}", anime.map(|m| m.videos.len()));
    }

    #[test]
    fn episode_lists_are_put_in_order_and_open_on_a_real_season() {
        let mut meta = Meta {
            videos: vec![
                Video { id: "t:2:1".into(), season: 2, episode: 1, ..Default::default() },
                Video { id: "t:1:2".into(), season: 1, number: 2, ..Default::default() },
                Video { season: 1, episode: 1, ..Default::default() },
                Video { id: "t:0:1".into(), season: 0, episode: 1, ..Default::default() },
            ],
            ..Default::default()
        };
        tidy_videos(&mut meta, "t");
        let ids: Vec<&str> = meta.videos.iter().map(|v| v.id.as_str()).collect();
        assert_eq!(ids, ["t:0:1", "t:1:1", "t:1:2", "t:2:1"]);
        assert_eq!(first_season(&meta.videos), Some(1));
        let specials = vec![Video { season: 0, episode: 1, ..Default::default() }];
        assert_eq!(first_season(&specials), Some(0));
        assert_eq!(first_season(&[]), None);
    }

    #[test]
    fn only_known_id_kinds_use_a_public_details_service() {
        assert_eq!(public_meta_bases("tt0944947").len(), 1);
        assert_eq!(public_meta_bases("kitsu:1").len(), 1);
        assert!(public_meta_bases("custom:1").is_empty());
    }

    /// Tries a real add-on. Runs only on request, with its address in an environment
    /// variable, so that private address is never stored in this project.
    #[test]
    #[ignore]
    fn live_personal_addon() {
        let Ok(address) = std::env::var("CB_ADDON") else {
            println!("no test add-on set, skipped");
            return;
        };
        let url = manifest_url(&address).unwrap();
        let manifest = fetch_manifest(&url).unwrap();
        let base = base_url(&url);
        println!("add-on: {} catalogs, types {:?}", manifest.catalogs.len(), manifest.types);
        for catalog in manifest.catalogs.iter().filter(|c| !c.needs_input()).take(3) {
            let items = fetch_catalog(&base, &catalog.kind, &catalog.id, &[]);
            println!("  catalog ({}): {:?}", catalog.kind, items.map(|i| i.len()));
        }
        // A public-domain film, so the check needs nothing beyond a list of sources.
        let id = "tt0063350";
        assert!(manifest.supports("stream", "movie", id));
        let streams = fetch_streams(&base, "movie", id).unwrap();
        let count = |kind| streams.iter().filter(|s| s.kind() == kind).count();
        println!(
            "  sources: {} total, {} direct, {} need debrid, {} external, {} unsupported",
            streams.len(),
            count(StreamKind::Direct),
            count(StreamKind::NeedsDebrid),
            count(StreamKind::External),
            count(StreamKind::Unsupported)
        );
    }

    #[test]
    fn streams_are_classified() {
        let direct = Stream { url: "https://e.com/a.mp4".into(), ..Default::default() };
        let torrent = Stream { info_hash: "a".repeat(40), ..Default::default() };
        let hostile = Stream { url: "--script=x".into(), ..Default::default() };
        assert_eq!(direct.kind(), StreamKind::Direct);
        assert_eq!(torrent.kind(), StreamKind::NeedsDebrid);
        assert_eq!(hostile.kind(), StreamKind::Unsupported);
    }
}
