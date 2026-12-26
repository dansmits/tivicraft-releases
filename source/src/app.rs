//! The app's state, background jobs and shared actions.

use crate::tv;
use crate::admin;
use crate::debrid;
use crate::epg::Epg;
use crate::model::*;
use crate::player;
use crate::playlist::{self, Loaded, ProviderEpisode};
use crate::sports::{self, Game, GameState};
use crate::stremio::{self, Meta, Stream, StreamKind};
use crate::theme::{self, Theme};
use crate::util;
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

pub const PIN_MAX_TRIES: u32 = 5;
pub const PIN_LOCK_SECONDS: i64 = 60;
pub const SPORTS_REFRESH_LIVE: i64 = 30;
pub const SPORTS_REFRESH_IDLE: i64 = 300;
const MAX_IMAGE_JOBS: usize = 6;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Screen {
    Guide,
    Movies,
    Shows,
    Recordings,
    Sports,
    Settings,
    Search,
    MyList,
    Player,
    OnDemand,
}

#[derive(Clone)]
pub enum PopupAction {
    Search,
    Settings,
    Run(Action),
    Describe(String, String),
}

#[derive(Clone)]
pub enum PopupItem {
    Line,
    Heading(String),
    Entry(String, PopupAction),
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum SettingsTab {
    Playlists,
    Guide,
    Vod,
    Sports,
    Appearance,
    Player,
    Parental,
    Backup,
    Other,
    Remote,
    WatchSync,
    About,
}

#[derive(Clone, Debug)]
pub enum Action {
    Play(String),
    PlayCatchup(String, Program),
    Record(String, Program),
    RecordNow(String),
    Remind(String, Program),
    AddProgramToList(String, Program),
    ToggleFavorite(String),
    Hide(String),
    Block(String),
    Unblock(String),
    AddToGroup(String, String),
    ToggleMultiview(String),
    StartMultiview,
    PlayVod(VodItem),
    PlayUrl { url: String, title: String },
    PlayStream { stream: Stream, title: String },
    OpenExternal(String),
    OpenSettings,
    OpenMenu(crate::ui_menu::MenuPage),
    OpenChannelMenu(Channel, Option<Program>),
    OpenGroupMenu(String),
    UnblockGroup(String),
    BlockGroup(String),
}

/// The steps of changing the PIN or turning parental controls on and off.
#[derive(Clone, PartialEq, Debug)]
pub enum PinFlow {
    TurnOff,
    CreateNew,
    CreateConfirm(String),
    Current,
    ChangeNew,
    ChangeConfirm(String),
}

pub enum JobResult {
    PhoneEntry { session: u64, values: Option<Vec<(String, String)>> },
    Playlist { id: String, result: Result<Loaded, String> },
    /// A scrob sign-in code to show, and the end of waiting for its approval.
    ScrobCode { id: u64, code: crate::scrob::DeviceCode },
    ScrobSignedIn { id: u64, result: Result<crate::scrob::Session, String> },
    /// Test connection's answer, and a refreshed sign-in to keep.
    ScrobTested { result: Result<u64, String>, session: Option<crate::scrob::Session> },
    /// From the scrob sender: an event sent, a refreshed sign-in, or a problem.
    Scrob(crate::scrob::Report),
    /// Recommendation rows from scrob, and the IMDb ids looked up for them.
    ScrobRows { result: Result<Vec<crate::scrob::Suggested>, String>, session: Option<crate::scrob::Session>, cache: HashMap<String, String> },
    /// scrob's Continue watching, to merge into this TV's.
    ScrobContinue { result: Result<(Vec<crate::scrob::Remote>, Option<Vec<crate::scrob::Listed>>), String>, session: Option<crate::scrob::Session> },
    /// The provider's titles indexed for matching, built away from the screen's thread.
    VodIndex { key: String, index: Arc<crate::vodmatch::Index> },
    /// A provider title's IMDb id, looked up so the add-ons can be asked for it.
    VodLink { token: u64, key: String, result: Result<Option<String>, String> },
    /// A playlist's movies and shows, read after its channels.
    Library { id: String, result: Result<Vec<VodItem>, String> },
    /// The whole guide with this source merged in, worked out away from the screen's thread.
    Epg { url: String, result: Result<Arc<Epg>, String> },
    Manifest { url: String, result: Result<stremio::Manifest, String> },
    Catalog { token: u64, result: Result<Vec<VodItem>, String> },
    SearchVod { token: u64, result: Result<Vec<VodItem>, String> },
    OdRow { key: String, result: Result<Vec<VodItem>, String> },
    Subtitles { video: String, list: Vec<crate::ui_vodplayer::FoundSubtitle> },
    Backdrop { url: String, image: Option<egui::ColorImage> },
    Meta { token: u64, result: Result<Meta, String> },
    Streams { token: u64, video: String, streams: Vec<Stream>, errors: Vec<String> },
    Episodes { token: u64, result: Result<Vec<ProviderEpisode>, String> },
    Resolved { title: String, result: Result<String, String> },
    Sports { games: Vec<Game>, errors: Vec<String>, full: bool },
    Image { url: String, image: Option<egui::ColorImage> },
    Enrolled(Result<ManagedState, String>),
    Synced { sent: channelboard_proto::Config, result: Result<channelboard_proto::SyncReply, String> },
    Waited(Result<u64, String>),
    Left,
    /// An app update from the management server, downloaded to this path and checked.
    UpdateDownloaded(Result<String, String>),
    /// A new address for the management server was checked: the address as typed or sent, and the address to store
    /// or why not. `asked_by_server` when the server sent it, rather than someone typing it on this device.
    ServerChecked { url: String, result: Result<String, String>, asked_by_server: bool },
    /// Settings > About's check for a newer version.
    UpdateChecked(Result<crate::selfupdate::Offer, String>),
    /// Automatic updates: a newer version found (TVs not managed), and one downloaded to install once idle.
    AutoUpdateChecked(Result<crate::selfupdate::Offer, String>),
    AutoUpdateDownloaded(Result<String, String>),
    DebridTest(Result<String, String>),
    RecordingDone { id: String, result: Result<(), String> },
}

#[derive(Clone, Default)]
pub struct VodDetail {
    pub item: VodItem,
    pub meta: Option<Meta>,
    pub loading: bool,
    pub season: u32,
    pub selected_video: String,
    pub streams: Vec<Stream>,
    pub streams_loading: bool,
    pub stream_errors: Vec<String>,
    pub provider_episodes: Vec<ProviderEpisode>,
    /// The provider's copies of this title, when it's an add-on title the provider also has, or a provider
    /// title matched to its add-on twin. Their streams go first on the sources page.
    pub provider: Vec<VodItem>,
    pub error: String,
    pub token: u64,
}

pub struct App {
    pub store: Store,
    pub offline: bool,
    pub screen: Screen,
    pub settings_tab: SettingsTab,
    pub epg: Arc<Epg>,
    /// The newest guide, which background updates merge into one at a time. `epg` follows it.
    pub epg_latest: Arc<std::sync::Mutex<Arc<Epg>>>,
    pub theme_applied: String,
    pub tx: Sender<JobResult>,
    pub rx: Receiver<JobResult>,
    pub ctx: egui::Context,
    pub toasts: Vec<(String, f64)>,
    pub actions: Vec<Action>,

    // Guide
    pub guide_group: String,
    pub group_names: Vec<String>,
    /// 0: the guide has the focus. 1: the groups and slim rail. 2: the rail with labels.
    pub menu_level: u8,
    pub rail_cursor: usize,
    pub rail_hover: bool,
    pub group_scroll: f32,
    pub playing: String,
    /// The channel played before the current one, which Right in full screen goes back to.
    pub previous_channel: String,
    pub popup: Option<(Channel, Option<Program>)>,
    pub popup_cursor: usize,
    pub description: Option<(String, String)>,
    pub search_text: String,
    pub my_tab: usize,
    pub settings_detail: bool,
    pub settings_cursor: usize,
    pub focus_search: bool,
    pub search_focus_list: bool,
    /// Search: the row the remote is in, its place in each row, the first item shown in each row that runs
    /// across, and each row's size and direction as last drawn.
    pub search_section: usize,
    pub search_cols: Vec<usize>,
    pub search_starts: Vec<usize>,
    pub search_shape: Vec<(usize, bool)>,
    pub search_scroll: f32,
    /// Where the remote was when the page last moved to show it.
    pub search_focus_sig: Option<(usize, usize)>,
    pub search_last_query: String,
    pub search_cache: Option<crate::ui_search::SearchFound>,
    /// The remote is on the microphone button beside the box.
    pub search_on_mic: bool,
    /// Whether the TV has voice input, asked once.
    pub voice_available: Option<bool>,
    /// While the microphone listens: the words heard so far.
    pub voice_heard: Option<String>,
    pub my_cursor: usize,
    pub rec_cursor: usize,
    pub focus_vod_search: bool,
    /// The search box opens on the frame after OK, so that press doesn't also reach the box.
    pub vod_search_pending: bool,
    /// What the add-on results in Search are for.
    pub search_vod_query: String,
    pub search_titles_key: String,
    pub search_titles: Vec<VodItem>,
    pub search_vod: Vec<VodItem>,
    /// The provider's titles by TMDB id and name, rebuilt when the libraries change.
    pub vod_index: Arc<crate::vodmatch::Index>,
    pub vod_index_key: String,
    /// Settings > Watch sync: the last status shown, and the sign-in window while it's open.
    pub scrob_status: String,
    pub scrob_signin: Option<crate::ui_scrob::ScrobSignIn>,
    /// The scrob sender, the sign-in it was last given, and what's playing as scrob has been told.
    pub scrob_tx: Option<std::sync::mpsc::Sender<crate::scrob::Msg>>,
    pub scrob_auth_sent: String,
    pub scrob_play: Option<crate::ui_scrob::ScrobPlay>,
    pub scrob_pulled_at: i64,
    /// Recommendation rows for VOD, when they were last read, and IMDb ids already looked up for them.
    pub scrob_rows: Vec<(String, Arc<Vec<VodItem>>)>,
    pub scrob_rows_at: i64,
    pub scrob_imdb: HashMap<String, String>,
    /// My list as last compared, to notice titles added or removed here.
    pub scrob_list_copy: Option<Vec<VodItem>>,
    pub scrob_pulling: bool,
    /// A Continue watching card with no source kept: where to start once a source is chosen.
    pub od_resume: Option<(String, i64)>,
    pub search_vod_loading: bool,
    pub search_vod_token: u64,
    pub scroll_to: Option<usize>,
    pub guide_search: String,
    pub guide_start: i64,
    /// The timeline was moved away from the current time with no program chosen (Right past the last
    /// listing, or the mouse's arrows). Until then the timeline follows the clock.
    pub guide_scrolled: bool,
    /// When Left was pressed on the guide with nowhere left to go: a short press opens the groups when it's
    /// let go, and holding it steps back into past programs instead.
    pub left_hold: Option<f64>,
    /// When holding Left last stepped back a program.
    pub left_step_at: f64,
    /// How many channel rows the guide shows, for Channel up and down.
    pub guide_page_rows: usize,
    /// Channel up or down asked for the chosen row to be at the top of the list.
    pub scroll_page: bool,
    pub selected_channel: String,
    pub selected_program: Option<Program>,
    pub view_channels: Vec<Channel>,
    pub view_dirty: bool,
    pub sample_mode: bool,
    pub multiview: Vec<String>,
    pub new_group_name: String,

    // Parental controls
    pub pin_prompt: Option<Action>,
    pub pin_input: String,
    pub pin_error: String,
    pub pin_tries: u32,
    pub pin_locked_until: i64,
    pub pin_unlocked_until: i64,
    pub pin_new: String,
    pub pin_confirm: String,
    pub pin_current: String,

