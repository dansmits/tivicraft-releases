//! The device side of the management server: working out what has changed here, applying what changed
//! there, and the loop that keeps the two in step. All the network calls run on background jobs; this file
//! only touches the app's data on the interface thread.

use crate::admin;
use crate::app::{App, JobResult};
use crate::model::*;
use crate::util;
use channelboard_proto::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;

fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn playlist_cfg(p: &Playlist) -> PlaylistCfg {
    let mut cfg = PlaylistCfg {
        name: p.name.clone(),
        enabled_tv: p.enabled_tv,
        enabled_vod: p.enabled_vod,
        epg_url: p.epg_url.clone(),
        user_agent: p.user_agent.clone(),
        options: p.options.clone(),
        ..Default::default()
    };
    match &p.kind {
        PlaylistKind::M3u { url } => {
            cfg.kind = "m3u".into();
            cfg.url = url.clone();
        }
        PlaylistKind::Xtream { server, username, password } => {
            cfg.kind = "xtream".into();
            cfg.url = server.clone();
            cfg.username = username.clone();
            cfg.password = password.clone();
        }
        PlaylistKind::Stalker { portal, mac } => {
            cfg.kind = "stalker".into();
            cfg.portal = portal.clone();
            cfg.mac = mac.clone();
        }
        // The server's page shows only whether a password is set, so an API key travels as the password,
        // with no username: Dispatcharr signs in with one or the other.
        PlaylistKind::Dispatcharr { server, username, password, api_key } => {
            cfg.kind = "dispatcharr".into();
            cfg.url = server.clone();
            if api_key.is_empty() {
                cfg.username = username.clone();
                cfg.password = password.clone();
            } else {
                cfg.password = api_key.clone();
            }
        }
    }
    cfg
}

fn kind_of(cfg: &PlaylistCfg) -> Option<PlaylistKind> {
    Some(match cfg.kind.as_str() {
        "m3u" if util::is_web_url(&cfg.url) => PlaylistKind::M3u { url: cfg.url.clone() },
        "xtream" if util::is_web_url(&cfg.url) => PlaylistKind::Xtream { server: cfg.url.clone(), username: cfg.username.clone(), password: cfg.password.clone() },
        "stalker" if util::is_web_url(&cfg.portal) => PlaylistKind::Stalker { portal: cfg.portal.clone(), mac: cfg.mac.clone() },
        "dispatcharr" if util::is_web_url(&cfg.url) => {
            let (username, password, api_key) = if cfg.username.trim().is_empty() {
                (String::new(), String::new(), cfg.password.clone())
            } else {
                (cfg.username.clone(), cfg.password.clone(), String::new())
            };
            PlaylistKind::Dispatcharr { server: cfg.url.clone(), username, password, api_key }
        }
        _ => return None,
    })
}

impl App {
    fn schema_cached(&mut self) -> Schema {
        if self.schema.is_none() {
            let schema = self.build_schema();
            let gaps = self.schema_gaps(&schema);
            if !gaps.is_empty() {
                eprintln!("channelboard: settings with no row on any page: {gaps:?}");
            }
            self.schema = Some(schema);
        }
        self.schema.clone().unwrap_or_default()
    }

    /// Everything this device shares, as it is now.
    fn collect_doc(&mut self) -> BTreeMap<String, Value> {
        let schema = self.schema_cached();
        let mut doc = BTreeMap::new();
        for row in &schema.rows {
            let value = self.key_get(&row.key);
            if row.kind == "secret" {
                doc.insert(format!("x:{}", row.key), json!(value));
            } else {
                doc.insert(format!("s:{}", row.key), json!(value));
            }
        }
        for p in &self.store.playlists {
            doc.insert(format!("pl:{}", p.id), json!(playlist_cfg(p)));
        }
        for e in &self.store.epg_sources {
            doc.insert(format!("ep:{}", e.url), json!(EpgCfg { name: e.name.clone() }));
        }
        for a in &self.store.addons {
            doc.insert(format!("ad:{}", a.manifest_url), json!(AddonCfg { enabled: a.enabled }));
        }
        doc
    }

