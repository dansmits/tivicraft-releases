//! Search, with pictures: the channels as a row of logo cards and the programs grouped under each channel's
//! logo with a details card beside them; movies and TV
//! shows as rows of posters, one row per add-on.
//!
//! The remote: Down from the box goes into the results. Up and Down move between rows (and through the
//! programs, one at a time), Left and Right move along a row, and each row keeps its place. Up from the
//! first row goes back to the box. Left from the start of a row, or Back, goes to the side menu.
//! Left from the box chooses the microphone button, and OK there opens the TV's voice input.

use crate::app::*;
use crate::model::*;
use crate::theme::{self, Theme};
use crate::tv::{self, TextField};
use crate::ui_guide::{fit_rect, placeholder_tile, selected_cell, GUIDE_FONT};
use crate::ui_ondemand::rounded_picture;
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Stroke, Vec2};

const SEARCH_TEXT: Color32 = Color32::from_rgb(24, 24, 24);
/// Asks the TV for spoken words for the search box.
const VOICE_ID: u64 = 0x766f_6963_6500;

/// Where the results start, below the box.
const RESULTS_TOP: f32 = 132.0;
const SIDE: f32 = 32.0;
const HEADING: f32 = 36.0;
const SECTION_GAP: f32 = 22.0;

/// The channel cards, at 1280 wide.
const CARD: Vec2 = Vec2::new(157.0, 118.0);
const CARD_PITCH: f32 = 168.0;
const MAX_CHANNELS: usize = 25;

/// Nuvio's posters, scaled to this screen.
const POSTER: Vec2 = Vec2::new(120.0, 180.0);
const POSTER_PITCH: f32 = 134.0;
const POSTER_TEXT: f32 = 44.0;

/// The programs: the channel's tile at the left, its programs beside it, the details card at the right.
const PROGRAM_TILE: Vec2 = Vec2::new(160.0, 136.0);
const PROGRAM_LINE: f32 = 79.0;
const PROGRAM_GROUP_GAP: f32 = 22.0;
const MAX_PROGRAMS: usize = 60;
const PROGRAMS_PER_CHANNEL: usize = 6;

/// What a search found, worked out once per search rather than on every frame.
#[derive(Default)]
pub struct SearchFound {
    key: String,
    channels: Vec<Channel>,
    /// Each channel with its matching programs. Channels of the same name share one group, so a program
    /// carried by several copies of a channel is listed once.
    programs: Vec<(Channel, Vec<Program>)>,
}

/// One row of results on screen.
enum Section {
    Channels(Vec<Channel>),
    Titles { heading: String, source: String, items: Vec<VodItem> },
    Programs(Vec<(Channel, Vec<Program>)>),
    /// A line of text, which the remote passes over.
    Note(String),
}

impl Section {
    /// How many things the remote can stop on, and whether they run across.
    fn shape(&self) -> Option<(usize, bool)> {
        match self {
            Section::Channels(list) => Some((list.len(), true)),
            Section::Titles { items, .. } => Some((items.len(), true)),
            Section::Programs(groups) => Some((groups.iter().map(|(_, p)| p.len()).sum(), false)),
            Section::Note(_) => None,
        }
        .filter(|(n, _)| *n > 0)
    }

    fn height(&self) -> f32 {
        match self {
            Section::Channels(_) => HEADING + CARD.y + 8.0,
            Section::Titles { .. } => HEADING + POSTER.y + POSTER_TEXT,
            Section::Programs(groups) => HEADING + groups.iter().map(|(_, p)| group_height(p.len()) + PROGRAM_GROUP_GAP).sum::<f32>(),
            Section::Note(_) => 40.0,
        }
    }
}

fn group_height(lines: usize) -> f32 {
    (lines as f32 * PROGRAM_LINE).max(PROGRAM_TILE.y)
}

/// "Sat, Nov 21, 12:00 PM — 03:00 PM", how a program's time is written.
/// A program that ends on another day says which.
fn program_time(p: &Program) -> String {
    use chrono::TimeZone;
    let day = |ts: i64| chrono::Local.timestamp_opt(ts, 0).single().map(|t| t.date_naive());
    let end = if day(p.start) == day(p.stop) { clock_text(p.stop) } else { day_clock_text(p.stop) };
    format!("{} — {end}", day_clock_text(p.start))
}

