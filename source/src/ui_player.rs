//! The full-screen player on a TV: the video fills the screen, with the info panel, channels list and
//! menu drawn over it, each following its page under Settings > Appearance > Player.

use crate::app::*;
use crate::model::Channel;
use crate::options::step_seconds;
use crate::theme::{self, Theme};
use crate::tv::{self, VideoState};
use crate::ui_guide::{range_text, truncate};
use crate::ui_menu::{ordered, MENU_BUTTONS};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};

const LIST_WIDTH: f32 = 400.0;
const LIST_ROW: f32 = 62.0;

/// Where each picture of a multiview sits: one, two side by side, or a grid of four.
pub fn multiview_rect(screen: Rect, index: usize, total: usize) -> Rect {
    if total <= 1 {
        return screen;
    }
    let half = screen.size() / 2.0;
    let column = (index % 2) as f32;
    let row = (index / 2) as f32;
    let top = if total == 2 { screen.top() + half.y / 2.0 } else { screen.top() + row * half.y };
    Rect::from_min_size(Pos2::new(screen.left() + column * half.x, top), half)
}

/// A clock-style time, for movie positions.
fn clock(ms: i64) -> String {
    let seconds = ms.max(0) / 1000;
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

use crate::ui_osd::size_label;

impl App {
    fn scrim(&self, t: &Theme) -> Color32 {
        // "User interface transparency": 0 is solid, 100 is see-through.
        let percent: f32 = self.opt("ui_alpha").parse().unwrap_or(50.0);
        let alpha = ((100.0 - percent) / 100.0 * 255.0).clamp(0.0, 255.0) as u8;
        Color32::from_rgba_unmultiplied(t.bg_dark.r(), t.bg_dark.g(), t.bg_dark.b(), alpha.max(70))
    }

    pub fn player_screen_tv(&mut self, ctx: &egui::Context, t: &Theme) {
        let now = ctx.input(|i| i.time);
        let status = tv::status(self.audio_slot);
        let live = self.player_live;
        let multi = self.player_slots > 1;

        if self.subs_panel.is_some() {
            self.subs_panel_keys(ctx);
        } else if self.player_choice.is_some() {
            self.player_choice_keys(ctx);
        } else if self.channel_list_open {
            self.channel_list_keys(ctx);
        } else if self.player_keys(ctx, &status, now, live, multi) {
            return;
        }
        // Continue watching keeps the place of what On-Demand plays.
        if !live && !multi {
            self.od_track(&status, now);
        }
        if !live && status.state == VideoState::Ended {
            self.leave_player();
            return;
        }

        egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| {
            let screen = ui.max_rect();
            let total = self.player_slots.max(1);
            for slot in 0..total {
                let mut rect = multiview_rect(screen, slot, total);
                // "Animated transition": the picture grows out of the guide's tile.
                if slot == 0 && self.video_anim_start > 0.0 {
                    let progress = ((now - self.video_anim_start) / 0.2) as f32;
                    if let (true, Some(tile)) = (progress < 1.0, self.tile_rect) {
                        rect = tile.lerp_towards(&rect, progress.max(0.0));
                        ctx.request_repaint();
                    } else {
                        self.video_anim_start = 0.0;
                    }
                }
                tv::set_rect(slot, tv::rect_in_pixels(ctx, rect));
            }
            let painter = ui.painter().clone();
            if status.state == VideoState::Loading && self.flag("black_switch") && !multi {
                painter.rect_filled(screen, Rounding::ZERO, Color32::BLACK);
            }
            if multi {
                // A thin outline shows which picture the sound is coming from.
                let active = multiview_rect(screen, self.audio_slot, total);
                painter.rect_stroke(active.shrink(2.0), Rounding::ZERO, egui::Stroke::new(3.0_f32, t.accent));
            }
            match status.state {
                VideoState::Loading => {
                    // A live channel that lost its stream says it's reconnecting, or when it tries again.
                    painter.text(screen.center(), Align2::CENTER_CENTER, status.loading_text(), FontId::proportional(24.0), Color32::WHITE);
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                VideoState::Failed => {
                    let message = format!("This couldn't be played: {}", status.error);
                    painter.text(screen.center(), Align2::CENTER_CENTER, message, FontId::proportional(24.0), Color32::WHITE);
                }
                _ => {}
            }
            if self.osd_showing(now) && !self.channel_list_open && !multi {
                // OK's overlay; it has its own date along the top.
                self.osd_draw(ui, t, screen, &status);
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else if !live && !multi {
                self.vp_draw(ui, t, screen, &status, now);
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
            } else {
                self.player_clock(&painter, screen);
                if (self.osd_until > now || (status.paused && !live)) && !self.channel_list_open {
                    self.player_band(ui, t, screen, &status, now);
                    ctx.request_repaint_after(std::time::Duration::from_millis(500));
                }
            }
            if self.channel_list_open {
                self.channel_list(ui, t, screen);
            }
            if self.player_choice.is_some() {
                self.player_choice_list(ui, t, screen);
            }
            if self.subs_panel.is_some() {
                self.subs_panel_draw(ui, t, screen);
            }
        });
    }

    /// The keys when no list is open. True when the player was left.
    fn player_keys(&mut self, ctx: &egui::Context, status: &tv::VideoStatus, now: f64, live: bool, multi: bool) -> bool {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let back = pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);
        let (left, right) = (pressed(egui::Key::ArrowLeft), pressed(egui::Key::ArrowRight));
        let (up, down) = (pressed(egui::Key::ArrowUp), pressed(egui::Key::ArrowDown));
        let (page_up, page_down) = (pressed(egui::Key::PageUp), pressed(egui::Key::PageDown));
        let enter = pressed(egui::Key::Enter);
        let timeout = self.panels_timeout();

        // A movie or episode has its own controls, laid out after Nuvio's player.
        if !live && !multi {
            return self.vp_keys(ctx, status, now);
        }

        // While OK's overlay shows, the keys move around it.
        if !multi && self.osd_showing(now) {
            self.osd_keys(ctx, now);
            return self.screen != Screen::Player;
        }

        // Left steps back as it does everywhere, except in a movie or replay, where it rewinds.
        if back || (left && live) {
            self.leave_player();
            return true;
        }
        // A long press of OK goes straight to the bar of player buttons.
        if pressed(egui::Key::M) && !multi {
            self.osd_open(2, now);
            return false;
        }
        if multi {
            if up || down {
                let total = self.player_slots;
                self.audio_slot = if up { (self.audio_slot + total - 1) % total } else { (self.audio_slot + 1) % total };
                tv::set_audio(self.audio_slot);
            }
        } else if live {
            if up || page_up {
                self.step_channel(-1);
                self.osd_full = false;
                self.osd_until = now + timeout;
            } else if down || page_down {
                self.step_channel(1);
                self.osd_full = false;
                self.osd_until = now + timeout;
            }
            // OK brings up the overlay.
            if enter {
                self.osd_open(0, now);
            }
            // Right goes back to the previous channel, and pressed again returns to this one.
            if right && !self.previous_channel.is_empty() && self.previous_channel != self.playing {
                self.actions.push(Action::Play(self.previous_channel.clone()));
                self.osd_full = false;
                self.osd_until = now + timeout;
            }
        } else {
            if left || right {
                let step = step_seconds(&self.opt(if left { "skip_back" } else { "skip_fwd" })) * 1000;
                tv::seek_by(if left { -step } else { step });
                self.osd_until = now + timeout;
            }
            if pressed(egui::Key::F8) || pressed(egui::Key::F9) {
                let rewind = pressed(egui::Key::F8);
                let step = step_seconds(&self.opt(if rewind { "skip_rw" } else { "skip_ff" })) * 1000;
                tv::seek_by(if rewind { -step } else { step });
                self.osd_until = now + timeout;
            }
            if enter || pressed(egui::Key::Space) {
                tv::toggle_pause();
                self.osd_until = now + timeout;
            }
            if up || down {
                self.osd_until = now + timeout;
            }
        }
        let _ = status;
        false
    }

    fn player_clock(&self, painter: &egui::Painter, screen: Rect) {
        if !self.flag("clock_on") {
            return;
        }
        let size = match self.opt("clock_size").as_str() {
            "Small" => 20.0,
            "Large" => 40.0,
            _ => 28.0,
        };
        let alpha = match self.opt("clock_alpha").as_str() {
            "Low" => 230,
            "High" => 90,
            _ => 160,
        };
        let text = chrono::Local::now().format("%-I:%M %p").to_string();
        let margin = 32.0;
        let (pos, align) = match self.opt("clock_pos").as_str() {
            "Top left" => (screen.left_top() + Vec2::new(margin, margin), Align2::LEFT_TOP),
            "Bottom left" => (screen.left_bottom() + Vec2::new(margin, -margin), Align2::LEFT_BOTTOM),
            "Bottom right" => (screen.right_bottom() + Vec2::new(-margin, -margin), Align2::RIGHT_BOTTOM),
            _ => (screen.right_top() + Vec2::new(-margin, margin), Align2::RIGHT_TOP),
        };
        painter.text(pos, align, text, FontId::proportional(size), Color32::from_white_alpha(alpha));
    }

    fn player_band(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect, status: &tv::VideoStatus, now: f64) {
        let switching = now - self.switched_at < self.panels_timeout();
        let channel = self.player_channel();
        let program = channel.as_ref().and_then(|c| self.now_program(c));
        let show_desc = self.player_live && self.flag("info_desc") && (switching || !self.flag("info_desc_switch"));
        // A channel gets a banner: the overlay's info block, with the description.
        if self.player_live {
            let at_top = switching && !self.flag("info_bottom");
            self.osd_banner(ui, t, screen, status, at_top, show_desc);
            return;
        }
        let description = program.as_ref().map(|p| p.description.replace('\n', " ")).filter(|d| show_desc && !d.is_empty());
        let height = if description.is_some() { 210.0 } else { 150.0 };
        // The panel shows at the top while switching channels, unless the setting keeps it at the bottom.
        let at_top = switching && self.player_live && !self.flag("info_bottom");
        let band = if at_top {
            Rect::from_min_size(screen.min, Vec2::new(screen.width(), height))
        } else {
            Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - height), screen.max)
        };
        let card = self.flag("info_card");
        let band = if card { band.shrink(20.0) } else { band };
        let painter = ui.painter_at(band.expand(1.0));
        painter.rect_filled(band, Rounding::same(if card { 12.0 } else { 0.0 }), self.scrim(t));
        let x = band.left() + 48.0;
        let right = band.right() - 48.0;
        let top = band.top();

        let title = if self.player_live {
            channel.as_ref().map(|c| self.shown_name(&c.name)).unwrap_or_else(|| self.now_playing.clone())
        } else {
            self.now_playing.clone()
        };
        crate::emoji::text(&painter, Pos2::new(x, top + 34.0), Align2::LEFT_CENTER, &truncate(&title, 48), theme::bold(27.0), Color32::WHITE);
        if self.store.settings.show_clock {
            let format = if self.flag("info_date") { "%a, %b %-d, %-I:%M %p" } else { "%-I:%M %p" };
            painter.text(Pos2::new(right, top + 34.0), Align2::RIGHT_CENTER, chrono::Local::now().format(format).to_string(), FontId::proportional(20.0), t.accent_light);
        }

        let row = top + 76.0;
        let mut after = x;
        if self.player_live {
            if let Some(p) = &program {
                let at = crate::emoji::text(&painter, Pos2::new(x, row), Align2::LEFT_CENTER, &format!("{}   {}", truncate(&p.title, 44), range_text(p.start, p.stop)), FontId::proportional(20.0), theme::TEXT_DIM);
                let time = util::now_ts();
                after = at.right() + 24.0;
                if p.start <= time && time < p.stop {
                    let done = (time - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                    self.player_bar(&painter, t, Pos2::new(after, row), (right - after).max(0.0), done);
                }
            } else {
                painter.text(Pos2::new(x, row), Align2::LEFT_CENTER, "No program information", FontId::proportional(20.0), theme::TEXT_DIM);
            }
        } else {
            let mark = if status.paused { "Paused   " } else { "" };
            let times = if status.duration_ms > 0 { format!("{mark}{} / {}", clock(status.position_ms), clock(status.duration_ms)) } else { format!("{mark}{}", clock(status.position_ms)) };
            let at = painter.text(Pos2::new(x, row), Align2::LEFT_CENTER, times, FontId::proportional(20.0), theme::TEXT_DIM);
            if status.duration_ms > 0 {
                let done = status.position_ms as f32 / status.duration_ms as f32;
                after = at.right() + 24.0;
                self.player_bar(&painter, t, Pos2::new(after, row), (right - after).max(0.0), done);
            }
        }

        // The small line: which playlist and group, and what the picture is.
        let mut parts = Vec::new();
        if self.flag("info_names") {
            if let Some(c) = &channel {
                if let Some(p) = self.store.playlists.iter().find(|p| p.id == c.playlist_id) {
                    parts.push(p.name.clone());
                }
                parts.push(c.group.clone());
            }
        }
        if self.flag("info_media") && status.height > 0 {
            parts.push(if self.flag("info_res") { format!("{}x{}", status.width, status.height) } else { size_label(status.height).to_string() });
            if status.fps > 0 {
                parts.push(format!("{} FPS", status.fps));
            }
        }
        if !parts.is_empty() {
            painter.text(Pos2::new(x, top + 110.0), Align2::LEFT_CENTER, parts.join("  ·  "), FontId::proportional(17.0), theme::TEXT_DIM);
        }
        if let Some(text) = description {
            let galley = painter.layout(text, FontId::proportional(18.0), theme::TEXT_DIM, (right - x).max(40.0));
            painter.with_clip_rect(Rect::from_min_max(Pos2::new(x, top + 128.0), Pos2::new(right, band.bottom() - 8.0))).galley(Pos2::new(x, top + 130.0), galley, theme::TEXT_DIM);
        }
        let _ = after;
    }

    fn player_bar(&self, painter: &egui::Painter, t: &Theme, start: Pos2, width: f32, done: f32) {
        let bar = Rect::from_min_size(start - Vec2::new(0.0, 2.0), Vec2::new(width, 4.0));
        painter.rect_filled(bar, Rounding::same(2.0), t.bg_light);
        painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(width * done.clamp(0.0, 1.0), 4.0)), Rounding::same(2.0), t.accent);
    }

    // --- The channels list ---

    /// What the list shows, in order: its buttons, then channels or recent channels.
    fn channel_list_entries(&self) -> Vec<(String, Option<Channel>)> {
        let mut out = Vec::new();
        if self.flag("hist_tv_btn") {
            out.push(("TV guide".to_string(), None));
        }
        if self.flag("hist_btn") {
            out.push(("History".to_string(), None));
        }
        if self.channel_list_recent {
            for key in &self.store.recent {
                if let Some(c) = self.store.find_channel(key) {
                    out.push((c.name.clone(), Some(c.clone())));
                }
            }
        } else {
            for c in &self.view_channels {
                out.push((c.name.clone(), Some(c.clone())));
            }
        }
        out
    }

    pub fn open_channel_list(&mut self) {
        self.channel_list_open = true;
        self.channel_list_recent = false;
        let entries = self.channel_list_entries();
        self.channel_list_cursor = entries.iter().position(|(_, c)| c.as_ref().is_some_and(|c| c.key == self.playing)).unwrap_or(0);
    }

    fn channel_list_keys(&mut self, ctx: &egui::Context) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
            self.channel_list_open = false;
            return;
        }
        let entries = self.channel_list_entries();
        if pressed(egui::Key::ArrowRight) {
            self.channel_list_recent = !self.channel_list_recent;
            self.channel_list_cursor = 0;
            return;
        }
        let moved = if pressed(egui::Key::ArrowUp) {
            self.channel_list_cursor = self.channel_list_cursor.saturating_sub(1);
            true
        } else if pressed(egui::Key::ArrowDown) {
            self.channel_list_cursor = (self.channel_list_cursor + 1).min(entries.len().saturating_sub(1));
            true
        } else {
            false
        };
        let autoplay = moved && self.flag("ov_autoplay");
        if pressed(egui::Key::Enter) || autoplay {
            let Some((label, channel)) = entries.get(self.channel_list_cursor).cloned() else { return };
            match channel {
                Some(channel) => {
                    if channel.key != self.playing {
                        self.actions.push(Action::Play(channel.key));
                    } else if !autoplay {
                        self.channel_list_open = false;
                    }
                    if !autoplay && !self.flag("ov_stay") {
                        self.channel_list_open = false;
                    }
                }
                None if autoplay => {}
                None => {
                    self.channel_list_open = false;
                    self.player_return = Screen::Guide;
                    if label == "History" {
                        self.guide_group = "History".into();
                        self.view_dirty = true;
                    }
                    self.menu_level = 0;
                    self.screen = Screen::Guide;
                }
            }
        }
    }

    fn channel_list(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect) {
        let entries = self.channel_list_entries();
        let panel = Rect::from_min_size(screen.min, Vec2::new(LIST_WIDTH, screen.height()));
        let painter = ui.painter_at(panel);
        painter.rect_filled(panel, Rounding::ZERO, self.scrim(t));
        let visible = (screen.height() / LIST_ROW) as usize;
        let first = self.channel_list_cursor.saturating_sub(visible / 2).min(entries.len().saturating_sub(visible));
        let (programs, highlight, dim) = (self.flag("ov_programs"), self.flag("list_highlight"), self.flag("list_dim"));
        let time = util::now_ts();
        for (row, (label, channel)) in entries.iter().enumerate().skip(first).take(visible + 1) {
            let area = Rect::from_min_size(Pos2::new(10.0, screen.top() + (row - first) as f32 * LIST_ROW + 6.0), Vec2::new(LIST_WIDTH - 20.0, LIST_ROW - 4.0));
            let on = row == self.channel_list_cursor;
            if on {
                painter.rect_filled(area, Rounding::same(8.0), t.selection);
            }
            let text = if on { t.selection_text } else { Color32::WHITE };
            let Some(channel) = channel else {
                crate::emoji::text(&painter, area.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(20.0), text);
                continue;
            };
            let name = self.shown_name(&channel.name);
            let showing_name = !self.channel_list_recent || self.flag("recent_names");
            let line = if showing_name { format!("{}  {}", channel.number, truncate(&name, 28)) } else { channel.number.to_string() };
            let program = self.now_program(channel);
            let upper = if programs && program.is_some() { area.center().y - 11.0 } else { area.center().y };
            painter.text(Pos2::new(area.left() + 16.0, upper), Align2::LEFT_CENTER, line, FontId::proportional(19.0), if channel.key == self.playing && !on { t.accent } else { text });
            if let (true, Some(p)) = (programs, &program) {
                let color = if on {
                    t.selection_text
                } else if highlight {
                    t.accent_light
                } else if dim && p.stop <= time {
                    Color32::from_gray(110)
                } else {
                    theme::TEXT_DIM
                };
                crate::emoji::text(&painter, Pos2::new(area.left() + 16.0, area.center().y + 12.0), Align2::LEFT_CENTER, &truncate(&p.title, 36), FontId::proportional(15.0), color);
            }
        }
        // The chosen channel's details, beside the list.
        if self.flag("ov_desc") {
            if let Some((_, Some(channel))) = entries.get(self.channel_list_cursor) {
                if let Some(p) = self.now_program(channel) {
                    let side = Rect::from_min_size(Pos2::new(LIST_WIDTH, screen.bottom() - 170.0), Vec2::new(screen.width() - LIST_WIDTH, 170.0));
                    let painter = ui.painter_at(side);
                    painter.rect_filled(side, Rounding::ZERO, self.scrim(t));
                    crate::emoji::text(&painter, side.left_top() + Vec2::new(32.0, 30.0), Align2::LEFT_CENTER, &truncate(&p.title, 50), theme::bold(22.0), Color32::WHITE);
                    painter.text(side.left_top() + Vec2::new(32.0, 62.0), Align2::LEFT_CENTER, range_text(p.start, p.stop), FontId::proportional(18.0), theme::TEXT_DIM);
                    let galley = painter.layout(p.description.replace('\n', " "), FontId::proportional(17.0), theme::TEXT_DIM, side.width() - 64.0);
                    painter.galley(side.left_top() + Vec2::new(32.0, 80.0), galley, theme::TEXT_DIM);
                }
            }
        }
    }

    // --- The menu ---

    pub fn visible_buttons(&self) -> Vec<(String, String)> {
        let all: Vec<String> = MENU_BUTTONS.iter().map(|(k, _)| k.to_string()).collect();
        ordered(&self.opt("menu_order"), &all)
            .into_iter()
            .filter(|key| self.flag(&format!("menu_{key}")))
            .filter_map(|key| MENU_BUTTONS.iter().find(|(k, _)| *k == key).map(|(k, l)| (k.to_string(), l.to_string())))
            // There's no way yet to delay a stream's sound in this player, so that button isn't offered.
            .filter(|(key, _)| key != "offset")
            .collect()
    }

    pub fn player_button(&mut self, key: &str) {
        self.player_menu_open = false;
        let playing = self.playing.clone();
        match key {
            "search" => {
                self.leave_player();
                self.rail_go("Search");
            }
            "channels" => self.open_channel_list(),
            "recordings" => {
                if !playing.is_empty() {
                    self.actions.push(Action::RecordNow(playing));
                }
            }
            "multiview" => {
                if !playing.is_empty() {
                    self.actions.push(Action::ToggleMultiview(playing));
                }
            }
            "pip" => tv::enter_pip(),
            "video" | "audio" | "captions" => {
                let options = tv::tracks(key);
                if options.is_empty() {
                    self.toast("There's only one choice for this stream");
                } else {
                    self.player_choice = Some((key.to_string(), options, 0));
                }
            }
            "display" => {
                let options: Vec<(String, String)> = ["Fit", "Fill", "Zoom"].iter().map(|m| (m.to_string(), m.to_string())).collect();
                let at = options.iter().position(|(_, v)| *v == self.display_mode).unwrap_or(0);
                self.player_choice = Some(("display".to_string(), options, at));
            }
            "sleep" => {
                let options: Vec<(String, String)> = [("Off", "0"), ("15 min", "15"), ("30 min", "30"), ("1 h", "60"), ("1 h 30 min", "90"), ("2 h", "120")].iter().map(|(l, v)| (l.to_string(), v.to_string())).collect();
                self.player_choice = Some(("sleep".to_string(), options, 0));
            }
            "favorite" => {
                if !playing.is_empty() {
                    self.actions.push(Action::ToggleFavorite(playing));
                }
            }
            "options" => {
                if let Some(channel) = self.player_channel() {
                    let program = self.now_program(&channel);
                    self.ask_channel_menu(channel, program);
                }
            }
            _ => {}
        }
    }

    fn player_choice_keys(&mut self, ctx: &egui::Context) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let Some((kind, options, mut at)) = self.player_choice.clone() else { return };
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
            self.player_choice = None;
            return;
        }
        if pressed(egui::Key::ArrowUp) {
            at = at.saturating_sub(1);
        }
        if pressed(egui::Key::ArrowDown) {
            at = (at + 1).min(options.len().saturating_sub(1));
        }
        if pressed(egui::Key::Enter) {
            self.player_choice = None;
            let value = options.get(at).map(|(_, v)| v.clone()).unwrap_or_default();
            match kind.as_str() {
                "display" => {
                    tv::set_display_mode(&value);
                    self.display_mode = value;
                }
                "sleep" => {
                    let minutes: i64 = value.parse().unwrap_or(0);
                    self.sleep_until = if minutes > 0 { util::now_ts() + minutes * 60 } else { 0 };
                }
                "subs" => {
                    self.vp_choose_subtitle(&value);
                }
                "more" => self.player_button(&value),
                _ => tv::select_track(&kind, &value),
            }
            return;
        }
        self.player_choice = Some((kind, options, at));
    }

    /// A choice in the player (subtitles, audio, video, display, sleep), as a panel down the right side.
    fn player_choice_list(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect) {
        let Some((kind, options, at)) = self.player_choice.clone() else { return };
        let title = match kind.as_str() {
            "subs" | "captions" => "Subtitles",
            "audio" => "Audio",
            "video" => "Video quality",
            "display" => "Display mode",
            "sleep" => "Sleep timer",
            "more" => "More",
            _ => "",
        };
        let panel = Rect::from_min_max(Pos2::new(screen.right() - 460.0, screen.top()), screen.max);
        let painter = ui.painter_at(panel);
        painter.rect_filled(panel, Rounding::ZERO, Color32::from_rgba_unmultiplied(18, 18, 20, 245));
        painter.text(panel.left_top() + Vec2::new(32.0, 54.0), Align2::LEFT_CENTER, title, theme::bold(24.0), Color32::WHITE);
        let top = panel.top() + 96.0;
        let fits = ((panel.bottom() - top - 16.0) / 58.0).floor().max(1.0) as usize;
        let first = at.saturating_sub(fits.saturating_sub(1));
        for (i, (label, _)) in options.iter().enumerate().skip(first).take(fits) {
            let area = Rect::from_min_size(Pos2::new(panel.left() + 14.0, top + (i - first) as f32 * 58.0), Vec2::new(panel.width() - 28.0, 54.0));
            let on = i == at;
            if on {
                painter.rect_filled(area, Rounding::same(8.0), t.selection);
            }
            painter.with_clip_rect(area).text(area.left_center() + Vec2::new(18.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(19.0), if on { t.selection_text } else { Color32::WHITE });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Rect {
        Rect::from_min_size(Pos2::ZERO, Vec2::new(1280.0, 720.0))
    }

    #[test]
    fn a_single_picture_fills_the_screen() {
        assert_eq!(multiview_rect(screen(), 0, 1), screen());
    }

    #[test]
    fn two_pictures_sit_side_by_side_in_the_middle() {
        let second = multiview_rect(screen(), 1, 2);
        assert_eq!(second.min, Pos2::new(640.0, 180.0));
        assert_eq!(second.size(), Vec2::new(640.0, 360.0));
    }

    #[test]
    fn four_pictures_make_a_grid() {
        assert_eq!(multiview_rect(screen(), 3, 4).min, Pos2::new(640.0, 360.0));
    }

    #[test]
    fn times_read_like_a_clock() {
        assert_eq!(clock(61_000), "1:01");
        assert_eq!(clock(3_725_000), "1:02:05");
    }

    #[test]
    fn picture_sizes_get_labels() {
        assert_eq!(size_label(1080), "FHD");
        assert_eq!(size_label(720), "HD");
        assert_eq!(size_label(480), "SD");
    }
}
