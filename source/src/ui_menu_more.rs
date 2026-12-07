//! More Settings pages: VOD, Sports and Remote administration,
//! built from the same rows as the rest. Also the panel with the QR code for typing on a phone.

use crate::app::*;
use crate::model::*;
use crate::phone::{self, PhoneField};
use crate::sports;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_menu::*;
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

const ESPN: &str = "ESPN public scoreboard (no key, includes TV listings)";
const SPORTSDB: &str = "TheSportsDB (free test key, or your own)";
const PROVIDER: &str = "My provider's library, from my playlists";
const ADDONS: &str = "Stremio add-ons and debrid services";

/// A field for the page on the phone: the row's key, what to call it, and whether it's hidden.
fn wanted(key: &str, label: &str, password: bool) -> (String, String, bool) {
    (key.to_string(), label.to_string(), password)
}

/// A session of typing on the phone, while its QR code is showing.
pub struct PhoneSession {
    pub id: u64,
    pub title: String,
    pub url: String,
    pub qr: (usize, Vec<bool>),
    pub fields: Vec<PhoneField>,
    pub cancel: Arc<AtomicBool>,
    pub cursor: usize,
}

impl App {
    pub fn more_rows(&self, page: &MenuPage) -> Option<(String, Vec<Row>)> {
        Some(match page {
            MenuPage::Movies => self.movies_page(),
            MenuPage::WatchSync => self.watch_sync_page(),
            MenuPage::Addon(url) => self.addon_page(url),
            MenuPage::Sports => self.sports_page(),
            MenuPage::Remote => self.remote_page(),
            MenuPage::RemoteJoin => self.join_page(),
            MenuPage::RemoteLog => {
                let log = self.store.managed.as_ref().map(|m| m.log.clone()).unwrap_or_default();
                let mut rows: Vec<Row> = log.iter().take(40).map(|l| note_row(l)).collect();
                if rows.is_empty() {
                    rows.push(note_row("Nothing yet"));
                }
                ("What your administrator has changed".into(), rows)
            }
            _ => return None,
        })
    }

    fn movies_page(&self) -> (String, Vec<Row>) {
        // VOD shows the provider's titles and the add-ons' together, so there's no choice between them any more.
        let addons_on = true;
        let mut rows = vec![header_row("Stremio add-ons")];
        for addon in &self.store.addons {
            let (name, info) = match &addon.manifest {
                Some(m) => (m.name.clone(), format!("Version {}  ·  {} catalogs  ·  {}", m.version, m.catalogs.len(), m.types.join(", "))),
                None => (site_of(&addon.manifest_url), "Not loaded yet".to_string()),
            };
            let info = if addon.enabled { info } else { format!("Off  ·  {info}") };
            let info = if addon.managed { format!("Managed  ·  {info}") } else { info };
            rows.push(link(name, MenuPage::Addon(addon.manifest_url.clone())).with_value(info).only_if(addons_on));
        }
        rows.push(self.phone_row("Add add-on", vec![wanted("addon:add", "Add-on manifest address", false)]).only_if(addons_on));
        rows.push(item("Add add-on", Act::Text { key: "addon:add".into(), title: "Add-on manifest address".into(), password: false }).only_if(addons_on));
        rows.push(note_row("You choose your own add-ons, and only use sources you have the right to watch."));
        rows.push(header_row("Debrid service"));
        let options = DebridService::ALL.iter().map(|d| (d.label().to_string(), d.label().to_string())).collect();
        rows.push(self.list_row("Debrid service", "debrid_service", options, "").only_if(addons_on));
        if self.store.settings.debrid_service != DebridService::None {
            rows.push(self.phone_row("Debrid API key", vec![wanted("debrid_key", "API key", true)]).only_if(addons_on));
            rows.push(self.text_row("API key", "debrid_key", true).only_if(addons_on));
            let mut test = run("Test key", Cmd::TestDebrid).only_if(addons_on);
            if !self.debrid_status.is_empty() {
                test = test.with_value(self.debrid_status.clone());
            }
            rows.push(test);
        }
        rows.push(note_row("Optional. Use your own account to play add-on sources that can't play directly. The key stays on this device."));
        ("VOD".into(), rows)
    }