    fn sync_status(&self) -> Status {
        let (version_code, version_name) = crate::tv::app_version();
        Status {
            name: self.join_name.clone(),
            model: crate::tv::device_name(),
            app_version: util::APP_VERSION.to_string(),
            playlist_count: self.store.playlists.len() as u32,
            last_playlist_update: self.store.playlists.iter().map(|p| p.last_update).max().unwrap_or(0),
            last_epg_update: self.opt("epg_last").parse().unwrap_or(0),
            errors: Vec::new(),
            update_problem: crate::tv::update_problem(),
            move_problem: self.move_problem.clone(),
            features: {
                let mut f = vec![channelboard_proto::FEATURE_SPEED_TEST.to_string(), channelboard_proto::FEATURE_MOVE_SERVER.to_string()];
                // Only a TV can install an app; on a computer there is nothing to update this way.
                if cfg!(target_os = "android") {
                    f.push(channelboard_proto::FEATURE_APP_UPDATE.to_string());
                    f.push(channelboard_proto::FEATURE_AUTO_UPDATE.to_string());
                }
                f
            },
            version_code,
            version_name,
        }
    }

    /// Sends what changed here and takes what changed there. One at a time.
    pub fn sync_now(&mut self) {
        if self.offline || self.sync_inflight {
            return;
        }
        let Some(state) = self.store.managed.clone() else { return };
        let doc = self.collect_doc();
        let now = now_ms();
        let mut changes = Config::new();
        for (key, value) in &doc {
            if state.synced.get(key).and_then(|e| e.value.as_ref()) != Some(value) {
                changes.insert(key.clone(), Entry { at: now, value: Some(value.clone()) });
            }
        }
        for (key, entry) in &state.synced {
            if entry.value.is_some() && !doc.contains_key(key) {
                changes.insert(key.clone(), Entry { at: now, value: None });
            }
        }
        let request = SyncRequest {
            revision: state.revision,
            changes: changes.clone(),
            status: self.sync_status(),
            schema_hash: self.schema_cached().hash,
        };
        self.sync_inflight = true;
        self.last_checkin_try = util::now_ts();
        self.spawn(move || JobResult::Synced { sent: changes, result: admin::sync(&state, &request) });
    }

    /// Called every frame: starts a sync when something changed here, and keeps the long wait going.
    pub fn sync_tick(&mut self, now: i64) {
        if self.offline || self.store.managed.is_none() {
            return;
        }
        if !self.sync_inflight && now >= self.sync_retry_at {
            if now - self.sync_checked >= 2 {
                self.sync_checked = now;
                let doc = self.collect_doc();
                let synced = &self.store.managed.as_ref().map(|m| m.synced.clone()).unwrap_or_default();
                let changed = doc.iter().any(|(k, v)| synced.get(k).and_then(|e| e.value.as_ref()) != Some(v))
                    || synced.iter().any(|(k, e)| e.value.is_some() && !doc.contains_key(k));
                if changed || now - self.last_checkin_try >= admin::HEARTBEAT_SECONDS {
                    self.sync_now();
                }
            }
        }
        if !self.wait_inflight && now >= self.sync_retry_at {
            if let Some(state) = self.store.managed.clone() {
                self.wait_inflight = true;
                self.spawn(move || JobResult::Waited(admin::wait(&state, state.revision)));
            }
        }
    }

    pub fn sync_failed(&mut self, error: &str) {
        if error.contains("401") || error.contains("404") {
            self.toast("Your administrator removed this device. It keeps its settings.");
            admin::forget(&mut self.store);
            self.mark_dirty();
            return;
        }
        let wait = if self.sync_backoff == 0 { admin::FIRST_RETRY_SECONDS } else { (self.sync_backoff * 2).min(admin::LAST_RETRY_SECONDS) };
        self.sync_backoff = wait;
        self.sync_retry_at = util::now_ts() + wait;
        self.managed_log(format!("Couldn't sync: {error}"));
    }

