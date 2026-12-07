//! Draws the Settings pages from `ui_menu`, and carries out what their rows do.

use crate::app::*;
use crate::emoji;
use crate::model::*;
use crate::options::playlist_opt;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_guide::truncate;
use crate::ui_menu::*;
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2};

pub const WIDTH: f32 = 480.0;
pub const HEADER: f32 = 96.0;
pub const ROW_INSET: f32 = 10.67;
pub const TEXT_X: f32 = 32.0;
pub const LABEL_FONT: f32 = 18.9;
pub const VALUE_FONT: f32 = 14.4;
const SWITCH_ROOM: f32 = 104.0;
/// How far a busy button's name moves right to make room for its spinner.
const BUSY_SHIFT: f32 = 53.0;
/// The grey for text that can't be chosen, such as the EPG page's update status.
const INFO_GREY: Color32 = Color32::from_rgb(0xad, 0xae, 0xaf);
pub const TEXT_ID: u64 = 7_001;
pub const FILE_ID: u64 = 7_002;

impl App {
    // --- Reading and changing any row's value ---

    pub fn key_get(&self, key: &str) -> String {
        if let Some(value) = self.more_get(key) {
            return value;
        }
        if let Some(rest) = key.strip_prefix("pl:") {
            let Some((id, name)) = rest.split_once(':') else { return String::new() };
            let Some(p) = self.playlist_of(id) else { return String::new() };
            return match name {
                "name" => p.name.clone(),
                "ua" => p.user_agent.clone(),
                "enabled" => if p.enabled_tv || p.enabled_vod { "1" } else { "0" }.to_string(),
                "server" => match &p.kind {
                    PlaylistKind::M3u { url } => url.clone(),
                    PlaylistKind::Xtream { server, .. } => server.clone(),
                    PlaylistKind::Stalker { portal, .. } => portal.clone(),
                    PlaylistKind::Dispatcharr { server, .. } => server.clone(),
                },
                "username" => match &p.kind {
                    PlaylistKind::Xtream { username, .. } | PlaylistKind::Dispatcharr { username, .. } => username.clone(),
                    _ => String::new(),
                },
                "password" => match &p.kind {
                    PlaylistKind::Xtream { password, .. } | PlaylistKind::Dispatcharr { password, .. } => password.clone(),
                    _ => String::new(),
                },
                "api_key" => if let PlaylistKind::Dispatcharr { api_key, .. } = &p.kind { api_key.clone() } else { String::new() },
                "mac" => if let PlaylistKind::Stalker { mac, .. } = &p.kind { mac.clone() } else { String::new() },
                other => playlist_opt(p, other),
            };
        }
        if let Some(rest) = key.strip_prefix("assign:") {
            let Some((id, url)) = rest.split_once(':') else { return String::new() };
            let Some(p) = self.playlist_of(id) else { return String::new() };
            let assigned = split_order(&playlist_opt(p, "epg_assigned")).iter().any(|u| u == url);
            let by_default = self.opt(&format!("epgdef:{url}")) == "1";
            return if assigned || by_default { "1" } else { "0" }.to_string();
        }
        if let Some(group) = key.strip_prefix("group:") {
            return if self.store.hidden_groups.contains(group) { "0" } else { "1" }.to_string();
        }
        if let Some(url) = key.strip_prefix("epgname:") {
            if let Some(p) = self.store.playlists.iter().find(|p| p.epg_url == url) {
                return p.name.clone();
            }
            return self.store.epg_sources.iter().find(|s| s.url == url).map(|s| s.name.clone()).unwrap_or_default();
        }
        if let Some(url) = key.strip_prefix("epgurl:") {
            return url.to_string();
        }
        if let Some(name) = key.strip_prefix("form:") {
            return match name {
                "url" => self.form_url.clone(),
                "user" => self.form_user.clone(),
                "pass" => self.form_pass.clone(),
                "mac" => self.form_mac.clone(),
                "epg_name" => self.epg_form_name.clone(),
                "epg_url" => self.epg_form_url.clone(),
                other => self.form_extra.get(other).cloned().unwrap_or_default(),
            };
        }
        self.opt(key)
    }