    // Movies and shows
    pub vod_group: String,
    pub vod_search: String,
    pub vod_catalog: Option<(String, String)>,
    pub vod_items: Vec<VodItem>,
    pub vod_loading: bool,
    pub vod_error: String,
    pub vod_view_key: String,
    pub detail: Option<VodDetail>,
    pub token: u64,
    pub catalog_token: u64,
    pub addon_input: String,
    pub vod_focus: u8,
    pub vod_cursor: usize,
    pub vod_columns: usize,
    /// The tile to go back to when details close.
    pub vod_return_cursor: usize,
    /// The row of tiles and the row of the details panel already brought into view.
    pub vod_followed_row: Option<usize>,
    pub vod_followed_detail: Option<usize>,
    pub vod_grid_offset: f32,
    /// Screenshot runs only: a list long enough to need scrolling.
    pub sample_long: bool,
    /// Set when the VOD screen consumed a Back key this frame, so the
    /// global "back to guide" guard doesn't fire on the same key press.
    pub now_playing: String,
    /// On a TV: whether the built-in player is open, and how.
    pub video_open: bool,
    pub player_live: bool,
    pub player_slots: usize,
    pub audio_slot: usize,
    pub player_return: Screen,
    pub osd_until: f64,
    /// The overlay OK brings up, rather than the banner shown while switching channels.
    pub osd_full: bool,
    // On-Demand: which page (home, a title, its sources) and where the remote is on it.
    pub od_view: u8,
    pub od_zone: u8,
    pub od_cursor: usize,
    pub od_episode: usize,
    pub od_row: usize,
    pub od_cols: Vec<usize>,
    pub od_rows: Vec<crate::ui_ondemand::OdRow>,
    pub od_rows_key: String,
    pub od_row_cache: crate::ui_ondemand::OdRowCache,
    pub od_backdrops: Vec<(String, Option<egui::TextureHandle>)>,
    pub od_backdrop_pending: HashSet<String>,
    pub od_focus_since: f64,
    pub od_hero_id: String,
    pub od_subtitle: String,
    pub od_src_zone: u8,
    pub od_src_cursor: usize,
    pub od_src_filter: usize,
    pub od_src_scroll: f32,
    /// Where Back from a title's page goes, when it wasn't opened from On-Demand itself.
    pub od_return_to: Option<Screen>,
    pub od_playing: Option<crate::ui_vodplayer::OdPlaying>,
    pub od_autoplay: Option<String>,
    /// Where to go once a resumed title has started, and when its place was last saved.
    pub pending_seek: Option<i64>,
    /// The menu from holding OK on an On-Demand tile or season.
    pub od_menu: Option<crate::ui_watched::OdMenu>,
    pub od_track_at: f64,
    // The player's controls for movies and episodes, and the subtitles found for what's playing.
    pub vp_focus: u8,
    pub vp_cursor: usize,
    pub vp_subs: Vec<crate::ui_vodplayer::FoundSubtitle>,
    pub vp_subs_for: String,
    pub sub_style_sent: String,
    pub subs_panel: Option<crate::ui_subs::SubsPanel>,
    pub sub_active: String,
    pub sub_delay_ms: i64,
    pub vp_subs_loading: bool,
    // My movies and My shows: whether the remote is on the posters, which one, and how many fit across.
    pub ml_in_grid: bool,
    pub ml_cursor: usize,
    pub ml_columns: usize,
    pub osd_level: u8,
    pub osd_cursor: usize,
    pub next_live: bool,
    pub next_in_tile: bool,
    /// The channel started at launch goes straight to full screen.
    pub start_full: bool,
    /// On a TV, Left moves between controls, and steps back when there's nothing further left.
    pub left_from: Option<egui::Id>,
    pub left_edge: bool,
    pub pin_ask: bool,
    pub pin_flow: Option<PinFlow>,
    pub pin_window_open: bool,
    pub phone: Option<crate::ui_menu_more::PhoneSession>,
    pub phone_was_open: bool,
    pub menu_text_shown: bool,
    pub pin_digits: [u8; 4],
    pub pin_pos: usize,
    pub menu_stack: Vec<(crate::ui_menu::MenuPage, usize)>,
    pub menu_scroll: f32,
    pub menu_side: bool,
    pub menu_grab: Option<usize>,
    pub menu_text: Option<(String, String, bool, String)>,
    pub form_extra: std::collections::BTreeMap<String, String>,
    pub group_menu: Option<String>,
    pub group_menu_cursor: usize,
    pub tile_rect: Option<egui::Rect>,
    pub video_anim_start: f64,
    pub last_key_time: f64,
    pub autoplay_at: Option<f64>,
    pub exit_pressed_at: f64,
    /// The question before leaving the app: the chosen answer, and whether it opened on this frame.
    pub exit_ask: Option<(usize, bool)>,
    /// The first-run screen, while there's no playlist: the highlighted button, whether the page showing was
    /// opened from it (so Back returns there), and whether a screenshot run asked for it.
    pub welcome_cursor: usize,
    pub welcome_direct: bool,
    pub welcome_forced: bool,
    pub pending_history: Option<(String, i64)>,
    pub pending_recent: Option<(String, i64)>,
    pub switched_at: f64,
    pub channel_list_open: bool,
    pub channel_list_cursor: usize,
    pub channel_list_recent: bool,
    pub player_menu_open: bool,
    pub player_menu_cursor: usize,
    pub player_choice: Option<(String, Vec<(String, String)>, usize)>,
    pub sleep_until: i64,
    pub display_mode: String,
    pub logo_files: HashMap<String, String>,
    pub was_in_pip: bool,
    pub focus_first: bool,
    pub vertical_from: Option<(egui::Id, bool)>,
    pub press_tab: Option<bool>,

    // Images
    pub images: HashMap<String, Option<egui::TextureHandle>>,
    pub images_pending: HashSet<String>,

    // Sports
    pub games: Vec<Game>,
    pub sports_errors: Vec<String>,
    pub sports_loading: bool,
    pub sports_fetched: i64,
    pub sports_full_at: i64,
    pub sports_sample: bool,
    pub selected_game: Option<String>,
    pub sports_match_key: String,
    pub sports_matches: Vec<sports::ChannelMatch>,
    pub sports_filter: String,
    /// 0: the list of games. 1: the channels for the chosen game. 2: the buttons at the top.
    pub sports_focus: u8,
    pub sports_cursor: usize,
    pub sports_list_scroll: f32,
    pub sports_detail_scroll: f32,
    pub sports_followed: String,
    pub sports_hits: Vec<String>,
    /// Keys a screenshot run presses, so keyboard paths can be tested.
    pub scripted_keys: Vec<egui::Key>,

    // Settings forms
    pub form_kind: usize,
    pub form_name: String,
    pub form_url: String,
    pub form_user: String,
    pub form_pass: String,
    pub form_mac: String,
    pub form_epg: String,
    pub epg_form_name: String,
    pub epg_form_url: String,
    pub confirm_delete: String,
    pub debrid_status: String,
    pub backup_path: String,
    pub confirm_restore: bool,
    pub updating: HashSet<String>,
    /// EPG sources being downloaded now. While any are, the EPG page shows a spinner on Update EPG.
    pub epg_loading: HashSet<String>,
    /// The first failure in the current round of EPG updates, reported once the round ends.
    pub epg_round_error: Option<String>,

    // Remote administration
    pub join_url: String,
    pub join_code: String,
    pub join_name: String,
    pub join_agreed: bool,
    pub join_status: String,
    /// A new management server address typed on the Remote administration page, before it's used ("" for none).
    pub move_url: String,
    pub move_status: String,
    /// Why the last move the server asked for didn't happen; sent back to it in the status.
    pub move_problem: String,
    /// Settings > About's update check: what it says, the version found that's newer than this one, and whether
    /// a check or download is under way.
    pub update_status: String,
    pub update_offer: Option<crate::selfupdate::Offer>,
    pub update_busy: bool,
    /// Why the last update didn't install (kept by Android's side across restarts), polled every few seconds; a
    /// change is sent to the management server straight away.
    pub update_problem_seen: String,
    pub update_problem_polled: i64,
    /// An automatic update that's downloaded and waits for an idle moment to install, and when a key was last
    /// pressed (seconds since 1970).
    pub pending_install: Option<String>,
    pub last_input_ts: i64,
    pub auto_update_polled: i64,
    pub message_seen: String,
    pub message_shown: bool,
    /// Reminders that are due, shown one at a time in the reminder popup; when the first was put up; and its button.
    pub reminder_due: Vec<Reminder>,
    pub reminder_opened: f64,
    pub reminder_cursor: usize,
    /// The wake-up times last handed to Android, so they're only sent again when they change.
    pub wake_times_sent: Option<Vec<i64>>,
    /// The episode "Autoplay next episode" last moved on from, so its end is acted on once.
    pub od_autoplayed: String,
    pub last_checkin_try: i64,
    pub confirm_leave: bool,
    pub schema: Option<channelboard_proto::Schema>,
    pub sync_inflight: bool,
    pub wait_inflight: bool,
    pub sync_checked: i64,
    pub sync_retry_at: i64,
    pub sync_backoff: i64,

    // Recording
    pub active_recordings: HashMap<String, Arc<AtomicBool>>,

    // Timers
    pub last_tick: i64,
    pub last_epg_update: i64,
    pub last_save: i64,
    pub store_dirty: bool,

    // Screenshot mode
    pub screenshot: Option<String>,
    pub frame: u32,
    pub screenshot_sent: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext, screenshot: Option<String>, screen: Option<String>) -> App {
        let offline = screenshot.is_some();
        // A screenshot run shows sample data and never touches this person's own files.
        let store = if offline { Store::default() } else { Store::load() };
        let epg = Arc::new(if offline { Epg::default() } else { Epg::load_cache() });
        theme::load_fonts(&cc.egui_ctx);
        let (tx, rx) = channel();
        let menu_level = match screen.as_deref() {
            Some("guide-full") => 0,
            Some("menu") => 2,
            _ => 1,
        };
        let settings_detail = matches!(screen.as_deref(), Some("vod-settings") | Some("remote"));
        let sample_show = matches!(screen.as_deref(), Some("show-detail") | Some("show-long"));
        let sample_long = matches!(screen.as_deref(), Some("movies-long") | Some("show-long"));
        let search_sample = screen.as_deref() == Some("search-results");
        let welcome_forced = screen.as_deref() == Some("welcome");
        let (screen, settings_tab) = match screen.as_deref() {
            Some("movies") | Some("movies-long") => (Screen::Movies, SettingsTab::Playlists),
            Some("shows") | Some("show-detail") | Some("show-long") => (Screen::Shows, SettingsTab::Playlists),
            Some("recordings") => (Screen::Recordings, SettingsTab::Playlists),
            Some("sports") => (Screen::Sports, SettingsTab::Playlists),
            Some("settings") => (Screen::Settings, SettingsTab::Playlists),
            Some("vod-settings") => (Screen::Settings, SettingsTab::Vod),
            Some("remote") => (Screen::Settings, SettingsTab::Remote),
            Some("search") | Some("search-results") => (Screen::Search, SettingsTab::Playlists),
            Some("ondemand") => (Screen::OnDemand, SettingsTab::Playlists),
            Some("mylist") => (Screen::MyList, SettingsTab::Playlists),
            Some("player") => (Screen::Player, SettingsTab::Playlists),
            _ => (Screen::Guide, SettingsTab::Playlists),
        };
        let backup_path = util::media_folder()
            .or_else(dirs::document_dir)
            .unwrap_or_else(|| std::path::PathBuf::from("."))
            .join("channelboard-backup.json")
            .to_string_lossy()
            .into_owned();
        let join_name = if tv::INSIDE {
            tv::device_name()
        } else {
            std::env::var("COMPUTERNAME").unwrap_or_else(|_| "My computer".to_string())
        };
        let mut app = App {
            store,
            offline,
            screen,
            settings_tab,
            epg_latest: Arc::new(std::sync::Mutex::new(epg.clone())),
            epg,
            theme_applied: String::new(),
            tx,
            rx,
            ctx: cc.egui_ctx.clone(),
            toasts: Vec::new(),
            actions: Vec::new(),
            guide_group: "All channels".into(),
            group_names: Vec::new(),
            menu_level,
            rail_cursor: 1,
            rail_hover: false,
            group_scroll: 0.0,
            playing: String::new(),
            popup: None,
            popup_cursor: 0,
            description: None,
            search_text: String::new(),
            my_tab: 0,
            settings_detail,
            settings_cursor: 0,
            focus_search: false,
            search_focus_list: false,
            search_section: 0,
            search_cols: Vec::new(),
            search_starts: Vec::new(),
            search_shape: Vec::new(),
            search_scroll: 0.0,
            search_focus_sig: None,
            search_last_query: String::new(),
            search_cache: None,
            search_on_mic: false,
            voice_available: None,
            voice_heard: None,
            my_cursor: 0,
            rec_cursor: 0,
            focus_vod_search: false,
            vod_search_pending: false,
            search_vod_query: String::new(),
            search_titles_key: String::new(),
            search_titles: Vec::new(),
            search_vod: Vec::new(),
            vod_index: Arc::new(crate::vodmatch::Index::default()),
            vod_index_key: String::new(),
            scrob_status: String::new(),
            scrob_signin: None,
            scrob_tx: None,
            scrob_auth_sent: String::new(),
            scrob_play: None,
            scrob_pulled_at: 0,
            scrob_rows: Vec::new(),
            scrob_rows_at: 0,
            scrob_imdb: HashMap::new(),
            scrob_list_copy: None,
            scrob_pulling: false,
            od_resume: None,
            search_vod_loading: false,
            search_vod_token: 0,
            scroll_to: None,
            guide_search: String::new(),
            guide_start: half_hour_floor(util::now_ts()),
            guide_scrolled: false,
            left_hold: None,
            left_step_at: 0.0,
            guide_page_rows: 8,
            scroll_page: false,
            selected_channel: String::new(),
            selected_program: None,
            view_channels: Vec::new(),
            view_dirty: true,
            sample_mode: false,
            multiview: Vec::new(),
            new_group_name: String::new(),
            pin_prompt: None,
            pin_input: String::new(),
            pin_error: String::new(),
            pin_tries: 0,
            pin_locked_until: 0,
            pin_unlocked_until: 0,
            pin_new: String::new(),
            pin_confirm: String::new(),
            pin_current: String::new(),
            vod_group: String::new(),
            vod_search: String::new(),
            vod_catalog: None,
            vod_items: Vec::new(),
            vod_loading: false,
            vod_error: String::new(),
            vod_view_key: String::new(),
            detail: None,
            token: 0,
            catalog_token: 0,
            addon_input: String::new(),
            vod_focus: 0,
            vod_cursor: 0,
            vod_columns: 1,
            vod_return_cursor: 0,
            vod_followed_row: Some(0),
            vod_followed_detail: None,
            vod_grid_offset: 0.0,
            sample_long,
            now_playing: String::new(),
            video_open: false,
            player_live: false,
            player_slots: 1,
            audio_slot: 0,
            player_return: Screen::Guide,
            osd_until: 0.0,
            osd_full: false,
            od_view: 0,
            od_zone: 0,
            od_cursor: 0,
            od_episode: 0,
            od_row: 0,
            od_cols: Vec::new(),
            od_rows: Vec::new(),
            od_rows_key: String::new(),
            od_row_cache: HashMap::new(),
            od_backdrops: Vec::new(),
            od_backdrop_pending: HashSet::new(),
            od_focus_since: 0.0,
            od_hero_id: String::new(),
            od_subtitle: String::new(),
            od_src_zone: 1,
            od_src_cursor: 0,
            od_src_filter: 1,
            od_src_scroll: 0.0,
            od_return_to: None,
            od_playing: None,
            od_autoplay: None,
            pending_seek: None,
            od_menu: None,
            od_track_at: 0.0,
            vp_focus: 0,
            vp_cursor: 0,
            vp_subs: Vec::new(),
            vp_subs_for: String::new(),
            sub_style_sent: String::new(),
            subs_panel: None,
            sub_active: String::new(),
            sub_delay_ms: 0,
            vp_subs_loading: false,
            ml_in_grid: false,
            ml_cursor: 0,
            ml_columns: 8,
            osd_level: 0,
            osd_cursor: 0,
            next_live: false,
            next_in_tile: false,
            start_full: false,
            left_from: None,
            left_edge: false,
            pin_ask: true,
            pin_flow: None,
            pin_window_open: false,
            phone: None,
            phone_was_open: false,
            menu_text_shown: false,
            pin_digits: [0; 4],
            pin_pos: 0,
            menu_stack: Vec::new(),
            welcome_cursor: 0,
            welcome_direct: false,
            welcome_forced,
            menu_scroll: 0.0,
            menu_side: false,
            menu_grab: None,
            menu_text: None,
            form_extra: Default::default(),
            group_menu: None,
            group_menu_cursor: 0,
            tile_rect: None,
            video_anim_start: 0.0,
            last_key_time: 0.0,
            autoplay_at: None,
            exit_pressed_at: -100.0,
            exit_ask: None,
            pending_history: None,
            pending_recent: None,
            previous_channel: String::new(),
            switched_at: 0.0,
            channel_list_open: false,
            channel_list_cursor: 0,
            channel_list_recent: false,
            player_menu_open: false,
            player_menu_cursor: 0,
            player_choice: None,
            sleep_until: 0,
            display_mode: "Fit".to_string(),
            logo_files: HashMap::new(),
            was_in_pip: false,
            focus_first: false,
            vertical_from: None,
            press_tab: None,
            images: HashMap::new(),
            images_pending: HashSet::new(),
            games: Vec::new(),
            sports_errors: Vec::new(),
            sports_loading: false,
            sports_fetched: 0,
            sports_full_at: 0,
            sports_sample: false,
            selected_game: None,
            sports_match_key: String::new(),
            sports_matches: Vec::new(),
            sports_filter: String::new(),
            sports_focus: 0,
            sports_cursor: 0,
            sports_list_scroll: 0.0,
            sports_detail_scroll: 0.0,
            sports_followed: String::new(),
            sports_hits: Vec::new(),
            scripted_keys: Vec::new(),
            form_kind: 0,
            form_name: String::new(),
            form_url: String::new(),
            form_user: String::new(),
            form_pass: String::new(),
            form_mac: String::new(),
            form_epg: String::new(),
            epg_form_name: String::new(),
            epg_form_url: String::new(),
            confirm_delete: String::new(),
            debrid_status: String::new(),
            backup_path,
            confirm_restore: false,
            updating: HashSet::new(),
            epg_loading: HashSet::new(),
            epg_round_error: None,
            join_url: String::new(),
            join_code: String::new(),
            join_name,
            join_agreed: false,
            join_status: String::new(),
            move_url: String::new(),
            move_status: String::new(),
            move_problem: String::new(),
            update_status: String::new(),
            update_offer: None,
            update_busy: false,
            update_problem_seen: String::new(),
            update_problem_polled: 0,
            pending_install: None,
            last_input_ts: util::now_ts(),
            auto_update_polled: util::now_ts(),
            message_seen: String::new(),
            message_shown: false,
            reminder_due: Vec::new(),
            reminder_opened: 0.0,
            reminder_cursor: 0,
            wake_times_sent: None,
            od_autoplayed: String::new(),
            last_checkin_try: 0,
            confirm_leave: false,
            schema: None,
            sync_inflight: false,
            wait_inflight: false,
            sync_checked: 0,
            sync_retry_at: 0,
            sync_backoff: 0,
            active_recordings: HashMap::new(),
            last_tick: 0,
            last_epg_update: util::now_ts(),
            last_save: util::now_ts(),
            store_dirty: false,
            screenshot,
            frame: 0,
            screenshot_sent: false,
        };
        if offline {
            app.sports_sample = true;
            app.games = sample_games();
            if search_sample {
                app.search_text = "the".into();
            }
            if sample_show {
                app.vod_view_key = format!("{:?}{:?}", VodKind::Show, app.grid_source());
                app.detail = Some(sample_show_detail(sample_long));
                if sample_long {
                    app.vod_focus = 2;
                    app.vod_cursor = 20;
                }
            }
        } else {
            app.store.settle_interrupted_recordings();
            app.reload_logo_files();
            app.push_host_options();
            app.startup_refresh();
        }
        app
    }