    fn addon_page(&self, url: &str) -> (String, Vec<Row>) {
        let Some(addon) = self.store.addons.iter().find(|a| a.manifest_url == url) else { return (String::new(), Vec::new()) };
        let title = addon.manifest.as_ref().map(|m| m.name.clone()).unwrap_or_else(|| "Add-on".to_string());
        let at = self.store.addons.iter().position(|a| a.manifest_url == url).unwrap_or(0);
        let mut rows = vec![self.toggle("Enable add-on", &format!("addon_on:{url}"))];
        if let Some(m) = &addon.manifest {
            rows.push(item("Version", Act::None).with_value(m.version.clone()));
            rows.push(item("Catalogs", Act::None).with_value(m.catalogs.len().to_string()));
            rows.push(item("Types", Act::None).with_value(m.types.join(", ")));
        }
        rows.push(run("Reload", Cmd::ReloadAddon(url.to_string())));
        rows.push(run("Move up", Cmd::MoveAddonUp(url.to_string())).only_if(at > 0));
        if addon.managed {
            rows.push(note_row("Your administrator added this."));
        } else {
            rows.push(link("Remove add-on", MenuPage::Confirm { title: "Remove this add-on?".into(), note: title.clone(), yes: Cmd::RemoveAddon(url.to_string()) }));
        }
        (title, rows)
    }

    fn sports_page(&self) -> (String, Vec<Row>) {
        let espn = self.store.settings.sports_provider == "espn";
        let mut rows = vec![self.list_row("Sports data", "sports_provider", vec![(ESPN.into(), "espn".into()), (SPORTSDB.into(), "thesportsdb".into())], "")];
        if espn {
            rows.push(note_row("This feed is public but not officially supported, so it could change without notice."));
        } else {
            rows.push(self.phone_row("Sports API key", vec![wanted("sports_key", "API key", true)]));
            rows.push(self.text_row("API key", "sports_key", true));
        }
        rows.push(header_row(if espn { "Leagues" } else { "Sports" }));
        if espn {
            for (id, name) in sports::ESPN_LEAGUES.iter() {
                rows.push(self.toggle(name, &format!("league:{id}")));
            }
        } else {
            for name in sports::SPORTSDB_SPORTS.iter() {
                rows.push(self.toggle(name, &format!("league:{name}")));
            }
        }
        ("Sports".into(), rows)
    }

    fn remote_page(&self) -> (String, Vec<Row>) {
        let mut rows = vec![header_row("This device")];
        match &self.store.managed {
            Some(state) => {
                let seen = if state.last_checkin > 0 { day_clock_text(state.last_checkin) } else { "not yet".to_string() };
                rows.push(item(crate::ui_guide::MANAGED_TEXT, Act::None));
                rows.push(self.text_row("Server address", "managed:url", false));
                if !self.move_url.is_empty() {
                    let note = if self.move_status.is_empty() { "Checks first that the server there knows this device" } else { self.move_status.as_str() };
                    rows.push(run("Use this address", Cmd::MoveServer).with_value(note.to_string()));
                } else if !self.move_status.is_empty() {
                    rows.push(note_row(&self.move_status));
                }
                rows.push(run("Sync now", Cmd::CheckNow).with_value(format!("Last synced: {seen}")));
                rows.push(link("What your administrator has changed", MenuPage::RemoteLog));
                rows.push(link("Leave", MenuPage::Confirm { title: "Leave?".into(), note: "This device stops syncing and keeps its settings, playlists and add-ons as they are.".into(), yes: Cmd::Leave }));
            }
            None => {
                rows.push(note_row("This device isn't managed. Nothing is shared unless you join a management server here."));
                rows.push(link("Join a management server", MenuPage::RemoteJoin));
            }
        }
        ("Remote administration".into(), rows)
    }

