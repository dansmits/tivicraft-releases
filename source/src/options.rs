//! The settings behind the Settings pages. Each has a name and a text value, with their
//! defaults here in one table. A few older settings keep their own fields, and are reached the same way.

use crate::app::App;
use crate::model::Playlist;

/// Name and default of every setting that isn't one of the older fields.
pub const DEFAULTS: &[(&str, &str)] = &[
    // General
    ("auto_boot", "0"),
    ("auto_wake", "0"),
    ("pip_home", "0"),
    ("confirm_exit", "0"),
    ("udp_proxy", ""),
    // EPG
    ("store_desc", "1"),
    ("epg_on_start", "0"),
    ("epg_on_playlist", "0"),
    ("epg_last", "0"),
    ("epg_status", ""),
    ("subs_addon_seeded", "0"),
    ("cinemeta_seeded", "0"),
    // Settings > About, on a TV not joined to a management server: install new releases by itself, and when it
    // last looked (seconds since 1970).
    ("auto_update", "0"),
    ("auto_update_checked", "0"),
    // Watch sync
    ("scrob_url", ""),
    ("scrob_key", ""),
    ("scrob_recs", "1"),
    // Subtitle style (Nuvio's ranges and defaults)
    ("sub_size", "100"),
    ("sub_bold", "0"),
    ("sub_color", "#FFFFFF"),
    ("sub_opacity", "100"),
    ("sub_outline", "1"),
    ("sub_outline_color", "#000000"),
    ("sub_bottom", "5"),
    // TV guide
    ("guide_names", "1"),
    ("guide_two_line_names", "0"),
    ("guide_catchup_icon", "1"),
    ("guide_highlight_channel", "1"),
    ("guide_two_line_titles", "0"),
    ("guide_progress_only", "1"),
    ("guide_full_height_now", "1"),
    ("guide_animated", "1"),
    ("guide_stay_overlay", "0"),
    ("guide_back_current", "1"),
    ("sort_favorites_first", "0"),
    ("sort_group_playlists", "1"),
    ("preview_on", "1"),
    ("preview_animated", "1"),
    ("preview_autoplay", "0"),
    ("preview_stay", "1"),
    ("preview_timeout", "120"),
    ("names_editor", "0"),
    ("names_prefixes", ""),
    ("names_suffixes", ""),
    // Player: channels list
    ("list_highlight", "1"),
    ("list_dim", "0"),
    ("ov_programs", "1"),
    ("ov_desc", "1"),
    ("ov_autoplay", "0"),
    ("ov_stay", "0"),
    ("pv_animated", "1"),
    ("pv_autoplay", "0"),
    ("pv_stay", "1"),
    // Player: info panel
    ("info_card", "0"),
    ("info_bottom", "0"),
    ("info_date", "1"),
    ("info_names", "1"),
    ("info_desc", "1"),
    ("info_desc_switch", "1"),
    ("info_media", "1"),
    ("info_res", "0"),
    // Player: history and recent channels
    ("hist_tv_btn", "1"),
    ("hist_btn", "1"),
    ("hist_delay", "10"),
    ("hist_current", "1"),
    ("hist_past", "0"),
    ("recent_count", "10"),
    ("recent_delay", "0"),
    ("recent_names", "0"),
    // Player: menu buttons, in the order they show
    ("menu_order", "search,channels,recordings,multiview,pip,video,audio,offset,captions,display,sleep,favorite,options"),
    ("menu_search", "1"),
    ("menu_channels", "1"),
    ("menu_recordings", "1"),
    ("menu_multiview", "1"),
    ("menu_pip", "1"),
    ("menu_video", "1"),
    ("menu_audio", "1"),
    ("menu_offset", "1"),
    ("menu_captions", "1"),
    ("menu_display", "1"),
    ("menu_sleep", "1"),
    ("menu_favorite", "1"),
    ("menu_options", "1"),
    // Player: the rest
    ("clock_on", "0"),
    ("clock_pos", "Top right"),
    ("clock_size", "Medium"),
    ("clock_alpha", "Medium"),
    ("panels_timeout", "5"),
    ("black_switch", "0"),
    // Groups and logos
    ("groups_sort", "By order in playlist"),
    ("groups_order", ""),
    ("show_all_playlists", "1"),
    ("logos_priority", "Prefer logos from playlist"),
    ("logos_folder", ""),
    ("logos_inexact", "0"),
    // The rest of Appearance
    ("language", "System"),
    ("accent", "Blue"),
    ("selection", "White"),
    ("ui_alpha", "50"),
    // Playback
    ("audio_decoder", "Hardware"),
    ("video_decoder", "Hardware"),
    ("afr_tv", "0"),
    ("afr_vod", "0"),
    ("afr_rate", "1"),
    ("afr_5060", "0"),
    ("afr_res", "0"),
    ("afr_delay", "0"),
    ("surround", "0"),
    ("passthrough", "0"),
    ("external", "No"),
    ("skip_back", "1 min"),
    ("skip_fwd", "1 min"),
    ("skip_rw", "10 sec"),
    ("skip_ff", "10 sec"),
    // Parental controls
    ("pin_method", "Picker"),
    ("pin_channels_only", "0"),
    ("pin_settings", "0"),
    ("pin_playlists", "0"),
    ("pin_epg", "0"),
    ("pin_channel_options", "0"),
    ("pin_group_options", "0"),
    // Other > Search, Reminders and VOD (the recording ones keep their older fields)
    ("search_voice", "0"),
    ("search_history", "1"),
    ("search_fav_first", "1"),
    ("search_past", "0"),
    ("search_stay", "0"),
    ("remind_popup_timeout", "10"),
    ("remind_action", "Watch"),
    ("remind_wake", "0"),
    ("vod_autoplay_next", "1"),
];