    pub fn theme(&self) -> Theme {
        theme::compose(&self.store.settings.theme, &self.opt("accent"), &self.opt("selection"))
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        let until = self.ctx.input(|i| i.time) + 5.0;
        self.toasts.push((text.into(), until));
    }

    pub fn mark_dirty(&mut self) {
        self.store_dirty = true;
        self.view_dirty = true;
    }

    pub fn spawn<F>(&self, work: F)
    where
        F: FnOnce() -> JobResult + Send + 'static,
    {
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(work());
            ctx.request_repaint();
        });
    }

    pub fn next_token(&mut self) -> u64 {
        self.token += 1;
        self.token
    }

    fn startup_refresh(&mut self) {
        let now = util::now_ts();
        let due: Vec<String> = self
            .store
            .playlists
            .iter()
            .filter(|p| {
                let hours: i64 = crate::options::playlist_opt(p, "update_hours").parse().unwrap_or(0);
                p.last_update == 0 || crate::options::playlist_flag(p, "update_on_start") || (hours > 0 && now - p.last_update >= hours * 3600)
            })
            .map(|p| p.id.clone())
            .collect();
        // A library that's read after its channels and was never read (an older build, or a failed try) is read now.
        let libraries: Vec<String> = self
            .store
            .playlists
            .iter()
            .filter(|p| playlist::library_comes_later(p) && p.enabled_vod && p.vod.is_empty() && !due.contains(&p.id))
            .map(|p| p.id.clone())
            .collect();
        for id in due {
            self.update_playlist(&id);
        }
        for id in libraries {
            self.update_library(&id);
        }
        if self.flag("epg_on_start") || self.epg_is_due(now) || self.epg.programs.is_empty() {
            self.update_all_epg();
        }
        self.last_epg_update = now;
        // OpenSubtitles is an ordinary add-on: put in once, and removable after that.
        if self.opt("subs_addon_seeded") != "1" {
            let url = "https://opensubtitles-v3.strem.io/manifest.json".to_string();
            if !self.store.addons.iter().any(|a| a.manifest_url == url) {
                self.store.addons.push(AddonEntry { manifest_url: url, enabled: true, managed: false, manifest: None });
                self.mark_dirty();
            }
            self.set_opt("subs_addon_seeded", "1");
        }
        // So is Cinemeta, which gives VOD its popular titles and search before any other add-on is added.
        // Matching titles calls Cinemeta's service directly, so taking the add-on out only takes out its rows.
        if self.opt("cinemeta_seeded") != "1" {
            let url = format!("{}/manifest.json", crate::vodmatch::CINEMETA);
            if !self.store.addons.iter().any(|a| stremio::base_url(&a.manifest_url) == crate::vodmatch::CINEMETA) {
                self.store.addons.insert(0, AddonEntry { manifest_url: url, enabled: true, managed: false, manifest: None });
                self.mark_dirty();
            }
            self.set_opt("cinemeta_seeded", "1");
        }
        for i in 0..self.store.addons.len() {
            if self.store.addons[i].manifest.is_none() {
                let url = self.store.addons[i].manifest_url.clone();
                self.fetch_manifest(url);
            }
        }
        self.sync_now();
        if self.store.settings.turn_on_last_channel && !self.store.settings.last_channel.is_empty() {
            let key = self.store.settings.last_channel.clone();
            if tv::INSIDE {
                self.start_full = true;
                self.menu_level = 0;
            }
            self.actions.push(Action::Play(key));
        }
    }

    // --- Playlists and guide ---

    pub fn update_playlist(&mut self, id: &str) {
        if self.offline || self.updating.contains(id) {
            return;
        }
        let Some(playlist) = self.store.playlist(id).cloned() else { return };
        self.updating.insert(id.to_string());
        let ua = self.user_agent();
        let id = id.to_string();
        self.spawn(move || JobResult::Playlist { id, result: playlist::load(&playlist, &ua) });
    }

    /// Reads a playlist's movies and shows, for playlists that read them after their channels.
    pub fn update_library(&mut self, id: &str) {
        let Some(playlist) = self.store.playlist(id).cloned() else { return };
        if self.offline || !playlist::library_comes_later(&playlist) || !playlist.enabled_vod {
            return;
        }
        let ua = self.user_agent();
        let id = id.to_string();
        self.spawn(move || JobResult::Library { id, result: playlist::load_library(&playlist, &ua) });
    }

    pub fn update_epg_url(&mut self, url: String) {
        if self.offline || url.is_empty() || self.epg_loading.contains(&url) {
            return;
        }
        if self.epg_loading.is_empty() {
            self.epg_round_error = None;
        }
        self.epg_loading.insert(url.clone());
        let days = self.store.settings.epg_past_days;
        let offset = crate::options::offset_seconds(&self.opt(&format!("epgoff:{url}")));
        let keep_descriptions = self.flag("store_desc");
        let rank = self.epg_rank(&url);
        let latest = self.epg_latest.clone();
        let offline = self.offline;
        self.spawn(move || {
            let result = crate::epg::fetch(&url, days).map(|mut fresh| {
                fresh.adjust(offset, keep_descriptions);
                // One merge at a time, each starting from the one before, so sources finishing together all count.
                let mut held = latest.lock().unwrap_or_else(|e| e.into_inner());
                let mut merged = Epg::clone(&held);
                // Placeholder listings never get saved alongside real ones.
                merged.programs.retain(|id, _| !id.starts_with("sample."));
                merged.merge_from(fresh, rank, &url);
                let merged = Arc::new(merged);
                *held = merged.clone();
                let ticket = Epg::save_ticket();
                drop(held);
                if !offline {
                    merged.save_with_ticket(ticket);
                }
                merged
            });
            JobResult::Epg { url, result }
        });
    }

    fn epg_is_due(&self, now: i64) -> bool {
        let hours = self.store.settings.epg_update_hours as i64;
        let last: i64 = self.opt("epg_last").parse().unwrap_or(0);
        (hours > 0 && now - last >= hours * 3600) || (now - last >= 3600 && epg_runs_out_soon(&self.epg, now))
    }

    /// A source's place among the priorities a playlist has given it; a lower number wins.
    fn epg_rank(&self, url: &str) -> u32 {
        self.store
            .playlists
            .iter()
            .filter_map(|p| {
                let order = crate::ui_menu::split_order(&crate::options::playlist_opt(p, "epg_order"));
                order.iter().position(|u| u == url).map(|i| i as u32)
            })
            .min()
            .unwrap_or(if self.store.playlists.iter().any(|p| p.epg_url == url) { 0 } else { 100 })
    }

    /// Only guides that some playlist uses get loaded: its own, those assigned to it, and default ones.
    pub fn update_all_epg(&mut self) {
        let mut urls: Vec<String> = Vec::new();
        for p in &self.store.playlists {
            if crate::options::playlist_flag(p, "epg_own") {
                urls.push(p.epg_url.clone());
            }
            urls.extend(crate::ui_menu::split_order(&crate::options::playlist_opt(p, "epg_assigned")));
        }
        for source in &self.store.epg_sources {
            if self.opt(&format!("epgdef:{}", source.url)) == "1" || self.store.playlists.is_empty() {
                urls.push(source.url.clone());
            }
        }
        urls.retain(|u| !u.is_empty());
        urls.sort();
        urls.dedup();
        for url in urls {
            self.update_epg_url(url);
        }
    }

    /// Settings the Android side needs to know about even when the app isn't running.
    pub fn push_host_options(&self) {
        tv::set_host_options(self.flag("auto_boot"), self.flag("auto_wake"), self.flag("pip_home"));
    }

    /// What needs doing straight away when a setting changes.
    pub fn after_option_change(&mut self, key: &str) {
        match key {
            "auto_boot" | "auto_wake" | "pip_home" => self.push_host_options(),
            "logos_folder" | "logos_inexact" => self.reload_logo_files(),
            _ => {}
        }
    }

    /// A change to the Catch-up page takes effect when the playlist is read again.
    pub fn apply_catchup_options(&mut self, id: &str) {
        self.update_playlist(id);
    }

    /// Lists the logos folder, so channels can find their files without looking each time.
    pub fn reload_logo_files(&mut self) {
        self.logo_files.clear();
        let folder = self.opt("logos_folder");
        if folder.trim().is_empty() {
            return;
        }
        let Ok(entries) = std::fs::read_dir(folder.trim()) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()).map(str::to_string) else { continue };
            let text = path.to_string_lossy().into_owned();
            self.logo_files.insert(stem.to_lowercase(), text.clone());
            self.logo_files.insert(format!("~{}", util::normalize_name(&stem)), text);
        }
    }

    /// The logo to show for a channel, from the Logos priority settings.
    pub fn channel_logo(&self, channel: &Channel) -> String {
        let own = self.store.playlists.iter().find(|p| p.id == channel.playlist_id).map(|p| crate::options::playlist_opt(p, "logos"));
        let priority = match own.as_deref() {
            Some("Default") | None => self.opt("logos_priority"),
            Some(other) => other.to_string(),
        };
        let from_epg = || {
            let id = if self.epg.icons.contains_key(&channel.tvg_id) { Some(channel.tvg_id.clone()) } else { self.epg.names.get(&util::normalize_name(&channel.name)).cloned() };
            id.and_then(|id| self.epg.icons.get(&id).cloned()).filter(|s| !s.is_empty())
        };
        let from_folder = || {
            let exact = self.logo_files.get(&channel.name.to_lowercase()).cloned();
            if exact.is_some() || !self.flag("logos_inexact") {
                return exact;
            }
            self.logo_files.get(&format!("~{}", util::normalize_name(&channel.name))).cloned()
        };
        let chosen = match priority.as_str() {
            "Prefer logos from EPG" => from_epg(),
            "Prefer logos from folder" => from_folder(),
            _ => None,
        };
        chosen.or_else(|| Some(channel.logo.clone()).filter(|l| !l.is_empty())).or_else(from_epg).or_else(from_folder).unwrap_or_default()
    }

    pub fn fetch_manifest(&mut self, url: String) {
        if self.offline {
            return;
        }
        self.spawn(move || {
            let result = stremio::fetch_manifest(&url);
            JobResult::Manifest { url, result }
        });
    }

    pub fn user_agent(&self) -> String {
        if self.store.settings.user_agent.trim().is_empty() {
            util::DEFAULT_UA.to_string()
        } else {
            self.store.settings.user_agent.clone()
        }
    }

    pub fn rebuild_view(&mut self) {
        self.view_dirty = false;
        let s = &self.store;
        let search = self.guide_search.to_lowercase();
        let now = util::now_ts();
        let hidden_ok = |c: &Channel| !s.hidden_channels.contains(&c.key) && !s.hidden_groups.contains(&c.group);
        let mut list: Vec<Channel> = match self.guide_group.as_str() {
            "Favorites" => s.channels().filter(|c| s.favorites.contains(&c.key)).cloned().collect(),
            "History" => s
                .history
                .iter()
                .filter_map(|h| s.find_channel(&h.channel_key))
                .cloned()
                .collect(),
            "All channels" | "All playlists" => s.channels().filter(|c| hidden_ok(c)).cloned().collect(),
            group => {
                if let Some(members) = s.custom_groups.get(group) {
                    members.iter().filter_map(|k| s.find_channel(k)).cloned().collect()
                } else {
                    s.channels().filter(|c| c.group == group && hidden_ok(c)).cloned().collect()
                }
            }
        };
        // Sample channels are only for screenshot runs. A real install with no playlist shows the first-run screen.
        self.sample_mode = s.channels().next().is_none() && self.offline;
        if self.sample_mode {
            let group = self.guide_group.clone();
            let sample: Vec<Channel> = sample_channels()
                .into_iter()
                .filter(|c| group == "All channels" || c.group == group)
                .collect();
            if !self.epg.programs.contains_key("sample.0") {
                Arc::make_mut(&mut self.epg).merge(sample_epg(&sample_channels(), now));
                *self.epg_latest.lock().unwrap_or_else(|e| e.into_inner()) = self.epg.clone();
            }
            list = sample;
        }
        if !search.is_empty() {
            let epg = &self.epg;
            list.retain(|c| {
                c.name.to_lowercase().contains(&search)
                    || epg.for_channel(&c.tvg_id, &c.name).is_some_and(|programs| {
                        programs
                            .iter()
                            .any(|p| p.stop > now && p.title.to_lowercase().contains(&search))
                    })
            });
        }
        if self.guide_group != "History" {
            match self.store.settings.sort_channels.as_str() {
                "By name" => list.sort_by_key(|c| c.name.to_lowercase()),
                "By date added" => {
                    let seen = &self.store.first_seen;
                    list.sort_by_key(|c| std::cmp::Reverse(seen.get(&c.key).copied().unwrap_or(0)));
                }
                "By watch time" => {
                    let watched = &self.store.watch_seconds;
                    list.sort_by_key(|c| std::cmp::Reverse(watched.get(&c.key).copied().unwrap_or(0)));
                }
                _ => {
                    if self.guide_group == "All playlists" && !self.flag("sort_group_playlists") {
                        list.sort_by_key(|c| c.number);
                    }
                }
            }
            if self.flag("sort_favorites_first") {
                let favorites = &self.store.favorites;
                list.sort_by_key(|c| !favorites.contains(&c.key));
            }
        }
        self.view_channels = list;
    }

    pub fn groups(&self) -> Vec<String> {
        let mut seen = HashSet::new();
        let mut groups = Vec::new();
        for p in self.store.playlists.iter().filter(|p| p.enabled_tv) {
            let own = crate::options::playlist_opt(p, "groups_sort");
            let sorting = if own == "Default" { self.opt("groups_sort") } else { own };
            let mut names = crate::ui_menu::playlist_groups(p);
            match sorting.as_str() {
                "By name" => names.sort_by_key(|n| n.to_lowercase()),
                "Manual" => names = crate::ui_menu::ordered(&crate::options::playlist_opt(p, "groups_order"), &names),
                _ => {}
            }
            for name in names {
                if !self.store.hidden_groups.contains(&name) && seen.insert(name.clone()) {
                    groups.push(name);
                }
            }
        }
        groups
    }

    pub fn now_program(&self, channel: &Channel) -> Option<Program> {
        let now = util::now_ts();
        self.epg
            .for_channel(&channel.tvg_id, &channel.name)?
            .iter()
            .find(|p| p.start <= now && now < p.stop)
            .cloned()
    }

    // --- Parental controls ---

    pub fn pin_set(&self) -> bool {
        !self.store.settings.pin_hash.is_empty()
    }

    pub fn pin_is_right(&self, pin: &str) -> bool {
        let s = &self.store.settings;
        util::constant_time_eq(&util::sha256_hex(&format!("{}{pin}", s.pin_salt)), &s.pin_hash)
    }

    pub fn set_pin(&mut self, pin: &str) {
        let salt = util::random_token(16);
        self.store.settings.pin_hash = util::sha256_hex(&format!("{salt}{pin}"));
        self.store.settings.pin_salt = salt;
        self.mark_dirty();
    }

    fn is_blocked(&self, channel: &Channel) -> bool {
        self.store.blocked_channels.contains(&channel.key) || self.store.blocked_groups.contains(&channel.group)
    }

    fn channel_locked(&self, key: &str) -> bool {
        self.store.find_channel(key).is_some_and(|c| self.is_blocked(c)) && self.pin_needed()
    }

    fn pin_needed(&self) -> bool {
        self.parental_on() && self.pin_set() && util::now_ts() >= self.pin_unlocked_until
    }

    /// With "Don't require for channels only" on, staying unlocked only applies to channels.
    pub fn pin_needed_for_settings(&self) -> bool {
        self.parental_on() && self.pin_set() && (self.flag("pin_channels_only") || util::now_ts() >= self.pin_unlocked_until)
    }

    /// Opens a channel's menu, asking for the PIN first if the settings say so.
    pub fn ask_channel_menu(&mut self, channel: Channel, program: Option<Program>) {
        if self.flag("pin_channel_options") && self.pin_needed_for_settings() {
            self.pin_prompt = Some(Action::OpenChannelMenu(channel, program));
        } else {
            self.popup = Some((channel, program));
            self.popup_cursor = 0;
        }
    }

    pub fn ask_group_menu(&mut self, group: String) {
        if self.flag("pin_group_options") && self.pin_needed_for_settings() {
            self.pin_prompt = Some(Action::OpenGroupMenu(group));
        } else {
            self.group_menu = Some(group);
            self.group_menu_cursor = 0;
        }
    }

    // --- Actions ---

    pub fn run_actions(&mut self) {
        let actions: Vec<Action> = self.actions.drain(..).collect();
        for action in actions {
            self.run_action(action);
        }
    }

    pub fn run_action(&mut self, action: Action) {
        match action {
            Action::Play(key) => {
                let Some(channel) = self.store.find_channel(&key).cloned() else {
                    if self.sample_mode {
                        self.toast("This is a sample channel. Add your own playlist in Settings to watch.");
                    }
                    return;
                };
                if self.is_blocked(&channel) && self.pin_needed() {
                    self.pin_prompt = Some(Action::Play(key));
                    return;
                }
                if tv::INSIDE {
                    // In the guide, OK plays a channel in the picture, and OK again makes it full screen.
                    // The same in the Sports hub's picture.
                    if self.on_preview_screen() && self.video_open && self.player_live && self.player_slots == 1 && self.playing == key {
                        self.player_return = self.screen;
                        self.screen = Screen::Player;
                        self.enter_full_screen();
                        return;
                    }
                    self.next_live = true;
                    let start_full = std::mem::take(&mut self.start_full);
                    // With the preview off, or not staying on the guide, a channel goes straight to full screen.
                    // The Sports hub always plays in its picture first while the preview is on.
                    self.next_in_tile = !start_full
                        && self.flag("preview_on")
                        && match self.screen {
                            Screen::Guide => self.flag("preview_stay") || self.autoplay_at.is_some(),
                            Screen::Sports => true,
                            _ => false,
                        };
                    // Other > Search > Stay on search screen when switching channels: a picture beside the results.
                    if !start_full && self.screen == Screen::Search && self.flag("search_stay") {
                        self.next_in_tile = true;
                    }
                }
                self.selected_channel = key.clone();
                self.playing = key.clone();
                let now = util::now_ts();
                self.pending_history = Some((key.clone(), now + self.opt("hist_delay").parse::<i64>().unwrap_or(0)));
                self.pending_recent = Some((key.clone(), now + self.opt("recent_delay").parse::<i64>().unwrap_or(0)));
                self.switched_at = self.ctx.input(|i| i.time);
                // last_channel still names the channel before this one, even after playback was stopped.
                if !self.store.settings.last_channel.is_empty() && self.store.settings.last_channel != key {
                    self.previous_channel = std::mem::take(&mut self.store.settings.last_channel);
                }
                self.store.settings.last_channel = key;
                self.mark_dirty();
                self.play_channel(&channel, None);
            }
            Action::PlayCatchup(key, program) => {
                let Some(channel) = self.store.find_channel(&key).cloned() else { return };
                if self.is_blocked(&channel) && self.pin_needed() {
                    self.pin_prompt = Some(Action::PlayCatchup(key, program));
                    return;
                }
                match playlist::catchup_url(&channel, &program) {
                    Some(url) => self.launch(&url, &format!("{} - {}", channel.name, program.title), None),
                    None => self.toast("No replay is available for this program."),
                }
            }
            Action::Record(key, program) => {
                if self.channel_locked(&key) {
                    self.pin_prompt = Some(Action::Record(key, program));
                    return;
                }
                self.schedule_recording(&key, program);
            }
            Action::RecordNow(key) => {
                if self.channel_locked(&key) {
                    self.pin_prompt = Some(Action::RecordNow(key));
                    return;
                }
                let now = util::now_ts();
                let channel = self.store.find_channel(&key).cloned();
                let current = channel.as_ref().and_then(|c| self.now_program(c));
                // Until the program ends, or for an hour when the guide has nothing listed.
                let program = current.unwrap_or(Program {
                    start: now,
                    stop: now + 3600,
                    title: "Recording".into(),
                    description: String::new(),
                });
                self.schedule_recording(&key, Program { start: now, ..program });
            }
            Action::Remind(key, program) => {
                let Some(channel) = self.store.find_channel(&key) else { return };
                let reminder = Reminder {
                    channel_key: key,
                    channel_name: channel.name.clone(),
                    title: program.title,
                    start: program.start,
                    fired: false,
                    snooze_until: 0,
                };
                self.store.reminders.push(reminder);
                self.mark_dirty();
                self.toast("Reminder added");
            }
            Action::AddProgramToList(key, program) => {
                let Some(channel) = self.store.find_channel(&key) else { return };
                let entry = Reminder {
                    channel_key: key,
                    channel_name: channel.name.clone(),
                    title: program.title,
                    start: program.start,
                    fired: false,
                    snooze_until: 0,
                };
                self.store.my_programs.push(entry);
                self.mark_dirty();
                self.toast("Added to My list");
            }
            Action::ToggleFavorite(key) => {
                if !self.store.favorites.remove(&key) {
                    self.store.favorites.insert(key);
                }
                self.mark_dirty();
            }
            Action::Hide(key) => {
                self.store.hidden_channels.insert(key);
                self.mark_dirty();
            }
            Action::Block(key) => {
                if self.pin_set() {
                    self.store.blocked_channels.insert(key);
                    self.mark_dirty();
                } else {
                    self.toast("Create a PIN in Settings first");
                }
            }
            Action::Unblock(key) => {
                if self.pin_needed() {
                    self.pin_prompt = Some(Action::Unblock(key));
                } else {
                    self.store.blocked_channels.remove(&key);
                    self.mark_dirty();
                }
            }
            Action::BlockGroup(group) => {
                if self.pin_set() {
                    self.store.blocked_groups.insert(group);
                    self.mark_dirty();
                } else {
                    self.toast("Create a PIN in Settings first");
                }
            }
            Action::UnblockGroup(group) => {
                if self.pin_needed() {
                    self.pin_prompt = Some(Action::UnblockGroup(group));
                } else {
                    self.store.blocked_groups.remove(&group);
                    self.mark_dirty();
                }
            }
            Action::AddToGroup(group, key) => {
                let members = self.store.custom_groups.entry(group).or_default();
                if !members.contains(&key) {
                    members.push(key);
                }
                self.mark_dirty();
            }
            Action::ToggleMultiview(key) => {
                if let Some(i) = self.multiview.iter().position(|k| *k == key) {
                    self.multiview.remove(i);
                } else if self.multiview.len() < 4 {
                    self.multiview.push(key);
                } else {
                    self.toast("A multiview holds up to 4 channels");
                }
            }
            Action::StartMultiview if tv::INSIDE => self.start_multiview_inside(),
            Action::StartMultiview => {
                let keys = self.multiview.clone();
                let total = keys.len();
                for (i, key) in keys.iter().enumerate() {
                    if let Some(channel) = self.store.find_channel(key).cloned() {
                        if self.is_blocked(&channel) && self.pin_needed() {
                            self.toast(format!("{} is blocked, so it was left out", channel.name));
                            continue;
                        }
                        self.play_channel(&channel, Some(player::multiview_geometry(i, total)));
                    }
                }
                self.multiview.clear();
            }
            Action::PlayVod(item) => {
                if item.url.is_empty() {
                    self.toast("Nothing to play for this title yet");
                } else {
                    self.launch(&item.url.clone(), &item.title, None);
                }
            }
            Action::PlayUrl { url, title } => self.launch(&url, &title, None),
            Action::PlayStream { stream, title } => self.play_stream(stream, title),
            Action::OpenSettings => {
                self.screen = Screen::Settings;
                self.settings_detail = false;
                self.menu_stack.clear();
            }
            Action::OpenMenu(page) => {
                self.screen = Screen::Settings;
                self.settings_detail = true;
                self.menu_open(page);
            }
            Action::OpenChannelMenu(channel, program) => {
                self.popup = Some((channel, program));
                self.popup_cursor = 0;
            }
            Action::OpenGroupMenu(group) => {
                self.group_menu = Some(group);
                self.group_menu_cursor = 0;
            }
            Action::OpenExternal(url) => {
                if let Err(e) = player::open_in_browser(&url) {
                    self.toast(capitalize(&e));
                }
            }
        }
    }

    fn launch(&mut self, url: &str, title: &str, geometry: Option<String>) {
        if tv::INSIDE {
            let url = crate::options::through_udp_proxy(url, &self.opt("udp_proxy"));
            if util::is_safe_stream_url(&url) {
                self.open_inside(&url, title);
            } else {
                self.toast("That stream's address can't be played");
            }
            return;
        }
        let ua = self.user_agent();
        let settings = &self.store.settings;
        let request = player::PlayRequest {
            url,
            title,
            user_agent: &ua,
            buffer: player::buffer_seconds(&settings.buffer_size),
            extra_args: &settings.extra_player_args,
            geometry,
        };
        if let Err(e) = player::play(&settings.player_path, &request) {
            self.toast(capitalize(&e));
        } else {
            self.now_playing = title.to_string();
            if !title.is_empty() {
                self.screen = Screen::Player;
            }
        }
    }

    fn play_channel(&mut self, channel: &Channel, geometry: Option<String>) {
        let parent = self.store.playlist(&channel.playlist_id).cloned();
        if let Some(extras) = parent.as_ref().map(playlist::StalkerExtras::of).filter(|_| matches!(parent, Some(Playlist { kind: PlaylistKind::Stalker { .. }, .. }))) {
            let Some(Playlist { kind: PlaylistKind::Stalker { portal, mac }, .. }) = parent else { return };
            let (cmd, title) = (channel.url.clone(), channel.name.clone());
            self.spawn(move || JobResult::Resolved {
                title,
                result: playlist::stalker_stream(&portal, &mac, &cmd, &extras),
            });
        } else {
            self.launch(&channel.url, &channel.name, geometry);
        }
    }

    fn play_stream(&mut self, stream: Stream, title: String) {
        match stream.kind() {
            StreamKind::Direct => self.launch(&stream.url, &title, None),
            StreamKind::External => {
                if let Some(address) = stream.external_address() {
                    self.actions.push(Action::OpenExternal(address));
                }
            }
            StreamKind::NeedsDebrid => {
                let service = self.store.settings.debrid_service;
                let key = self.store.settings.debrid_key.clone();
                if service == DebridService::None {
                    self.toast("This stream needs a debrid service. Choose one in Settings.");
                    return;
                }
                self.toast(format!("Asking {}…", service.label()));
                self.spawn(move || JobResult::Resolved {
                    title,
                    result: debrid::resolve(service, &key, &stream),
                });
            }
            StreamKind::Unsupported => self.toast("This stream type can't be played."),
        }
    }

    fn schedule_recording(&mut self, key: &str, program: Program) {
        let Some(channel) = self.store.find_channel(key) else {
            self.toast("Sample channels can't be recorded");
            return;
        };
        let recording = Recording {
            id: new_id(),
            channel_key: key.to_string(),
            channel_name: channel.name.clone(),
            title: program.title.clone(),
            start: program.start,
            stop: program.stop,
            state: RecordingState::Scheduled,
            file: String::new(),
        };
        self.store.recordings.push(recording);
        self.mark_dirty();
        self.toast("Recording is scheduled");
    }

    fn start_recording(&mut self, index: usize) {
        let settings = &self.store.settings;
        let recording = self.store.recordings[index].clone();
        let Some(channel) = self.store.find_channel(&recording.channel_key).cloned() else {
            self.store.recordings[index].state = RecordingState::Failed("the channel is gone".into());
            return;
        };
        let parent = self.store.playlist(&channel.playlist_id).map(|p| p.kind.clone());
        let extras = self.store.playlist(&channel.playlist_id).map(playlist::StalkerExtras::of).unwrap_or_default();
        let path = player::recording_path(&settings.recordings_folder, &channel.name, &recording.title, recording.start);
        let stop_at = recording.stop + settings.record_pad_after_min as i64 * 60;
        let ua = self.user_agent();
        let cancel = Arc::new(AtomicBool::new(false));
        self.active_recordings.insert(recording.id.clone(), cancel.clone());
        self.store.recordings[index].state = RecordingState::Running;
        self.store.recordings[index].file = path.to_string_lossy().into_owned();
        let id = recording.id.clone();
        self.spawn(move || {
            let url = match parent {
                Some(PlaylistKind::Stalker { portal, mac }) => playlist::stalker_stream(&portal, &mac, &channel.url, &extras),
                _ => Ok(channel.url.clone()),
            };
            let result = url.and_then(|u| player::record_stream(&u, &ua, &path, stop_at, &cancel));
            JobResult::RecordingDone { id, result }
        });
        self.mark_dirty();
    }

    pub fn stop_recording(&mut self, id: &str) {
        if let Some(flag) = self.active_recordings.get(id) {
            flag.store(true, Ordering::SeqCst);
        }
    }

    // --- Movies and shows ---

    pub fn load_catalog(&mut self, base: String, kind: String, id: String, search: Option<String>, addon_name: String) {
        if self.offline {
            return;
        }
        let token = self.next_token();
        self.catalog_token = token;
        self.vod_loading = true;
        self.vod_error.clear();
        self.vod_items.clear();
        self.spawn(move || {
            let extra: Vec<(&str, String)> = search.iter().map(|s| ("search", s.clone())).collect();
            let result = stremio::fetch_catalog(&base, &kind, &id, &extra).map(|metas| {
                metas.into_iter().map(|m| meta_to_item(m, &kind, &base, &addon_name)).collect()
            });
            JobResult::Catalog { token, result }
        });
    }

    /// Searches every enabled add-on catalog that can search, for one type of title.
    pub fn search_addons(&mut self, kind_name: &str, query: String) {
        if self.offline {
            return;
        }
        let token = self.next_token();
        self.catalog_token = token;
        self.vod_loading = true;
        self.vod_error.clear();
        self.vod_items.clear();
        let targets: Vec<(String, String, String)> = self
            .store
            .addons
            .iter()
            .filter(|a| a.enabled)
            .filter_map(|a| a.manifest.as_ref().map(|m| (a, m)))
            .flat_map(|(a, m)| {
                m.catalogs
                    .iter()
                    .filter(|c| c.kind == kind_name && c.supports_search())
                    .map(|c| (stremio::base_url(&a.manifest_url), c.id.clone(), m.name.clone()))
                    .collect::<Vec<_>>()
            })
            .collect();
        let kind = kind_name.to_string();
        self.spawn(move || {
            let mut items: Vec<VodItem> = Vec::new();
            let mut failures = 0;
            let total = targets.len();
            for (base, id, name) in targets {
                match stremio::fetch_catalog(&base, &kind, &id, &[("search", query.clone())]) {
                    Ok(metas) => {
                        for m in metas {
                            if !items.iter().any(|i| i.id == m.id) {
                                items.push(meta_to_item(m, &kind, &base, &name));
                            }
                        }
                    }
                    Err(_) => failures += 1,
                }
            }
            let result = if total > 0 && failures == total {
                Err("none of your add-ons could search right now".to_string())
            } else {
                Ok(items)
            };
            JobResult::Catalog { token, result }
        });
    }

    /// Searches every searchable catalog of every enabled add-on, movies and
    /// series alike, without disturbing the catalog the VOD screen is showing.
    pub fn search_vod_addons(&mut self, query: String) {
        if self.offline {
            return;
        }
        let token = self.next_token();
        self.search_vod_token = token;
        self.search_vod_loading = true;
        let mut targets: Vec<(String, String, String, String)> = Vec::new();
        for a in self.store.addons.iter().filter(|a| a.enabled) {
            let Some(m) = a.manifest.as_ref() else { continue };
            for c in m.catalogs.iter().filter(|c| c.supports_search()) {
                targets.push((stremio::base_url(&a.manifest_url), c.kind.clone(), c.id.clone(), m.name.clone()));
            }
        }
        self.spawn(move || {
            let mut items: Vec<VodItem> = Vec::new();
            let mut failures = 0;
            let total = targets.len();
            for (base, kind, id, name) in targets {
                match stremio::fetch_catalog(&base, &kind, &id, &[("search", query.clone())]) {
                    Ok(metas) => {
                        for m in metas {
                            if !items.iter().any(|i| i.id == m.id) {
                                items.push(meta_to_item(m, &kind, &base, &name));
                            }
                        }
                    }
                    Err(_) => failures += 1,
                }
            }
            let result = if total > 0 && failures == total {
                Err("none of your add-ons could search right now".to_string())
            } else {
                Ok(items)
            };
            JobResult::SearchVod { token, result }
        });
    }

    pub fn open_detail(&mut self, item: VodItem) {
        let token = self.next_token();
        let mut detail = VodDetail { item: item.clone(), token, season: 1, ..Default::default() };
        if !item.addon_base.is_empty() {
            // The provider's copies, when the title's TMDB id is already known; otherwise once its details arrive.
            if item.tmdb_id.is_some() {
                detail.provider = self.vod_index().find(item.kind, item.tmdb_id, &item.title, crate::vodmatch::year_of(&item.year));
            }
            self.detail = Some(detail);
            self.load_meta();
            self.od_fetch_provider_episodes();
            if item.kind == VodKind::Movie {
                self.load_streams(item.id.clone());
            }
            return;
        }
        if item.kind == VodKind::Show {
            detail.loading = self.spawn_provider_episodes(&item, token);
        }
        self.detail = Some(detail);
        self.od_find_addon_twin();
    }

    /// Asks the add-ons, then the public services, for the open title's details.
    pub(crate) fn load_meta(&mut self) {
        let Some(detail) = self.detail.as_mut() else { return };
        let item = detail.item.clone();
        let token = detail.token;
        let kind = stremio_kind(item.kind).to_string();
        // Details can come from any add-on that describes this id, not only the catalog's,
        // and then from the public services for add-ons that don't describe titles at all.
        let mut bases: Vec<String> = self
            .store
            .addons
            .iter()
            .filter(|a| a.enabled)
            .filter_map(|a| a.manifest.as_ref().map(|m| (a, m)))
            .filter(|(_, m)| m.supports("meta", &kind, &item.id))
            .map(|(a, _)| stremio::base_url(&a.manifest_url))
            .collect();
        for public in stremio::public_meta_bases(&item.id) {
            if !bases.iter().any(|b| b == public) {
                bases.push(public.to_string());
            }
        }
        if bases.is_empty() || self.offline {
            return;
        }
        detail.loading = true;
        let id = item.id.clone();
        let is_show = item.kind == VodKind::Show;
        self.spawn(move || {
            let mut best = Err("no details could be found for this title".to_string());
            for base in bases {
                match stremio::fetch_meta(&base, &kind, &id) {
                    Ok(mut meta) => {
                        stremio::tidy_videos(&mut meta, &id);
                        // A show's details are only useful here if they list its episodes.
                        let complete = !is_show || !meta.videos.is_empty();
                        best = Ok(meta);
                        if complete {
                            break;
                        }
                    }
                    Err(e) => {
                        if best.is_err() {
                            best = Err(e);
                        }
                    }
                }
            }
            // Many add-ons describe a title without its trailers; Cinemeta lists them (only the id is sent).
            if let Ok(meta) = best.as_mut() {
                if meta.trailer().is_none() {
                    if let Some(public) = stremio::public_meta_bases(&id).iter().find(|b| b.contains("cinemeta")) {
                        if let Ok(other) = stremio::fetch_meta(public, &kind, &id) {
                            meta.trailers = other.trailers;
                            meta.trailer_streams = other.trailer_streams;
                        }
                    }
                }
            }
            JobResult::Meta { token, result: best }
        });
    }

    /// Starts fetching a provider show's episodes. False when its playlist lists none.
    pub(crate) fn spawn_provider_episodes(&mut self, item: &VodItem, token: u64) -> bool {
        let Some(playlist) = self.store.playlist(&item.playlist_id).cloned() else { return false };
        if self.offline || !matches!(playlist.kind, PlaylistKind::Xtream { .. } | PlaylistKind::Dispatcharr { .. }) {
            return false;
        }
        let series_id = item.id.rsplit(":s").next().unwrap_or("").to_string();
        let ua = self.user_agent();
        self.spawn(move || JobResult::Episodes {
            token,
            result: playlist::provider_episodes(&playlist, &series_id, &ua).unwrap_or_else(|| Ok(Vec::new())),
        });
        true
    }

    /// Asks every enabled add-on that serves this title for its streams.
    pub fn load_streams(&mut self, id: String) {
        let Some(detail) = self.detail.as_mut() else { return };
        let token = detail.token;
        let kind = stremio_kind(detail.item.kind).to_string();
        detail.selected_video = id.clone();
        detail.streams.clear();
        detail.stream_errors.clear();
        detail.streams_loading = true;
        let has_provider = !detail.provider.is_empty();
        let targets: Vec<(String, String)> = self
            .store
            .addons
            .iter()
            .filter(|a| a.enabled)
            .filter_map(|a| a.manifest.as_ref().map(|m| (a, m)))
            .filter(|(_, m)| m.supports("stream", &kind, &id))
            .map(|(a, m)| (stremio::base_url(&a.manifest_url), m.name.clone()))
            .collect();
        self.spawn(move || {
            let mut streams = Vec::new();
            let mut errors = Vec::new();
            for (base, name) in &targets {
                match stremio::fetch_streams(base, &kind, &id) {
                    Ok(list) => streams.extend(list.into_iter().map(|mut s| {
                        s.addon = name.clone();
                        s
                    })),
                    Err(e) => errors.push(format!("{name}: {e}")),
                }
            }
            if targets.is_empty() && !has_provider {
                errors.push("None of your add-ons offer streams for this title.".to_string());
            }
            JobResult::Streams { token, video: id, streams, errors }
        });
        self.od_refresh_provider_streams();
    }

    pub fn test_debrid(&mut self) {
        let service = self.store.settings.debrid_service;
        let key = self.store.settings.debrid_key.clone();
        self.debrid_status = "Checking…".into();
        self.spawn(move || JobResult::DebridTest(debrid::test_key(service, &key)));
    }

    // --- Images ---

    pub fn image(&mut self, url: &str) -> Option<egui::TextureHandle> {
        self.image_sized(url, 360, 540)
    }

    /// A small picture such as a team's logo. A week of games can list hundreds of them.
    pub fn logo_image(&mut self, url: &str) -> Option<egui::TextureHandle> {
        self.image_sized(url, 128, 128)
    }

    pub fn image_sized(&mut self, url: &str, width: u32, height: u32) -> Option<egui::TextureHandle> {
        let local = std::path::Path::new(url).is_absolute();
        if url.is_empty() || !(util::is_web_url(url) || local) || self.offline {
            return None;
        }
        if let Some(handle) = self.images.get(url) {
            return handle.clone();
        }
        if self.images_pending.len() < MAX_IMAGE_JOBS && !self.images_pending.contains(url) {
            self.images_pending.insert(url.to_string());
            let url = url.to_string();
            self.spawn(move || {
                let bytes = if local { std::fs::read(&url).ok() } else { util::get_bytes(&url, &[], 5 * util::MB).ok() };
                let image = bytes.and_then(|bytes| {
                    let decoded = image::load_from_memory(&bytes).ok()?.thumbnail(width, height).to_rgba8();
                    let size = [decoded.width() as usize, decoded.height() as usize];
                    Some(egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw()))
                });
                JobResult::Image { url, image }
            });
        }
        None
    }

    // --- Sports ---

    pub fn refresh_sports(&mut self) {
        if self.offline || self.sports_loading {
            return;
        }
        let now = util::now_ts();
        // The whole week is listed now and then; live refreshes only ask about today.
        let full = self.sports_fetched == 0 || self.games.is_empty() || now - self.sports_full_at >= SPORTS_REFRESH_IDLE;
        self.sports_loading = true;
        self.sports_fetched = now;
        if full {
            self.sports_full_at = now;
        }
        let provider = self.store.settings.sports_provider.clone();
        let key = self.store.settings.sports_key.clone();
        let leagues: Vec<String> = self.store.settings.sports_leagues.iter().cloned().collect();
        self.spawn(move || {
            let (games, errors) = sports::fetch(&provider, &key, &leagues, full);
            JobResult::Sports { games, errors, full }
        });
    }

    // --- Remote administration ---

    pub fn start_join(&mut self) {
        let (url, code, name) = (self.join_url.clone(), self.join_code.clone(), self.join_name.clone());
        self.join_status = "Joining…".into();
        let model = tv::device_name();
        self.spawn(move || JobResult::Enrolled(admin::enroll(&url, &code, &name, &model)));
    }

    /// Settings > About: asks the management server (when managed) or GitHub for the newest version.
    pub fn check_for_update(&mut self) {
        if self.update_busy {
            return;
        }
        self.update_busy = true;
        self.update_status = "Checking…".into();
        let managed = self.store.managed.clone();
        self.spawn(move || JobResult::UpdateChecked(crate::selfupdate::check(managed.as_ref())));
    }

    /// Downloads the version the check found and hands it to Android's installer, which asks to confirm.
    pub fn install_offered_update(&mut self) {
        let Some(offer) = self.update_offer.clone() else { return };
        if self.update_busy {
            return;
        }
        if !tv::can_install_updates() {
            tv::ask_install_permission();
            self.update_status = "Allow Tivicraft in the list that opened, then choose Install again".into();
            return;
        }
        tv::clear_update_problem();
        self.update_busy = true;
        self.update_status = format!("Downloading {}…", offer.info.version_name);
        let managed = self.store.managed.clone();
        self.spawn(move || JobResult::UpdateDownloaded(crate::selfupdate::download(&offer, managed.as_ref())));
    }

    /// Automatic updates. A TV not joined to a management server, with Settings > About > Install updates
    /// automatically on, looks for a newer release half a minute after starting and then once a day. Either way, a
    /// downloaded update waits, because installing closes the app: Android's side installs it when the app goes to
    /// the background (Home, another app, the TV asleep), and this installs it once nothing has played, nothing is
    /// recording and no key has been pressed for 5 minutes.
    fn auto_update_tick(&mut self, now: i64) {
        if !tv::INSIDE || now - self.auto_update_polled < 30 {
            return;
        }
        self.auto_update_polled = now;
        if let Some(path) = self.pending_install.clone() {
            let idle = !self.video_open && self.od_playing.is_none() && self.active_recordings.is_empty() && now - self.last_input_ts >= 300;
            if idle {
                self.pending_install = None;
                tv::set_pending_update("");
                if tv::install_update(&path) {
                    self.managed_log("Installing the automatic update".into());
                }
            }
            return;
        }
        let checked: i64 = self.opt("auto_update_checked").parse().unwrap_or(0);
        if self.store.managed.is_none() && self.flag("auto_update") && !self.offline && !self.update_busy && now - checked >= 24 * 3600 {
            self.set_opt("auto_update_checked", &now.to_string());
            self.spawn(move || JobResult::AutoUpdateChecked(crate::selfupdate::check(None)));
        }
    }

    /// Notices, every few seconds, when an update fails to install (or that problem clears), and tells the
    /// management server at once instead of at the next heartbeat.
    fn update_problem_tick(&mut self, now: i64) {
        if !tv::INSIDE || now - self.update_problem_polled < 3 {
            return;
        }
        self.update_problem_polled = now;
        let problem = tv::update_problem();
        if problem != self.update_problem_seen {
            if !problem.is_empty() && self.update_offer.is_some() {
                self.update_status = "Not installed. Choose Install to try again".into();
            }
            self.update_problem_seen = problem;
            if self.store.managed.is_some() {
                self.sync_now();
            }
        }
    }

    /// Checks a new address for the management server, and moves there if it knows this device.
    pub fn start_server_move(&mut self, url: String, asked_by_server: bool) {
        let Some(state) = self.store.managed.clone() else { return };
        if !asked_by_server {
            self.move_status = "Checking…".into();
        }
        self.spawn(move || {
            let result = admin::check_new_server(&state, &url);
            JobResult::ServerChecked { url, result, asked_by_server }
        });
    }

    fn server_checked(&mut self, url: String, result: Result<String, String>, asked_by_server: bool) {
        let Some(state) = self.store.managed.as_mut() else { return };
        match result {
            Ok(base) => {
                if base != state.server_url {
                    let from = std::mem::replace(&mut state.server_url, base.clone());
                    // The new server's copy of the data may be older than what this device last saw, so ask it for
                    // everything; what this device already has wins where it's newer.
                    state.revision = 0;
                    let who = if asked_by_server { "Your administrator moved" } else { "Moved" };
                    self.managed_log(format!("{who} the management server from {from} to {base}"));
                    self.mark_dirty();
                }
                self.move_problem.clear();
                self.move_url.clear();
                self.move_status = "Using the new address".into();
                self.sync_backoff = 0;
                self.sync_retry_at = 0;
                self.sync_now();
            }
            Err(e) => {
                if asked_by_server {
                    self.managed_log(format!("Didn't move to {url}: {e}"));
                    self.move_problem = capitalize(&e);
                    self.sync_now();
                } else {
                    self.move_status = capitalize(&e);
                }
            }
        }
    }

    /// Leaving always works here, even if the server can't be reached. The settings stay as they are.
    pub fn leave_management(&mut self) {
        if let Some(state) = self.store.managed.clone() {
            self.spawn(move || {
                let _ = admin::leave(&state);
                JobResult::Left
            });
        }
        admin::forget(&mut self.store);
        self.confirm_leave = false;
        self.join_agreed = false;
        self.mark_dirty();
        self.toast("This device is no longer managed");
    }

    pub fn managed_log(&mut self, line: String) {
        if let Some(state) = self.store.managed.as_mut() {
            let stamp = chrono::Local::now().format("%d %b %H:%M");
            state.log.insert(0, format!("{stamp}  {line}"));
            state.log.truncate(100);
        }
    }

    // --- Results ---

    pub fn handle_jobs(&mut self, ctx: &egui::Context) {
        while let Ok(result) = self.rx.try_recv() {
            self.handle_job(ctx, result);
        }
    }

    fn handle_job(&mut self, ctx: &egui::Context, result: JobResult) {
        match result {
            JobResult::PhoneEntry { session, values } => self.phone_received(session, values),
            JobResult::Playlist { id, result } => {
                self.updating.remove(&id);
                match result {
                    Ok(loaded) => {
                        let mut new_guide = None;
                        let mut ids_moved = false;
                        let mut library = None;
                        let refresh_guide = self.flag("epg_on_playlist");
                        let now = util::now_ts();
                        for c in &loaded.channels {
                            self.store.first_seen.entry(c.key.clone()).or_insert(now);
                        }
                        if let Some(p) = self.store.playlists.iter_mut().find(|p| p.id == id) {
                            let first_load = p.last_update == 0;
                            let known = crate::ui_menu::split_order(&crate::options::playlist_opt(p, "known_groups"));
                            // Guides name channels by id (Dispatcharr's by channel number), so when ids move the
                            // listings already held would land on the wrong channels until the guide is read again.
                            fn ids(list: &[Channel]) -> HashSet<(&str, &str)> {
                                list.iter().map(|c| (c.key.as_str(), c.tvg_id.as_str())).collect()
                            }
                            ids_moved = !first_load && ids(&p.channels) != ids(&loaded.channels);
                            // Freeing thousands of old channels takes a moment, so it's done on another thread.
                            // A library read afterwards keeps the titles it had until the new ones arrive.
                            let later = playlist::library_comes_later(p);
                            let old_vod = if later { None } else { Some(std::mem::replace(&mut p.vod, Arc::new(loaded.vod))) };
                            let old = (std::mem::replace(&mut p.channels, Arc::new(loaded.channels)), old_vod);
                            std::thread::spawn(move || drop(old));
                            if later {
                                library = Some(id.clone());
                            }
                            let groups = crate::ui_menu::playlist_groups(p);
                            if !first_load && !crate::options::playlist_flag(p, "show_new_groups") {
                                for group in groups.iter().filter(|g| !known.contains(g)) {
                                    self.store.hidden_groups.insert(group.clone());
                                }
                            }
                            p.options.insert("known_groups".into(), groups.join("\n"));
                            p.expires = loaded.expires;
                            p.max_connections = loaded.max_connections;
                            p.last_update = util::now_ts();
                            if p.epg_url.is_empty() {
                                p.epg_url = loaded.epg_url;
                            }
                            if first_load || refresh_guide {
                                new_guide = Some(p.epg_url.clone());
                            }
                            let text = format!("{}: {} channels, {} movies and shows", p.name, p.channels.len(), p.vod.len());
                            self.toast(text);
                        }
                        if ids_moved {
                            self.update_all_epg();
                        } else if let Some(url) = new_guide {
                            self.update_epg_url(url);
                        }
                        if self.sample_mode {
                            self.guide_group = "All channels".into();
                        }
                        if let Some(pid) = library {
                            self.update_library(&pid);
                        }
                        self.vod_view_key.clear();
                        self.mark_dirty();
                    }
                    Err(e) => self.toast(format!("The playlist couldn't be updated: {e}")),
                }
            }
            JobResult::Library { id, result } => match result {
                Ok(vod) => {
                    if let Some(p) = self.store.playlists.iter_mut().find(|p| p.id == id) {
                        let changed = vod.len() != p.vod.len();
                        let old = std::mem::replace(&mut p.vod, Arc::new(vod));
                        std::thread::spawn(move || drop(old));
                        if changed {
                            let text = format!("{}: {} movies and shows", p.name, p.vod.len());
                            self.toast(text);
                        }
                        self.vod_view_key.clear();
                        self.mark_dirty();
                    }
                }
                Err(e) => self.toast(format!("Movies and shows couldn't be updated: {e}")),
            },
            JobResult::Epg { url, result } => {
                self.epg_loading.remove(&url);
                match result {
                Ok(epg) => {
                    // Another source's merge may have finished since, so take the newest rather than this one.
                    let latest = self.epg_latest.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    // The old guide is large enough that freeing it would stall the screen.
                    let old = (std::mem::replace(&mut self.epg, latest), epg);
                    std::thread::spawn(move || drop(old));
                    self.store.settings.options.insert("epg_last".into(), util::now_ts().to_string());
                    for source in self.store.epg_sources.iter_mut().filter(|e| e.url == url) {
                        source.last_update = util::now_ts();
                    }
                    self.mark_dirty();
                }
                Err(e) => {
                    self.toast(format!("The TV guide couldn't be updated: {e}"));
                    self.epg_round_error.get_or_insert_with(|| e.to_string());
                }
                }
                // The status line, once every source in this round has answered.
                if self.epg_loading.is_empty() {
                    let when = chrono::Local::now().format("%-m/%-d/%y %-I:%M %p");
                    let status = match self.epg_round_error.take() {
                        Some(e) => format!("EPG update failed on {when}: {e}"),
                        None => {
                            let channels = self.store.channels().filter(|c| self.epg.for_channel(&c.tvg_id, &c.name).is_some()).count();
                            format!("EPG is successfully updated for {channels} channels on {when}")
                        }
                    };
                    self.store.settings.options.insert("epg_status".into(), status);
                    self.mark_dirty();
                }
            }
            JobResult::Manifest { url, result } => {
                match result {
                    Ok(manifest) => {
                        if let Some(a) = self.store.addons.iter_mut().find(|a| a.manifest_url == url) {
                            let name = manifest.name.clone();
                            a.manifest = Some(manifest);
                            self.toast(format!("Add-on ready: {name}"));
                        }
                    }
                    Err(e) => self.toast(format!("That add-on couldn't be read: {e}")),
                }
                self.vod_view_key.clear();
                self.mark_dirty();
            }
            JobResult::Catalog { token, result } => {
                if token == self.catalog_token {
                    self.vod_loading = false;
                    match result {
                        Ok(items) => self.vod_items = items,
                        Err(e) => self.vod_error = capitalize(&e),
                    }
                }
            }
            JobResult::OdRow { key, result } => self.od_row_arrived(key, result),
            JobResult::Subtitles { video, list } => self.subtitles_arrived(video, list),
            JobResult::Backdrop { url, image } => self.od_backdrop_arrived(ctx, url, image),
            JobResult::SearchVod { token, result } => {
                if token == self.search_vod_token {
                    self.search_vod_loading = false;
                    match result {
                        Ok(items) => self.search_vod = items,
                        Err(_) => self.search_vod.clear(),
                    }
                }
            }
            JobResult::Meta { token, result } => {
                if let Some(d) = self.detail.as_mut().filter(|d| d.token == token) {
                    d.loading = false;
                    match result {
                        Ok(meta) => {
                            if let Some(first) = stremio::first_season(&meta.videos) {
                                d.season = first;
                            }
                            if d.item.tmdb_id.is_none() {
                                d.item.tmdb_id = meta.tmdb();
                            }
                            d.meta = Some(meta);
                        }
                        Err(e) => {
                            // A provider title whose add-on details didn't come keeps the provider's.
                            if d.provider_episodes.is_empty() {
                                d.error = capitalize(&e);
                            }
                        }
                    }
                    self.od_find_provider_copies();
                }
            }
            JobResult::ScrobCode { id, code } => self.scrob_code_arrived(id, code),
            JobResult::ScrobSignedIn { id, result } => self.scrob_signed_in(id, result),
            JobResult::ScrobTested { result, session } => self.scrob_tested(result, session),
            JobResult::Scrob(report) => self.scrob_report(report),
            JobResult::ScrobRows { result, session, cache } => self.scrob_rows_arrived(result, session, cache),
            JobResult::ScrobContinue { result, session } => self.scrob_continue_arrived(result, session),
            JobResult::VodIndex { key, index } => {
                if key == self.vod_index_key {
                    self.vod_index = index;
                    self.od_find_provider_copies();
                }
            }
            JobResult::VodLink { token, key, result } => {
                if let Ok(found) = &result {
                    self.store.vod_links.insert(key, VodLink { imdb: found.clone().unwrap_or_default(), checked: util::now_ts() });
                    self.mark_dirty();
                }
                if let Ok(Some(imdb)) = result {
                    if self.detail.as_ref().is_some_and(|d| d.token == token && d.item.addon_base.is_empty()) {
                        self.od_link_to_addons(imdb);
                    }
                }
            }
            JobResult::Streams { token, video, streams, errors } => {
                // An answer for an episode the person has since moved on from is dropped.
                if let Some(d) = self.detail.as_mut().filter(|d| d.token == token && d.selected_video == video) {
                    d.streams_loading = false;
                    d.streams = streams;
                    d.stream_errors = errors;
                    self.od_refresh_provider_streams();
                }
                self.od_streams_arrived(&video);
            }
            JobResult::Episodes { token, result } => {
                if let Some(d) = self.detail.as_mut().filter(|d| d.token == token) {
                    // An add-on title's details and episodes are its own; the provider's episodes only add sources.
                    let own = d.item.addon_base.is_empty();
                    if own {
                        d.loading = false;
                    }
                    match result {
                        Ok(list) => {
                            if own || d.meta.as_ref().map_or(true, |m| m.videos.is_empty()) {
                                if let Some(first) = list.first() {
                                    d.season = first.season;
                                }
                            }
                            d.provider_episodes = list;
                        }
                        Err(e) if own => d.error = capitalize(&e),
                        Err(_) => {}
                    }
                    self.od_refresh_provider_streams();
                }
            }
            JobResult::Resolved { title, result } => match result {
                Ok(url) => self.launch(&url, &title, None),
                Err(e) => self.toast(capitalize(&e)),
            },
            JobResult::Sports { games, errors, full } => {
                self.sports_loading = false;
                if full {
                    self.games = games;
                } else {
                    sports::merge(&mut self.games, games);
                }
                self.sports_errors = errors;
            }
            JobResult::Image { url, image } => {
                self.images_pending.remove(&url);
                let handle = image.map(|i| ctx.load_texture(&url, i, egui::TextureOptions::LINEAR));
                self.images.insert(url, handle);
            }
            JobResult::Enrolled(result) => match result {
                Ok(state) => {
                    self.join_status = format!("Joined {}", state.org_name);
                    self.store.managed = Some(state);
                    self.join_code.clear();
                    self.managed_log("Joined".to_string());
                    self.mark_dirty();
                    self.sync_now();
                }
                Err(e) => self.join_status = capitalize(&e),
            },
            JobResult::Synced { sent, result } => {
                self.sync_inflight = false;
                match result {
                    Ok(reply) => self.sync_done(sent, reply),
                    Err(e) => self.sync_failed(&e),
                }
            }
            JobResult::Waited(result) => {
                self.wait_inflight = false;
                match result {
                    Ok(revision) => {
                        self.sync_backoff = 0;
                        let known = self.store.managed.as_ref().map(|m| m.revision).unwrap_or(0);
                        if revision > known {
                            self.sync_now();
                        }
                    }
                    Err(e) => self.sync_failed(&e),
                }
            }
            JobResult::Left => {}
            JobResult::ServerChecked { url, result, asked_by_server } => self.server_checked(url, result, asked_by_server),
            JobResult::AutoUpdateChecked(result) => match result {
                Ok(offer) if offer.info.version_code > tv::app_version().0 && tv::can_install_updates() => {
                    let managed = self.store.managed.clone();
                    self.spawn(move || JobResult::AutoUpdateDownloaded(crate::selfupdate::download(&offer, managed.as_ref())));
                }
                Ok(offer) if offer.info.version_code > tv::app_version().0 => {
                    tv::note_update_problem("Allow Tivicraft to install apps on this TV (Settings > Apps > Security & restrictions > Unknown sources) for automatic updates");
                }
                Ok(_) => {}
                Err(e) => eprintln!("channelboard: automatic update check: {e}"),
            },
            JobResult::AutoUpdateDownloaded(result) => match result {
                Ok(path) => {
                    self.managed_log("The automatic update is ready; it installs when Tivicraft is closed or left, or after 5 minutes with nothing playing".into());
                    tv::set_pending_update(&path);
                    self.pending_install = Some(path);
                }
                Err(e) => {
                    self.managed_log(format!("Couldn't download the automatic update: {e}"));
                    tv::note_update_problem(&format!("The automatic update couldn't be downloaded: {e}"));
                }
            },
            JobResult::UpdateChecked(result) => {
                self.update_busy = false;
                match result {
                    Ok(offer) => {
                        let (have, _) = tv::app_version();
                        if offer.info.version_code > have {
                            self.update_status = format!("{} is available {}", offer.info.version_name, offer.from_text());
                            self.update_offer = Some(offer);
                        } else {
                            self.update_status = format!("Up to date ({} has {})", if offer.source == crate::selfupdate::Source::Server { "the management server" } else { "GitHub" }, offer.info.version_name);
                            self.update_offer = None;
                        }
                    }
                    Err(e) => self.update_status = format!("Couldn't check: {e}"),
                }
            }
            JobResult::UpdateDownloaded(result) => {
                self.update_busy = false;
                match result {
                    Ok(path) => {
                        if tv::install_update(&path) {
                            self.managed_log("Installing the app update".into());
                            self.update_status = "Android asks to install it: press Right to choose Install (Cancel is chosen first), then OK".into();
                            self.toast("When Android asks, press Right to choose Install, then OK");
                        } else {
                            self.managed_log("Couldn't start installing the app update".into());
                            self.update_status = "The update couldn't be installed".into();
                            self.toast("The app update couldn't be installed");
                        }
                    }
                    Err(e) => {
                        self.managed_log(format!("Couldn't download the app update: {e}"));
                        self.update_status = format!("Couldn't download it: {e}");
                        self.toast(format!("The app update couldn't be downloaded: {e}"));
                    }
                }
            }
            JobResult::DebridTest(result) => {
                self.debrid_status = match result {
                    Ok(text) => text,
                    Err(e) => capitalize(&e),
                };
            }
            JobResult::RecordingDone { id, result } => {
                let cancelled = self.active_recordings.remove(&id).is_some_and(|f| f.load(Ordering::SeqCst));
                if let Some(r) = self.store.recordings.iter_mut().find(|r| r.id == id) {
                    r.state = match result {
                        Ok(()) if cancelled => RecordingState::Cancelled,
                        Ok(()) => RecordingState::Done,
                        Err(e) => RecordingState::Failed(e),
                    };
                }
                self.mark_dirty();
            }
        }
    }

    // --- Once a second ---

    pub fn tick(&mut self) {
        let now = util::now_ts();
        if now == self.last_tick {
            return;
        }
        self.last_tick = now;

        if self.offline {
            return;
        }
        self.scrob_tick();

        let before = self.store.settings.record_pad_before_min as i64 * 60;
        let due: Vec<usize> = self
            .store
            .recordings
            .iter()
            .enumerate()
            .filter(|(_, r)| r.state == RecordingState::Scheduled && r.start - before <= now)
            .map(|(i, _)| i)
            .collect();
        for index in due {
            if self.store.recordings[index].stop < now {
                self.store.recordings[index].state = RecordingState::Failed("the app wasn't running at that time".into());
                self.mark_dirty();
            } else {
                self.start_recording(index);
            }
        }

        self.reminders_tick(now);

        self.update_problem_tick(now);
        self.auto_update_tick(now);
        self.sync_tick(now);

        if let Some((key, at)) = self.pending_history.clone() {
            if now >= at {
                self.pending_history = None;
                if self.playing == key {
                    self.store.add_history(&key);
                    self.mark_dirty();
                }
            }
        }
        if let Some((key, at)) = self.pending_recent.clone() {
            if now >= at {
                self.pending_recent = None;
                if self.playing == key {
                    let limit: usize = self.opt("recent_count").parse().unwrap_or(10);
                    self.store.recent.retain(|k| *k != key);
                    self.store.recent.insert(0, key);
                    self.store.recent.truncate(limit);
                    self.store_dirty = true;
                }
            }
        }
        if self.video_open && !self.playing.is_empty() {
            *self.store.watch_seconds.entry(self.playing.clone()).or_insert(0) += 1;
        }
        if self.sleep_until > 0 && now >= self.sleep_until {
            self.sleep_until = 0;
            self.stop_video();
            self.store.save();
            tv::exit_app();
        }
        if now - self.last_epg_update >= 60 && self.epg_is_due(now) {
            self.last_epg_update = now;
            self.update_all_epg();
        }
        let due: Vec<String> = self
            .store
            .playlists
            .iter()
            .filter(|p| {
                let hours: i64 = crate::options::playlist_opt(p, "update_hours").parse().unwrap_or(0);
                hours > 0 && p.last_update > 0 && now - p.last_update >= hours * 3600
            })
            .map(|p| p.id.clone())
            .collect();
        for id in due {
            self.update_playlist(&id);
        }

        if self.screen == Screen::Sports {
            let any_live = self.games.iter().any(|g| g.state == GameState::Live);
            let wait = if any_live { SPORTS_REFRESH_LIVE } else { SPORTS_REFRESH_IDLE };
            if now - self.sports_fetched >= wait {
                self.refresh_sports();
            }
        }

        if self.store_dirty && now - self.last_save >= 2 {
            self.store.save_in_background();
            self.store_dirty = false;
            self.last_save = now;
        }
    }

    pub fn managed_locked(&self) -> bool {
        self.store.managed.as_ref().is_some_and(|m| m.lock_settings)
    }
}