    fn watch_sync_page(&self) -> (String, Vec<Row>) {
        let by_code = self.store.scrob.is_some();
        let signed_in = by_code || !self.opt("scrob_key").trim().is_empty();
        let has_url = !self.opt("scrob_url").trim().is_empty();
        // The setting rows are always listed, so the management server's page always has them.
        let mut rows = vec![
            header_row("Server"),
            self.phone_row("Watch sync", vec![wanted("scrob_url", "scrob server address", false), wanted("scrob_key", "API key (optional)", true)]),
            self.text_row("Server address", "scrob_url", false),
        ];
        if signed_in {
            let how = if by_code { "Signed in with a code" } else { "Signed in with an API key" };
            let test = run("Test connection", Cmd::ScrobTest).with_value(if self.scrob_status.is_empty() { how.to_string() } else { self.scrob_status.clone() });
            rows.push(test);
            if !self.store.scrob_outbox.is_empty() {
                rows.push(item("Waiting to send", Act::None).with_value(self.store.scrob_outbox.len().to_string()));
            }
            rows.push(link("Sign out", MenuPage::Confirm { title: "Sign out?".into(), note: "This TV stops syncing with the scrob server. What's on it stays as it is.".into(), yes: Cmd::ScrobSignOut }));
        } else {
            let mut sign_in = run("Sign in with a code", Cmd::ScrobSignIn).only_if(has_url);
            if !self.scrob_status.is_empty() {
                sign_in = sign_in.with_value(self.scrob_status.clone());
            }
            rows.push(sign_in);
        }
        rows.push(self.text_row(if by_code { "API key (not needed when signed in with a code)" } else { "Or use an API key" }, "scrob_key", true));
        rows.push(self.toggle("Show recommendations", "scrob_recs"));
        rows.push(note_row("scrob is a tracker you run on your own server (github.com/ellite/scrob). Once signed in, this TV sends it what you watch in VOD, and keeps your place, watched marks and My list the same on every TV signed in to the same account."));
        rows.push(note_row("Live TV, favourites, recordings and your PIN are never sent. The sign-in stays on this TV and isn't put in backups."));
        ("Watch sync".into(), rows)
    }

    fn join_page(&self) -> (String, Vec<Row>) {
        let ready = self.join_agreed && !self.join_url.trim().is_empty() && !self.join_code.trim().is_empty();
        let mut join = run("Join", Cmd::Join).only_if(ready);
        if !self.join_status.is_empty() {
            join = join.with_value(self.join_status.clone());
        }
        ("Join a management server".into(), vec![
            self.phone_row("Join a management server", vec![wanted("join:url", "Administrator address", false), wanted("join:code", "Join code", false), wanted("join:name", "Name for this device", false)]),
            self.text_row("Administrator address", "join:url", false),
            self.text_row("Join code", "join:code", false),
            self.text_row("Name for this device", "join:name", false),
            header_row("If you join, the server"),
            note_row("Keeps a copy of your settings, playlists (with their passwords), guide sources, add-ons and your debrid and sports keys, and can change any of them. Changes made here or on its web page reach the other side within seconds."),
            note_row("It can also ask this device to reload playlists, refresh the guide, show a message, or clear the parental PIN."),
            header_row("It can't"),
            note_row("See what you watch, your favourites or history, or read your PIN. It can't see your screen or files, or run anything on this device."),
            note_row("You can leave at any time. This device then keeps everything as it is."),
            self.toggle("I agree to let this administrator manage this app", "join:agreed"),
            join,
        ])
    }

    /// The row that opens a page on the phone for the boxes below it.
    pub fn phone_row(&self, title: &str, fields: Vec<(String, String, bool)>) -> Row {
        run("Enter on your phone", Cmd::PhoneForm(title.to_string(), fields))
    }

    // --- Values ---