/// A playlist's own settings and their defaults.
pub const PLAYLIST_DEFAULTS: &[(&str, &str)] = &[
    ("logos", "Default"),
    ("catchup_type", "Auto"),
    ("catchup_days", ""),
    ("catchup_offset", "0:00:00"),
    ("output", "MPEG-TS"),
    ("include_tv", "1"),
    ("include_vod", "1"),
    ("update_hours", "24"),
    ("update_on_start", "0"),
    ("groups_sort", "Default"),
    ("groups_order", ""),
    ("show_new_groups", "1"),
    ("known_groups", ""),
    ("epg_own", "1"),
    ("epg_assigned", ""),
    ("epg_order", ""),
    ("stalker_user", ""),
    ("stalker_pass", ""),
    ("device_id", ""),
    ("device_id2", ""),
    ("serial", ""),
];

pub fn default_of(key: &str) -> &'static str {
    DEFAULTS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("")
}

pub fn playlist_default(key: &str) -> &'static str {
    PLAYLIST_DEFAULTS.iter().find(|(k, _)| *k == key).map(|(_, v)| *v).unwrap_or("")
}

/// A playlist's own setting.
pub fn playlist_opt(playlist: &Playlist, key: &str) -> String {
    playlist.options.get(key).cloned().unwrap_or_else(|| playlist_default(key).to_string())
}

pub fn playlist_flag(playlist: &Playlist, key: &str) -> bool {
    playlist_opt(playlist, key) == "1"
}

fn bool_text(value: bool) -> String {
    if value { "1" } else { "0" }.to_string()
}

/// Reads times like "1 min", "10 sec", as used by the skip steps.
pub fn step_seconds(text: &str) -> i64 {
    let mut parts = text.split_whitespace();
    let number: i64 = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
    match parts.next() {
        Some("min") => number * 60,
        Some("h") => number * 3600,
        _ => number,
    }
}

/// Reads "h:min:sec" or "h:min", either of which may start with a minus sign.
pub fn offset_seconds(text: &str) -> i64 {
    let text = text.trim();
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let parts: Vec<i64> = digits.split(':').map(|p| p.trim().parse().unwrap_or(0)).collect();
    let seconds = match parts.as_slice() {
        [h, m, s] => h * 3600 + m * 60 + s,
        [h, m] => h * 3600 + m * 60,
        [h] => h * 3600,
        _ => 0,
    };
    sign * seconds
}

/// A UDP stream, turned into the address of the home proxy that relays it.
pub fn through_udp_proxy(url: &str, proxy: &str) -> String {
    let proxy = proxy.trim();
    if proxy.is_empty() {
        return url.to_string();
    }
    for scheme in ["udp", "rtp"] {
        if let Some(rest) = url.strip_prefix(&format!("{scheme}://")) {
            return format!("http://{proxy}/{scheme}/{}", rest.trim_start_matches('@'));
        }
    }
    url.to_string()
}

/// Takes the listed prefixes and suffixes off a channel's name.
pub fn edited_name(name: &str, prefixes: &str, suffixes: &str) -> String {
    let mut out = name.trim();
    for prefix in prefixes.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        if let Some(rest) = out.strip_prefix(prefix) {
            out = rest.trim_start();
        }
    }
    for suffix in suffixes.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        if let Some(rest) = out.strip_suffix(suffix) {
            out = rest.trim_end();
        }
    }
    out.to_string()
}