    pub fn sync_done(&mut self, sent: Config, reply: SyncReply) {
        self.sync_backoff = 0;
        self.sync_retry_at = 0;
        if let Some(state) = self.store.managed.as_mut() {
            for (key, entry) in sent {
                state.synced.insert(key, entry);
            }
            state.last_checkin = util::now_ts();
            state.revision = reply.revision;
        }
        let mut reload = Vec::new();
        let mut changed_anything = false;
        for (key, entry) in reply.changes {
            let known = self.store.managed.as_ref().and_then(|m| m.synced.get(&key).map(|e| e.at));
            if known.is_some_and(|at| at >= entry.at) {
                continue;
            }
            changed_anything |= self.apply_entry(&key, &entry, &mut reload);
            // What the setting reads back as may differ a little from what was sent (trimmed, for one); remember that,
            // so it isn't taken for a change made here and sent back and forth.
            let mut entry = entry;
            if let Some(name) = key.strip_prefix("s:").or_else(|| key.strip_prefix("x:")) {
                if entry.value.is_some() {
                    entry.value = Some(json!(self.key_get(name)));
                }
            }
            if let Some(state) = self.store.managed.as_mut() {
                state.synced.insert(key, entry);
            }
        }
        for id in reload {
            self.update_playlist(&id);
        }
        if changed_anything {
            self.vod_view_key.clear();
            self.mark_dirty();
        }
        if reply.need_schema {
            if let (Some(state), Some(schema)) = (self.store.managed.clone(), self.schema.clone()) {
                self.spawn(move || {
                    let _ = admin::put_schema(&state, &schema);
                    JobResult::Left
                });
            }
        }
        for action in reply.actions {
            match action {
                Action::ReloadPlaylists => {
                    let ids: Vec<String> = self.store.playlists.iter().map(|p| p.id.clone()).collect();
                    for id in ids {
                        self.update_playlist(&id);
                    }
                    self.managed_log("Reloading playlists".into());
                }
                Action::RefreshEpg => {
                    self.update_all_epg();
                    self.managed_log("Refreshing the guide".into());
                }
                Action::Message { text } => {
                    let text: String = text.chars().take(300).collect();
                    self.toast(format!("Your administrator: {text}"));
                    self.managed_log(format!("Message: {text}"));
                    if let Some(state) = self.store.managed.as_mut() {
                        state.message = text;
                    }
                }
                Action::ClearPin => {
                    self.store.settings.pin_hash.clear();
                    self.store.settings.pin_salt.clear();
                    self.managed_log("The parental PIN was cleared".into());
                    self.toast("Your administrator cleared the parental PIN");
                    self.mark_dirty();
                }
                Action::UpdateApp { version_code, version_name, size, sha256, when_idle } => {
                    let (have, _) = crate::tv::app_version();
                    crate::tv::clear_update_problem();
                    if version_code <= have {
                        self.managed_log(format!("Already up to date ({version_name})"));
                    } else if when_idle {
                        // An automatic update: fetch it now, install it once nothing is going on (`auto_update_tick`).
                        if !crate::tv::can_install_updates() {
                            crate::tv::note_update_problem("Allow Tivicraft to install apps on this TV (Settings > Apps > Security & restrictions > Unknown sources) for automatic updates");
                            self.managed_log("Can't take the automatic update: this app isn't allowed to install apps".into());
                        } else if let Some(state) = self.store.managed.clone() {
                            self.managed_log(format!("Downloading the automatic update {version_name}"));
                            self.spawn(move || JobResult::AutoUpdateDownloaded(admin::download_update(&state, size, &sha256)));
                        }
                    } else if !crate::tv::can_install_updates() {
                        // Without this Android stops the install after the download; ask first, and say why.
                        crate::tv::ask_install_permission();
                        self.managed_log("Can't install the app update: this app isn't allowed to install apps".into());
                        self.toast("To get app updates, turn on Tivicraft in this list, then ask your administrator to send the update again");
                        self.last_checkin_try = 0;
                    } else if let Some(state) = self.store.managed.clone() {
                        self.managed_log(format!("Downloading the app update {version_name}"));
                        self.toast("Your administrator sent an app update. Downloading it…");
                        self.spawn(move || JobResult::UpdateDownloaded(admin::download_update(&state, size, &sha256)));
                    }
                }
                Action::MoveServer { url } => {
                    self.managed_log(format!("Asked to use a new server address: {url}"));
                    self.start_server_move(url, true);
                }
                Action::SpeedTest { target } => {
                    if let Some(state) = self.store.managed.clone() {
                        self.managed_log("Running a speed test".into());
                        self.spawn(move || {
                            if let Err(e) = admin::speed_test(&state, &target) {
                                eprintln!("speed test: {e}");
                            }
                            JobResult::Left
                        });
                    }
                }
            }
        }
    }

