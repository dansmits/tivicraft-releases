//! The Settings pages: General, Playlists, EPG, Appearance,
//! Playback, Parental controls, Other and About. This file says what's on each page; `ui_menu_draw` draws
//! them and carries out what a row does.

use crate::app::*;
use crate::model::*;
use crate::options::{playlist_flag, playlist_opt};
use crate::theme::THEMES;
use crate::tv;

#[derive(Clone, PartialEq, Debug)]
pub enum MenuPage {
    General,
    Playlists,
    Playlist(String),
    AddType,
    AddM3u,
    AddXtream,
    AddStalker,
    AddDispatcharr,
    PlaylistEpg(String),
    PlaylistEpgOrder(String),
    PlaylistCatchup(String),
    PlaylistParams(String),
    PlaylistGroups(String),
    PlaylistGroupOrder(String),
    Confirm { title: String, note: String, yes: Cmd },
    Epg,
    EpgSources,
    EpgSource(String),
    EpgAdd,
    Appearance,
    TvGuide,
    ChannelSort,
    Preview,
    NamesEditor,
    Player,
    ChannelsList,
    InfoPanel,
    History,
    MenuButtons,
    MenuOrder,
    Clock,
    Groups,
    Logos,
    Colors,
    Playback,
    Afr,
    Skip,
    Parental,
    Other,
    OtherSearch,
    OtherReminders,
    OtherRecording,
    OtherVod,
    About,
    Movies,
    WatchSync,
    Addon(String),
    Sports,
    Remote,
    RemoteJoin,
    RemoteLog,
    List { title: String, key: String, options: Vec<(String, String)>, note: String },
}