impl App {
    pub fn opt(&self, key: &str) -> String {
        let s = &self.store.settings;
        match key {
            "turn_on_last_channel" => bool_text(s.turn_on_last_channel),
            "show_channel_numbers" => bool_text(s.show_channel_numbers),
            "show_clock" => bool_text(s.show_clock),
            "show_all_channels_category" => bool_text(s.show_all_channels_category),
            "show_favorites_category" => bool_text(s.show_favorites_category),
            "highlight_current" => bool_text(s.highlight_current),
            "dim_past_programs" => bool_text(s.dim_past_programs),
            "user_agent" => s.user_agent.clone(),
            "buffer_size" => s.buffer_size.clone(),
            "sort_channels" => s.sort_channels.clone(),
            "theme" => s.theme.clone(),
            "history_days" => s.history_days.to_string(),
            "epg_past_days" => s.epg_past_days.to_string(),
            "epg_update_hours" => s.epg_update_hours.to_string(),
            "record_pad_before_min" => s.record_pad_before_min.to_string(),
            "record_pad_after_min" => s.record_pad_after_min.to_string(),
            "remind_before_min" => s.remind_before_min.to_string(),
            "recordings_folder" => s.recordings_folder.clone(),
            "player_path" => s.player_path.clone(),
            "extra_player_args" => s.extra_player_args.clone(),
            "pin_unlock_minutes" => s.pin_unlock_minutes.to_string(),
            "font_scale" => s.font_scale.to_string(),
            _ => s.options.get(key).cloned().unwrap_or_else(|| default_of(key).to_string()),
        }
    }

    pub fn flag(&self, key: &str) -> bool {
        self.opt(key) == "1"
    }

    /// Whether the "On" switch for parental controls is on. It starts on if a PIN exists.
    pub fn parental_on(&self) -> bool {
        match self.store.settings.options.get("parental_on") {
            Some(value) => value == "1",
            None => self.pin_set(),
        }
    }

    pub fn set_opt(&mut self, key: &str, value: &str) {
        let on = value == "1";
        let number = value.parse::<u32>().ok();
        let s = &mut self.store.settings;
        match key {
            "turn_on_last_channel" => s.turn_on_last_channel = on,
            "show_channel_numbers" => s.show_channel_numbers = on,
            "show_clock" => s.show_clock = on,
            "show_all_channels_category" => s.show_all_channels_category = on,
            "show_favorites_category" => s.show_favorites_category = on,
            "highlight_current" => s.highlight_current = on,
            "dim_past_programs" => s.dim_past_programs = on,
            "user_agent" => s.user_agent = value.trim().to_string(),
            "buffer_size" => s.buffer_size = value.to_string(),
            "sort_channels" => s.sort_channels = value.to_string(),
            "theme" => s.theme = value.to_string(),
            "history_days" => s.history_days = number.unwrap_or(s.history_days),
            "epg_past_days" => s.epg_past_days = number.unwrap_or(s.epg_past_days),
            "epg_update_hours" => s.epg_update_hours = number.unwrap_or(0),
            "record_pad_before_min" => s.record_pad_before_min = number.unwrap_or(s.record_pad_before_min),
            "record_pad_after_min" => s.record_pad_after_min = number.unwrap_or(s.record_pad_after_min),
            "remind_before_min" => s.remind_before_min = number.unwrap_or(s.remind_before_min),
            "recordings_folder" => s.recordings_folder = value.trim().to_string(),
            "player_path" => s.player_path = value.trim().to_string(),
            "extra_player_args" => s.extra_player_args = value.to_string(),
            "pin_unlock_minutes" => s.pin_unlock_minutes = value.parse().unwrap_or(0),
            "font_scale" => s.font_scale = value.parse().unwrap_or(1.0),
            _ => {
                s.options.insert(key.to_string(), value.to_string());
            }
        }
        self.mark_dirty();
        self.after_option_change(key);
    }

    /// The channel name to show, after the channel names editor.
    pub fn shown_name(&self, name: &str) -> String {
        if self.flag("names_editor") {
            edited_name(name, &self.opt("names_prefixes"), &self.opt("names_suffixes"))
        } else {
            name.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_setting_is_listed_once() {
        for (i, (key, _)) in DEFAULTS.iter().enumerate() {
            assert!(!DEFAULTS[i + 1..].iter().any(|(other, _)| other == key), "{key} is listed twice");
        }
    }

    #[test]
    fn skip_steps_are_read() {
        assert_eq!(step_seconds("10 sec"), 10);
        assert_eq!(step_seconds("2 min"), 120);
    }

    #[test]
    fn offsets_are_read() {
        assert_eq!(offset_seconds("0:30"), 1800);
        assert_eq!(offset_seconds("-1:00"), -3600);
        assert_eq!(offset_seconds("0:00:15"), 15);
    }

    #[test]
    fn udp_streams_go_through_the_proxy() {
        assert_eq!(through_udp_proxy("udp://@239.0.0.1:1234", "192.168.1.2:4022"), "http://192.168.1.2:4022/udp/239.0.0.1:1234");
        assert_eq!(through_udp_proxy("https://e.com/a", "192.168.1.2:4022"), "https://e.com/a");
        assert_eq!(through_udp_proxy("udp://@239.0.0.1:1234", ""), "udp://@239.0.0.1:1234");
    }

    #[test]
    fn channel_names_are_edited() {
        assert_eq!(edited_name("US: News | HD", "US:, UK:", "| HD, | FHD"), "News");
        assert_eq!(edited_name("News", "US:", ""), "News");
    }
}