    pub fn more_get(&self, key: &str) -> Option<String> {
        let s = &self.store.settings;
        Some(match key {
            "vod_source" => if s.vod_source == VodSource::Addons { ADDONS } else { PROVIDER }.to_string(),
            "debrid_service" => s.debrid_service.label().to_string(),
            "debrid_key" => s.debrid_key.clone(),
            "sports_provider" => s.sports_provider.clone(),
            "sports_key" => s.sports_key.clone(),
            "sports:filter" => self.sports_filter.clone(),
            "join:url" => self.join_url.clone(),
            "managed:url" => if self.move_url.is_empty() { self.store.managed.as_ref().map(|m| m.server_url.clone()).unwrap_or_default() } else { self.move_url.clone() },
            "join:code" => self.join_code.clone(),
            "join:name" => self.join_name.clone(),
            "join:agreed" => if self.join_agreed { "1" } else { "0" }.to_string(),
            "addon:add" | "restore" => String::new(),
            _ => {
                if let Some(id) = key.strip_prefix("league:") {
                    if s.sports_leagues.contains(id) { "1" } else { "0" }.to_string()
                } else if let Some(url) = key.strip_prefix("addon_on:") {
                    if self.store.addons.iter().any(|a| a.manifest_url == url && a.enabled) { "1" } else { "0" }.to_string()
                } else {
                    return None;
                }
            }
        })
    }

    /// True when this was one of these pages' values.
    pub fn more_set(&mut self, key: &str, value: &str) -> bool {
        let trimmed = value.trim();
        let on = value == "1";
        match key {
            "vod_source" => {
                self.store.settings.vod_source = if value == ADDONS { VodSource::Addons } else { VodSource::Provider };
                self.vod_view_key.clear();
                self.mark_dirty();
            }
            "debrid_service" => {
                if let Some(service) = DebridService::ALL.iter().find(|d| d.label() == value) {
                    self.store.settings.debrid_service = *service;
                }
                self.debrid_status.clear();
                self.mark_dirty();
            }
            "debrid_key" => {
                self.store.settings.debrid_key = trimmed.to_string();
                self.debrid_status.clear();
                self.store_dirty = true;
            }
            "sports_provider" => {
                if value != self.store.settings.sports_provider {
                    // Each provider has its own list of leagues or sports.
                    self.store.settings.sports_leagues = if value == "espn" {
                        ["football/nfl", "basketball/nba", "soccer/eng.1"].iter().map(|s| s.to_string()).collect()
                    } else {
                        ["Soccer", "Basketball"].iter().map(|s| s.to_string()).collect()
                    };
                    self.store.settings.sports_provider = value.to_string();
                    self.games.clear();
                    self.sports_fetched = 0;
                    self.store_dirty = true;
                }
            }
            "sports_key" => {
                self.store.settings.sports_key = trimmed.to_string();
                self.sports_fetched = 0;
                self.store_dirty = true;
            }
            "sports:filter" => self.sports_filter = trimmed.to_string(),
            "join:url" => self.join_url = trimmed.to_string(),
            "managed:url" => {
                let current = self.store.managed.as_ref().map(|m| m.server_url.clone()).unwrap_or_default();
                self.move_url = if trimmed.trim_end_matches('/') == current { String::new() } else { trimmed.to_string() };
                self.move_status.clear();
            }
            "join:code" => self.join_code = trimmed.to_string(),
            "join:name" => self.join_name = trimmed.to_string(),
            "join:agreed" => self.join_agreed = on,
            "addon:add" => {
                self.addon_input = trimmed.to_string();
                self.add_addon();
            }
            _ => {
                if let Some(id) = key.strip_prefix("league:") {
                    if on {
                        self.store.settings.sports_leagues.insert(id.to_string());
                    } else {
                        self.store.settings.sports_leagues.remove(id);
                    }
                    self.sports_fetched = 0;
                    self.store_dirty = true;
                } else if let Some(url) = key.strip_prefix("addon_on:") {
                    let url = url.to_string();
                    if let Some(addon) = self.store.addons.iter_mut().find(|a| a.manifest_url == url) {
                        addon.enabled = on;
                    }
                    self.vod_view_key.clear();
                    self.mark_dirty();
                } else {
                    return false;
                }
            }
        }
        true
    }

    // --- Commands ---