#[derive(Clone, PartialEq, Debug)]
pub enum Cmd {
    BackupData,
    UpdateAllPlaylists,
    AddNext,
    PasteUrl,
    PickFile,
    UpdatePlaylist(String),
    DeletePlaylist(String),
    ApplyParams(String),
    ShowAllGroups(String),
    HideAllGroups(String),
    UpdateEpg,
    ClearEpg,
    AddEpgSource,
    DeleteEpgSource(String),
    ResetWatchTime,
    ClearLogos,
    ParentalSwitch,
    ChangePin,
    ShowHidden,
    ReloadAddon(String),
    MoveAddonUp(String),
    RemoveAddon(String),
    TestDebrid,
    CheckNow,
    Leave,
    Join,
    /// Use the management server address typed on the Remote administration page.
    MoveServer,
    /// Settings > About: look for a newer version, and install the one found.
    CheckUpdate,
    InstallUpdate,
    ScrobSignIn,
    ScrobTest,
    ScrobSignOut,
    /// Opens one page on the phone for several boxes: its title, and each box's key, name and whether it's hidden.
    PhoneForm(String, Vec<(String, String, bool)>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Act {
    None,
    Go(MenuPage),
    Toggle(String),
    Pick { key: String, value: String },
    Text { key: String, title: String, password: bool },
    Do(Cmd),
    Back,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Item,
    Switch(bool),
    Check(bool),
    Picked(bool),
    Header,
    Note,
    /// A button whose work is under way: greyed out, with a spinning ring before its name.
    Busy,
    /// A title and text that can't be chosen, both in grey (the EPG page's "Latest update status").
    Info,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub label: String,
    pub value: Option<String>,
    pub kind: Kind,
    pub act: Act,
    pub enabled: bool,
}

impl Row {
    pub fn selectable(&self) -> bool {
        self.enabled && !matches!(self.kind, Kind::Header | Kind::Note | Kind::Busy | Kind::Info) && self.act != Act::None
    }

    pub fn with_value(mut self, value: impl Into<String>) -> Row {
        self.value = Some(value.into());
        self
    }

    pub fn only_if(mut self, enabled: bool) -> Row {
        self.enabled = enabled;
        self
    }
}

pub fn item(label: impl Into<String>, act: Act) -> Row {
    Row { label: label.into(), value: None, kind: Kind::Item, act, enabled: true }
}

pub fn link(label: impl Into<String>, page: MenuPage) -> Row {
    item(label, Act::Go(page))
}

pub fn run(label: impl Into<String>, cmd: Cmd) -> Row {
    item(label, Act::Do(cmd))
}

pub fn header_row(label: impl Into<String>) -> Row {
    header(label)
}

pub fn note_row(label: impl Into<String>) -> Row {
    note(label)
}

fn header(label: impl Into<String>) -> Row {
    Row { label: label.into(), value: None, kind: Kind::Header, act: Act::None, enabled: true }
}

fn note(label: impl Into<String>) -> Row {
    Row { label: label.into(), value: None, kind: Kind::Note, act: Act::None, enabled: true }
}

fn options_of(values: &[&str]) -> Vec<(String, String)> {
    values.iter().map(|v| (v.to_string(), v.to_string())).collect()
}

fn numbers(values: impl IntoIterator<Item = u32>) -> Vec<(String, String)> {
    values.into_iter().map(|v| (v.to_string(), v.to_string())).collect()
}

/// The minute lists for reminders and recording.
const REMIND_MINUTES: [u32; 10] = [0, 1, 2, 3, 4, 5, 10, 15, 20, 30];
pub const REMIND_ACTIONS: [&str; 3] = ["Watch", "Watch later", "Dismiss"];
const UPDATE_HOURS:[&str; 12] = ["None", "2", "4", "8", "16", "24", "48", "72", "96", "120", "144", "168"];
const STEPS: [&str; 16] = [
    "5 sec", "10 sec", "15 sec", "20 sec", "25 sec", "30 sec", "40 sec", "50 sec", "1 min", "2 min", "3 min", "4 min", "5 min", "6 min", "8 min", "10 min",
];
pub const MENU_BUTTONS: [(&str, &str); 13] = [
    ("search", "Search"),
    ("channels", "Channels list"),
    ("recordings", "Recordings"),
    ("multiview", "Multiview"),
    ("pip", "Picture-in-picture"),
    ("video", "Video tracks"),
    ("audio", "Audio tracks"),
    ("offset", "Audio offset"),
    ("captions", "Closed captions"),
    ("display", "Display mode"),
    ("sleep", "Sleep timer"),
    ("favorite", "Change Favorite status"),
    ("options", "Channel options"),
];

fn update_hours() -> Vec<(String, String)> {
    UPDATE_HOURS.iter().map(|h| (h.to_string(), if *h == "None" { "0".to_string() } else { h.to_string() })).collect()
}

fn hours_text(value: &str) -> String {
    if value == "0" || value.is_empty() { "None".to_string() } else { value.to_string() }
}

/// A list saved one entry per line, or by commas in the default of the menu buttons.
pub fn split_order(text: &str) -> Vec<String> {
    let parts: Vec<&str> = if text.contains('\n') { text.split('\n').collect() } else { text.split(',').collect() };
    parts.into_iter().map(str::trim).filter(|p| !p.is_empty()).map(str::to_string).collect()
}

/// A saved order, with anything new added on the end and anything gone left out.
pub fn ordered(saved: &str, current: &[String]) -> Vec<String> {
    let mut out: Vec<String> = if saved.contains('\n') || !current.iter().any(|c| c.contains(',')) {
        split_order(saved)
    } else {
        vec![saved.trim().to_string()]
    };
    out.retain(|s| current.contains(s));
    for item in current {
        if !out.contains(item) {
            out.push(item.clone());
        }
    }
    out
}

/// The groups a playlist has, in its own order.
pub fn playlist_groups(playlist: &Playlist) -> Vec<String> {
    let mut seen = std::collections::HashSet::new();
    playlist.channels.iter().filter(|c| seen.insert(c.group.clone())).map(|c| c.group.clone()).collect()
}

impl App {
    pub fn toggle(&self, label: &str, key: &str) -> Row {
        Row {
            label: label.to_string(),
            value: None,
            kind: Kind::Switch(self.key_get(key) == "1"),
            act: Act::Toggle(key.to_string()),
            enabled: true,
        }
    }

    pub fn text_row(&self, label: &str, key: &str, password: bool) -> Row {
        let current = self.key_get(key);
        let shown = if current.is_empty() {
            "Not set".to_string()
        } else if password {
            "•".repeat(current.chars().count())
        } else {
            current
        };
        item(label, Act::Text { key: key.to_string(), title: label.to_string(), password }).with_value(shown)
    }

    pub fn list_row(&self, label: &str, key: &str, options: Vec<(String, String)>, note: &str) -> Row {
        let current = self.key_get(key);
        let shown = options.iter().find(|(_, v)| *v == current).map(|(l, _)| l.clone()).unwrap_or(current);
        link(label, MenuPage::List { title: label.to_string(), key: key.to_string(), options, note: note.to_string() }).with_value(shown)
    }

    pub fn playlist_of(&self, id: &str) -> Option<&Playlist> {
        self.store.playlists.iter().find(|p| p.id == id)
    }

    /// Every guide the Settings pages can talk about, the playlists' own first.
    fn guide_urls(&self) -> Vec<(String, String, bool)> {
        let mut out: Vec<(String, String, bool)> = Vec::new();
        for p in self.store.playlists.iter().filter(|p| !p.epg_url.is_empty()) {
            if !out.iter().any(|(u, _, _)| *u == p.epg_url) {
                out.push((p.epg_url.clone(), p.name.clone(), true));
            }
        }
        for source in &self.store.epg_sources {
            if !out.iter().any(|(u, _, _)| *u == source.url) {
                let name = if source.name.is_empty() { source.url.clone() } else { source.name.clone() };
                out.push((source.url.clone(), name, false));
            }
        }
        out
    }

    pub fn menu_rows(&self, page: &MenuPage) -> (String, Vec<Row>) {
        if let Some(found) = self.more_rows(page) {
            return found;
        }
        match page {
            MenuPage::General => ("General".into(), {
                let mut rows = vec![
                self.toggle("Auto start app on boot", "auto_boot"),
                self.toggle("Auto start app on wake up from sleep mode", "auto_wake").with_value("May not work on all devices"),
                self.toggle("Turn on last channel on app start", "turn_on_last_channel"),
                self.toggle("Switch to picture-in-picture mode on press Home", "pip_home"),
                self.toggle("Confirm exit by second press Back", "confirm_exit"),
                self.phone_row("General", vec![
                    ("user_agent".to_string(), "User-Agent".to_string(), false),
                    ("udp_proxy".to_string(), "UDP proxy (address:port)".to_string(), false),
                    ("restore".to_string(), "Link to a backup file, or the path of a local backup file".to_string(), false),
                ]),
                self.text_row("User-Agent", "user_agent", false),
                self.text_row("UDP proxy (address:port)", "udp_proxy", false),
                run("Back up data", Cmd::BackupData),
                item("Restore data", Act::Text { key: "restore".into(), title: "Enter link to a backup file, or the path of a local backup file".into(), password: false }),
                ];
                // This app's way back for channels hidden from the channel menu.
                if !self.store.hidden_channels.is_empty() {
                    rows.push(run(format!("Show {} hidden channels again", self.store.hidden_channels.len()), Cmd::ShowHidden));
                }
                rows
            }),
            MenuPage::Playlists => {
                let mut rows = Vec::new();
                for p in &self.store.playlists {
                    let value = if self.updating.contains(&p.id) { "Updating…".to_string() } else { format!("Channels: {}", p.channels.len()) };
                    rows.push(link(p.name.clone(), MenuPage::Playlist(p.id.clone())).with_value(value));
                }
                rows.push(link("Add playlist", MenuPage::AddType));
                rows.push(run("Update all playlists", Cmd::UpdateAllPlaylists));
                ("Playlists".into(), rows)
            }
            MenuPage::Playlist(id) => self.playlist_page(id),
            MenuPage::PlaylistEpg(id) => {
                let Some(p) = self.playlist_of(id) else { return (String::new(), Vec::new()) };
                let mut rows = vec![
                    link("Manage sources", MenuPage::EpgSources),
                    link("Change sources priority", MenuPage::PlaylistEpgOrder(id.clone())),
                    header("Assigned sources"),
                ];
                if !p.epg_url.is_empty() {
                    rows.push(self.toggle(&format!("Default ({})", p.name), &format!("pl:{id}:epg_own")).with_value(p.epg_url.clone()));
                }
                for source in &self.store.epg_sources {
                    let name = if source.name.is_empty() { source.url.clone() } else { source.name.clone() };
                    rows.push(self.toggle(&name, &format!("assign:{id}:{}", source.url)).with_value(source.url.clone()));
                }
                (format!("EPG sources ({})", p.name), rows)
            }
            MenuPage::PlaylistCatchup(id) => {
                let Some(p) = self.playlist_of(id) else { return (String::new(), Vec::new()) };
                let mut days_row = self.list_row("Duration, days", &format!("pl:{id}:catchup_days"), numbers(1..=14), "");
                if playlist_opt(p, "catchup_days").is_empty() {
                    let provided = p.channels.iter().filter_map(|c| c.catchup.as_ref().map(|k| k.days)).max().unwrap_or(0);
                    days_row.value = Some(provided.to_string());
                }
                ("Catch-up".into(), vec![
                    self.list_row("Type", &format!("pl:{id}:catchup_type"), options_of(&["None", "Auto", "Xtream Codes", "Flussonic"]), ""),
                    days_row,
                    self.text_row("Start time offset, h:min:sec", &format!("pl:{id}:catchup_offset"), false),
                ])
            }
            MenuPage::PlaylistParams(id) => self.playlist_params(id),
            MenuPage::PlaylistGroups(id) => {
                let Some(p) = self.playlist_of(id) else { return (String::new(), Vec::new()) };
                let mut rows = vec![
                    self.list_row("Groups sorting", &format!("pl:{id}:groups_sort"), options_of(&["Default", "By order in playlist", "By name", "Manual"]), ""),
                    link("Reorder groups", MenuPage::PlaylistGroupOrder(id.clone())),
                    run("Show all groups", Cmd::ShowAllGroups(id.clone())),
                    run("Hide all groups", Cmd::HideAllGroups(id.clone())),
                    self.toggle("Show newly added groups", &format!("pl:{id}:show_new_groups")),
                    header("Groups"),
                ];
                for group in playlist_groups(p) {
                    rows.push(self.toggle(&group, &format!("group:{group}")));
                }
                ("Manage groups".into(), rows)
            }
            MenuPage::PlaylistGroupOrder(_) | MenuPage::MenuOrder | MenuPage::PlaylistEpgOrder(_) => {
                let title = match page {
                    MenuPage::MenuOrder => "Reorder buttons",
                    MenuPage::PlaylistEpgOrder(_) => "Change sources priority",
                    _ => "Reorder groups",
                };
                let items = self.reorder_items(page).map(|(_, items)| items).unwrap_or_default();
                let label = |entry: String| MENU_BUTTONS.iter().find(|(k, _)| *k == entry).map(|(_, l)| l.to_string()).unwrap_or(entry);
                (title.into(), items.into_iter().map(|i| item(label(i), Act::Back)).collect())
            }
            MenuPage::Confirm { title, note: text, yes } => {
                let mut rows = Vec::new();
                if !text.is_empty() {
                    rows.push(note(text.clone()));
                }
                rows.push(run("Yes", yes.clone()));
                rows.push(item("No", Act::Back));
                (title.clone(), rows)
            }
            MenuPage::Epg => self.epg_page(),
            MenuPage::EpgSources => {
                let mut rows = Vec::new();
                for (url, name, own) in self.guide_urls() {
                    let default = own || self.key_get(&format!("epgdef:{url}")) == "1";
                    let label = if default { format!("{name} (default)") } else { name };
                    rows.push(link(label, MenuPage::EpgSource(url.clone())).with_value(url));
                }
                rows.push(link("Add source", MenuPage::EpgAdd));
                rows.push(note("EPG sources should be assigned in the playlist settings"));
                ("EPG sources".into(), rows)
            }
            MenuPage::EpgSource(url) => self.epg_source_page(url),
            MenuPage::EpgAdd => ("Add source".into(), vec![
                self.phone_row("Add source", vec![("form:epg_name".to_string(), "Source name".to_string(), false), ("form:epg_url".to_string(), "EPG URL".to_string(), false)]),
                self.text_row("Source name", "form:epg_name", false),
                self.text_row("EPG URL", "form:epg_url", false),
                run("Add source", Cmd::AddEpgSource).only_if(!self.epg_form_url.trim().is_empty()),
            ]),
            MenuPage::Appearance => {
                let font = match self.store.settings.font_scale {
                    s if s < 0.95 => "Small",
                    s if s < 1.1 => "Medium",
                    s if s < 1.3 => "Large",
                    _ => "Very large",
                };
                let sizes = [("Small", "0.85"), ("Medium", "1"), ("Large", "1.2"), ("Very large", "1.4")];
                let mut font_row = self.list_row("Font size", "font_scale", sizes.iter().map(|(l, v)| (l.to_string(), v.to_string())).collect(), "");
                font_row.value = Some(font.to_string());
                ("Appearance".into(), vec![
                    link("TV guide", MenuPage::TvGuide),
                    link("Player", MenuPage::Player),
                    link("Groups", MenuPage::Groups),
                    link("Logos", MenuPage::Logos),
                    self.list_row("Language", "language", options_of(&["System", "English"]), ""),
                    font_row,
                    link("Color theme", MenuPage::Colors).with_value(format!("{}  ·  {}", self.opt("theme"), self.opt("accent"))),
                    self.list_row("User interface transparency, %", "ui_alpha", numbers((0..=100).step_by(10)), ""),
                ])
            }
            MenuPage::TvGuide => ("TV guide".into(), vec![
                link("Channels sorting", MenuPage::ChannelSort).with_value(self.opt("sort_channels")),
                link("Preview", MenuPage::Preview).with_value(if self.flag("preview_on") { "On" } else { "Off" }),
                link("Channel names editor", MenuPage::NamesEditor).with_value(if self.flag("names_editor") { "On" } else { "Off" }),
                self.toggle("Show channel numbers", "show_channel_numbers"),
                self.toggle("Show channel names", "guide_names"),
                self.toggle("Two-line channel names", "guide_two_line_names"),
                self.toggle("Show catch-up icon in channels list", "guide_catchup_icon"),
                self.toggle("Highlight current channel in color", "guide_highlight_channel"),
                self.toggle("Two-line program titles", "guide_two_line_titles"),
                self.toggle("Highlight current programs", "highlight_current"),
                self.toggle("Highlight progress only", "guide_progress_only"),
                self.toggle("Show current time indicator at full height", "guide_full_height_now"),
                self.toggle("Animated channels scrolling", "guide_animated"),
                self.toggle("Stay on TV guide when switching channels in overlay mode", "guide_stay_overlay"),
                self.toggle("Use Back to return to current programs", "guide_back_current"),
            ]),
            MenuPage::ChannelSort => {
                let current = self.opt("sort_channels");
                let mut rows: Vec<Row> = ["By order in playlist", "By name", "By date added", "By watch time"]
                    .iter()
                    .map(|o| Row {
                        label: o.to_string(),
                        value: None,
                        kind: Kind::Picked(current == *o),
                        act: Act::Pick { key: "sort_channels".into(), value: o.to_string() },
                        enabled: true,
                    })
                    .collect();
                rows.push(self.toggle("Show favorite channels first", "sort_favorites_first"));
                rows.push(self.toggle("Group channels by playlists in \"All playlists\" category", "sort_group_playlists"));
                rows.push(link("Reset watch time", MenuPage::Confirm { title: "Reset watch time?".into(), note: String::new(), yes: Cmd::ResetWatchTime }));
                rows.push(note("This setting defines the global sorting for all groups. You can override the sorting method for individual groups or manually sort channels in the group options."));
                ("Channels sorting".into(), rows)
            }
            MenuPage::Preview => {
                let on = self.flag("preview_on");
                ("Preview".into(), vec![
                    self.toggle(if on { "On" } else { "Off" }, "preview_on"),
                    self.toggle("Animated transition", "preview_animated").only_if(on),
                    self.toggle("Autoplay channels", "preview_autoplay").only_if(on),
                    self.toggle("Stay on TV guide when switching channels", "preview_stay").only_if(on),
                    self.list_row("Full screen switching timeout, sec", "preview_timeout", numbers([0, 10, 20, 30, 45, 60, 90, 120, 180, 240, 300]), "").only_if(on),
                ])
            }
            MenuPage::NamesEditor => {
                let on = self.flag("names_editor");
                ("Channel names editor".into(), vec![
                    self.toggle(if on { "On" } else { "Off" }, "names_editor"),
                    self.phone_row("Channel names editor", vec![
                        ("names_prefixes".to_string(), "Prefixes to remove".to_string(), false),
                        ("names_suffixes".to_string(), "Suffixes to remove".to_string(), false),
                    ]).only_if(on),
                    self.text_row("Prefixes to remove", "names_prefixes", false).only_if(on),
                    self.text_row("Suffixes to remove", "names_suffixes", false).only_if(on),
                    note("Enter the comma separated lists of prefixes and suffixes to remove from channel names, for example, \"US:, UK:\" and \"| HD, | FHD\""),
                ])
            }
            MenuPage::Player => ("Player".into(), vec![
                link("Channels list", MenuPage::ChannelsList),
                link("Info panel", MenuPage::InfoPanel),
                link("History / Recent channels", MenuPage::History),
                link("Menu", MenuPage::MenuButtons),
                link("Clock", MenuPage::Clock).with_value(if self.flag("clock_on") { "On" } else { "Off" }),
                self.list_row("Panels timeout, sec", "panels_timeout", numbers(1..=15), ""),
                self.toggle("Show black screen when switching channels", "black_switch"),
            ]),
            MenuPage::ChannelsList => ("Channels list".into(), vec![
                self.toggle("Highlight current programs in color", "list_highlight"),
                self.toggle("Dim past programs", "list_dim"),
                header("Overlay mode"),
                self.toggle("Show programs", "ov_programs"),
                self.toggle("Show program description", "ov_desc"),
                self.toggle("Autoplay channels", "ov_autoplay"),
                self.toggle("Stay on list when switching channels", "ov_stay"),
                header("Preview mode"),
                self.toggle("Animated transition", "pv_animated"),
                self.toggle("Autoplay channels", "pv_autoplay"),
                self.toggle("Stay on list when switching channels", "pv_stay"),
            ]),
            MenuPage::InfoPanel => ("Info panel".into(), vec![
                self.toggle("Card style", "info_card"),
                self.toggle("Show info panel at the bottom when switching channels", "info_bottom"),
                self.toggle("Show clock", "show_clock"),
                self.toggle("Show date on clock", "info_date"),
                self.toggle("Show playlist and group name", "info_names"),
                self.toggle("Show program description", "info_desc"),
                self.toggle("Show description when switching channels only", "info_desc_switch"),
                self.toggle("Show media properties", "info_media"),
                self.toggle("Show video resolution instead of labels", "info_res").with_value("For example, \"1920x1080\" instead of \"FHD\""),
            ]),
            MenuPage::History => ("History / Recent channels".into(), vec![
                self.toggle("Show \"TV guide\" button", "hist_tv_btn"),
                self.toggle("Show \"History\" button", "hist_btn"),
                header("History"),
                self.list_row("History day count", "history_days", numbers(1..=14), ""),
                self.list_row("Delay before adding to history, sec", "hist_delay", numbers([0, 5, 10, 15, 20, 30, 60]), ""),
                self.toggle("Show current programs", "hist_current"),
                self.toggle("Show past programs without catch-up", "hist_past"),
                header("Recent channels"),
                self.list_row("Recent channel count", "recent_count", numbers(1..=20), ""),
                self.list_row("Delay before adding to recent channels, sec", "recent_delay", numbers([0, 5, 10, 15, 20, 30, 60]), ""),
                self.toggle("Show channel names", "recent_names"),
            ]),
            MenuPage::MenuButtons => {
                let mut rows = vec![link("Reorder buttons", MenuPage::MenuOrder), header("Visible buttons")];
                for (key, label) in MENU_BUTTONS {
                    rows.push(self.toggle(label, &format!("menu_{key}")));
                }
                ("Menu".into(), rows)
            }
            MenuPage::Clock => {
                let on = self.flag("clock_on");
                ("Clock".into(), vec![
                    self.toggle(if on { "On" } else { "Off" }, "clock_on"),
                    self.list_row("Position", "clock_pos", options_of(&["Top left", "Top right", "Bottom left", "Bottom right"]), "").only_if(on),
                    self.list_row("Size", "clock_size", options_of(&["Small", "Medium", "Large"]), "").only_if(on),
                    self.list_row("Transparency", "clock_alpha", options_of(&["Low", "Medium", "High"]), "").only_if(on),
                ])
            }
            MenuPage::Groups => ("Groups".into(), vec![
                self.list_row("Groups sorting", "groups_sort", options_of(&["By order in playlist", "By name", "Manual"]), ""),
                self.toggle("Show \"All playlists\" category", "show_all_playlists"),
                self.toggle("Show \"Favorites\" category", "show_favorites_category"),
                self.toggle("Show \"All channels\" category", "show_all_channels_category"),
            ]),
            MenuPage::Logos => {
                let mut folder = self.text_row("Logos folder", "logos_folder", false);
                if self.opt("logos_folder").is_empty() {
                    folder.value = Some("—".into());
                }
                ("Logos".into(), vec![
                    self.list_row("Logos priority", "logos_priority", options_of(&["Prefer logos from playlist", "Prefer logos from EPG", "Prefer logos from folder"]), ""),
                    self.phone_row("Logos folder", vec![("logos_folder".to_string(), "Logos folder".to_string(), false)]),
                    folder,
                    self.toggle("Inexact matching for logos files", "logos_inexact"),
                    run("Clear logos cache", Cmd::ClearLogos),
                ])
            }
            MenuPage::Colors => ("Color theme".into(), vec![
                self.list_row("Background color", "theme", THEMES.iter().map(|t| (t.name.to_string(), t.name.to_string())).collect(), ""),
                self.list_row("Accent color", "accent", THEMES.iter().filter(|t| t.name != "Dark" && t.name != "Dark grey").map(|t| (t.name.to_string(), t.name.to_string())).collect(), ""),
                self.list_row("Selection color", "selection", options_of(&["White", "Accent color"]), ""),
            ]),
            MenuPage::Playback => ("Playback".into(), vec![
                self.list_row("Buffer size", "buffer_size", options_of(&["None", "Small", "Medium", "Large", "Very large"]), "The buffer size determines duration of video that must be downloaded to start playback. Try increasing this size if you frequently see buffering while watching. This can increase the channel switching time."),
                self.list_row("Audio decoder", "audio_decoder", options_of(&["Hardware", "Software"]), "Try the software audio decoder if your device has issues when decoding audio using the hardware decoder"),
                self.list_row("Video decoder", "video_decoder", options_of(&["Hardware", "Software"]), "Try the software video decoder if your device has issues when decoding video using the hardware decoder"),
                link("Auto frame rate (AFR)", MenuPage::Afr).with_value(if self.flag("afr_tv") || self.flag("afr_vod") { "On" } else { "Off" }),
                self.toggle("Select surround audio track by default", "surround"),
                self.toggle("Audio passthrough", "passthrough"),
                self.list_row("Use external player", "external", options_of(&["Yes", "No", "For VOD only"]), ""),
                link("Skip steps", MenuPage::Skip),
            ]),
            MenuPage::Afr => ("Auto frame rate (AFR)".into(), vec![
                self.toggle("Enable for TV", "afr_tv"),
                self.toggle("Enable for VOD", "afr_vod"),
                self.toggle("Switch screen refresh rate", "afr_rate"),
                self.toggle("Switch rate for 50/60 FPS only", "afr_5060"),
                self.toggle("Switch screen resolution", "afr_res"),
                self.list_row("Delay before switching, sec", "afr_delay", numbers(0..=10), ""),
                note("Turn on this setting to switch TV refresh rate to match the video frame rate. This can make playback more smooth. Note that not all devices support auto frame rate."),
            ]),
            MenuPage::Skip => ("Skip steps".into(), vec![
                self.list_row("Skip step for time bar (backward)", "skip_back", options_of(&STEPS), ""),
                self.list_row("Skip step for time bar (forward)", "skip_fwd", options_of(&STEPS), ""),
                self.list_row("Skip step for RW button", "skip_rw", options_of(&STEPS), ""),
                self.list_row("Skip step for FF button", "skip_ff", options_of(&STEPS), ""),
            ]),
            MenuPage::Parental => {
                let on = self.parental_on();
                let mut master = run(if on { "On" } else { "Off" }, Cmd::ParentalSwitch);
                master.kind = Kind::Switch(on);
                let unlock_options = [("Always require", "0"), ("10 min", "10"), ("30 min", "30"), ("1 h", "60"), ("2 h", "120")];
                let unlock = self.list_row("Don't require PIN after unlocking", "pin_unlock_minutes", unlock_options.iter().map(|(l, v)| (l.to_string(), v.to_string())).collect(), "").only_if(on);
                ("Parental controls".into(), vec![
                    master,
                    run("Change PIN", Cmd::ChangePin).only_if(on),
                    self.list_row("PIN input method", "pin_method", options_of(&["Picker", "Keyboard"]), "").only_if(on),
                    unlock,
                    self.toggle("Don't require for channels only", "pin_channels_only").only_if(on),
                    header("Require PIN for"),
                    self.toggle("Settings", "pin_settings").only_if(on),
                    self.toggle("Settings | Playlists", "pin_playlists").only_if(on),
                    self.toggle("Settings | EPG", "pin_epg").only_if(on),
                    self.toggle("Channel options", "pin_channel_options").only_if(on),
                    self.toggle("Group options", "pin_group_options").only_if(on),
                ])
            }
            // The Other page: four sub-pages.
            MenuPage::Other => ("Other".into(), vec![
                link("Search", MenuPage::OtherSearch),
                link("Reminders", MenuPage::OtherReminders),
                link("Recording", MenuPage::OtherRecording),
                link("VOD", MenuPage::OtherVod),
            ]),
            MenuPage::OtherSearch => {
                let mut rows = Vec::new();
                if tv::INSIDE {
                    rows.push(self.toggle("Prefer voice search", "search_voice"));
                }
                rows.extend([
                    self.toggle("Show search history", "search_history"),
                    self.toggle("Show favorite channels first", "search_fav_first"),
                    self.toggle("Show past programs without catch-up", "search_past"),
                    self.toggle("Stay on search screen when switching channels", "search_stay"),
                ]);
                ("Search".into(), rows)
            }
            MenuPage::OtherReminders => {
                let timeouts = [("None", "0"), ("5", "5"), ("10", "10"), ("15", "15"), ("20", "20"), ("30", "30"), ("40", "40"), ("50", "50"), ("60", "60")];
                let mut rows = vec![
                    self.list_row("Remind before program start, min", "remind_before_min", numbers(REMIND_MINUTES), ""),
                    self.list_row("Popup timeout, sec", "remind_popup_timeout", timeouts.iter().map(|(l, v)| (l.to_string(), v.to_string())).collect(), ""),
                    self.list_row("Default action", "remind_action", options_of(&REMIND_ACTIONS), ""),
                ];
                if tv::INSIDE {
                    rows.push(self.toggle("Wake up from sleep mode", "remind_wake").with_value("May not work on all devices"));
                }
                ("Reminders".into(), rows)
            }
            MenuPage::OtherRecording => {
                let folder = if tv::INSIDE {
                    // Android only lets the app write to its own folder, so the folder is shown, not chosen.
                    let shown = crate::player::default_recordings_folder().display().to_string();
                    Row { label: "Recordings folder".into(), value: Some(shown), kind: Kind::Info, act: Act::None, enabled: true }
                } else {
                    self.text_row("Recordings folder", "recordings_folder", false)
                };
                let mut rows = vec![
                    folder,
                    self.list_row("Start recording before program start, min", "record_pad_before_min", numbers(REMIND_MINUTES), ""),
                    self.list_row("Stop recording after program end, min", "record_pad_after_min", numbers(REMIND_MINUTES), ""),
                ];
                if !tv::INSIDE {
                    rows.push(header("Media player on this computer"));
                    rows.push(self.text_row("Player path", "player_path", false));
                    rows.push(self.text_row("Extra player options", "extra_player_args", false));
                }
                ("Recording".into(), rows)
            }
            MenuPage::OtherVod => ("VOD".into(), vec![self.toggle("Autoplay next episode", "vod_autoplay_next")]),
            // About: the device, the version, the licence and what's used from other projects.
            MenuPage::About => {
                let info = |label: &str, value: String| Row { label: label.into(), value: Some(value), kind: Kind::Info, act: Act::None, enabled: true };
                let version = if tv::INSIDE {
                    let (_, name) = tv::app_version();
                    if name.is_empty() { crate::util::APP_VERSION.to_string() } else { name }
                } else {
                    crate::util::APP_VERSION.to_string()
                };
                let mut rows = vec![
                    info("Device name", tv::device_name()),
                    info("Version", version),
                ];
                if tv::INSIDE {
                    let status = if self.update_status.is_empty() {
                        if self.store.managed.is_some() { "From the management server, or GitHub if it has none" } else { "From GitHub" }.to_string()
                    } else {
                        self.update_status.clone()
                    };
                    rows.push(run("Check for updates", Cmd::CheckUpdate).with_value(status));
                    if let Some(offer) = &self.update_offer {
                        let size = format!("{:.0} MB {}", offer.info.size as f64 / 1e6, offer.from_text());
                        rows.push(run(format!("Install {}", offer.info.version_name), Cmd::InstallUpdate).with_value(size));
                    }
                    if !self.update_problem_seen.is_empty() {
                        rows.push(note(self.update_problem_seen.clone()));
                    }
                    if self.store.managed.is_none() {
                        rows.push(self.toggle("Install updates automatically", "auto_update"));
                        rows.push(note("Looks for a new release once a day, and installs it when you leave Tivicraft or the TV goes to sleep, or after 5 minutes with nothing playing. Android 12 and later install it without asking once Tivicraft has updated itself once; older Android asks you to press Install."));
                    } else {
                        rows.push(note("Automatic updates for this TV are set on your management server's page."));
                    }
                }
                rows.extend([
                    info("License", format!("{} is free software under the GNU GPL version 3", crate::util::APP_NAME)),
                    note("Includes egui_glow (MIT or Apache-2.0) and the Roboto font (Apache-2.0). NOTICE.md in the source code lists everything used from other projects."),
                ]);
                ("About".into(), rows)
            }
            MenuPage::List { title, key, options, note: text } => {
                let current = self.key_get(key);
                let mut rows: Vec<Row> = options
                    .iter()
                    .map(|(label, value)| Row {
                        label: label.clone(),
                        value: None,
                        kind: Kind::Picked(*value == current),
                        act: Act::Pick { key: key.clone(), value: value.clone() },
                        enabled: true,
                    })
                    .collect();
                if !text.is_empty() {
                    rows.push(note(text.clone()));
                }
                (title.clone(), rows)
            }
            _ => (String::new(), Vec::new()),
        }
    }

    fn epg_page(&self) -> (String, Vec<Row>) {
        let status = self.opt("epg_status");
        let mut hours = self.list_row("Update interval, hours", "epg_update_hours", update_hours(), "");
        hours.value = hours.value.map(|v| hours_text(&v));
        // While sources download, a ring spins on Update EPG and greys out both buttons.
        let busy = !self.epg_loading.is_empty();
        let mut update = run("Update EPG", Cmd::UpdateEpg);
        if busy {
            update.kind = Kind::Busy;
        }
        let status = Row {
            label: "Latest update status".into(),
            value: Some(if status.is_empty() { "No updates yet".to_string() } else { status }),
            kind: Kind::Info,
            act: Act::None,
            enabled: true,
        };
        ("EPG".into(), vec![
            link("EPG sources", MenuPage::EpgSources),
            self.list_row("Past days to keep EPG", "epg_past_days", numbers(1..=14), ""),
            self.toggle("Store program descriptions", "store_desc"),
            header("Update options"),
            hours,
            self.toggle("Update on app start", "epg_on_start"),
            self.toggle("Update on playlists change", "epg_on_playlist"),
            update,
            run("Clear EPG", Cmd::ClearEpg).only_if(!busy),
            status,
        ])
    }

    fn epg_source_page(&self, url: &str) -> (String, Vec<Row>) {
        let own = self.store.playlists.iter().find(|p| p.epg_url == url);
        let name = own.map(|p| p.name.clone()).or_else(|| {
            self.store.epg_sources.iter().find(|s| s.url == url).map(|s| if s.name.is_empty() { s.url.clone() } else { s.name.clone() })
        });
        let mut rows = vec![
            self.phone_row("EPG source", vec![
                (format!("epgname:{url}"), "Source name".to_string(), false),
                (format!("epgurl:{url}"), "EPG URL".to_string(), false),
            ]),
            self.text_row("Source name", &format!("epgname:{url}"), false),
            self.text_row("EPG URL", &format!("epgurl:{url}"), false),
        ];
        let mut offset = self.text_row("Time offset, h:min", &format!("epgoff:{url}"), false);
        if self.key_get(&format!("epgoff:{url}")).is_empty() {
            offset.value = Some("0:00".into());
        }
        rows.push(offset);
        if own.is_some() {
            rows.push(Row { label: "Default source".into(), value: None, kind: Kind::Switch(true), act: Act::None, enabled: true });
        } else {
            rows.push(self.toggle("Default source", &format!("epgdef:{url}")));
            rows.push(link("Delete source", MenuPage::Confirm { title: "Delete source?".into(), note: String::new(), yes: Cmd::DeleteEpgSource(url.to_string()) }));
        }
        (name.unwrap_or_else(|| "EPG source".into()), rows)
    }

    fn playlist_page(&self, id: &str) -> (String, Vec<Row>) {
        let Some(p) = self.playlist_of(id) else { return (String::new(), Vec::new()) };
        let sources = usize::from(!p.epg_url.is_empty() && playlist_flag(p, "epg_own"))
            + self.store.epg_sources.iter().filter(|s| self.key_get(&format!("assign:{id}:{}", s.url)) == "1").count();
        let sources_text = if sources == 1 { "1 source".to_string() } else { format!("{sources} sources") };
        let params = match p.kind {
            PlaylistKind::M3u { .. } => "M3U playlist parameters",
            PlaylistKind::Xtream { .. } => "Xtream Codes parameters",
            PlaylistKind::Stalker { .. } => "Stalker Portal parameters",
            PlaylistKind::Dispatcharr { .. } => "Dispatcharr parameters",
        };
        let mut hours = self.list_row("Update interval, hours", &format!("pl:{id}:update_hours"), update_hours(), "");
        hours.value = hours.value.map(|v| hours_text(&v));
        let logos = playlist_opt(p, "logos");
        let logos_shown = if logos == "Default" { self.opt("logos_priority") } else { logos };
        let logo_options = options_of(&["Default", "Prefer logos from playlist", "Prefer logos from EPG", "Prefer logos from folder"]);
        let rows = vec![
            self.toggle("Enable playlist", &format!("pl:{id}:enabled")),
            self.phone_row("Playlist", vec![
                (format!("pl:{id}:name"), "Playlist name".to_string(), false),
                (format!("pl:{id}:ua"), "User-Agent".to_string(), false),
            ]),
            self.text_row("Playlist name", &format!("pl:{id}:name"), false),
            link("EPG sources", MenuPage::PlaylistEpg(id.to_string())).with_value(sources_text),
            self.list_row("Logos priority", &format!("pl:{id}:logos"), logo_options, "").with_value(logos_shown),
            link("Catch-up", MenuPage::PlaylistCatchup(id.to_string())).with_value(playlist_opt(p, "catchup_type")),
            self.text_row("User-Agent", &format!("pl:{id}:ua"), false),
            link(params, MenuPage::PlaylistParams(id.to_string())),
            link("Manage groups", MenuPage::PlaylistGroups(id.to_string())),
            header("Update options"),
            hours,
            self.toggle("Update on app start", &format!("pl:{id}:update_on_start")),
            run("Update playlist", Cmd::UpdatePlaylist(id.to_string())),
            link("Delete playlist", MenuPage::Confirm { title: "Delete playlist?".into(), note: p.name.clone(), yes: Cmd::DeletePlaylist(id.to_string()) }),
        ];
        (p.name.clone(), rows)
    }

    fn playlist_params(&self, id: &str) -> (String, Vec<Row>) {
        let Some(p) = self.playlist_of(id) else { return (String::new(), Vec::new()) };
        let key = |name: &str| format!("pl:{id}:{name}");
        let mut rows = Vec::new();
        let title = match &p.kind {
            PlaylistKind::M3u { .. } => {
                rows.push(self.phone_row("M3U playlist parameters", vec![(key("server"), "Playlist URL".to_string(), false)]));
                rows.push(self.text_row("Playlist URL", &key("server"), false));
                "M3U playlist parameters"
            }
            PlaylistKind::Xtream { .. } => {
                rows.push(self.phone_row("Xtream Codes parameters", vec![
                    (key("server"), "Server address".to_string(), false),
                    (key("username"), "Username".to_string(), false),
                    (key("password"), "Password".to_string(), true),
                ]));
                rows.push(self.text_row("Server address", &key("server"), false));
                rows.push(self.text_row("Username", &key("username"), false));
                rows.push(self.text_row("Password", &key("password"), false));
                rows.push(self.list_row("Output format", &key("output"), options_of(&["MPEG-TS", "HLS"]), ""));
                rows.push(self.toggle("Include TV channels", &key("include_tv")));
                rows.push(self.toggle("Include VOD", &key("include_vod")));
                "Xtream Codes parameters"
            }
            PlaylistKind::Stalker { .. } => {
                rows.push(self.phone_row("Stalker Portal parameters", vec![
                    (key("server"), "Server address".to_string(), false),
                    (key("mac"), "MAC address".to_string(), false),
                    (key("stalker_user"), "Username (optional)".to_string(), false),
                    (key("stalker_pass"), "Password (optional)".to_string(), true),
                    (key("device_id"), "Device ID (optional)".to_string(), false),
                    (key("device_id2"), "Device ID 2 (optional)".to_string(), false),
                    (key("serial"), "Serial number (optional)".to_string(), false),
                ]));
                rows.push(self.text_row("Server address", &key("server"), false));
                rows.push(self.text_row("MAC address", &key("mac"), false));
                rows.push(self.text_row("Username (optional)", &key("stalker_user"), false));
                rows.push(self.text_row("Password (optional)", &key("stalker_pass"), false));
                rows.push(self.text_row("Device ID (optional)", &key("device_id"), false));
                rows.push(self.text_row("Device ID 2 (optional)", &key("device_id2"), false));
                rows.push(self.text_row("Serial number (optional)", &key("serial"), false));
                "Stalker Portal parameters"
            }
            PlaylistKind::Dispatcharr { .. } => {
                rows.push(self.phone_row("Dispatcharr parameters", vec![
                    (key("server"), "Server address".to_string(), false),
                    (key("username"), "Username".to_string(), false),
                    (key("password"), "Password".to_string(), true),
                    (key("api_key"), "API key (instead of a username)".to_string(), true),
                    (key("profile"), "Channel profile (optional)".to_string(), false),
                ]));
                rows.push(self.text_row("Server address", &key("server"), false));
                rows.push(self.text_row("Username", &key("username"), false));
                rows.push(self.text_row("Password", &key("password"), true));
                rows.push(self.text_row("API key (instead of a username)", &key("api_key"), true));
                rows.push(self.text_row("Channel profile (optional)", &key("profile"), false));
                "Dispatcharr parameters"
            }
        };
        rows.push(run("Apply changes", Cmd::ApplyParams(id.to_string())));
        if let Some(ends) = p.expires {
            let date = chrono::DateTime::from_timestamp(ends, 0).map(|t| t.format("%-m/%-d/%y").to_string()).unwrap_or_default();
            rows.push(item("Expiration date", Act::None).with_value(date));
        }
        (title.into(), rows)
    }

    /// What a page that rearranges a list is rearranging: where it's saved, and the items in order.
    pub fn reorder_items(&self, page: &MenuPage) -> Option<(String, Vec<String>)> {
        match page {
            MenuPage::MenuOrder => {
                let all: Vec<String> = MENU_BUTTONS.iter().map(|(k, _)| k.to_string()).collect();
                Some(("menu_order".into(), ordered(&self.opt("menu_order"), &all)))
            }
            MenuPage::PlaylistGroupOrder(id) => {
                let p = self.playlist_of(id)?;
                Some((format!("pl:{id}:groups_order"), ordered(&playlist_opt(p, "groups_order"), &playlist_groups(p))))
            }
            MenuPage::PlaylistEpgOrder(id) => {
                let p = self.playlist_of(id)?;
                let mut all: Vec<String> = Vec::new();
                if !p.epg_url.is_empty() {
                    all.push(p.epg_url.clone());
                }
                all.extend(self.store.epg_sources.iter().map(|s| s.url.clone()));
                Some((format!("pl:{id}:epg_order"), ordered(&playlist_opt(p, "epg_order"), &all)))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_orders_follow_what_exists_now() {
        let current = vec!["a".to_string(), "b".to_string(), "c".to_string()];
        assert_eq!(ordered("c\ngone\na", &current), vec!["c", "a", "b"]);
        assert_eq!(ordered("", &current), vec!["a", "b", "c"]);
    }

    #[test]
    fn group_names_with_commas_survive_a_saved_order() {
        assert_eq!(split_order("News, Local\nSports"), vec!["News, Local", "Sports"]);
    }
}
