//! Everything the app remembers between runs.

use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub enum PlaylistKind {
    M3u { url: String },
    Xtream { server: String, username: String, password: String },
    Stalker { portal: String, mac: String },
    /// A Dispatcharr server read through its own API. Signs in with the username and password, or with the
    /// API key when one is given.
    Dispatcharr { server: String, username: String, password: String, api_key: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Catchup {
    pub kind: String,
    pub days: u32,
    pub source: String,
    /// Moves the start of a replay by this many seconds, from the playlist's Catch-up page.
    #[serde(default)]
    pub offset: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Channel {
    pub key: String,
    pub name: String,
    pub number: u32,
    pub group: String,
    pub logo: String,
    pub url: String,
    pub tvg_id: String,
    /// The source's own guide id, when the guide matches the channel by another (a Dispatcharr channel's
    /// guide is found by its number). The Sports hub looks for event ids in it.
    #[serde(default)]
    pub provider_tvg_id: String,
    pub catchup: Option<Catchup>,
    pub playlist_id: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VodKind {
    #[default]
    Movie,
    Show,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct VodItem {
    pub id: String,
    pub title: String,
    pub group: String,
    pub kind: VodKind,
    pub poster: String,
    pub description: String,
    pub year: String,
    pub rating: String,
    pub url: String,
    pub playlist_id: String,
    /// The Stremio add-on it came from, when it isn't from the provider.
    pub addon_base: String,
    /// A wide picture, a title logo and genres, when an add-on's catalog has them.
    #[serde(default)]
    pub background: String,
    #[serde(default)]
    pub logo: String,
    #[serde(default)]
    pub genres: Vec<String>,
    /// The title's TMDB id, when the provider or the add-on's details give one. Used to find the same title
    /// in the provider's library and among the add-ons.
    #[serde(default)]
    pub tmdb_id: Option<u64>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Playlist {
    pub id: String,
    pub name: String,
    pub kind: PlaylistKind,
    pub enabled_tv: bool,
    pub enabled_vod: bool,
    pub epg_url: String,
    pub user_agent: String,
    /// Added by the administrator; removed if this device leaves.
    pub managed: bool,
    pub last_update: i64,
    /// From the Xtream account: when it ends, and how many streams it allows at once.
    #[serde(default)]
    pub expires: Option<i64>,
    #[serde(default)]
    pub max_connections: Option<i64>,
    /// Shared, so saving takes a copy of the store without copying every channel on the screen's thread.
    pub channels: std::sync::Arc<Vec<Channel>>,
    pub vod: std::sync::Arc<Vec<VodItem>>,
    /// This playlist's own settings, by name; see `options.rs`.
    #[serde(default)]
    pub options: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct EpgSource {
    pub name: String,
    pub url: String,
    pub managed: bool,
    pub last_update: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub struct Program {
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub description: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum VodSource {
    /// Movies and shows from the IPTV provider's playlist. No longer a choice: VOD shows both together.
    /// Kept so saved settings and older management servers still read.
    #[default]
    Provider,
    /// Movies and shows from Stremio add-ons, played through debrid or direct links.
    Addons,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum DebridService {
    #[default]
    None,
    RealDebrid,
    AllDebrid,
    Premiumize,
    TorBox,
}

impl DebridService {
    pub const ALL: [DebridService; 5] = [
        DebridService::None,
        DebridService::RealDebrid,
        DebridService::AllDebrid,
        DebridService::Premiumize,
        DebridService::TorBox,
    ];
    pub fn label(self) -> &'static str {
        match self {
            DebridService::None => "None (direct links only)",
            DebridService::RealDebrid => "Real-Debrid",
            DebridService::AllDebrid => "AllDebrid",
            DebridService::Premiumize => "Premiumize",
            DebridService::TorBox => "TorBox",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct AddonEntry {
    pub manifest_url: String,
    pub enabled: bool,
    pub managed: bool,
    pub manifest: Option<crate::stremio::Manifest>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub enum RecordingState {
    #[default]
    Scheduled,
    Running,
    Done,
    Failed(String),
    Cancelled,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Recording {
    pub id: String,
    pub channel_key: String,
    pub channel_name: String,
    pub title: String,
    pub start: i64,
    pub stop: i64,
    pub state: RecordingState,
    pub file: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Reminder {
    pub channel_key: String,
    pub channel_name: String,
    pub title: String,
    pub start: i64,
    pub fired: bool,
    /// Set by "Watch later" on the reminder popup: when to remind again. 0 means at the start, less the lead time.
    #[serde(default)]
    pub snooze_until: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    pub font_scale: f32,
    pub show_clock: bool,
    pub show_channel_numbers: bool,
    pub show_all_channels_category: bool,
    pub show_favorites_category: bool,
    pub dim_past_programs: bool,
    pub highlight_current: bool,
    pub turn_on_last_channel: bool,
    pub last_channel: String,
    pub player_path: String,
    pub extra_player_args: String,
    pub buffer_size: String,
    pub recordings_folder: String,
    pub record_pad_before_min: u32,
    pub record_pad_after_min: u32,
    pub remind_before_min: u32,
    pub history_days: u32,
    pub epg_update_hours: u32,
    pub playlist_update_hours: u32,
    pub epg_past_days: u32,
    pub sort_channels: String,
    pub user_agent: String,

    pub vod_source: VodSource,
    pub debrid_service: DebridService,
    /// Stays on this computer. Never reported to an administrator or put in a backup.
    pub debrid_key: String,

    pub pin_hash: String,
    pub pin_salt: String,
    pub pin_unlock_minutes: i32,

    pub sports_provider: String,
    pub sports_key: String,
    pub sports_leagues: BTreeSet<String>,
    pub sports_links: BTreeMap<String, String>,

    /// The Settings pages' options, by name; see `options.rs`.
    pub options: BTreeMap<String, String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "Dark".into(),
            font_scale: 1.0,
            show_clock: true,
            show_channel_numbers: true,
            show_all_channels_category: true,
            show_favorites_category: true,
            dim_past_programs: true,
            highlight_current: true,
            turn_on_last_channel: false,
            last_channel: String::new(),
            player_path: String::new(),
            extra_player_args: String::new(),
            buffer_size: "Small".into(),
            recordings_folder: String::new(),
            record_pad_before_min: 1,
            record_pad_after_min: 5,
            remind_before_min: 1,
            history_days: 7,
            epg_update_hours: 24,
            playlist_update_hours: 24,
            epg_past_days: 7,
            sort_channels: "By order in playlist".into(),
            user_agent: String::new(),
            vod_source: VodSource::Provider,
            debrid_service: DebridService::None,
            debrid_key: String::new(),
            pin_hash: String::new(),
            pin_salt: String::new(),
            pin_unlock_minutes: 0,
            sports_provider: "espn".into(),
            sports_key: "3".into(),
            sports_leagues: ["football/nfl", "basketball/nba", "soccer/eng.1"]
                .iter()
                .map(|s| s.to_string())
                .collect(),
            sports_links: BTreeMap::new(),
            options: BTreeMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct HistoryEntry {
    pub channel_key: String,
    pub at: i64,
}

/// A device's enrolment with an administrator. Absent unless the person joined.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct ManagedState {
    pub server_url: String,
    pub device_id: String,
    pub token: String,
    pub org_name: String,
    /// The server's revision this device has seen.
    pub revision: u64,
    /// When the last sync worked.
    pub last_checkin: i64,
    pub message: String,
    /// Read so old data loads; nothing sets it any more.
    pub lock_settings: bool,
    pub log: Vec<String>,
    /// What the server is known to hold, with the time of each change, to find what has changed here.
    pub synced: channelboard_proto::Config,
}

/// Where an On-Demand title is up to, for Continue watching: part way through, or the next episode up.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct WatchState {
    pub item: VodItem,
    /// The movie or episode: an add-on's id, or "prov:season:episode" for the provider's.
    pub video: String,
    /// "S1 E2  •  name" for an episode.
    pub label: String,
    pub position_ms: i64,
    pub duration_ms: i64,
    /// The add-on source that was playing, to resume it. Left out of backups.
    pub stream: Option<crate::stremio::Stream>,
    /// The provider's address for its movies and episodes.
    pub url: String,
    pub up_next: bool,
    pub updated: i64,
    /// Seen in scrob's Continue watching at the last check, so it can leave here when it leaves there.
    #[serde(default)]
    pub synced: bool,
}

static STORE_SLOT: crate::util::SaveSlot = crate::util::SaveSlot::new();

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct Store {
    pub playlists: Vec<Playlist>,
    pub epg_sources: Vec<EpgSource>,
    pub favorites: BTreeSet<String>,
    pub hidden_channels: BTreeSet<String>,
    pub blocked_channels: BTreeSet<String>,
    pub hidden_groups: BTreeSet<String>,
    pub blocked_groups: BTreeSet<String>,
    pub custom_groups: BTreeMap<String, Vec<String>>,
    pub my_list: Vec<VodItem>,
    pub my_programs: Vec<Reminder>,
    pub search_history: Vec<String>,
    pub history: Vec<HistoryEntry>,
    pub recordings: Vec<Recording>,
    pub reminders: Vec<Reminder>,
    pub addons: Vec<AddonEntry>,
    pub managed: Option<ManagedState>,
    pub settings: Settings,
    /// For sorting channels by watch time and by date added, and for the recent channels list.
    pub watch_seconds: BTreeMap<String, u64>,
    pub first_seen: BTreeMap<String, i64>,
    pub recent: Vec<String>,
    pub continue_watching: Vec<WatchState>,
    /// The On-Demand movies and episodes marked or played as watched, as "title#movie-or-episode".
    pub watched: BTreeSet<String>,
    /// Provider titles looked up among Cinemeta's, by the provider title's key (`vodmatch::link_key`): the
    /// IMDb id found, or empty for none, and when it was looked up.
    pub vod_links: BTreeMap<String, VodLink>,
    /// This TV's sign-in to a scrob server (Settings > Watch sync). Never synced or put in a backup.
    pub scrob: Option<crate::scrob::Session>,
    /// What's waiting to be sent to scrob, oldest first, kept so it goes once the server is back.
    pub scrob_outbox: Vec<crate::scrob::Queued>,
    /// The watchlist's titles at the last check ("tmdb:movie:2118", "imdb:tt0119488"), so a title removed there
    /// can be told from one only added here.
    pub scrob_list_seen: BTreeSet<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default)]
pub struct VodLink {
    pub imdb: String,
    pub checked: i64,
}

impl Store {
    /// A recording that was running when the app last closed can't still be running. It's kept if
    /// anything was saved, because a stream copied to a file plays fine up to where it stopped.
    pub fn settle_interrupted_recordings(&mut self) {
        for recording in self.recordings.iter_mut().filter(|r| r.state == RecordingState::Running) {
            let saved = std::fs::metadata(&recording.file).map(|m| m.len() > 0).unwrap_or(false);
            recording.state = if saved {
                RecordingState::Cancelled
            } else {
                RecordingState::Failed("the app closed before anything was saved".into())
            };
        }
    }

    fn path() -> std::path::PathBuf {
        util::data_dir().join("data.json")
    }

    pub fn load() -> Store {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// Saves straight away, for leaving the app.
    pub fn save(&self) {
        STORE_SLOT.write(STORE_SLOT.ticket(), &Self::path(), self);
    }

    /// Saves a copy on another thread: the file is large enough (every channel of every playlist) that
    /// writing it on the screen's thread froze the picture.
    pub fn save_in_background(&self) {
        let copy = self.clone();
        let ticket = STORE_SLOT.ticket();
        std::thread::spawn(move || STORE_SLOT.write(ticket, &Self::path(), &copy));
    }

    /// A copy safe to keep in a backup file: no passwords for other services.
    pub fn for_backup(&self) -> Store {
        let mut copy = self.clone();
        copy.settings.debrid_key.clear();
        copy.settings.options.remove("scrob_key");
        copy.scrob = None;
        copy.scrob_outbox.clear();
        copy.scrob_list_seen.clear();
        copy.managed = None;
        copy.playlists.retain(|p| !p.managed);
        copy.addons.retain(|a| !a.managed);
        copy.epg_sources.retain(|e| !e.managed);
        // An add-on's source address can hold that add-on's private settings, so backups don't keep it.
        for watch in copy.continue_watching.iter_mut() {
            watch.stream = None;
        }
        copy
    }

    pub fn channels(&self) -> impl Iterator<Item = &Channel> {
        self.playlists
            .iter()
            .filter(|p| p.enabled_tv)
            .flat_map(|p| p.channels.iter())
    }

    pub fn find_channel(&self, key: &str) -> Option<&Channel> {
        self.playlists
            .iter()
            .flat_map(|p| p.channels.iter())
            .find(|c| c.key == key)
    }

    pub fn playlist(&self, id: &str) -> Option<&Playlist> {
        self.playlists.iter().find(|p| p.id == id)
    }

    pub fn provider_vod(&self, kind: VodKind) -> Vec<VodItem> {
        self.playlists
            .iter()
            .filter(|p| p.enabled_vod)
            .flat_map(|p| p.vod.iter())
            .filter(|v| v.kind == kind)
            .cloned()
            .collect()
    }

    pub fn add_history(&mut self, channel_key: &str) {
        self.history.retain(|h| h.channel_key != channel_key);
        self.history.insert(
            0,
            HistoryEntry { channel_key: channel_key.to_string(), at: util::now_ts() },
        );
        let cutoff = util::now_ts() - self.settings.history_days as i64 * 86_400;
        self.history.retain(|h| h.at >= cutoff);
    }
}

/// Keeps user-entered items in place while the managed ones are swapped.
pub fn new_id() -> String {
    util::random_token(8)
}

#[cfg(test)]
mod recording_tests {
    use super::*;

    #[test]
    fn a_recording_cut_off_by_closing_the_app_is_settled() {
        let file = std::env::temp_dir().join("channelboard-test-recording.ts");
        std::fs::write(&file, b"video").unwrap();
        let mut store = Store::default();
        store.recordings.push(Recording { state: RecordingState::Running, file: file.to_string_lossy().into_owned(), ..Default::default() });
        store.recordings.push(Recording { state: RecordingState::Running, ..Default::default() });
        store.recordings.push(Recording { state: RecordingState::Scheduled, ..Default::default() });
        store.settle_interrupted_recordings();
        let _ = std::fs::write(&file, b"");
        assert_eq!(store.recordings[0].state, RecordingState::Cancelled);
        assert!(matches!(store.recordings[1].state, RecordingState::Failed(_)));
        assert_eq!(store.recordings[2].state, RecordingState::Scheduled);
    }
}
