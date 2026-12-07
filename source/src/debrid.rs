//! Turns an add-on's stream into a playable link through the person's own debrid account.

use crate::model::DebridService;
use crate::stremio::Stream;
use crate::util;
use serde_json::Value;
use std::time::Duration;

const VIDEO_EXTS: [&str; 7] = ["mp4", "mkv", "avi", "mov", "wmv", "m4v", "webm"];
const NOT_READY: &str = "Your debrid service doesn't have this ready yet. It may still be fetching it, so try again later.";

fn is_video(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    VIDEO_EXTS.iter().any(|e| lower.ends_with(&format!(".{e}")))
}

fn magnet(stream: &Stream) -> String {
    let mut link = format!("magnet:?xt=urn:btih:{}", stream.info_hash);
    for source in &stream.sources {
        if let Some(tracker) = source.strip_prefix("tracker:") {
            link.push_str("&tr=");
            link.push_str(&util::percent_encode(tracker));
        }
    }
    link
}

/// Checks the key by asking the service for the account's details.
pub fn test_key(service: DebridService, key: &str) -> Result<String, String> {
    let bearer = format!("Bearer {key}");
    let auth = [("Authorization", bearer.as_str())];
    let value = match service {
        DebridService::None => return Err("choose a debrid service first".into()),
        DebridService::RealDebrid => util::get_json("https://api.real-debrid.com/rest/1.0/user", &auth)?,
        DebridService::AllDebrid => util::get_json("https://api.alldebrid.com/v4/user", &auth)?,
        DebridService::Premiumize => util::get_json("https://www.premiumize.me/api/account/info", &auth)?,
        DebridService::TorBox => util::get_json("https://api.torbox.app/v1/api/user/me", &auth)?,
    };
    if value.get("status").and_then(Value::as_str) == Some("error") {
        return Err("the service didn't accept that key".into());
    }
    Ok(format!("{} accepted the key", service.label()))
}

pub fn resolve(service: DebridService, key: &str, stream: &Stream) -> Result<String, String> {
    if key.trim().is_empty() {
        return Err("add your debrid key in Settings first".into());
    }
    let link = match service {
        DebridService::None => Err("this stream needs a debrid service: choose one in Settings".to_string()),
        DebridService::RealDebrid => real_debrid(key, stream),
        DebridService::AllDebrid => all_debrid(key, stream),
        DebridService::Premiumize => premiumize(key, stream),
        DebridService::TorBox => torbox(key, stream),
    }?;
    if util::is_safe_stream_url(&link) {
        Ok(link)
    } else {
        Err("the debrid service returned an address that can't be played".into())
    }
}

/// Picks the requested file, then a file with the right name, then the largest video.
fn pick_file(files: &[(i64, String, u64)], stream: &Stream, index_base: i64) -> Option<i64> {
    if let Some(idx) = stream.file_idx {
        let wanted = idx as i64 + index_base;
        if files.iter().any(|f| f.0 == wanted) {
            return Some(wanted);
        }
    }
    let name = stream.filename();
    if !name.is_empty() {
        if let Some(f) = files.iter().find(|f| f.1.ends_with(&name)) {
            return Some(f.0);
        }
    }
    files
        .iter()
        .filter(|f| is_video(&f.1))
        .max_by_key(|f| f.2)
        .or_else(|| files.iter().max_by_key(|f| f.2))
        .map(|f| f.0)
}

fn real_debrid(key: &str, stream: &Stream) -> Result<String, String> {
    const API: &str = "https://api.real-debrid.com/rest/1.0";
    let bearer = format!("Bearer {key}");
    let auth = [("Authorization", bearer.as_str())];
    let added = util::post_form(&format!("{API}/torrents/addMagnet"), &auth, &[("magnet", &magnet(stream))])?;
    let id = added.get("id").and_then(Value::as_str).ok_or("the service didn't accept this stream")?.to_string();
    let info_url = format!("{API}/torrents/info/{}", util::percent_encode(&id));

    // The file list takes a moment to appear after adding.
    let mut info = Value::Null;
    for _ in 0..8 {
        info = util::get_json(&info_url, &auth)?;
        if info.get("files").and_then(Value::as_array).is_some_and(|f| !f.is_empty()) {
            break;
        }
        std::thread::sleep(Duration::from_millis(750));
    }
    let files: Vec<(i64, String, u64)> = info
        .get("files")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|f| {
                    (
                        f.get("id").and_then(Value::as_i64).unwrap_or(0),
                        f.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                        f.get("bytes").and_then(Value::as_u64).unwrap_or(0),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    // Real-Debrid numbers files from 1; the add-on protocol counts from 0.
    let chosen = pick_file(&files, stream, 1).ok_or(NOT_READY)?;
    util::post_form(
        &format!("{API}/torrents/selectFiles/{}", util::percent_encode(&id)),
        &auth,
        &[("files", &chosen.to_string())],
    )?;
    for _ in 0..8 {
        let info = util::get_json(&info_url, &auth)?;
        if info.get("status").and_then(Value::as_str) == Some("downloaded") {
            let link = info
                .get("links")
                .and_then(Value::as_array)
                .and_then(|l| l.first())
                .and_then(Value::as_str)
                .ok_or(NOT_READY)?
                .to_string();
            let open = util::post_form(&format!("{API}/unrestrict/link"), &auth, &[("link", &link)])?;
            return open
                .get("download")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| NOT_READY.to_string());
        }
        std::thread::sleep(Duration::from_millis(750));
    }
    Err(NOT_READY.into())
}

fn all_debrid(key: &str, stream: &Stream) -> Result<String, String> {
    const API: &str = "https://api.alldebrid.com/v4";
    let bearer = format!("Bearer {key}");
    let auth = [("Authorization", bearer.as_str())];
    let added = util::post_form(&format!("{API}/magnet/upload"), &auth, &[("magnets[]", &magnet(stream))])?;
    let id = added
        .pointer("/data/magnets/0/id")
        .and_then(Value::as_i64)
        .ok_or("the service didn't accept this stream")?;
    for _ in 0..8 {
        let status = util::post_form(&format!("{API}/magnet/status"), &auth, &[("id", &id.to_string())])?;
        let links = status.pointer("/data/magnets/links").and_then(Value::as_array);
        if let Some(list) = links.filter(|l| !l.is_empty()) {
            let files: Vec<(i64, String, u64)> = list
                .iter()
                .enumerate()
                .map(|(i, l)| {
                    (
                        i as i64,
                        l.get("filename").and_then(Value::as_str).unwrap_or("").to_string(),
                        l.get("size").and_then(Value::as_u64).unwrap_or(0),
                    )
                })
                .collect();
            let chosen = pick_file(&files, stream, 0).ok_or(NOT_READY)? as usize;
            let link = list[chosen].get("link").and_then(Value::as_str).ok_or(NOT_READY)?;
            let open = util::post_form(&format!("{API}/link/unlock"), &auth, &[("link", link)])?;
            return open
                .pointer("/data/link")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| NOT_READY.to_string());
        }
        std::thread::sleep(Duration::from_millis(750));
    }
    Err(NOT_READY.into())
}