pub fn stremio_kind(kind: VodKind) -> &'static str {
    match kind {
        VodKind::Movie => "movie",
        VodKind::Show => "series",
    }
}

pub fn meta_to_item(m: Meta, kind: &str, base: &str, addon: &str) -> VodItem {
    VodItem {
        tmdb_id: m.tmdb(),
        background: m.background,
        logo: m.logo,
        genres: m.genres,
        id: m.id,
        title: m.name,
        group: addon.to_string(),
        kind: if kind == "series" { VodKind::Show } else { VodKind::Movie },
        poster: m.poster,
        description: m.description,
        year: stremio::value_text(&m.release_info),
        rating: stremio::value_text(&m.rating),
        addon_base: base.to_string(),
        ..Default::default()
    }
}

pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

pub fn half_hour_floor(ts: i64) -> i64 {
    ts - ts.rem_euclid(1800)
}

pub fn clock_text(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.format("%I:%M %p").to_string())
        .unwrap_or_default()
}

pub fn day_clock_text(ts: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_opt(ts, 0)
        .single()
        .map(|t| t.format("%a, %b %-d, %I:%M %p").to_string())
        .unwrap_or_default()
}

// --- Placeholder content, shown only until the person adds a playlist ---

const SAMPLE_NAMES: [(&str, &str); 12] = [
    ("Sample News", "News"),
    ("Sample World", "News"),
    ("Sample Sports", "Sports"),
    ("Sample Sports 2", "Sports"),
    ("Sample Movies", "Movies"),
    ("Sample Classics", "Movies"),
    ("Sample Kids", "Family"),
    ("Sample Nature", "Documentary"),
    ("Sample History", "Documentary"),
    ("Sample Music", "Music"),
    ("Sample Food", "Lifestyle"),
    ("Sample Travel", "Lifestyle"),
];