    pub fn key_set(&mut self, key: &str, value: &str) {
        if key != "restore" && self.more_set(key, value) {
            return;
        }
        let trimmed = value.trim();
        if let Some(rest) = key.strip_prefix("pl:") {
            let Some((id, name)) = rest.split_once(':') else { return };
            let (id, name) = (id.to_string(), name.to_string());
            if let Some(p) = self.store.playlists.iter_mut().find(|p| p.id == id) {
                match name.as_str() {
                    "name" => {
                        if !trimmed.is_empty() {
                            p.name = trimmed.to_string();
                        }
                    }
                    "ua" => p.user_agent = trimmed.to_string(),
                    "enabled" => {
                        p.enabled_tv = value == "1";
                        p.enabled_vod = value == "1";
                    }
                    "server" => match &mut p.kind {
                        PlaylistKind::M3u { url } => *url = trimmed.to_string(),
                        PlaylistKind::Xtream { server, .. } => *server = trimmed.to_string(),
                        PlaylistKind::Stalker { portal, .. } => *portal = trimmed.to_string(),
                        PlaylistKind::Dispatcharr { server, .. } => *server = trimmed.to_string(),
                    },
                    "username" => {
                        if let PlaylistKind::Xtream { username, .. } | PlaylistKind::Dispatcharr { username, .. } = &mut p.kind {
                            *username = trimmed.to_string();
                        }
                    }
                    "password" => {
                        if let PlaylistKind::Xtream { password, .. } | PlaylistKind::Dispatcharr { password, .. } = &mut p.kind {
                            *password = value.to_string();
                        }
                    }
                    "api_key" => {
                        if let PlaylistKind::Dispatcharr { api_key, .. } = &mut p.kind {
                            *api_key = trimmed.to_string();
                        }
                    }
                    "mac" => {
                        if let PlaylistKind::Stalker { mac, .. } = &mut p.kind {
                            *mac = trimmed.to_string();
                        }
                    }
                    other => {
                        p.options.insert(other.to_string(), value.to_string());
                    }
                }
            }
            self.mark_dirty();
            if matches!(name.as_str(), "catchup_type" | "catchup_days" | "catchup_offset") {
                self.apply_catchup_options(&id);
            }
            return;
        }
        if let Some(rest) = key.strip_prefix("assign:") {
            let Some((id, url)) = rest.split_once(':') else { return };
            let (id, url) = (id.to_string(), url.to_string());
            if let Some(p) = self.store.playlists.iter_mut().find(|p| p.id == id) {
                let mut list = split_order(&playlist_opt(p, "epg_assigned"));
                if value == "1" {
                    if !list.contains(&url) {
                        list.push(url.clone());
                    }
                } else {
                    list.retain(|u| *u != url);
                }
                p.options.insert("epg_assigned".into(), list.join("\n"));
            }
            self.mark_dirty();
            return;
        }
        if let Some(group) = key.strip_prefix("group:") {
            if value == "1" {
                self.store.hidden_groups.remove(group);
            } else {
                self.store.hidden_groups.insert(group.to_string());
            }
            self.mark_dirty();
            return;
        }
        if let Some(url) = key.strip_prefix("epgname:") {
            let url = url.to_string();
            if let Some(source) = self.store.epg_sources.iter_mut().find(|s| s.url == url) {
                source.name = trimmed.to_string();
            } else if let Some(p) = self.store.playlists.iter_mut().find(|p| p.epg_url == url) {
                if !trimmed.is_empty() {
                    p.name = trimmed.to_string();
                }
            }
            self.mark_dirty();
            return;
        }
        if let Some(url) = key.strip_prefix("epgurl:") {
            let url = url.to_string();
            for source in self.store.epg_sources.iter_mut().filter(|s| s.url == url) {
                source.url = trimmed.to_string();
            }
            for p in self.store.playlists.iter_mut().filter(|p| p.epg_url == url) {
                p.epg_url = trimmed.to_string();
            }
            // The page being shown is named after the old address.
            if let Some((MenuPage::EpgSource(current), _)) = self.menu_stack.last_mut() {
                *current = trimmed.to_string();
            }
            self.mark_dirty();
            return;
        }
        if let Some(name) = key.strip_prefix("form:") {
            match name {
                "url" => self.form_url = trimmed.to_string(),
                "user" => self.form_user = trimmed.to_string(),
                "pass" => self.form_pass = value.to_string(),
                "mac" => self.form_mac = trimmed.to_string(),
                "epg_name" => self.epg_form_name = trimmed.to_string(),
                "epg_url" => self.epg_form_url = trimmed.to_string(),
                other => {
                    self.form_extra.insert(other.to_string(), value.to_string());
                }
            }
            return;
        }
        if key == "restore" {
            self.restore_from(trimmed);
            return;
        }
        self.set_opt(key, value);
    }

    // --- Doing what a row says ---

    pub fn menu_open(&mut self, page: MenuPage) {
        let (_, rows) = self.menu_rows(&page);
        // A list opens on the option that's chosen now.
        let chosen = if matches!(page, MenuPage::List { .. }) { rows.iter().position(|r| r.kind == Kind::Picked(true)) } else { None };
        let at = chosen.or_else(|| rows.iter().position(Row::selectable)).unwrap_or(0);
        self.menu_stack.push((page, at));
        self.menu_scroll = 0.0;
        self.menu_side = false;
    }

    pub fn menu_back(&mut self) {
        self.menu_grab = None;
        self.menu_side = false;
        self.menu_scroll = 0.0;
        self.menu_stack.pop();
        if self.menu_stack.is_empty() {
            self.settings_detail = false;
            if self.welcome_direct {
                self.welcome_return();
            }
        }
    }

    pub fn menu_run(&mut self, act: Act) {
        match act {
            Act::None => {}
            Act::Back => self.menu_back(),
            Act::Go(page) => self.menu_open(page),
            Act::Toggle(key) => {
                let next = if key.starts_with("form:") {
                    if self.key_get(&key) == "0" { "1" } else { "0" }
                } else if self.key_get(&key) == "1" {
                    "0"
                } else {
                    "1"
                };
                self.key_set(&key, next);
            }
            Act::Pick { key, value } => {
                self.key_set(&key, &value);
                if matches!(self.menu_stack.last(), Some((MenuPage::List { .. }, _))) {
                    self.menu_back();
                }
            }
            Act::Text { key, title, password } => {
                let current = if key == "restore" { self.backup_path.clone() } else { self.key_get(&key) };
                if tv::INSIDE {
                    tv::ask_text(TEXT_ID, &title, &current, password, false);
                }
                self.menu_text = Some((key, title, password, current));
            }
            Act::Do(cmd) => self.menu_command(cmd),
        }
    }