fn premiumize(key: &str, stream: &Stream) -> Result<String, String> {
    let bearer = format!("Bearer {key}");
    let value = util::post_form(
        "https://www.premiumize.me/api/transfer/directdl",
        &[("Authorization", bearer.as_str())],
        &[("src", &magnet(stream))],
    )?;
    let list = value.get("content").and_then(Value::as_array).ok_or(NOT_READY)?;
    let files: Vec<(i64, String, u64)> = list
        .iter()
        .enumerate()
        .map(|(i, f)| {
            (
                i as i64,
                f.get("path").and_then(Value::as_str).unwrap_or("").to_string(),
                f.get("size").and_then(Value::as_u64).unwrap_or(0),
            )
        })
        .collect();
    let chosen = pick_file(&files, stream, 0).ok_or(NOT_READY)? as usize;
    list[chosen]
        .get("link")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| NOT_READY.to_string())
}

fn torbox(key: &str, stream: &Stream) -> Result<String, String> {
    const API: &str = "https://api.torbox.app/v1/api";
    let bearer = format!("Bearer {key}");
    let auth = [("Authorization", bearer.as_str())];
    let boundary = format!("----channelboard{}", util::random_token(8));
    let body = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"magnet\"\r\n\r\n{}\r\n--{boundary}--\r\n",
        magnet(stream)
    );
    let added = util::post_body(
        &format!("{API}/torrents/createtorrent"),
        &auth,
        &format!("multipart/form-data; boundary={boundary}"),
        body.as_bytes(),
    )?;
    let id = added
        .pointer("/data/torrent_id")
        .and_then(Value::as_i64)
        .ok_or("the service didn't accept this stream")?;
    for _ in 0..8 {
        let info = util::get_json(&format!("{API}/torrents/mylist?id={id}&bypass_cache=true"), &auth)?;
        let data = info.get("data").cloned().unwrap_or(Value::Null);
        if data.get("download_finished").and_then(Value::as_bool) == Some(true) {
            let files: Vec<(i64, String, u64)> = data
                .get("files")
                .and_then(Value::as_array)
                .map(|list| {
                    list.iter()
                        .map(|f| {
                            (
                                f.get("id").and_then(Value::as_i64).unwrap_or(0),
                                f.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                                f.get("size").and_then(Value::as_u64).unwrap_or(0),
                            )
                        })
                        .collect()
                })
                .unwrap_or_default();
            let chosen = pick_file(&files, stream, 0).ok_or(NOT_READY)?;
            let link = util::get_json(
                &format!(
                    "{API}/torrents/requestdl?token={}&torrent_id={id}&file_id={chosen}",
                    util::percent_encode(key)
                ),
                &auth,
            )?;
            return link
                .get("data")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| NOT_READY.to_string());
        }
        std::thread::sleep(Duration::from_millis(750));
    }
    Err(NOT_READY.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_right_file_is_chosen() {
        let files = vec![
            (1, "a/sample.mkv".to_string(), 10),
            (2, "a/film.mkv".to_string(), 1000),
            (3, "a/poster.jpg".to_string(), 5000),
        ];
        let plain = Stream::default();
        assert_eq!(pick_file(&files, &plain, 1), Some(2));
        let indexed = Stream { file_idx: Some(0), ..Default::default() };
        assert_eq!(pick_file(&files, &indexed, 1), Some(1));
        let named = Stream {
            hints: serde_json::json!({"filename": "sample.mkv"}),
            ..Default::default()
        };
        assert_eq!(pick_file(&files, &named, 1), Some(1));
    }

    #[test]
    fn magnet_includes_only_trackers() {
        let s = Stream {
            info_hash: "abc".into(),
            sources: vec!["tracker:udp://t.example:80".into(), "dht:abc".into()],
            ..Default::default()
        };
        assert_eq!(magnet(&s), "magnet:?xt=urn:btih:abc&tr=udp%3A%2F%2Ft.example%3A80");
    }
}