const SAMPLE_TITLES: [&str; 10] = [
    "Morning Bulletin", "Open Road", "The Long Match", "Kitchen Table", "Wild Coast",
    "Late Edition", "Night Shift", "City Lights", "Old Maps", "Studio Session",
];

pub fn sample_channels() -> Vec<Channel> {
    SAMPLE_NAMES
        .iter()
        .enumerate()
        .map(|(i, (name, group))| Channel {
            key: format!("sample:{i}"),
            name: name.to_string(),
            number: i as u32 + 1,
            group: group.to_string(),
            tvg_id: format!("sample.{i}"),
            // Some have catch-up, so screenshot runs show its mark.
            catchup: (i % 3 == 0).then(|| crate::model::Catchup { kind: "default".into(), days: 2, ..Default::default() }),
            ..Default::default()
        })
        .collect()
}

pub fn sample_epg(channels: &[Channel], now: i64) -> Epg {
    let mut epg = Epg::default();
    let base = half_hour_floor(now) - 3600;
    for (i, channel) in channels.iter().enumerate() {
        let mut start = base - (i as i64 % 3) * 600;
        let mut programs = Vec::new();
        let mut n = i;
        while start < now + 8 * 3600 {
            let length = [1800, 2700, 3600, 5400][n % 4];
            programs.push(Program {
                start,
                stop: start + length,
                title: SAMPLE_TITLES[n % SAMPLE_TITLES.len()].to_string(),
                description: "Sample listing. Add your own playlist and TV guide in Settings to see real programs.".to_string(),
            });
            start += length;
            n += 3;
        }
        epg.programs.insert(channel.tvg_id.clone(), programs.into());
    }
    epg
}

