//! The wire types shared by the app and the management server, so they can't drift apart.
//!
//! A device's whole configuration is one flat map from a key to an `Entry`. Every entry has the time it was
//! last changed, and the latest change wins per key. Keys:
//!
//! | Prefix | Meaning | Value |
//! |---|---|---|
//! | `s:` | a setting, by the app's own name (`s:panels_timeout`) | string |
//! | `x:` | a secret (`x:debrid_key`, `x:sports_key`); write-only in the web page | string |
//! | `pl:` | a playlist, by id | [`PlaylistCfg`] |
//! | `ep:` | a guide source, by address | [`EpgCfg`] |
//! | `ad:` | an add-on, by manifest address | [`AddonCfg`] |
//! | `hg:` / `bg:` | a hidden or blocked group, by name | `true` |
//!
//! A deleted item stays as an entry with no value, so the deletion reaches the other side.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const API: &str = "/api/v1";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// Milliseconds since 1970, when this was last changed.
    pub at: i64,
    /// None when deleted.
    pub value: Option<Value>,
}

pub type Config = BTreeMap<String, Entry>;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct PlaylistCfg {
    pub name: String,
    /// "m3u", "xtream", "stalker" or "dispatcharr". A Dispatcharr playlist with no username carries its API key
    /// as the password.
    pub kind: String,
    pub url: String,
    pub username: String,
    pub password: String,
    pub portal: String,
    pub mac: String,
    pub enabled_tv: bool,
    pub enabled_vod: bool,
    pub epg_url: String,
    pub user_agent: String,
    pub options: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct EpgCfg {
    pub name: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AddonCfg {
    pub enabled: bool,
}

/// Merges one incoming entry into a map. The later change wins; on a tie the existing one stays.
/// Gives back true when the map changed.
pub fn merge_entry(into: &mut Config, key: &str, incoming: Entry) -> bool {
    match into.get(key) {
        Some(have) if have.at >= incoming.at => false,
        _ => {
            into.insert(key.to_string(), incoming);
            true
        }
    }
}

/// Keys whose value is a secret, so the web page can say "set" and never show it.
pub fn is_secret_key(key: &str) -> bool {
    key.starts_with("x:")
}

/// The playlist option that holds a Stalker portal's password.
pub const STALKER_PASSWORD: &str = "stalker_pass";

/// Copy of a value that is safe to show: secrets and playlist passwords are replaced with "set" or "".
pub fn masked(key: &str, value: &Value) -> Value {
    if is_secret_key(key) {
        let set = value.as_str().is_some_and(|s| !s.is_empty());
        return Value::String(if set { "set".into() } else { String::new() });
    }
    if key.starts_with("pl:") {
        let mut v = value.clone();
        if let Some(o) = v.as_object_mut() {
            let set = o.get("password").and_then(Value::as_str).is_some_and(|s| !s.is_empty());
            o.insert("password".into(), Value::String(if set { "set".into() } else { String::new() }));
            // A Stalker portal's optional password is kept with the playlist's options.
            if let Some(pass) = o.get_mut("options").and_then(|v| v.get_mut(STALKER_PASSWORD)) {
                let set = pass.as_str().is_some_and(|s| !s.is_empty());
                *pass = Value::String(if set { "set".into() } else { String::new() });
            }
        }
        return v;
    }
    value.clone()
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct EnrollRequest {
    pub code: String,
    pub device_name: String,
    pub model: String,
    pub app_version: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct EnrollReply {
    pub device_id: String,
    pub token: String,
    pub org_name: String,
}

/// What a device says about itself. Never what is being watched.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Status {
    pub name: String,
    pub model: String,
    pub app_version: String,
    pub playlist_count: u32,
    pub last_playlist_update: i64,
    pub last_epg_update: i64,
    pub errors: Vec<String>,
    /// What this app version can do that older ones can't, so the server never asks for something it would refuse
    /// (an action an older app doesn't know makes its whole sync reply unreadable). "speed_test" so far.
    pub features: Vec<String>,
    /// The installed app's Android version code (higher is newer) and its readable name. 0 and "" off a TV.
    pub version_code: i64,
    pub version_name: String,
    /// Why the last update sent from the server didn't install (no permission, cancelled, refused), or "".
    pub update_problem: String,
    /// Why the last move to a new server address (from [`Action::MoveServer`]) didn't happen, or "".
    pub move_problem: String,
}

pub const FEATURE_SPEED_TEST: &str = "speed_test";
/// The app can download a newer copy of itself from the server and ask Android to install it.
pub const FEATURE_APP_UPDATE: &str = "app_update";
/// The app can take an update "when idle": it downloads it, and installs it only once nothing has played and no key
/// has been pressed for a while, so an automatic update never cuts into a programme.
pub const FEATURE_AUTO_UPDATE: &str = "auto_update";
/// The app can be told a new address for its management server, and checks it before using it.
pub const FEATURE_MOVE_SERVER: &str = "move_server";
/// The only app the server hands out as an update.
pub const APP_PACKAGE: &str = "app.channelboard.tv";

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SyncRequest {
    /// The server revision this device has already seen.
    pub revision: u64,
    pub changes: Config,
    pub status: Status,
    pub schema_hash: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct SyncReply {
    pub revision: u64,
    pub changes: Config,
    /// True when the server doesn't have this device's schema yet.
    pub need_schema: bool,
    pub actions: Vec<Action>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum Action {
    ReloadPlaylists,
    RefreshEpg,
    Message { text: String },
    ClearPin,
    /// Measure the connection: "internet" (Cloudflare's public speed test), "server" (to the management server)
    /// or "both". Only sent to devices that list [`FEATURE_SPEED_TEST`].
    SpeedTest { target: String },
    /// Download the app the server holds (`/api/v1/app/apk`) and ask Android to install it. The TV checks the size,
    /// the SHA-256 and that the version is newer than its own; Android checks it's signed with the same key. Only
    /// sent to devices that list [`FEATURE_APP_UPDATE`].
    UpdateApp {
        version_code: i64,
        version_name: String,
        size: u64,
        sha256: String,
        /// Sent by the server's automatic updates: install once the TV is idle rather than straight away. Only
        /// sent to devices that list [`FEATURE_AUTO_UPDATE`]; older apps ignore it.
        #[serde(default, skip_serializing_if = "is_false")]
        when_idle: bool,
    },
    /// Use this address for the management server from now on, keeping the device id and token. The TV first asks
    /// the new address who it is (`/api/v1/hello`) and moves only if that server knows it by the same id, so a
    /// mistyped address or a server without this one's data can't strand it. Only sent to devices that list
    /// [`FEATURE_MOVE_SERVER`].
    MoveServer { url: String },
}

/// The app a management server holds (`/api/v1/app/info`), or a release found on GitHub: what a TV needs to
/// download it (`/api/v1/app/apk`) and check it.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct AppInfo {
    pub version_code: i64,
    pub version_name: String,
    pub size: u64,
    pub sha256: String,
}

fn is_false(b: &bool) -> bool {
    !*b
}

/// The answer to `/api/v1/hello`: which device the token belongs to.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct HelloReply {
    pub device_id: String,
}

/// One measured connection.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SpeedResult {
    pub down_mbps: f64,
    pub up_mbps: f64,
    pub ping_ms: f64,
    /// Why this part failed, empty when it worked.
    pub error: String,
}

/// What a device sends back after a speed test.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SpeedReport {
    /// Milliseconds since 1970, when the test finished.
    pub at: i64,
    pub internet: Option<SpeedResult>,
    pub server: Option<SpeedResult>,
    /// The address the internet test saw this device come from.
    pub public_ip: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct WaitReply {
    pub revision: u64,
}

/// One row of the settings the app has, so the web page can show every setting with its proper name.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct SchemaRow {
    pub key: String,
    pub page: String,
    pub label: String,
    /// "switch", "choice", "number", "text" or "secret".
    pub kind: String,
    /// For choices: (label, value).
    pub choices: Vec<(String, String)>,
    pub default: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default)]