    pub fn more_command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::ReloadAddon(url) => {
                self.fetch_manifest(url);
                self.toast("Reloading the add-on…");
            }
            Cmd::MoveAddonUp(url) => {
                if let Some(i) = self.store.addons.iter().position(|a| a.manifest_url == url).filter(|i| *i > 0) {
                    self.store.addons.swap(i, i - 1);
                    self.vod_view_key.clear();
                    self.mark_dirty();
                }
            }
            Cmd::RemoveAddon(url) => {
                self.store.addons.retain(|a| a.manifest_url != url);
                self.vod_view_key.clear();
                self.mark_dirty();
                self.menu_back();
                self.menu_back();
            }
            Cmd::TestDebrid => self.test_debrid(),
            Cmd::CheckNow => {
                self.sync_now();
                self.toast("Syncing…");
            }
            Cmd::Leave => {
                self.leave_management();
                self.menu_back();
            }
            Cmd::Join => self.start_join(),
            Cmd::MoveServer => self.start_server_move(self.move_url.clone(), false),
            Cmd::CheckUpdate => self.check_for_update(),
            Cmd::InstallUpdate => self.install_offered_update(),
            Cmd::ScrobSignIn => self.scrob_sign_in(),
            Cmd::ScrobTest => self.scrob_test(),
            Cmd::ScrobSignOut => {
                if let Some(s) = self.scrob_signin.take() {
                    s.cancel.store(true, Ordering::Relaxed);
                }
                self.store.scrob = None;
                self.store.scrob_outbox.clear();
                self.set_opt("scrob_key", "");
                self.scrob_status.clear();
                self.mark_dirty();
                self.toast("Signed out of the scrob server");
            }
            Cmd::PhoneForm(title, fields) => {
                let fields = fields
                    .into_iter()
                    .map(|(key, label, password)| {
                        let value = self.key_get(&key);
                        PhoneField { key, label, password, value }
                    })
                    .collect();
                if !self.phone_open(title, fields) {
                    self.toast("This device isn't on a home network, so a phone can't reach it");
                }
            }
            _ => {}
        }
    }

    // --- The phone ---

    /// Shows the QR code and starts the page it leads to. False if there's no home network to use.
    pub fn phone_open(&mut self, title: String, fields: Vec<PhoneField>) -> bool {
        self.phone_close();
        let Some(ip) = phone::local_ip() else { return false };
        let Ok(page) = phone::open(ip) else { return false };
        let Some(qr) = phone::qr_modules(&page.url) else { return false };
        let id = self.next_token();
        let cancel = Arc::new(AtomicBool::new(false));
        let url = page.url.clone();
        let (serve_title, serve_fields, serve_cancel) = (title.clone(), fields.clone(), cancel.clone());
        self.spawn(move || JobResult::PhoneEntry { session: id, values: phone::serve(page, &serve_title, &serve_fields, &serve_cancel) });
        self.phone = Some(PhoneSession { id, title, url, qr, fields, cancel, cursor: 0 });
        true
    }

    pub fn phone_close(&mut self) {
        if let Some(session) = self.phone.take() {
            session.cancel.store(true, Ordering::SeqCst);
        }
    }

    /// What the phone sent. An empty password box means to keep the current one.
    pub fn phone_received(&mut self, session: u64, values: Option<Vec<(String, String)>>) {
        if self.phone.as_ref().map(|p| p.id) != Some(session) {
            return;
        }
        let fields = self.phone.as_ref().map(|p| p.fields.clone()).unwrap_or_default();
        let Some(values) = values else {
            self.phone = None;
            self.toast("The page for your phone timed out");
            return;
        };
        self.phone = None;
        for (key, value) in values {
            // A box left empty that was shown empty changes nothing, so a hidden value is kept.
            let keep = value.is_empty() && fields.iter().find(|f| f.key == key).is_some_and(|f| phone::safe_to_show(f).is_empty());
            if !keep {
                self.key_set(&key, &value);
            }
        }
        self.toast("Received from your phone");
    }

    /// Goes from the QR code to typing on this device: straight to the box if there's only one,
    /// or back to the page's boxes if there are several.
    fn phone_type_instead(&mut self) {
        let only = self.phone.as_ref().filter(|p| p.fields.len() == 1).map(|p| p.fields[0].clone());
        self.phone_close();
        if let Some(field) = only {
            self.menu_run(Act::Text { key: field.key, title: field.label, password: field.password });
        }
    }

    pub fn phone_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(session) = self.phone.as_ref() else { return };
        let buttons = ["Type on this device", "Cancel"];
        let count = buttons.len();
        let mut cursor = session.cursor.min(count - 1);
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let opened_now = !self.phone_was_open;
        self.phone_was_open = true;
        if !opened_now {
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
                self.phone_close();
                return;
            }
            if pressed(egui::Key::ArrowUp) {
                cursor = cursor.saturating_sub(1);
            }
            if pressed(egui::Key::ArrowDown) {
                cursor = (cursor + 1).min(count - 1);
            }
            if pressed(egui::Key::Enter) {
                if buttons[cursor] == "Cancel" {
                    self.phone_close();
                } else {
                    self.phone_type_instead();
                }
                return;
            }
        }
        let Some(session) = self.phone.as_mut() else { return };
        session.cursor = cursor;
        let screen = ctx.screen_rect();
        let panel = Rect::from_center_size(screen.center(), Vec2::new(760.0, 400.0));
        let mut clicked = None;
        egui::Area::new(egui::Id::new("phone_panel")).order(egui::Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let painter = ui.painter().clone();
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            painter.rect_filled(panel, Rounding::same(10.0), t.bg);

            // The code keeps a white border, or phones can't read it.
            let (width, modules) = &session.qr;
            let quiet = 4;
            let room = 340.0_f32;
            let cell = (room / (*width + quiet * 2) as f32).floor().max(1.0);
            let side = cell * (*width + quiet * 2) as f32;
            let code = Rect::from_min_size(panel.left_center() + Vec2::new(30.0, -side / 2.0), Vec2::splat(side));
            painter.rect_filled(code, 0.0, Color32::WHITE);
            for (i, dark) in modules.iter().enumerate() {
                if *dark {
                    let (x, y) = ((i % width + quiet) as f32 * cell, (i / width + quiet) as f32 * cell);
                    painter.rect_filled(Rect::from_min_size(code.min + Vec2::new(x, y), Vec2::splat(cell)), 0.0, Color32::BLACK);
                }
            }

            let x = code.right() + 30.0;
            let room = panel.right() - x - 26.0;
            let mut y = panel.top() + 28.0;
            let title = painter.layout(session.title.clone(), theme::bold(24.0), Color32::WHITE, room);
            let height = title.size().y;
            painter.galley(Pos2::new(x, y), title, Color32::WHITE);
            y += height + 12.0;
            let guide = painter.layout("Scan this with your phone's camera, on the same network as this device. Then type on your phone and send it here.".to_string(), FontId::proportional(18.9), Color32::WHITE, room);
            let height = guide.size().y;
            painter.galley(Pos2::new(x, y), guide, Color32::WHITE);
            y += height + 10.0;
            let address = painter.layout(session.url.clone(), FontId::proportional(14.4), theme::TEXT_DIM, room);
            let height = address.size().y;
            painter.galley(Pos2::new(x, y), address, theme::TEXT_DIM);
            let _ = y + height;

            let first = panel.bottom() - 24.0 - buttons.len() as f32 * 60.0;
            for (i, label) in buttons.iter().enumerate() {
                let area = Rect::from_min_size(Pos2::new(x - 8.0, first + i as f32 * 60.0), Vec2::new(room + 8.0, 56.0));
                let on = i == cursor;
                if ui.interact(area, ui.id().with(("phone_button", i)), tv::sense_click()).clicked() {
                    clicked = Some(i);
                }
                if on {
                    painter.rect_filled(area, Rounding::same(8.0), t.selection);
                }
                painter.text(area.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, *label, FontId::proportional(18.9), if on { t.selection_text } else { Color32::WHITE });
            }
        });
        if let Some(i) = clicked {
            if i + 1 == count {
                self.phone_close();
            } else {
                self.phone_type_instead();
            }
        }
    }
}

/// Just the site of an address, because the rest of it can hold a password or a private key.
fn site_of(url: &str) -> String {
    util::url_host(url).filter(|host| !host.is_empty()).unwrap_or_else(|| "Saved address".to_string())
}