/// A placeholder show, used only to picture the episode list in a screenshot run.
fn sample_show_detail(long: bool) -> VodDetail {
    let mut list: Vec<(u32, u32, String)> =
        [(1, 1, "Opening Night"), (1, 2, "The Long Road"), (1, 3, "Old Friends"), (2, 1, "New Season")]
            .iter()
            .map(|(season, episode, title)| (*season, *episode, title.to_string()))
            .collect();
    if long {
        list.extend((4..=30).map(|episode| (1, episode, format!("Episode {episode}"))));
        list.sort_by_key(|v| (v.0, v.1));
    }
    let videos = list
        .into_iter()
        .map(|(season, episode, title)| stremio::Video {
            id: format!("sample:{season}:{episode}"),
            title,
            season,
            episode,
            ..Default::default()
        })
        .collect();
    VodDetail {
        item: VodItem {
            id: "sample".into(),
            title: "Sample Show".into(),
            kind: VodKind::Show,
            description: "Sample listing.".into(),
            addon_base: "sample".into(),
            ..Default::default()
        },
        meta: Some(Meta { videos, ..Default::default() }),
        season: 1,
        ..Default::default()
    }
}

/// A placeholder guide listing for a sample game, used only until a real playlist is added.
pub fn sample_game_listing(game: &Game) -> Epg {
    let mut epg = Epg::default();
    epg.programs.insert(
        "sample.2".to_string(),
        vec![Program {
            start: game.start,
            stop: game.start + 3 * 3600,
            title: game.league.clone(),
            description: format!("{} at {}", game.away, game.home),
        }].into(),
    );
    epg
}