    fn menu_command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::BackupData => {
                let text = serde_json::to_string_pretty(&self.store.for_backup());
                let saved = text.ok().and_then(|t| std::fs::write(self.backup_path.trim(), t).ok());
                let message = if saved.is_some() { format!("Backup created successfully: {}", self.backup_path) } else { "Failed to create backup".to_string() };
                self.toast(message);
            }
            Cmd::UpdateAllPlaylists => {
                let ids: Vec<String> = self.store.playlists.iter().map(|p| p.id.clone()).collect();
                for id in ids {
                    self.update_playlist(&id);
                }
            }
            Cmd::AddNext => self.finish_add_playlist(),
            Cmd::PasteUrl => {
                let text = tv::clipboard();
                if text.trim().is_empty() {
                    self.toast("The clipboard is empty");
                } else {
                    self.form_url = text.trim().to_string();
                }
            }
            Cmd::PickFile => {
                if !tv::INSIDE {
                    self.menu_run(Act::Text { key: "form:url".into(), title: "Select local playlist".into(), password: false });
                } else if !tv::pick_file(FILE_ID) {
                    self.toast("System file picker not found");
                }
            }
            Cmd::UpdatePlaylist(id) | Cmd::ApplyParams(id) => {
                self.update_playlist(&id);
                self.toast("Updating the playlist…");
            }
            Cmd::DeletePlaylist(id) => {
                self.store.playlists.retain(|p| p.id != id);
                self.vod_view_key.clear();
                self.mark_dirty();
                self.menu_back();
                self.menu_back();
            }
            Cmd::ShowAllGroups(id) => {
                if let Some(p) = self.playlist_of(&id) {
                    for group in playlist_groups(p) {
                        self.store.hidden_groups.remove(&group);
                    }
                }
                self.mark_dirty();
            }
            Cmd::HideAllGroups(id) => {
                if let Some(p) = self.playlist_of(&id) {
                    for group in playlist_groups(p) {
                        self.store.hidden_groups.insert(group);
                    }
                }
                self.mark_dirty();
            }
            Cmd::UpdateEpg => {
                // The page's spinner shows the progress, so there's no message here.
                self.update_all_epg();
            }
            Cmd::ClearEpg => {
                self.epg = Default::default();
                *self.epg_latest.lock().unwrap_or_else(|e| e.into_inner()) = self.epg.clone();
                crate::epg::Epg::save_in_background(self.epg.clone());
                self.store.settings.options.remove("epg_status");
                self.store.settings.options.remove("epg_last");
                self.mark_dirty();
            }
            Cmd::AddEpgSource => {
                let url = self.epg_form_url.trim().to_string();
                self.store.epg_sources.push(EpgSource { name: self.epg_form_name.trim().to_string(), url: url.clone(), managed: false, last_update: 0 });
                self.epg_form_name.clear();
                self.epg_form_url.clear();
                self.mark_dirty();
                self.update_epg_url(url);
                self.menu_back();
            }
            Cmd::DeleteEpgSource(url) => {
                self.store.epg_sources.retain(|s| s.url != url);
                self.mark_dirty();
                self.menu_back();
                self.menu_back();
            }
            Cmd::ResetWatchTime => {
                self.store.watch_seconds.clear();
                self.mark_dirty();
                self.menu_back();
            }
            Cmd::ClearLogos => {
                self.images.clear();
                self.images_pending.clear();
                self.toast("Logos cache is cleared");
            }
            Cmd::ParentalSwitch => {
                if self.parental_on() {
                    self.pin_flow = Some(PinFlow::TurnOff);
                } else if self.pin_set() {
                    self.set_opt("parental_on", "1");
                } else {
                    self.pin_flow = Some(PinFlow::CreateNew);
                }
                self.pin_entry_reset();
            }
            Cmd::ChangePin => {
                self.pin_flow = Some(PinFlow::Current);
                self.pin_entry_reset();
            }
            Cmd::ShowHidden => {
                self.store.hidden_channels.clear();
                self.mark_dirty();
            }
            other => self.more_command(other),
        }
    }

    fn finish_add_playlist(&mut self) {
        let page = self.menu_stack.last().map(|(p, _)| p.clone());
        let url = self.form_url.trim().to_string();
        let mut options = std::collections::BTreeMap::new();
        let kind = match page {
            Some(MenuPage::AddM3u) => PlaylistKind::M3u { url: url.clone() },
            Some(MenuPage::AddXtream) => {
                for name in ["include_tv", "include_vod"] {
                    options.insert(name.to_string(), self.form_extra.get(name).cloned().unwrap_or_else(|| "1".to_string()));
                }
                PlaylistKind::Xtream { server: url.clone(), username: self.form_user.trim().to_string(), password: self.form_pass.clone() }
            }
            Some(MenuPage::AddDispatcharr) => {
                let profile = self.form_extra.get("profile").map(|p| p.trim().to_string()).unwrap_or_default();
                if !profile.is_empty() {
                    options.insert("profile".to_string(), profile);
                }
                PlaylistKind::Dispatcharr {
                    server: url.clone(),
                    username: self.form_user.trim().to_string(),
                    password: self.form_pass.clone(),
                    api_key: self.form_extra.get("api_key").map(|k| k.trim().to_string()).unwrap_or_default(),
                }
            }
            _ => {
                for name in ["stalker_user", "stalker_pass", "device_id", "device_id2", "serial"] {
                    if let Some(value) = self.form_extra.get(name) {
                        options.insert(name.to_string(), value.clone());
                    }
                }
                PlaylistKind::Stalker { portal: url.clone(), mac: self.form_mac.trim().to_string() }
            }
        };
        let id = new_id();
        let name = util::url_host(&url).filter(|h| !h.is_empty()).unwrap_or_else(|| format!("Playlist {}", self.store.playlists.len() + 1));
        self.store.playlists.push(Playlist {
            id: id.clone(),
            name,
            kind,
            enabled_tv: true,
            enabled_vod: true,
            epg_url: String::new(),
            user_agent: String::new(),
            managed: false,
            last_update: 0,
            expires: None,
            max_connections: None,
            channels: Vec::new().into(),
            vod: Vec::new().into(),
            options,
        });
        self.form_url.clear();
        self.form_user.clear();
        self.form_pass.clear();
        self.form_mac.clear();
        self.form_extra.clear();
        self.mark_dirty();
        self.update_playlist(&id);
        // Leaves the steps of adding a playlist, back on the Playlists page.
        while !matches!(self.menu_stack.last(), Some((MenuPage::Playlists, _)) | None) {
            self.menu_stack.pop();
        }
        self.menu_side = false;
        // Added from the first-run screen: the guide shows, filling as the playlist loads.
        if self.menu_stack.is_empty() {
            self.welcome_return();
            self.menu_level = 1;
        }
    }

    pub fn restore_from(&mut self, source: &str) {
        let text = if util::is_web_url(source) { util::get_text(source, &[], 256 * util::MB).ok() } else { std::fs::read_to_string(source).ok() };
        match text.and_then(|t| serde_json::from_str::<Store>(&t).ok()) {
            Some(restored) => self.apply_restored(restored),
            None => self.toast("Failed to restore data"),
        }
    }

    // --- Drawing ---

    /// A row's text and height, from how its words wrap.
    /// Names from playlists often carry emoji ("🏈 NFL Sunday Ticket"), so rows are laid out with them in colour.
    pub fn row_layout(&self, ui: &egui::Ui, row: &Row) -> (emoji::EmojiGalley, Option<emoji::EmojiGalley>, f32) {
        let room = WIDTH - TEXT_X - match row.kind {
            Kind::Switch(_) => SWITCH_ROOM,
            Kind::Busy => 32.0 + BUSY_SHIFT,
            _ => 32.0,
        };
        let (font, color) = match row.kind {
            Kind::Header => (theme::bold(17.0), Color32::WHITE),
            Kind::Note => (FontId::proportional(VALUE_FONT), theme::TEXT_DIM),
            _ => (FontId::proportional(LABEL_FONT), Color32::WHITE),
        };
        let label = emoji::layout(ui.ctx(), &row.label, font, color, room);
        let value = row.value.as_ref().map(|v| emoji::layout(ui.ctx(), v, FontId::proportional(VALUE_FONT), theme::TEXT_DIM, room));
        let text_height = label.size().y + value.as_ref().map(|v| v.size().y + 2.0).unwrap_or(0.0);
        let height = match row.kind {
            Kind::Note => text_height + 20.0,
            Kind::Header => 56.0,
            _ => (text_height + if value.is_some() { 41.0 } else { 38.0 }).max(60.0),
        };
        (label, value, height)
    }

    pub fn menu_panel(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((page, mut cursor)) = self.menu_stack.last().cloned() else { return };
        self.menu_keep_typed_text();
        if matches!(page, MenuPage::AddType | MenuPage::AddM3u | MenuPage::AddXtream | MenuPage::AddStalker | MenuPage::AddDispatcharr) {
            self.wizard(ctx, t, &page);
            return;
        }
        let (title, rows) = self.menu_rows(&page);
        let reorder = self.reorder_items(&page);
        let blocked = self.menu_text.is_some() || self.pin_flow.is_some() || self.pin_prompt.is_some() || self.phone.is_some() || self.scrob_signin.is_some();

        let mut activate = false;
        if !blocked {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            // Left and Right do nothing on a Settings page; Back steps out.
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) {
                if self.menu_grab.take().is_none() {
                    self.menu_back();
                }
                return;
            }
            let step: i32 = if pressed(egui::Key::ArrowUp) { -1 } else if pressed(egui::Key::ArrowDown) { 1 } else { 0 };
            if let (Some(grabbed), Some((key, items))) = (self.menu_grab, reorder.as_ref()) {
                let target = grabbed as i32 + step;
                if step != 0 && target >= 0 && (target as usize) < items.len() {
                    let mut items = items.clone();
                    items.swap(grabbed, target as usize);
                    self.key_set(key, &items.join("\n"));
                    self.menu_grab = Some(target as usize);
                    cursor = target as usize;
                }
            } else if step != 0 {
                let mut next = cursor as i32 + step;
                while next >= 0 && (next as usize) < rows.len() {
                    if rows[next as usize].selectable() {
                        cursor = next as usize;
                        break;
                    }
                    next += step;
                }
            }
            activate = pressed(egui::Key::Enter);
        }

        crate::ui_guide::dim_layer(ctx, "settings_dim");
        let screen = ctx.screen_rect();
        let origin = Pos2::new(screen.right() - WIDTH, screen.top());
        let mut clicked = None;
        egui::Area::new(egui::Id::new("menu_panel")).order(egui::Order::Foreground).fixed_pos(origin).show(ctx, |ui| {
            let panel = Rect::from_min_size(origin, Vec2::new(WIDTH, screen.height()));
            ui.set_min_size(panel.size());
            ui.painter().rect_filled(panel, 0.0, t.bg);
            let body = Rect::from_min_max(Pos2::new(panel.left(), panel.top() + HEADER), panel.max);

            let layouts: Vec<_> = rows.iter().map(|r| self.row_layout(ui, r)).collect();
            // Rows start just below the header, and the list moves only as far as the chosen row needs.
            let mut y = 10.67;
            let mut top_of = Vec::with_capacity(rows.len());
            for layout in &layouts {
                top_of.push(y);
                y += layout.2;
            }
            let total = y + 16.0;
            if let (Some(top), Some(layout)) = (top_of.get(cursor), layouts.get(cursor)) {
                // On the first or last row that can be chosen, the list also shows the headers and notes
                // before or after it, so the EPG page's update status shows under Clear EPG.
                let first = !rows[..cursor].iter().any(Row::selectable);
                let last = !rows[cursor + 1..].iter().any(Row::selectable);
                let (top, bottom) = (if first { 0.0 } else { *top }, if last { total - 16.0 } else { top + layout.2 });
                if top - self.menu_scroll < 8.0 {
                    self.menu_scroll = top - 8.0;
                }
                if bottom - self.menu_scroll > body.height() - 8.0 {
                    self.menu_scroll = bottom - body.height() + 8.0;
                }
            }
            if ui.rect_contains_pointer(body) {
                self.menu_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
            }
            self.menu_scroll = self.menu_scroll.clamp(0.0, (total - body.height()).max(0.0));

            let painter = ui.painter_at(body);
            for (i, row) in rows.iter().enumerate() {
                let (label, value, height) = &layouts[i];
                let top = body.top() + top_of[i] - self.menu_scroll;
                let area = Rect::from_min_size(Pos2::new(panel.left() + ROW_INSET, top), Vec2::new(WIDTH - ROW_INSET * 2.0, *height));
                if area.bottom() < body.top() || area.top() > body.bottom() {
                    continue;
                }
                let on = i == cursor && row.selectable();
                let response = ui.interact(area.intersect(body), ui.id().with(("menu_row", i)), tv::sense_click());
                if row.selectable() && !blocked && response.clicked() {
                    clicked = Some(i);
                }
                if on {
                    painter.rect_filled(area, Rounding::same(8.0), if self.menu_grab == Some(i) { t.accent } else { t.selection });
                }
                let (text, dim) = match row.kind {
                    _ if on => (t.selection_text, t.selection_text),
                    Kind::Info => (INFO_GREY, INFO_GREY),
                    Kind::Busy => (Color32::from_gray(120), Color32::from_gray(100)),
                    _ if !row.enabled => (Color32::from_gray(120), Color32::from_gray(100)),
                    _ => (Color32::WHITE, theme::TEXT_DIM),
                };
                let mut x = panel.left() + TEXT_X;
                let center = area.center().y;
                let block = label.size().y + value.as_ref().map(|v| v.size().y + 2.0).unwrap_or(0.0);
                match row.kind {
                    Kind::Header => {
                        emoji::paint_color(&painter, Pos2::new(x, area.bottom() - label.size().y - 12.0), label, t.accent);
                        continue;
                    }
                    Kind::Note => {
                        emoji::paint(&painter, Pos2::new(x, area.top() + 8.0), label);
                        continue;
                    }
                    Kind::Busy => {
                        draw_spinner(&painter, Pos2::new(x + 15.0, center), ui.input(|i| i.time), t.accent);
                        ui.ctx().request_repaint();
                        x += BUSY_SHIFT;
                    }
                    _ => {}
                }
                let start = center - block / 2.0;
                emoji::paint_color(&painter, Pos2::new(x, start), label, text);
                if let Some(value) = value {
                    emoji::paint_color(&painter, Pos2::new(x, start + label.size().y + 2.0), value, dim);
                }
                match row.kind {
                    Kind::Switch(state) => draw_switch(&painter, Pos2::new(area.right() - 56.0, center), state, row.enabled, on, t),
                    Kind::Picked(true) => {
                        painter.circle_filled(Pos2::new(area.right() - 28.0, center), 5.0, if on { t.selection_text } else { t.accent });
                    }
                    _ => {}
                }
            }

            ui.painter().rect_filled(Rect::from_min_size(panel.min, Vec2::new(WIDTH, HEADER)), 0.0, t.bg_light);
            emoji::text(ui.painter(), panel.left_top() + Vec2::new(TEXT_X, HEADER / 2.0), Align2::LEFT_CENTER, &truncate(&title, 30), theme::bold(27.0), Color32::WHITE);
        });

        if let Some(i) = clicked {
            activate = true;
            cursor = i;
        }
        if let Some(top) = self.menu_stack.last_mut() {
            top.1 = cursor;
        }
        if activate {
            if reorder.is_some() {
                self.menu_grab = if self.menu_grab.is_some() { None } else { Some(cursor) };
            } else if let Some(row) = rows.get(cursor).filter(|r| r.selectable()) {
                let act = row.act.clone();
                self.menu_run(act);
            }
        }
    }

    /// The full-screen steps for adding a playlist: a title on the left, its rows, then Next and Back.
    fn wizard(&mut self, ctx: &egui::Context, t: &Theme, page: &MenuPage) {
        let (title, rows, side) = self.wizard_rows(page);
        let Some((_, mut cursor)) = self.menu_stack.last().cloned() else { return };
        let blocked = self.menu_text.is_some() || self.phone.is_some() || self.scrob_signin.is_some();
        let mut activate = false;
        if !blocked {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) {
                self.menu_back();
                return;
            }
            // Left and Right only move between the form and its buttons; Left is never Back here.
            if pressed(egui::Key::ArrowLeft) && self.menu_side {
                self.menu_side = false;
                cursor = 0;
            } else if pressed(egui::Key::ArrowRight) && !self.menu_side {
                self.menu_side = true;
                cursor = side.iter().position(Row::selectable).unwrap_or(side.len().saturating_sub(1));
            } else {
                let list = if self.menu_side { &side } else { &rows };
                let step: i32 = if pressed(egui::Key::ArrowUp) { -1 } else if pressed(egui::Key::ArrowDown) { 1 } else { 0 };
                if step != 0 {
                    let mut next = cursor as i32 + step;
                    while next >= 0 && (next as usize) < list.len() {
                        if list[next as usize].selectable() {
                            cursor = next as usize;
                            break;
                        }
                        next += step;
                    }
                }
                activate = pressed(egui::Key::Enter);
            }
        }
        let screen = ctx.screen_rect();
        let mut clicked = None;
        egui::Area::new(egui::Id::new("menu_wizard")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let painter = ui.painter().clone();
            painter.rect_filled(screen, 0.0, t.bg_dark);
            painter.rect_filled(Rect::from_min_size(screen.min, Vec2::new(627.0, screen.height())), 0.0, t.bg);
            painter.vline(1077.0, screen.y_range(), Stroke::new(1.0_f32, t.bg_light));
            // A word too long for the column ("Dispatcharr") gets smaller rather than breaking in two.
            let widest = title
                .split_whitespace()
                .map(|w| painter.layout_no_wrap(w.to_string(), FontId::proportional(48.0), Color32::WHITE).size().x)
                .fold(0.0_f32, f32::max);
            let size = if widest > 228.0 { 48.0 * 228.0 / widest } else { 48.0 };
            let galley = painter.layout(title.clone(), FontId::proportional(size), Color32::WHITE, 240.0);
            painter.galley(Pos2::new(278.0, 288.0 - galley.size().y / 2.0), galley, Color32::WHITE);
            draw_add_icon(&painter, Pos2::new(160.0, 288.0));

            // The rows move up once the chosen one would pass the fifth place.
            let pitch = 69.33;
            let shift = if self.menu_side { 0.0 } else { (cursor as f32 - 4.0).max(0.0) * pitch };
            for (column, list) in [(false, &rows), (true, &side)] {
                for (i, row) in list.iter().enumerate() {
                    let (x, width) = if column { (1098.0, 170.0) } else { (653.0, 397.0) };
                    let y = 252.0 + i as f32 * pitch - if column { 0.0 } else { shift };
                    let area = Rect::from_min_size(Pos2::new(x, y), Vec2::new(width, 59.0));
                    if area.bottom() < 0.0 || area.top() > screen.bottom() {
                        continue;
                    }
                    let on = i == cursor && self.menu_side == column;
                    if on {
                        painter.rect_filled(area, Rounding::same(8.0), t.selection);
                    }
                    let response = ui.interact(area, ui.id().with(("wizard", column, i)), tv::sense_click());
                    if response.clicked() && row.selectable() {
                        clicked = Some((column, i));
                    }
                    let color = if on { t.selection_text } else if row.enabled { Color32::WHITE } else { Color32::from_gray(90) };
                    let mut text_x = x + 19.0;
                    if let Kind::Check(state) = row.kind {
                        let c = Pos2::new(x + 29.0, area.center().y);
                        let box_rect = Rect::from_center_size(c, Vec2::splat(13.0));
                        painter.rect_stroke(box_rect, Rounding::same(2.0), Stroke::new(1.5_f32, color));
                        if state {
                            painter.rect_filled(box_rect, Rounding::same(2.0), color);
                            let tick = if on { Color32::WHITE } else { t.bg_dark };
                            painter.line_segment([c + Vec2::new(-4.0, 0.0), c + Vec2::new(-1.0, 3.0)], Stroke::new(1.8_f32, tick));
                            painter.line_segment([c + Vec2::new(-1.0, 3.0), c + Vec2::new(4.0, -3.0)], Stroke::new(1.8_f32, tick));
                        }
                        text_x = x + 46.0;
                    }
                    let label_y = if row.value.is_some() { area.center().y - 11.0 } else { area.center().y };
                    painter.with_clip_rect(area).text(Pos2::new(text_x, label_y), Align2::LEFT_CENTER, &row.label, FontId::proportional(19.0), color);
                    if let Some(value) = &row.value {
                        let dim = if on { t.selection_text } else { theme::TEXT_DIM };
                        painter.with_clip_rect(area).text(Pos2::new(text_x, area.center().y + 13.0), Align2::LEFT_CENTER, value, FontId::proportional(15.0), dim);
                    }
                    if column && i == 0 && !matches!(page, MenuPage::AddType) {
                        let tip = area.right_center();
                        painter.add(egui::Shape::convex_polygon(
                            vec![tip + Vec2::new(-22.0, -7.0), tip + Vec2::new(-13.0, 0.0), tip + Vec2::new(-22.0, 7.0)],
                            color,
                            Stroke::NONE,
                        ));
                    }
                }
            }
        });
        if let Some((column, i)) = clicked {
            self.menu_side = column;
            cursor = i;
            activate = true;
        }
        if let Some(top) = self.menu_stack.last_mut() {
            top.1 = cursor;
        }
        if activate {
            let list = if self.menu_side { &side } else { &rows };
            if let Some(row) = list.get(cursor).filter(|r| r.selectable()) {
                let act = row.act.clone();
                self.menu_run(act);
            }
        }
    }

    fn wizard_rows(&self, page: &MenuPage) -> (String, Vec<Row>, Vec<Row>) {
        let field = |label: &str, key: &str, password: bool| {
            let current = self.key_get(key);
            let row = item(label, Act::Text { key: key.to_string(), title: label.to_string(), password });
            if current.is_empty() {
                row
            } else if password {
                row.with_value("•".repeat(current.chars().count()))
            } else {
                row.with_value(current)
            }
        };
        let check = |label: &str, key: &str| {
            let mut row = item(label, Act::Toggle(key.to_string()));
            row.kind = Kind::Check(self.key_get(key) != "0");
            row
        };
        let filled = !self.form_url.trim().is_empty();
        let next = |ready: bool| run("Next", Cmd::AddNext).only_if(ready);
        match page {
            MenuPage::AddType => (
                "Playlist type".into(),
                vec![link("M3U playlist", MenuPage::AddM3u), link("Xtream Codes", MenuPage::AddXtream), link("Stalker Portal", MenuPage::AddStalker), link("Dispatcharr", MenuPage::AddDispatcharr)],
                vec![item("Cancel", Act::Back)],
            ),
            MenuPage::AddM3u => (
                "M3U playlist".into(),
                vec![
                    self.phone_row("M3U playlist", vec![("form:url".to_string(), "Enter URL".to_string(), false)]),
                    field("Enter URL", "form:url", false),
                    run("Paste from clipboard", Cmd::PasteUrl),
                    run("Select local playlist", Cmd::PickFile),
                ],
                vec![next(filled), item("Back", Act::Back)],
            ),
            MenuPage::AddXtream => (
                "Xtream Codes".into(),
                vec![
                    self.phone_row("Xtream Codes", vec![
                        ("form:url".to_string(), "Server address".to_string(), false),
                        ("form:user".to_string(), "Username".to_string(), false),
                        ("form:pass".to_string(), "Password".to_string(), true),
                    ]),
                    field("Server address", "form:url", false),
                    field("Username", "form:user", false),
                    field("Password", "form:pass", true),
                    check("Include TV channels", "form:include_tv"),
                    check("Include VOD", "form:include_vod"),
                ],
                vec![next(filled && !self.form_user.trim().is_empty()), item("Back", Act::Back)],
            ),
            MenuPage::AddDispatcharr => {
                let has_key = !self.form_extra.get("api_key").map(|k| k.trim().is_empty()).unwrap_or(true);
                (
                    "Dispatcharr".into(),
                    vec![
                        self.phone_row("Dispatcharr", vec![
                            ("form:url".to_string(), "Server address".to_string(), false),
                            ("form:user".to_string(), "Username".to_string(), false),
                            ("form:pass".to_string(), "Password".to_string(), true),
                            ("form:api_key".to_string(), "API key (instead of a username)".to_string(), true),
                            ("form:profile".to_string(), "Channel profile (optional)".to_string(), false),
                        ]),
                        field("Server address", "form:url", false),
                        field("Username", "form:user", false),
                        field("Password", "form:pass", true),
                        field("API key (instead of a username)", "form:api_key", true),
                        field("Channel profile (optional)", "form:profile", false),
                    ],
                    vec![next(filled && (!self.form_user.trim().is_empty() || has_key)), item("Back", Act::Back)],
                )
            }
            _ => (
                "Stalker Portal".into(),
                vec![
                    self.phone_row("Stalker Portal", vec![
                        ("form:url".to_string(), "Server address".to_string(), false),
                        ("form:mac".to_string(), "MAC address".to_string(), false),
                        ("form:stalker_user".to_string(), "Username (optional)".to_string(), false),
                        ("form:stalker_pass".to_string(), "Password (optional)".to_string(), true),
                        ("form:device_id".to_string(), "Device ID (optional)".to_string(), false),
                        ("form:device_id2".to_string(), "Device ID 2 (optional)".to_string(), false),
                        ("form:serial".to_string(), "Serial number (optional)".to_string(), false),
                    ]),
                    field("Server address", "form:url", false),
                    field("MAC address", "form:mac", false),
                    field("Username (optional)", "form:stalker_user", false),
                    field("Password (optional)", "form:stalker_pass", true),
                    field("Device ID (optional)", "form:device_id", false),
                    field("Device ID 2 (optional)", "form:device_id2", false),
                    field("Serial number (optional)", "form:serial", false),
                ],
                vec![next(filled && !self.form_mac.trim().is_empty()), item("Back", Act::Back)],
            ),
        }
    }

    /// Takes in what was typed on the TV's keyboard.
    pub fn menu_keep_typed_text(&mut self) {
        if let Some(path) = tv::take_text(FILE_ID) {
            self.form_url = path;
        }
        let Some((key, _, _, _)) = self.menu_text.clone() else { return };
        if tv::INSIDE {
            if let Some(text) = tv::take_text(TEXT_ID) {
                self.menu_text = None;
                self.key_set(&key, &text);
            } else if tv::text_dialog_cancelled() {
                self.menu_text = None;
            }
        }
    }

    /// The small box for typing on a computer.
    pub fn menu_text_window(&mut self, ctx: &egui::Context) {
        if tv::INSIDE {
            return;
        }
        let Some((key, title, password, mut value)) = self.menu_text.clone() else {
            self.menu_text_shown = false;
            return;
        };
        let opened_now = !self.menu_text_shown;
        self.menu_text_shown = true;
        let mut done = None;
        egui::Window::new(truncate(&title, 40))
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                let field = ui.add(egui::TextEdit::singleline(&mut value).password(password).desired_width(420.0));
                field.request_focus();
                ui.horizontal(|ui| {
                    if ui.button("OK").clicked() || (!opened_now && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                        done = Some(true);
                    }
                    if ui.button("Cancel").clicked() || (!opened_now && ui.input(|i| i.key_pressed(egui::Key::Escape))) {
                        done = Some(false);
                    }
                });
            });
        match done {
            Some(true) => {
                self.menu_text = None;
                self.key_set(&key, &value);
            }
            Some(false) => self.menu_text = None,
            None => self.menu_text = Some((key, title, password, value)),
        }
    }
}