    /// Carries one change from the server into this device. True when something here changed.
    fn apply_entry(&mut self, key: &str, entry: &Entry, reload: &mut Vec<String>) -> bool {
        if let Some(name) = key.strip_prefix("s:").or_else(|| key.strip_prefix("x:")) {
            let Some(text) = entry.value.as_ref().and_then(Value::as_str) else { return false };
            if self.key_get(name) == text {
                return false;
            }
            self.key_set(name, text);
            self.managed_log(format!("Changed {name}"));
            return true;
        }
        if let Some(id) = key.strip_prefix("pl:") {
            return self.apply_playlist(id, entry.value.as_ref(), reload);
        }
        if let Some(url) = key.strip_prefix("ep:") {
            match &entry.value {
                Some(v) => {
                    if !self.store.epg_sources.iter().any(|e| e.url == url) && util::is_web_url(url) {
                        let cfg: EpgCfg = serde_json::from_value(v.clone()).unwrap_or_default();
                        self.store.epg_sources.push(EpgSource { name: cfg.name, url: url.to_string(), managed: false, last_update: 0 });
                        return true;
                    }
                }
                None => {
                    let before = self.store.epg_sources.len();
                    self.store.epg_sources.retain(|e| e.url != url);
                    return self.store.epg_sources.len() != before;
                }
            }
            return false;
        }
        if let Some(url) = key.strip_prefix("ad:") {
            match &entry.value {
                Some(v) => {
                    let cfg: AddonCfg = serde_json::from_value(v.clone()).unwrap_or_default();
                    if let Some(a) = self.store.addons.iter_mut().find(|a| a.manifest_url == url) {
                        let changed = a.enabled != cfg.enabled;
                        a.enabled = cfg.enabled;
                        return changed;
                    }
                    if let Ok(manifest_url) = crate::stremio::manifest_url(url) {
                        self.store.addons.push(AddonEntry { manifest_url: manifest_url.clone(), enabled: cfg.enabled, managed: false, manifest: None });
                        self.fetch_manifest(manifest_url);
                        return true;
                    }
                }
                None => {
                    let before = self.store.addons.len();
                    self.store.addons.retain(|a| a.manifest_url != url);
                    return self.store.addons.len() != before;
                }
            }
        }
        false
    }

    fn apply_playlist(&mut self, id: &str, value: Option<&Value>, reload: &mut Vec<String>) -> bool {
        let Some(value) = value else {
            let before = self.store.playlists.len();
            self.store.playlists.retain(|p| p.id != id);
            return self.store.playlists.len() != before;
        };
        let Ok(cfg) = serde_json::from_value::<PlaylistCfg>(value.clone()) else { return false };
        let Some(kind) = kind_of(&cfg) else { return false };
        if let Some(p) = self.store.playlists.iter_mut().find(|p| p.id == id) {
            let connection_changed = p.kind != kind;
            let before = playlist_cfg(p);
            p.name = cfg.name.clone();
            p.kind = kind;
            p.enabled_tv = cfg.enabled_tv;
            p.enabled_vod = cfg.enabled_vod;
            p.epg_url = cfg.epg_url.clone();
            p.user_agent = cfg.user_agent.clone();
            p.options = cfg.options.clone();
            if connection_changed {
                reload.push(id.to_string());
            }
            return before != cfg;
        }
        self.store.playlists.push(Playlist {
            id: id.to_string(),
            name: if cfg.name.is_empty() { "Playlist".into() } else { cfg.name.clone() },
            kind,
            enabled_tv: cfg.enabled_tv,
            enabled_vod: cfg.enabled_vod,
            epg_url: cfg.epg_url.clone(),
            user_agent: cfg.user_agent.clone(),
            managed: false,
            last_update: 0,
            expires: None,
            max_connections: None,
            channels: Vec::new().into(),
            vod: Vec::new().into(),
            options: cfg.options.clone(),
        });
        reload.push(id.to_string());
        true
    }
}