impl App {
    /// The remote in Search. Gives back the row and the item OK was pressed on.
    fn search_keys(&mut self, ctx: &egui::Context) -> Option<(usize, usize)> {
        let busy = self.menu_level == 2 || self.pin_prompt.is_some() || self.popup.is_some() || self.exit_ask.is_some() || self.menu_text.is_some() || self.phone.is_some();
        if busy {
            return None;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        // While the microphone listens, Back stops it and the other keys wait.
        if self.voice_heard.is_some() {
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) {
                tv::cancel_voice();
                self.voice_heard = None;
            }
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. })));
            return None;
        }
        let (up, down, enter) = (pressed(egui::Key::ArrowUp), pressed(egui::Key::ArrowDown), pressed(egui::Key::Enter));
        let (left, right) = (pressed(egui::Key::ArrowLeft), pressed(egui::Key::ArrowRight));
        if !(up || down || enter || left || right) {
            return None;
        }
        let shape = self.search_shape.clone();
        let mut pick = None;
        let mic = self.search_has_mic();
        let typing = ctx.memory(|m| m.focused().is_some());
        if !mic {
            self.search_on_mic = false;
        }
        if self.search_focus_list {
            if shape.is_empty() {
                self.search_focus_list = false;
                return None;
            }
            let s = self.search_section.min(shape.len() - 1);
            self.search_section = s;
            if self.search_cols.len() < shape.len() {
                self.search_cols.resize(shape.len(), 0);
            }
            let (count, across) = shape[s];
            let col = self.search_cols[s].min(count - 1);
            self.search_cols[s] = col;
            let to_box = |app: &mut App| {
                app.search_focus_list = false;
                // On a computer the box takes the typing again; on a TV OK opens the keyboard.
                if !tv::INSIDE {
                    app.focus_search = true;
                }
            };
            if across && left && col > 0 {
                self.search_cols[s] = col - 1;
            } else if across && right {
                self.search_cols[s] = (col + 1).min(count - 1);
            } else if left || right {
                // Left from the start of a row goes to the side menu.
                return None;
            } else if up && !across && col > 0 {
                self.search_cols[s] = col - 1;
            } else if down && !across && col + 1 < count {
                self.search_cols[s] = col + 1;
            } else if up && s == 0 {
                to_box(self);
            } else if up {
                self.search_section = s - 1;
            } else if down {
                self.search_section = (s + 1).min(shape.len() - 1);
            } else {
                pick = Some((s, col));
            }
        } else if self.search_on_mic && (right || enter) {
            // Right goes back to the box; OK listens.
            self.search_on_mic = false;
            if enter {
                self.search_listen();
            }
        } else if self.search_on_mic && left {
            // Left from the microphone goes to the side menu.
            return None;
        } else if mic && left && !typing {
            self.search_on_mic = true;
        } else if self.search_on_mic && up {
            // Nothing is above the microphone.
        } else if down && !shape.is_empty() {
            self.search_on_mic = false;
            self.search_focus_list = true;
            self.search_section = 0;
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        } else if enter && tv::INSIDE && ctx.memory(|m| m.focused().is_none()) {
            // OK on the box opens the keyboard.
            self.focus_search = true;
        } else {
            return None;
        }
        let used = |k: &egui::Key| matches!(k, egui::Key::ArrowUp | egui::Key::ArrowDown | egui::Key::Enter | egui::Key::ArrowLeft | egui::Key::ArrowRight);
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { key, .. } if used(key))));
        ctx.request_repaint();
        pick
    }

    pub fn search_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        self.voice_heard = if tv::INSIDE { tv::voice_state() } else { None };
        if self.voice_heard.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        let pick = self.search_keys(ctx);
        egui::CentralPanel::default().frame(egui::Frame::none().fill(t.bg_dark)).show(ctx, |ui| {
            let wanted = std::mem::take(&mut self.focus_first);
            tv::focus_anchor(ui, wanted);
            let screen = ui.max_rect();
            let top = screen.top();
            let in_results = self.search_focus_list && self.menu_level != 2;
            // The box. It darkens once the remote goes down into the results.
            let box_rect = Rect::from_center_size(Pos2::new(screen.center().x, top + 72.0), Vec2::new(800.0_f32.min(screen.width() - 160.0), 75.0));
            let (box_fill, box_text) = if in_results { (Color32::from_rgb(0x45, 0x48, 0x4b), Color32::from_gray(200)) } else { (Color32::from_rgb(0xb9, 0xbb, 0xb9), SEARCH_TEXT) };
            ui.painter().rect_filled(box_rect, Rounding::same(10.0), box_fill);
            if tv::INSIDE && !self.search_focus_list && !self.search_on_mic && self.menu_level != 2 {
                ui.painter().rect_stroke(box_rect.expand(3.0), Rounding::same(12.0), Stroke::new(3.0_f32, Color32::WHITE));
            }
            // The microphone button at the box's left: blue while chosen.
            if self.search_has_mic() {
                let centre = Pos2::new(box_rect.left() - 128.0, box_rect.center().y);
                let button = ui.interact(Rect::from_center_size(centre, Vec2::splat(74.0)), ui.id().with("search_mic"), tv::sense_click());
                let listening = self.voice_heard.is_some();
                let chosen = listening || (self.search_on_mic && !self.search_focus_list && self.menu_level != 2) || button.hovered();
                let (fill, ink) = if chosen { (t.accent, Color32::WHITE) } else { (Color32::from_rgb(0xd5, 0xd6, 0xd5), Color32::from_gray(90)) };
                if listening {
                    // A ring that breathes while it listens.
                    let swell = (ctx.input(|i| i.time) * 4.0).sin() as f32 * 0.5 + 0.5;
                    ui.painter().circle_stroke(centre, 41.0 + swell * 6.0, Stroke::new(3.0_f32, t.accent.gamma_multiply(0.6)));
                }
                ui.painter().circle_filled(centre, 37.0, fill);
                mic_icon(ui.painter(), centre, ink);
                if button.clicked() {
                    self.search_listen();
                }
            }
            let inner = box_rect.shrink2(Vec2::new(32.0, 20.0));
            let mut entered = false;
            // Prefer voice search: opening the box asks the TV's voice input, or its keyboard when it has none.
            let voice = tv::INSIDE && self.flag("search_voice");
            let mut open_box = std::mem::take(&mut self.focus_search);
            if open_box && voice && tv::ask_voice(VOICE_ID) {
                open_box = false;
            }
            if let Some(heard) = tv::take_text(VOICE_ID) {
                self.search_text = heard;
                entered = true;
            }
            let hint = if voice { "Speak to search" } else { "Search" };
            // While listening, the box shows what's been heard so far.
            if let Some(heard) = self.voice_heard.clone() {
                let (text, color) = if heard.is_empty() { ("Listening…".to_string(), Color32::from_gray(110)) } else { (heard, box_text) };
                crate::emoji::text(&ui.painter().with_clip_rect(inner), inner.left_center(), Align2::LEFT_CENTER, &text, FontId::proportional(24.0), color);
            } else {
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(inner), |ui| {
                    let field = TextField::new(&mut self.search_text)
                        .frameless()
                        .hint(RichText::new(hint).size(24.0).color(Color32::from_gray(120)))
                        .text_color(box_text)
                        .font(FontId::proportional(24.0))
                        .width(inner.width())
                        .open_now(open_box)
                        .show(ui);
                    if tv::submitted(ui, &field) {
                        entered = true;
                    }
                });
            }
            let query = self.search_text.trim().to_lowercase();
            if entered && !query.is_empty() {
                let text = self.search_text.trim().to_string();
                if self.flag("search_history") {
                    self.store.search_history.retain(|h| *h != text);
                    self.store.search_history.insert(0, text.clone());
                    self.store.search_history.truncate(30);
                    self.store_dirty = true;
                }
                self.search_addons_for(text);
            }
            // A new search starts each row at its first item.
            if query != self.search_last_query {
                self.search_last_query = query.clone();
                self.search_cols.clear();
                self.search_starts.clear();
                self.search_section = 0;
                self.search_scroll = 0.0;
                self.search_focus_sig = None;
            }

            let gear = Pos2::new(screen.right() - 59.0, top + 69.0);
            let gear_area = ui.interact(Rect::from_center_size(gear, Vec2::splat(40.0)), ui.id().with("search_gear"), tv::sense_click());
            crate::ui_guide::nav_icon(ui.painter(), gear, "Settings", if gear_area.hovered() { Color32::WHITE } else { Color32::from_gray(170) });
            if gear_area.clicked() {
                self.rail_go("Settings");
            }

            let mut area = Rect::from_min_max(Pos2::new(screen.left() + SIDE, top + RESULTS_TOP), Pos2::new(screen.right() - SIDE, screen.bottom()));
            // "Stay on search screen when switching channels": the channel plays in a picture beside the results.
            if self.search_keeps_picture() && self.video_open && self.player_live {
                let size = Vec2::new(320.0, 180.0);
                let tile = Rect::from_min_size(Pos2::new(screen.right() - size.x - 24.0, top + RESULTS_TOP), size);
                let channel = self.player_channel();
                self.video_tile(ui.painter(), tile, channel.as_ref(), t);
                area.max.x = area.max.x.min(tile.left() - 24.0);
            }
            if query.is_empty() && !self.flag("search_history") {
                self.search_shape.clear();
            } else if query.is_empty() {
                let history_column = Rect::from_min_max(Pos2::new(box_rect.left() + 19.0, top + 150.0), Pos2::new(box_rect.right() - 19.0, screen.bottom()));
                ui.allocate_new_ui(egui::UiBuilder::new().max_rect(history_column), |ui| self.search_history_list(ui, screen, pick));
            } else {
                self.search_results(ui, t, area, &query, pick);
            }
        });
    }

    fn search_history_list(&mut self, ui: &mut egui::Ui, screen: Rect, chosen: Option<(usize, usize)>) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("Search history").font(theme::bold(19.0)).color(theme::TEXT_DIM));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.store.search_history.is_empty() && ui.button("Clear").clicked() {
                    self.store.search_history.clear();
                    self.store_dirty = true;
                }
            });
        });
        ui.add_space(10.0);
        let count = self.store.search_history.len();
        self.search_shape = if count > 0 { vec![(count, false)] } else { Vec::new() };
        if count == 0 {
            ui.painter().text(Pos2::new(screen.center().x, screen.top() + 456.0), Align2::CENTER_CENTER, "No history", FontId::proportional(GUIDE_FONT), Color32::from_gray(120));
            return;
        }
        let cursor = self.search_cols.first().copied().unwrap_or(0);
        let mut pick = None;
        crate::tv::scroll_area().id_salt("search_history").auto_shrink([false; 2]).show(ui, |ui| {
            for (row, item) in self.store.search_history.iter().enumerate() {
                let on = self.search_focus_list && row == cursor;
                let response = ui.selectable_label(on, RichText::new(item).size(19.0));
                if on {
                    response.scroll_to_me(None);
                }
                if response.clicked() || chosen == Some((0, row)) {
                    pick = Some(item.clone());
                }
            }
        });
        if let Some(text) = pick {
            self.search_text = text.clone();
            self.search_focus_list = false;
            self.search_addons_for(text);
        }
    }

    /// The channels and programs that match, looked up again only when the search, the channels or the guide change.
    fn search_found(&mut self, query: &str) -> SearchFound {
        let now = util::now_ts();
        let channel_count = if self.sample_mode { 0 } else { self.store.channels().count() };
        let key = format!("{query}|{}|{channel_count}|{}|{}|{}|{}", self.sample_mode, std::sync::Arc::as_ptr(&self.epg) as usize, now / 60, self.flag("search_past"), self.flag("search_fav_first"));
        if let Some(found) = self.search_cache.take() {
            if found.key == key {
                return found;
            }
        }
        let source: Vec<Channel> = if self.sample_mode { sample_channels() } else { self.store.channels().cloned().collect() };
        let past_too = self.flag("search_past");
        // Past programs show when the channel can replay them, or always with "Show past programs without catch-up".
        let shown = |channel: &Channel, p: &Program| p.stop > now || past_too || channel.catchup.as_ref().is_some_and(|c| p.start >= now - c.days as i64 * 86_400);
        let mut channels: Vec<Channel> = Vec::new();
        let mut programs: Vec<(Channel, Vec<Program>)> = Vec::new();
        let mut seen_names: std::collections::HashSet<String> = std::collections::HashSet::new();
        let mut total = 0;
        for channel in &source {
            if channels.len() < MAX_CHANNELS && channel.name.to_lowercase().contains(query) {
                channels.push(channel.clone());
            }
            if total >= MAX_PROGRAMS || !seen_names.insert(util::normalize_name(&channel.name)) {
                continue;
            }
            let Some(list) = self.epg.for_channel(&channel.tvg_id, &channel.name) else { continue };
            let mut found: Vec<Program> = Vec::new();
            for p in list.iter().filter(|p| shown(channel, p) && p.title.to_lowercase().contains(query)) {
                if !found.iter().any(|f| f.start == p.start && f.title == p.title) {
                    found.push(p.clone());
                }
                if found.len() >= PROGRAMS_PER_CHANNEL {
                    break;
                }
            }
            if !found.is_empty() {
                found.sort_by_key(|p| p.start);
                total += found.len();
                programs.push((channel.clone(), found));
            }
        }
        if self.flag("search_fav_first") {
            let favorites = &self.store.favorites;
            channels.sort_by_key(|c| !favorites.contains(&c.key));
        }
        // What's on now or next comes first.
        programs.sort_by_key(|(_, list)| list.iter().find(|p| p.stop > now).map(|p| p.start).unwrap_or(i64::MAX - list[0].start.max(0)));
        SearchFound { key, channels, programs }
    }

    fn search_sections(&mut self, query: &str, found: &SearchFound) -> Vec<Section> {
        let mut sections = Vec::new();
        if !found.channels.is_empty() {
            sections.push(Section::Channels(found.channels.clone()));
        }
        let addons = self.search_addons_on();
        let titles = self.search_titles_for(query);
        // One row per kind: the provider's titles first, then one row per add-on, as Nuvio lists its catalogs.
        for (kind, heading) in [(VodKind::Movie, "Movies"), (VodKind::Show, "TV shows")] {
            let mut sources: Vec<String> = Vec::new();
            for item in titles.iter().filter(|v| v.kind == kind) {
                let from = if item.addon_base.is_empty() { String::new() } else { item.group.clone() };
                if !sources.contains(&from) {
                    sources.push(from);
                }
            }
            for from in sources {
                let items: Vec<VodItem> = titles.iter().filter(|v| v.kind == kind && (if from.is_empty() { v.addon_base.is_empty() } else { !v.addon_base.is_empty() && v.group == from })).cloned().collect();
                sections.push(Section::Titles { heading: heading.to_string(), source: from, items });
            }
        }
        let addons_pending = addons && (self.search_vod_query.to_lowercase() != query || self.search_vod_loading);
        if addons && self.search_vod_loading {
            sections.push(Section::Note("Searching your add-ons…".into()));
        } else if addons && self.search_vod_query.to_lowercase() != query {
            sections.push(Section::Note("Press OK to search your add-ons for movies and TV shows".into()));
        }
        if !found.programs.is_empty() {
            sections.push(Section::Programs(found.programs.clone()));
        }
        if sections.is_empty() && !addons_pending {
            sections.push(Section::Note("Nothing found".into()));
        }
        sections
    }

    fn search_results(&mut self, ui: &mut egui::Ui, t: &Theme, area: Rect, query: &str, chosen: Option<(usize, usize)>) {
        let now = util::now_ts();
        let found = self.search_found(query);
        let sections = self.search_sections(query, &found);
        self.search_cache = Some(found);

        // Which rows the remote can stop on, in order.
        let stops: Vec<usize> = sections.iter().enumerate().filter(|(_, s)| s.shape().is_some()).map(|(i, _)| i).collect();
        self.search_shape = stops.iter().map(|&i| sections[i].shape().unwrap_or((0, false))).collect();
        if self.search_cols.len() < stops.len() {
            self.search_cols.resize(stops.len(), 0);
        }
        if self.search_starts.len() < stops.len() {
            self.search_starts.resize(stops.len(), 0);
        }
        for (s, (count, _)) in self.search_shape.iter().enumerate() {
            self.search_cols[s] = self.search_cols[s].min(count.saturating_sub(1));
        }
        if self.search_section >= stops.len() {
            self.search_section = stops.len().saturating_sub(1);
        }
        let focus = if self.search_focus_list && !stops.is_empty() { Some((self.search_section, self.search_cols[self.search_section])) } else { None };

        // Where each row sits, before scrolling.
        let mut tops = Vec::with_capacity(sections.len());
        let mut y = 0.0;
        for section in &sections {
            tops.push(y);
            y += section.height() + SECTION_GAP;
        }
        let total = y;
        let view = area.height();
        // The page moves only when the remote moves, so the mouse wheel can still look around.
        if focus != self.search_focus_sig {
            self.search_focus_sig = focus;
            match focus {
                None => self.search_scroll = 0.0,
                Some((s, col)) => {
                    let i = stops[s];
                    let (lo, hi) = match &sections[i] {
                        Section::Programs(groups) => {
                            let (mut line_top, mut n) = (tops[i] + HEADING, 0);
                            let mut place = (line_top, line_top + PROGRAM_LINE);
                            for (_, list) in groups {
                                if col < n + list.len() {
                                    let at = line_top + (col - n) as f32 * PROGRAM_LINE;
                                    // The whole of the channel's tile comes into view with its first program.
                                    let tile_bottom = line_top + group_height(list.len());
                                    place = (if col == n { at - HEADING } else { at }, (at + PROGRAM_LINE).max(if col == n { tile_bottom } else { 0.0 }));
                                    break;
                                }
                                n += list.len();
                                line_top += group_height(list.len()) + PROGRAM_GROUP_GAP;
                            }
                            place
                        }
                        section => (tops[i], tops[i] + section.height()),
                    };
                    if lo < self.search_scroll {
                        self.search_scroll = lo;
                    } else if hi > self.search_scroll + view {
                        self.search_scroll = hi - view;
                    }
                }
            }
        }
        if ui.rect_contains_pointer(area) {
            self.search_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.search_scroll = self.search_scroll.clamp(0.0, (total - view).max(0.0));

        let painter = ui.painter_at(area);
        let mut play: Option<String> = None;
        let mut open: Option<(String, Program)> = None;
        let mut open_title: Option<VodItem> = None;
        let mut stop = 0usize;
        for (i, section) in sections.iter().enumerate() {
            let y = area.top() + tops[i] - self.search_scroll;
            let s = if section.shape().is_some() {
                stop += 1;
                Some(stop - 1)
            } else {
                None
            };
            if y > area.bottom() || y + section.height() < area.top() {
                continue;
            }
            let chosen_col = |s: Option<usize>| s.and_then(|s| focus.filter(|f| f.0 == s).map(|f| f.1));
            match section {
                Section::Note(text) => {
                    painter.text(Pos2::new(area.left(), y + 16.0), Align2::LEFT_CENTER, text, FontId::proportional(18.0), theme::TEXT_DIM);
                }
                Section::Channels(list) => {
                    let s = s.unwrap_or(0);
                    heading(&painter, area, y, "Channels", "", chosen_col(Some(s)).is_some());
                    let start = self.search_row_start(s, list.len(), area.width(), CARD_PITCH);
                    for (j, channel) in list.iter().enumerate().skip(start) {
                        let left = area.left() + (j - start) as f32 * CARD_PITCH;
                        if left > area.right() {
                            break;
                        }
                        let card = Rect::from_min_size(Pos2::new(left, y + HEADING), CARD);
                        let on = chosen_col(Some(s)) == Some(j);
                        self.channel_card(&painter, t, card, channel, on, now);
                        let response = ui.interact(card.intersect(area), ui.id().with(("search_channel", j)), tv::sense_click());
                        if response.clicked() || chosen == Some((s, j)) {
                            play = Some(channel.key.clone());
                        }
                    }
                }
                Section::Titles { heading: words, source, items } => {
                    let s = s.unwrap_or(0);
                    let from = if source.is_empty() { String::new() } else { format!("from {source}") };
                    heading(&painter, area, y, words, &from, chosen_col(Some(s)).is_some());
                    let start = self.search_row_start(s, items.len(), area.width(), POSTER_PITCH);
                    for (j, item) in items.iter().enumerate().skip(start) {
                        let left = area.left() + (j - start) as f32 * POSTER_PITCH;
                        if left > area.right() {
                            break;
                        }
                        let poster = Rect::from_min_size(Pos2::new(left, y + HEADING), POSTER);
                        let on = chosen_col(Some(s)) == Some(j);
                        self.title_poster(&painter, t, poster, item, on);
                        let response = ui.interact(poster.intersect(area), ui.id().with(("search_title", i, j)), tv::sense_click());
                        if response.clicked() || chosen == Some((s, j)) {
                            open_title = Some(item.clone());
                        }
                    }
                }
                Section::Programs(groups) => {
                    let s = s.unwrap_or(0);
                    let on_col = chosen_col(Some(s));
                    heading(&painter, area, y, "Programs", "", on_col.is_some());
                    // The details card shows the chosen program, or the first one.
                    let lines_right = (area.left() + PROGRAM_TILE.x + 32.0 + 550.0).min(area.right() - 340.0);
                    let mut details: Option<&Program> = None;
                    let mut line_top = y + HEADING;
                    let mut n = 0;
                    for (g, (channel, list)) in groups.iter().enumerate() {
                        let height = group_height(list.len());
                        let holds_focus = on_col.is_some_and(|c| c >= n && c < n + list.len());
                        if line_top < area.bottom() && line_top + height > area.top() {
                            let tile = Rect::from_min_size(Pos2::new(area.left(), line_top), PROGRAM_TILE);
                            self.program_channel_tile(&painter, t, tile, channel, holds_focus);
                            for (k, program) in list.iter().enumerate() {
                                let line = Rect::from_min_max(Pos2::new(tile.right() + 32.0, line_top + k as f32 * PROGRAM_LINE), Pos2::new(lines_right, line_top + k as f32 * PROGRAM_LINE + PROGRAM_LINE - 6.0));
                                let on = on_col == Some(n + k);
                                program_line(&painter, t, line, program, on, now);
                                let response = ui.interact(line.intersect(area), ui.id().with(("search_program", g, k)), tv::sense_click());
                                if response.clicked() || chosen == Some((s, n + k)) {
                                    open = Some((channel.key.clone(), program.clone()));
                                }
                            }
                        }
                        for (k, program) in list.iter().enumerate() {
                            if on_col == Some(n + k) || (on_col.is_none() && details.is_none()) {
                                details = Some(program);
                            }
                        }
                        n += list.len();
                        line_top += height + PROGRAM_GROUP_GAP;
                    }
                    if let Some(p) = details {
                        // It stays in view at the top while the list moves beneath it.
                        let card_top = (y + HEADING).max(area.top());
                        let card = Rect::from_min_max(Pos2::new(lines_right + 32.0, card_top), Pos2::new(area.right(), card_top + 400.0));
                        details_card(&painter, t, card, p);
                    }
                }
            }
        }

        if let Some(key) = play {
            // OK plays the channel full screen, and Back comes back here.
            // With "Stay on search screen" it plays in the picture beside the results, and OK again goes full screen.
            self.selected_channel = key.clone();
            self.actions.push(Action::Play(key));
            return;
        }
        // A title's page comes back to the same poster; the guide doesn't come back here.
        if open.is_some() {
            self.search_focus_list = false;
        }
        if let Some(title) = open_title {
            let text = self.search_text.trim().to_string();
            self.open_vod_result(title, &text);
            return;
        }
        if let Some((key, program)) = open {
            self.selected_channel = key;
            self.guide_start = half_hour_floor(program.start.max(now));
            self.selected_program = Some(program);
            self.guide_group = "All channels".into();
            self.view_dirty = true;
            self.menu_level = 0;
            self.screen = Screen::Guide;
        }
    }

    /// The first item shown in a row that runs across: it moves only as far as needed to keep the chosen one in view.
    fn search_row_start(&mut self, s: usize, count: usize, width: f32, pitch: f32) -> usize {
        let visible = ((width / pitch).floor() as usize).max(1);
        let col = self.search_cols.get(s).copied().unwrap_or(0);
        let mut start = self.search_starts.get(s).copied().unwrap_or(0);
        if col < start {
            start = col;
        } else if col >= start + visible {
            start = col + 1 - visible;
        }
        start = start.min(count.saturating_sub(visible));
        if let Some(slot) = self.search_starts.get_mut(s) {
            *slot = start;
        }
        start
    }

    /// A channel card: the logo, the name, what's on now in the accent colour, and how far through it is.
    fn channel_card(&mut self, painter: &egui::Painter, t: &Theme, card: Rect, channel: &Channel, on: bool, now: i64) {
        let card = if on { card.expand(4.0) } else { card };
        painter.rect_filled(card, Rounding::same(6.0), if on { selected_cell(t) } else { t.bg_light });
        let logo_box = Rect::from_min_max(card.min + Vec2::new(12.0, 8.0), Pos2::new(card.right() - 12.0, card.top() + 66.0));
        let address = self.channel_logo(channel);
        match self.image(&address) {
            Some(texture) => {
                painter.image(texture.id(), fit_rect(texture.size(), logo_box), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => placeholder_tile(painter, logo_box, &channel.name, t),
        }
        let text_box = card.shrink2(Vec2::new(10.0, 0.0));
        let name_font = theme::bold(17.0);
        let name = crate::emoji::truncate_to_width(painter.ctx(), &channel.name, &name_font, text_box.width());
        crate::emoji::text(&painter.with_clip_rect(card), Pos2::new(text_box.left(), card.top() + 82.0), Align2::LEFT_CENTER, &name, name_font, Color32::WHITE);
        let current = self.epg.for_channel(&channel.tvg_id, &channel.name).and_then(|list| list.iter().find(|p| p.start <= now && p.stop > now).cloned());
        if let Some(p) = current {
            let font = FontId::proportional(15.0);
            let title = crate::emoji::truncate_to_width(painter.ctx(), &p.title, &font, text_box.width());
            crate::emoji::text(&painter.with_clip_rect(card), Pos2::new(text_box.left(), card.top() + 103.0), Align2::LEFT_CENTER, &title, font, t.accent_light);
            let bar = Rect::from_min_size(Pos2::new(card.left(), card.bottom() - 3.0), Vec2::new(card.width(), 3.0));
            let done = ((now - p.start) as f32 / (p.stop - p.start).max(1) as f32).clamp(0.0, 1.0);
            painter.rect_filled(bar, Rounding::ZERO, Color32::from_gray(90));
            painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * done, bar.height())), Rounding::ZERO, t.accent_light);
        }
    }

    /// A movie's or show's poster with its title and year beneath, as Nuvio shows them.
    fn title_poster(&mut self, painter: &egui::Painter, t: &Theme, poster: Rect, item: &VodItem, on: bool) {
        match self.image_sized(&item.poster, 200, 300) {
            Some(texture) => rounded_picture(painter, &texture, poster, 8.0),
            None => placeholder_tile(painter, poster, &item.title, t),
        }
        if item.kind == VodKind::Movie && self.is_watched(&item.id, &item.id) {
            crate::ui_watched::watched_badge(painter, poster);
        }
        if on {
            painter.rect_stroke(poster.expand(2.5), Rounding::same(10.0), Stroke::new(2.7_f32, Color32::WHITE));
        }
        let font = FontId::proportional(15.0);
        let name = crate::emoji::truncate_to_width(painter.ctx(), &item.title, &font, POSTER_PITCH - 8.0);
        crate::emoji::text(painter, Pos2::new(poster.left(), poster.bottom() + 15.0), Align2::LEFT_CENTER, &name, font, if on { Color32::WHITE } else { Color32::from_gray(215) });
        if !item.year.is_empty() {
            painter.text(Pos2::new(poster.left(), poster.bottom() + 34.0), Align2::LEFT_CENTER, &item.year, FontId::proportional(13.0), theme::TEXT_DIM);
        }
    }

    /// The channel beside its programs: the logo with the name under it, outlined while one of its programs is chosen.
    fn program_channel_tile(&mut self, painter: &egui::Painter, t: &Theme, tile: Rect, channel: &Channel, holds_focus: bool) {
        if holds_focus {
            painter.rect_stroke(tile, Rounding::same(6.0), Stroke::new(1.5_f32, Color32::from_gray(150)));
        }
        let logo_box = Rect::from_min_max(tile.min + Vec2::new(16.0, 14.0), Pos2::new(tile.right() - 16.0, tile.top() + 84.0));
        let address = self.channel_logo(channel);
        match self.image(&address) {
            Some(texture) => {
                painter.image(texture.id(), fit_rect(texture.size(), logo_box), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => placeholder_tile(painter, logo_box, &channel.name, t),
        }
        let galley = crate::emoji::layout_rows(painter.ctx(), &channel.name, theme::bold(16.0), Color32::WHITE, tile.width() - 16.0, 2);
        let at = Pos2::new(tile.center().x - galley.size().x / 2.0, tile.top() + 92.0);
        crate::emoji::paint(painter, at, &galley);
    }
}

/// A row's heading, with "from <add-on>" beneath it in grey when there is one. Brighter while the remote is in the row.
fn heading(painter: &egui::Painter, area: Rect, y: f32, text: &str, from: &str, active: bool) {
    let color = if active { Color32::WHITE } else { theme::TEXT_DIM };
    let at = painter.text(Pos2::new(area.left(), y + 12.0), Align2::LEFT_CENTER, text, theme::bold(19.0), color);
    if !from.is_empty() {
        painter.text(Pos2::new(at.right() + 12.0, y + 13.0), Align2::LEFT_CENTER, from, FontId::proportional(15.0), Color32::from_gray(130));
    }
}

/// One program: its title, and its day and time beneath. The chosen one is a white pill with dark text.
fn program_line(painter: &egui::Painter, t: &Theme, line: Rect, p: &Program, on: bool, now: i64) {
    let (title_color, time_color) = if on {
        painter.rect_filled(line, Rounding::same(6.0), t.selection);
        (t.selection_text, t.selection_text.lerp_to_gamma(t.selection, 0.35))
    } else {
        (Color32::from_gray(225), theme::TEXT_DIM)
    };
    let inner = line.shrink2(Vec2::new(16.0, 0.0));
    let font = FontId::proportional(19.0);
    let title = crate::emoji::truncate_to_width(painter.ctx(), &p.title, &font, inner.width());
    crate::emoji::text(painter, Pos2::new(inner.left(), line.top() + 25.0), Align2::LEFT_CENTER, &title, font, title_color);
    let mut when = program_time(p);
    if p.start <= now && p.stop > now {
        when.push_str("  ·  On now");
    }
    painter.text(Pos2::new(inner.left(), line.top() + 52.0), Align2::LEFT_CENTER, when, FontId::proportional(15.0), time_color);
}

/// The chosen program's title, time and description, in a card at the right.
fn details_card(painter: &egui::Painter, t: &Theme, card: Rect, p: &Program) {
    let inner = card.shrink(20.0);
    let title = crate::emoji::layout_rows(painter.ctx(), &p.title, theme::bold(21.0), Color32::WHITE, inner.width(), 2);
    let mut y = inner.top();
    let title_height = title.size().y;
    let description = (!p.description.is_empty()).then(|| crate::emoji::layout_rows(painter.ctx(), &p.description.replace('\n', " "), FontId::proportional(16.0), theme::TEXT_DIM, inner.width(), 7));
    let height = 20.0 + title_height + 34.0 + description.as_ref().map(|d| d.size().y + 10.0).unwrap_or(0.0) + 20.0;
    painter.rect_filled(Rect::from_min_size(card.min, Vec2::new(card.width(), height)), Rounding::same(8.0), t.bg_light);
    crate::emoji::paint(painter, Pos2::new(inner.left(), y), &title);
    y += title_height + 8.0;
    painter.text(Pos2::new(inner.left(), y + 10.0), Align2::LEFT_CENTER, program_time(p), FontId::proportional(16.0), theme::TEXT_DIM);
    y += 34.0;
    if let Some(d) = description {
        crate::emoji::paint(painter, Pos2::new(inner.left(), y), &d);
    }
}

/// A microphone drawn from shapes: the head, the cradle around it, and the stand.
fn mic_icon(painter: &egui::Painter, c: Pos2, ink: Color32) {
    let stroke = Stroke::new(3.0_f32, ink);
    painter.rect_filled(Rect::from_center_size(c + Vec2::new(0.0, -6.0), Vec2::new(12.0, 22.0)), Rounding::same(6.0), ink);
    let arc: Vec<Pos2> = (0..=16).map(|i| {
        let a = std::f32::consts::PI * i as f32 / 16.0;
        c + Vec2::new(-11.0 * a.cos(), -2.0 + 11.0 * a.sin())
    }).collect();
    painter.add(egui::Shape::line(arc, stroke));
    painter.line_segment([c + Vec2::new(0.0, 9.0), c + Vec2::new(0.0, 16.0)], stroke);
}

impl App {
    /// The microphone button shows only on a TV that has voice input.
    fn search_has_mic(&mut self) -> bool {
        if !tv::INSIDE {
            return false;
        }
        *self.voice_available.get_or_insert_with(tv::has_voice)
    }

    /// Opens the TV's voice input; what's said fills the box and searches.
    fn search_listen(&mut self) {
        if !tv::ask_voice(VOICE_ID) {
            self.toast("Voice search isn't available on this TV");
        }
    }

    /// True when an add-on has a catalog that can be searched for movies or shows.
    fn search_addons_on(&self) -> bool {
        self.store.addons.iter().filter(|a| a.enabled).filter_map(|a| a.manifest.as_ref()).any(|m| m.catalogs.iter().any(|c| (c.kind == "movie" || c.kind == "series") && c.supports_search()))
    }

    /// Asks the add-ons for movies and shows.
    pub fn search_addons_for(&mut self, text: String) {
        if self.search_addons_on() && !text.trim().is_empty() {
            self.search_vod_query = text.trim().to_string();
            self.search_vod.clear();
            self.search_vod_addons(text.trim().to_string());
        }
    }

    /// Movies and shows whose titles match: the provider's library, as typed, then the add-ons' answer once sent.
    /// A provider title an add-on also found is listed once, as the add-on's (its page offers the provider's copy).
    fn search_titles_for(&mut self, query: &str) -> Vec<VodItem> {
        let from_addons: &[VodItem] = if self.search_vod_query.to_lowercase() == query { &self.search_vod } else { &[] };
        // Looking through a large library is too slow to repeat on every frame.
        let size: usize = self.store.playlists.iter().map(|p| p.vod.len()).sum();
        let key = format!("{query}|{}|{size}|{}|{}", self.sample_mode, from_addons.len(), from_addons.first().map(|v| v.id.as_str()).unwrap_or(""));
        if key == self.search_titles_key {
            return self.search_titles.clone();
        }
        let library: Vec<VodItem> = if self.sample_mode {
            sample_vod()
        } else {
            self.store.playlists.iter().filter(|p| p.enabled_vod).flat_map(|p| p.vod.iter()).filter(|v| v.title.to_lowercase().contains(query)).cloned().collect()
        };
        let mut found = Vec::new();
        for kind in [VodKind::Movie, VodKind::Show] {
            found.extend(library.iter().filter(|v| v.kind == kind && v.title.to_lowercase().contains(query)).take(25).cloned());
        }
        let ident = |v: &VodItem| {
            let (name, year) = crate::vodmatch::clean_title(&v.title);
            (v.kind, v.tmdb_id, crate::vodmatch::title_key(&name), year.or_else(|| crate::vodmatch::year_of(&v.year)))
        };
        let addon_ids: Vec<_> = from_addons.iter().map(ident).collect();
        let same = |a: &(VodKind, Option<u64>, String, Option<u32>), b: &(VodKind, Option<u64>, String, Option<u32>)| {
            a.0 == b.0
                && match (a.1, b.1) {
                    (Some(x), Some(y)) => x == y,
                    _ => a.2 == b.2 && matches!((a.3, b.3), (Some(x), Some(y)) if x.abs_diff(y) <= 1),
                }
        };
        let mut out: Vec<VodItem> = found.into_iter().filter(|p| { let id = ident(p); !addon_ids.iter().any(|a| same(&id, a)) }).collect();
        out.extend(from_addons.iter().cloned());
        self.search_titles_key = key;
        self.search_titles = out;
        self.search_titles.clone()
    }
}