pub struct Schema {
    pub hash: String,
    pub app_version: String,
    pub rows: Vec<SchemaRow>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn latest_change_wins_and_ties_keep_the_old_one() {
        let mut c = Config::new();
        assert!(merge_entry(&mut c, "s:a", Entry { at: 10, value: Some(json!("1")) }));
        assert!(!merge_entry(&mut c, "s:a", Entry { at: 10, value: Some(json!("2")) }));
        assert!(!merge_entry(&mut c, "s:a", Entry { at: 5, value: Some(json!("3")) }));
        assert!(merge_entry(&mut c, "s:a", Entry { at: 11, value: None }));
        assert_eq!(c["s:a"].value, None);
    }

    #[test]
    fn secrets_are_never_shown() {
        assert_eq!(masked("x:debrid_key", &json!("abc")), json!("set"));
        assert_eq!(masked("x:debrid_key", &json!("")), json!(""));
        let p = json!({"name":"A","password":"hunter2","url":"http://u:p@h.example/x.m3u?password=zz&a=1"});
        let m = masked("pl:1", &p);
        assert_eq!(m["password"], json!("set"));
        assert!(!m.to_string().contains("hunter2"));
        let m = masked("pl:2", &json!({"kind":"stalker","password":"","options":{"stalker_user":"dan","stalker_pass":"hunter2"}}));
        assert_eq!(m["options"], json!({"stalker_user":"dan","stalker_pass":"set"}));
        assert_eq!(masked("pl:3", &json!({"options":{"stalker_pass":""}}))["options"]["stalker_pass"], json!(""));
    }
}