pub fn sample_games() -> Vec<Game> {
    let now = util::now_ts();
    let game = |id: &str, league: &str, home: &str, away: &str, hs: &str, aw: &str, state, status: &str, start: i64, tv: &str| Game {
        id: id.to_string(),
        league: league.to_string(),
        home: home.to_string(),
        away: away.to_string(),
        home_score: hs.to_string(),
        away_score: aw.to_string(),
        state,
        status: status.to_string(),
        start,
        broadcasts: vec![tv.to_string()],
        home_names: Vec::new(),
        away_names: Vec::new(),
        home_place: String::new(),
        away_place: String::new(),
        logos: Default::default(),
    };
    vec![
        game("s1", "Sample League", "North City", "South Bay", "78", "74", GameState::Live, "Q4 2:10", now - 7000, "Sample Sports"),
        game("s2", "Sample League", "East Harbor", "West Ridge", "1", "1", GameState::Live, "63'", now - 4000, "Sample Sports 2"),
        game("s3", "Sample Cup", "Lake Town", "Hill County", "", "", GameState::Upcoming, "Starts soon", now + 3600, "Sample Sports"),
        game("s4", "Sample Cup", "River Union", "Forest Athletic", "", "", GameState::Upcoming, "Tonight", now + 14000, "Sample Sports 2"),
        game("s5", "Sample League", "Bay United", "Valley FC", "2", "0", GameState::Final, "Final", now - 20000, "Sample World"),
    ]
}