fn draw_switch(painter: &egui::Painter, center: Pos2, on: bool, enabled: bool, chosen: bool, t: &Theme) {
    let track = Rect::from_center_size(center, Vec2::new(36.0, 14.0));
    let (track_color, knob) = if !enabled {
        (Color32::from_gray(58), Color32::from_gray(96))
    } else if chosen && t.selection == t.accent {
        // On a row filled with the accent color, the switch has to stand out from it.
        (Color32::from_white_alpha(110), if on { Color32::WHITE } else { Color32::from_gray(200) })
    } else if on {
        (t.accent.linear_multiply(0.45), t.accent)
    } else {
        (Color32::from_gray(90), Color32::from_gray(160))
    };
    painter.rect_filled(track, Rounding::same(7.0), track_color);
    let x = if on { track.right() - 7.0 } else { track.left() + 7.0 };
    painter.circle_filled(Pos2::new(x, center.y), 13.0, knob);
}

/// An arrow going into a box, this app's own drawing for the steps of adding a playlist.
fn draw_add_icon(painter: &egui::Painter, center: Pos2) {
    let stroke = Stroke::new(14.0_f32, Color32::WHITE);
    let frame = Rect::from_center_size(center + Vec2::new(16.0, 0.0), Vec2::new(78.0, 128.0));
    painter.line_segment([frame.left_top() + Vec2::new(0.0, 20.0), frame.left_top()], stroke);
    painter.line_segment([frame.left_top(), frame.right_top()], stroke);
    painter.line_segment([frame.right_top(), frame.right_bottom()], stroke);
    painter.line_segment([frame.right_bottom(), frame.left_bottom()], stroke);
    painter.line_segment([frame.left_bottom(), frame.left_bottom() - Vec2::new(0.0, 20.0)], stroke);
    painter.rect_filled(Rect::from_min_size(center + Vec2::new(-64.0, -14.0), Vec2::new(62.0, 28.0)), Rounding::ZERO, Color32::WHITE);
    painter.add(egui::Shape::convex_polygon(
        vec![center + Vec2::new(-2.0, -34.0), center + Vec2::new(36.0, 0.0), center + Vec2::new(-2.0, 34.0)],
        Color32::WHITE,
        Stroke::NONE,
    ));
}

/// A ring with a gap that turns once a second, on a busy button.
fn draw_spinner(painter: &egui::Painter, center: Pos2, time: f64, color: Color32) {
    let radius = 13.0;
    let start = (time * std::f64::consts::TAU) as f32;
    // The arc grows and shrinks a little while it turns.
    let sweep = std::f32::consts::PI * (1.0 + 0.5 * (time * 2.0).sin() as f32);
    let points: Vec<Pos2> = (0..=32)
        .map(|i| {
            let angle = start + sweep * i as f32 / 32.0;
            center + Vec2::new(angle.cos(), angle.sin()) * radius
        })
        .collect();
    painter.add(egui::Shape::line(points, Stroke::new(3.0_f32, color)));
}