/// Sample movies and shows so the VOD screens have something to show before a
/// playlist or add-on is added. Posters are empty so the placeholder tile is used.
pub fn sample_vod() -> Vec<VodItem> {
    let item = |id: &str, title: &str, group: &str, kind: VodKind, year: &str, rating: &str, description: &str| VodItem {
        id: id.to_string(),
        title: title.to_string(),
        group: group.to_string(),
        kind,
        poster: String::new(),
        description: description.to_string(),
        year: year.to_string(),
        rating: rating.to_string(),
        url: format!("sample://vod/{id}"),
        playlist_id: String::new(),
        addon_base: String::new(),
        ..Default::default()
    };
    let desc = "Sample title. Add a playlist or a Stremio add-on in Settings to see real ones.";
    vec![
        item("m1", "The Long Road", "Drama", VodKind::Movie, "2023", "7.8", desc),
        item("m2", "Night Harbour", "Drama", VodKind::Movie, "2022", "7.1", desc),
        item("m3", "Paper Moon", "Comedy", VodKind::Movie, "2021", "6.9", desc),
        item("m4", "The Last Signal", "Sci-Fi", VodKind::Movie, "2024", "8.2", desc),
        item("m5", "Copper Sky", "Western", VodKind::Movie, "2020", "6.5", desc),
        item("m6", "Blue Hour", "Drama", VodKind::Movie, "2023", "7.4", desc),
        item("s1", "Harbour Lights", "Drama", VodKind::Show, "2022", "8.0", desc),
        item("s2", "The Cartographer", "Mystery", VodKind::Show, "2023", "7.6", desc),
        item("s3", "Static", "Sci-Fi", VodKind::Show, "2024", "7.9", desc),
        item("s4", "Golden Fields", "Documentary", VodKind::Show, "2021", "8.4", desc),
    ]
}

impl eframe::App for App {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if tv::INSIDE {
            [0.0; 4] // Wherever nothing is drawn, the video shows through.
        } else {
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if tv::INSIDE {
            // Every TV is laid out as the same 1280 by 720 screen, whatever its pixels and density.
            let native = ctx.native_pixels_per_point().unwrap_or(1.0);
            let pixels = ctx.input(|i| i.screen_rect().width()) * ctx.pixels_per_point();
            let wanted = pixels / 1280.0 / native * self.store.settings.font_scale.clamp(0.7, 1.6);
            if pixels > 100.0 && (ctx.zoom_factor() - wanted).abs() > 0.001 {
                ctx.set_zoom_factor(wanted);
            }
        }
        let look = format!("{}{}{}{}", self.store.settings.theme, self.opt("accent"), self.opt("selection"), format!("{}{}", self.store.settings.font_scale, self.opt("guide_animated")));
        if self.theme_applied != look {
            let t = self.theme();
            theme::apply(ctx, &t, self.store.settings.font_scale);
            self.theme_applied = look;
            let animated = self.flag("guide_animated");
            ctx.style_mut(|style| {
                style.scroll_animation = if animated { egui::style::ScrollAnimation::default() } else { egui::style::ScrollAnimation::none() };
            });
        }
        self.handle_jobs(ctx);
        self.message_keys(ctx);
        self.reminder_keys(ctx);
        self.hold_back_keys(ctx);
        self.tick();
        self.run_actions();
        if self.view_dirty {
            self.rebuild_view();
        }
        self.draw(ctx);
        self.run_actions();
        self.screenshot_step(ctx);
        ctx.request_repaint_after(std::time::Duration::from_secs(1));
    }

    /// A screenshot run ignores the mouse and keyboard, so a stray click can't change the picture.
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        tv::poll_input(raw_input);
        if raw_input.events.iter().any(|e| matches!(e, egui::Event::Key { .. })) {
            self.last_key_time = raw_input.time.unwrap_or(self.last_key_time);
            self.last_input_ts = util::now_ts();
        }
        if let Some(back) = self.press_tab.take() {
            raw_input.events.push(egui::Event::Key {
                key: egui::Key::Tab,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: if back { egui::Modifiers::SHIFT } else { egui::Modifiers::NONE },
            });
        }
        if self.screenshot.is_some() {
            raw_input.events.retain(|e| matches!(e, egui::Event::Screenshot { .. }));
            // Scripted keys go in one at a time, once the first frames have settled.
            if self.frame >= 20 && self.frame % 6 == 0 && !self.scripted_keys.is_empty() {
                let key = self.scripted_keys.remove(0);
                for pressed in [true, false] {
                    raw_input.events.push(egui::Event::Key {
                        key,
                        physical_key: None,
                        pressed,
                        repeat: false,
                        modifiers: egui::Modifiers::NONE,
                    });
                }
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // What was playing is left paused on scrob, not "playing", which scrob would count as watched later.
        self.scrob_stopped();
        if !self.offline {
            self.store.save();
        }
    }
}

/// The built-in player, on a TV.
impl App {
    fn open_inside(&mut self, address: &str, title: &str) {
        let ua = self.user_agent();
        let buffer = player::buffer_seconds(&self.store.settings.buffer_size);
        let live = std::mem::take(&mut self.next_live);
        let in_tile = std::mem::take(&mut self.next_in_tile);
        let external = self.opt("external");
        if external == "Yes" || (external == "For VOD only" && !live) {
            if !tv::open_external(address, title) {
                self.toast("No video player app was found on this TV");
            }
            return;
        }
        if self.player_slots > 1 {
            tv::stop_all();
        }
        self.send_video_options(live);
        tv::play(0, address, &ua, buffer, live, true);
        self.video_open = true;
        self.player_live = live;
        self.player_slots = 1;
        self.audio_slot = 0;
        self.now_playing = title.to_string();
        if !live {
            self.playing.clear();
        }
        if !in_tile {
            if self.screen != Screen::Player {
                self.player_return = self.screen;
            }
            self.screen = Screen::Player;
            self.enter_full_screen();
        }
    }

    /// Starts the move to full screen, and shows the info panel for its timeout.
    pub fn enter_full_screen(&mut self) {
        let now = self.ctx.input(|i| i.time);
        self.osd_until = now + self.panels_timeout();
        self.video_anim_start = if self.flag("preview_animated") && self.tile_rect.is_some() { now } else { 0.0 };
    }

    pub fn panels_timeout(&self) -> f64 {
        self.opt("panels_timeout").parse().unwrap_or(5.0)
    }

    /// The Playback settings, sent to the player before it starts.
    fn send_video_options(&self, live: bool) {
        let afr_on = self.flag(if live { "afr_tv" } else { "afr_vod" });
        let text = format!(
            "audio={};video={};surround={};passthrough={};afr={};rate={};only5060={};res={};delay={}",
            self.opt("audio_decoder"),
            self.opt("video_decoder"),
            self.opt("surround"),
            self.opt("passthrough"),
            u8::from(afr_on),
            self.opt("afr_rate"),
            self.opt("afr_5060"),
            self.opt("afr_res"),
            self.opt("afr_delay"),
        );
        tv::video_options(&text);
    }

    pub fn open_file_inside(&mut self, file: &str, title: &str) {
        self.next_live = false;
        self.next_in_tile = false;
        self.open_inside(file, title);
    }

    fn start_multiview_inside(&mut self) {
        let keys = std::mem::take(&mut self.multiview);
        let ua = self.user_agent();
        let buffer = player::buffer_seconds(&self.store.settings.buffer_size);
        tv::stop_all();
        let mut slot = 0;
        for key in keys {
            let Some(channel) = self.store.find_channel(&key).cloned() else { continue };
            if self.is_blocked(&channel) && self.pin_needed() {
                self.toast(format!("{} is blocked, so it was left out", channel.name));
                continue;
            }
            if !util::is_safe_stream_url(&channel.url) {
                self.toast(format!("{} can't be part of a multiview", channel.name));
                continue;
            }
            tv::play(slot, &channel.url, &ua, buffer, true, slot == 0);
            slot += 1;
        }
        if slot > 0 {
            self.video_open = true;
            self.player_live = true;
            self.player_slots = slot;
            self.audio_slot = 0;
            self.playing.clear();
            self.now_playing = "Multiview".to_string();
            if self.screen != Screen::Player {
                self.player_return = self.screen;
            }
            self.screen = Screen::Player;
        }
    }

    pub fn stop_video(&mut self) {
        tv::stop_all();
        self.video_open = false;
        self.player_slots = 1;
        self.audio_slot = 0;
        self.playing.clear();
        self.now_playing.clear();
    }

    /// Back from the full-screen player: a channel carries on in the guide's or the Sports hub's picture;
    /// anything else stops.
    pub fn leave_player(&mut self) {
        self.od_save_on_leave();
        let to = if self.player_return == Screen::Player { Screen::Guide } else { self.player_return };
        let keeps = match to {
            Screen::Guide | Screen::Sports => self.flag("preview_on"),
            Screen::Search => self.flag("search_stay"),
            _ => false,
        };
        if !(self.player_live && self.player_slots == 1 && keeps) {
            self.stop_video();
        }
        if to == Screen::Sports {
            self.sports_follow_playing();
        }
        self.screen = to;
        self.channel_list_open = false;
        self.player_menu_open = false;
        self.player_choice = None;
        self.subs_panel = None;
    }

    /// The channel playing right now, when one is.
    pub fn player_channel(&self) -> Option<Channel> {
        self.store.find_channel(&self.playing).cloned()
    }

    /// Up and down on a channel move through the guide's current list, or, from the Sports hub, through
    /// the channels showing that game.
    pub fn step_channel(&mut self, by: i32) {
        let keys: Vec<String> = if self.player_return == Screen::Sports {
            self.sports_matches.iter().map(|m| m.channel_key.clone()).collect()
        } else {
            self.view_channels.iter().map(|c| c.key.clone()).collect()
        };
        let Some(at) = keys.iter().position(|k| *k == self.playing) else { return };
        let next = (at as i32 + by).rem_euclid(keys.len() as i32) as usize;
        self.actions.push(Action::Play(keys[next].clone()));
    }

    /// The screens with a picture that keeps playing a channel: the guide and the Sports hub.
    pub fn on_preview_screen(&self) -> bool {
        matches!(self.screen, Screen::Guide | Screen::Sports) || self.search_keeps_picture()
    }

    /// Search with "Stay on search screen when switching channels" on, which plays channels in a picture there.
    pub fn search_keeps_picture(&self) -> bool {
        self.screen == Screen::Search && self.flag("search_stay")
    }

    /// Whether Left should act as Back right now.
    pub fn left_is_back(&self, ctx: &egui::Context) -> bool {
        let left = ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft));
        if tv::INSIDE {
            self.left_edge || (left && ctx.memory(|m| m.focused().is_none()))
        } else {
            left
        }
    }
}

impl App {
    fn screenshot_step(&mut self, ctx: &egui::Context) {
        let Some(path) = self.screenshot.clone() else { return };
        self.frame += 1;
        ctx.request_repaint();
        if self.frame >= 120 && !self.screenshot_sent {
            self.screenshot_sent = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot);
        }
        let shot = ctx.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        if let Some(image) = shot {
            let target = std::path::PathBuf::from(&path);
            if let Some(parent) = target.parent() {
                let _ = std::fs::create_dir_all(parent);
            }
            let saved = image::save_buffer(
                &target,
                image.as_raw(),
                image.width() as u32,
                image.height() as u32,
                image::ExtendedColorType::Rgba8,
            );
            if saved.is_err() {
                std::process::exit(1);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
}

/// Whether most channels' listings end within two hours. Some guides only hold a few hours ahead (the
/// guide Dispatcharr makes can), so loading them once a day left the guide empty by the next morning.
pub fn epg_runs_out_soon(epg: &crate::epg::Epg, now: i64) -> bool {
    let mut ends: Vec<i64> = epg
        .programs
        .iter()
        .filter(|(id, _)| !id.starts_with("sample."))
        .filter_map(|(_, list)| list.last().map(|p| p.stop))
        .collect();
    if ends.is_empty() {
        return false;
    }
    let middle = ends.len() / 2;
    let (_, median, _) = ends.select_nth_unstable(middle);
    *median < now + 2 * 3600
}

#[cfg(test)]
mod guide_refresh_tests {
    use super::*;
    use crate::model::Program;

    fn listing(stop: i64) -> Vec<Program> {
        vec![Program { start: stop - 3600, stop, title: "x".into(), description: String::new() }]
    }

    #[test]
    fn a_guide_that_is_running_out_is_reloaded() {
        let now = 1_000_000;
        let mut epg = crate::epg::Epg::default();
        epg.programs.insert("a".into(), listing(now + 3600).into());
        epg.programs.insert("b".into(), listing(now + 1800).into());
        epg.programs.insert("c".into(), listing(now + 86_400).into());
        assert!(epg_runs_out_soon(&epg, now));
        epg.programs.insert("b".into(), listing(now + 86_400).into());
        assert!(!epg_runs_out_soon(&epg, now));
        assert!(!epg_runs_out_soon(&crate::epg::Epg::default(), now));
    }
}
