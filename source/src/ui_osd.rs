//! The overlay over a playing channel: OK shows it, and it hides 5 seconds
//! (the "Panels timeout") after the last key. It has three levels:
//! - the middle one: the channel's logo and program, a progress bar, and tiles for TV guide, History,
//!   recent channels and Clear;
//! - Up: the playback controls;
//! - Down: the bar of player buttons (Search, Channels list, Recordings and so on).
//! The banner shown while switching channels uses the same info block, with the description.

use crate::app::*;
use crate::model::{Channel, Program};
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_guide::{fit_rect, placeholder_tile, range_text, truncate};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};

/// Sizes in this app's units, where 1920×1080 is 1280×720.
const LEFT: f32 = 53.3;
const TEXT_X: f32 = 240.0;
const RIGHT_EDGE: f32 = 53.3;
const TITLE: f32 = 26.7;
const LINE: f32 = 19.3;
const TILE: Vec2 = Vec2::new(157.3, 120.0);
const TILE_PITCH: f32 = 168.0;
const BAR_PITCH: f32 = 141.3;
const CONTROL_PITCH: f32 = 69.3;

#[derive(Clone)]
enum Tile {
    Guide,
    History,
    Recent(Channel),
    Clear,
}

#[derive(Clone, Copy, PartialEq)]
enum Control {
    Previous,
    Rewind,
    Pause,
    Forward,
    Next,
    Record,
}

const CONTROLS: [Control; 6] = [Control::Previous, Control::Rewind, Control::Pause, Control::Forward, Control::Next, Control::Record];

/// A shade from one color at the top to another at the bottom.
fn gradient(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
}

fn line(painter: &egui::Painter, points: &[Pos2], color: Color32, width: f32) {
    painter.add(Shape::line(points.to_vec(), Stroke::new(width, color)));
}

fn triangle(painter: &egui::Painter, a: Pos2, b: Pos2, c: Pos2, color: Color32) {
    painter.add(Shape::convex_polygon(vec![a, b, c], color, Stroke::NONE));
}

/// The small drawings on the bar of player buttons, about 24 units across.
fn bar_icon(painter: &egui::Painter, key: &str, c: Pos2, color: Color32) {
    let stroke = Stroke::new(2.2_f32, color);
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    match key {
        "search" => {
            painter.circle_stroke(at(-2.5, -2.5), 7.0, Stroke::new(2.6_f32, color));
            line(painter, &[at(2.5, 2.5), at(9.5, 9.5)], color, 3.0);
        }
        "channels" => {
            for y in [-7.0, 0.0, 7.0] {
                painter.circle_filled(at(-9.0, y), 1.6, color);
                line(painter, &[at(-5.0, y), at(10.0, y)], color, 2.2);
            }
        }
        "recordings" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(26.0, 18.0)), Rounding::same(2.0), stroke);
            painter.text(c, Align2::CENTER_CENTER, "DVR", theme::bold(8.5), color);
        }
        "multiview" => {
            for (x, y) in [(-5.5, -5.5), (5.5, -5.5), (-5.5, 5.5), (5.5, 5.5)] {
                painter.rect_stroke(Rect::from_center_size(at(x, y), Vec2::splat(8.0)), Rounding::same(1.0), Stroke::new(1.8_f32, color));
            }
        }
        "pip" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(26.0, 20.0)), Rounding::same(2.0), stroke);
            painter.rect_filled(Rect::from_min_size(at(1.0, -6.0), Vec2::new(8.0, 6.0)), Rounding::ZERO, color);
        }
        "video" => {
            painter.rect_filled(Rect::from_center_size(at(-3.0, 0.0), Vec2::new(17.0, 14.0)), Rounding::same(2.0), color);
            triangle(painter, at(6.0, 0.0), at(12.0, -6.0), at(12.0, 6.0), color);
        }
        "audio" => {
            painter.rect_filled(Rect::from_center_size(at(-8.0, 0.0), Vec2::new(5.0, 8.0)), Rounding::ZERO, color);
            triangle(painter, at(-6.0, 0.0), at(1.0, -8.0), at(1.0, 8.0), color);
            painter.rect_filled(Rect::from_min_max(at(-6.0, -4.0), at(1.0, 4.0)), Rounding::ZERO, color);
            line(painter, &[at(5.0, -4.0), at(7.0, 0.0), at(5.0, 4.0)], color, 2.0);
            line(painter, &[at(8.5, -8.0), at(11.5, 0.0), at(8.5, 8.0)], color, 2.0);
        }
        "offset" => {
            triangle(painter, at(-12.0, 0.0), at(-6.0, -5.0), at(-6.0, 5.0), color);
            triangle(painter, at(12.0, 0.0), at(6.0, -5.0), at(6.0, 5.0), color);
            painter.circle_filled(c, 3.0, color);
        }
        "captions" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(26.0, 20.0)), Rounding::same(3.0), stroke);
            painter.text(c, Align2::CENTER_CENTER, "CC", theme::bold(10.0), color);
        }
        "display" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(26.0, 18.0)), Rounding::same(2.0), stroke);
            line(painter, &[at(-8.0, -1.0), at(-8.0, -5.0), at(-4.0, -5.0)], color, 1.8);
            line(painter, &[at(8.0, 1.0), at(8.0, 5.0), at(4.0, 5.0)], color, 1.8);
        }
        "sleep" => {
            painter.circle_stroke(c, 10.0, stroke);
            line(painter, &[at(0.0, -6.0), at(0.0, 0.0), at(5.0, 3.0)], color, 2.0);
        }
        "favorite" => {
            let points: Vec<Pos2> = (0..10)
                .map(|i| {
                    let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
                    let radius = if i % 2 == 0 { 11.0 } else { 4.6 };
                    c + Vec2::new(angle.cos(), angle.sin()) * radius
                })
                .collect();
            painter.add(Shape::closed_line(points, Stroke::new(2.0_f32, color)));
        }
        _ => {
            for x in [-8.0, 0.0, 8.0] {
                painter.circle_filled(at(x, 0.0), 2.6, color);
            }
        }
    }
}

/// The playback controls' drawings.
fn control_icon(painter: &egui::Painter, control: Control, c: Pos2, color: Color32, paused: bool) {
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    match control {
        Control::Previous => {
            painter.rect_filled(Rect::from_center_size(at(-7.0, 0.0), Vec2::new(2.6, 15.0)), Rounding::ZERO, color);
            triangle(painter, at(-5.0, 0.0), at(7.0, -7.5), at(7.0, 7.5), color);
        }
        Control::Next => {
            painter.rect_filled(Rect::from_center_size(at(7.0, 0.0), Vec2::new(2.6, 15.0)), Rounding::ZERO, color);
            triangle(painter, at(5.0, 0.0), at(-7.0, -7.5), at(-7.0, 7.5), color);
        }
        Control::Rewind => {
            triangle(painter, at(-11.0, 0.0), at(0.0, -7.0), at(0.0, 7.0), color);
            triangle(painter, at(0.0, 0.0), at(11.0, -7.0), at(11.0, 7.0), color);
        }
        Control::Forward => {
            triangle(painter, at(11.0, 0.0), at(0.0, -7.0), at(0.0, 7.0), color);
            triangle(painter, at(0.0, 0.0), at(-11.0, -7.0), at(-11.0, 7.0), color);
        }
        Control::Pause if paused => triangle(painter, at(-6.0, -9.0), at(-6.0, 9.0), at(9.0, 0.0), color),
        Control::Pause => {
            painter.rect_filled(Rect::from_center_size(at(-4.5, 0.0), Vec2::new(4.6, 16.0)), Rounding::ZERO, color);
            painter.rect_filled(Rect::from_center_size(at(4.5, 0.0), Vec2::new(4.6, 16.0)), Rounding::ZERO, color);
        }
        Control::Record => {
            painter.circle_filled(c, 9.0, color);
        }
    }
}

/// A clock-style length: "17:59" or "2:00:00".
fn span(seconds: i64) -> String {
    let seconds = seconds.max(0);
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

impl App {
    fn osd_timeout(&self) -> f64 {
        let seconds = self.panels_timeout();
        if seconds > 0.0 {
            seconds
        } else {
            5.0
        }
    }

    /// Shows the overlay at a level: 0 the middle, 1 the playback controls, 2 the bar of buttons.
    pub fn osd_open(&mut self, level: u8, now: f64) {
        self.osd_full = true;
        self.osd_level = level;
        self.osd_cursor = if level == 1 { 2 } else { 0 };
        self.osd_until = now + self.osd_timeout();
    }

    pub fn osd_close(&mut self) {
        self.osd_full = false;
        self.osd_until = 0.0;
    }

    pub fn osd_showing(&self, now: f64) -> bool {
        self.osd_full && self.osd_until > now
    }

    fn osd_channel(&self) -> Option<Channel> {
        self.player_channel().or_else(|| if tv::INSIDE { None } else { self.selected_channel_data() })
    }

    fn next_program(&self, channel: &Channel, after: i64) -> Option<Program> {
        self.epg.for_channel(&channel.tvg_id, &channel.name)?.iter().find(|p| p.start >= after).cloned()
    }

    fn osd_tiles(&self) -> Vec<Tile> {
        let mut tiles = Vec::new();
        if self.flag("hist_tv_btn") {
            tiles.push(Tile::Guide);
        }
        if self.flag("hist_btn") {
            tiles.push(Tile::History);
        }
        for key in self.store.recent.iter().filter(|k| **k != self.playing) {
            if let Some(channel) = self.store.find_channel(key) {
                tiles.push(Tile::Recent(channel.clone()));
            }
        }
        if tiles.iter().any(|t| matches!(t, Tile::Recent(_))) {
            tiles.push(Tile::Clear);
        }
        if tiles.is_empty() {
            tiles.push(Tile::Guide);
        }
        tiles
    }

    /// Which controls work on this stream. A live channel has no earlier or later program to jump to here,
    /// and can't be wound, so only pause and record are offered; a movie can do everything but record.
    fn control_works(&self, control: Control) -> bool {
        let live = self.player_live || !tv::INSIDE;
        match control {
            Control::Pause => true,
            Control::Record => live && !self.playing.is_empty(),
            Control::Rewind | Control::Forward => !live,
            Control::Previous | Control::Next => false,
        }
    }

    /// The keys while the overlay shows.
    pub fn osd_keys(&mut self, ctx: &egui::Context, now: f64) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (left, right, up, down, enter) = (
            pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowRight),
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::Enter),
        );
        let back = pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);
        if !(left || right || up || down || enter || back) {
            return;
        }
        self.osd_until = now + self.osd_timeout();
        if back {
            self.osd_close();
            return;
        }
        match self.osd_level {
            0 => {
                let tiles = self.osd_tiles();
                self.osd_cursor = self.osd_cursor.min(tiles.len().saturating_sub(1));
                if left {
                    // Left steps back, as everywhere in this app, once there's nothing further left.
                    if self.osd_cursor == 0 {
                        self.osd_close();
                    } else {
                        self.osd_cursor -= 1;
                    }
                } else if right {
                    self.osd_cursor = (self.osd_cursor + 1).min(tiles.len().saturating_sub(1));
                } else if up {
                    self.osd_level = 1;
                    self.osd_cursor = 2;
                } else if down {
                    self.osd_level = 2;
                    self.osd_cursor = 0;
                } else if enter {
                    if let Some(tile) = tiles.get(self.osd_cursor).cloned() {
                        self.osd_tile(tile);
                    }
                }
            }
            1 => {
                let usable: Vec<usize> = (0..CONTROLS.len()).filter(|i| self.control_works(CONTROLS[*i])).collect();
                let at = usable.iter().position(|i| *i == self.osd_cursor).unwrap_or(0);
                if left {
                    if at == 0 {
                        self.osd_close();
                    } else {
                        self.osd_cursor = usable[at - 1];
                    }
                } else if right {
                    self.osd_cursor = usable[(at + 1).min(usable.len() - 1)];
                } else if down {
                    self.osd_level = 0;
                    self.osd_cursor = 0;
                } else if enter {
                    self.osd_control(CONTROLS[self.osd_cursor]);
                }
            }
            _ => {
                let buttons = self.visible_buttons();
                if left {
                    if self.osd_cursor == 0 {
                        self.osd_close();
                    } else {
                        self.osd_cursor -= 1;
                    }
                } else if right {
                    self.osd_cursor = (self.osd_cursor + 1).min(buttons.len().saturating_sub(1));
                } else if up && (self.player_live || !tv::INSIDE) {
                    self.osd_level = 0;
                    self.osd_cursor = 0;
                } else if enter {
                    if let Some((key, _)) = buttons.get(self.osd_cursor).cloned() {
                        self.osd_close();
                        self.player_button(&key);
                    }
                }
            }
        }
    }

    fn osd_tile(&mut self, tile: Tile) {
        match tile {
            Tile::Guide | Tile::History => {
                self.osd_close();
                self.player_return = Screen::Guide;
                if matches!(tile, Tile::History) {
                    self.guide_group = "History".into();
                    self.view_dirty = true;
                }
                self.menu_level = 0;
                self.screen = Screen::Guide;
            }
            Tile::Recent(channel) => {
                self.osd_close();
                self.actions.push(Action::Play(channel.key));
            }
            Tile::Clear => {
                let playing = self.playing.clone();
                self.store.recent.retain(|k| *k == playing);
                self.store_dirty = true;
                self.osd_cursor = 0;
            }
        }
    }

    fn osd_control(&mut self, control: Control) {
        match control {
            Control::Pause => tv::toggle_pause(),
            Control::Rewind | Control::Forward => {
                let rewind = control == Control::Rewind;
                let step = crate::options::step_seconds(&self.opt(if rewind { "skip_rw" } else { "skip_ff" })) * 1000;
                tv::seek_by(if rewind { -step } else { step });
            }
            Control::Record => {
                if !self.playing.is_empty() {
                    self.osd_close();
                    self.actions.push(Action::RecordNow(self.playing.clone()));
                }
            }
            Control::Previous | Control::Next => {}
        }
    }

    /// The info card: a rounded dark panel with the channel's number, logo and name at the left, and the
    /// program, its times and group, the picture's labels, the date, and what's next at the right.
    /// `margin` is the gap to the top edge, or to the bottom edge when `from_bottom`. Gives back the card's bottom edge.
    fn osd_card(&mut self, painter: &egui::Painter, t: &Theme, screen: Rect, margin: f32, from_bottom: bool, channel: Option<&Channel>, status: &tv::VideoStatus, description: bool) -> f32 {
        let now = util::now_ts();
        let dim = Color32::from_gray(185);
        let program = channel.and_then(|c| self.now_program(c));
        let next = match (&program, channel) {
            (Some(p), Some(c)) => self.next_program(c, p.stop),
            _ => None,
        };
        let text_x_off = 224.0;
        let width = screen.width() - 160.0;
        let details_width = width - text_x_off - 24.0;
        let desc = program.as_ref().map(|p| p.description.replace('\n', " ")).filter(|d| description && !d.is_empty()).map(|d| {
            crate::emoji::layout_rows(painter.ctx(), &d, FontId::proportional(17.0), dim, details_width, 2)
        });
        let height = 106.0 + if next.is_some() { 26.0 } else { 0.0 } + desc.as_ref().map(|g| g.size().y + 6.0).unwrap_or(0.0);
        let top = if from_bottom { screen.bottom() - margin - height } else { screen.top() + margin };
        let card = Rect::from_min_size(Pos2::new(screen.left() + 80.0, top), Vec2::new(width, height));
        painter.rect_filled(card, Rounding::same(10.0), Color32::from_rgba_unmultiplied(34, 37, 41, 235));
        let x = card.left() + text_x_off;
        let right = card.right() - 24.0;

        // Left: the number and logo, with the name beneath.
        if let Some(c) = channel {
            let number = painter.text(Pos2::new(card.left() + 24.0, top + 40.0), Align2::LEFT_CENTER, c.number.to_string(), FontId::proportional(32.0), Color32::WHITE);
            let logo_box = Rect::from_min_max(Pos2::new(number.right() + 10.0, top + 18.0), Pos2::new(card.left() + text_x_off - 16.0, top + 62.0));
            let address = self.channel_logo(c);
            match self.image(&address) {
                Some(texture) => {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let fitted = fit_rect(texture.size(), logo_box);
                    painter.image(texture.id(), Rect::from_min_size(logo_box.min + Vec2::new(0.0, (logo_box.height() - fitted.height()) / 2.0), fitted.size()), uv, Color32::WHITE);
                }
                None => placeholder_tile(painter, Rect::from_center_size(logo_box.center(), Vec2::new(54.0, 36.0)), &c.name, t),
            }
            let name = self.shown_name(&c.name);
            let galley = crate::emoji::layout_rows(painter.ctx(), &name, theme::bold(16.0), Color32::WHITE, text_x_off - 40.0, 2);
            crate::emoji::paint(painter, Pos2::new(card.left() + 24.0, top + 72.0), &galley);
        }

        // Right: title and date.
        let title = match (&program, channel) {
            (Some(p), _) => p.title.clone(),
            (None, Some(c)) => self.shown_name(&c.name),
            (None, None) => self.now_playing.clone(),
        };
        let date = chrono::Local::now().format("%a, %b %-d, %-I:%M %p").to_string();
        let date_rect = painter.text(Pos2::new(right, top + 26.0), Align2::RIGHT_CENTER, date, FontId::proportional(19.0), Color32::from_gray(225));
        let title_area = Rect::from_min_max(Pos2::new(x, top + 6.0), Pos2::new(date_rect.left() - 16.0, top + 46.0));
        crate::emoji::text(&painter.with_clip_rect(title_area), Pos2::new(x, top + 26.0), Align2::LEFT_CENTER, &title, theme::bold(23.0), Color32::WHITE);

        // Times, how far along, minutes left, the group, and the picture's labels.
        let row = top + 62.0;
        let mut after = x;
        if let Some(p) = &program {
            after = painter.text(Pos2::new(x, row), Align2::LEFT_CENTER, range_text(p.start, p.stop), FontId::proportional(LINE), dim).right() + 14.0;
            if p.start <= now && now < p.stop {
                let bar = Rect::from_min_size(Pos2::new(after, row - 1.5), Vec2::new(40.0, 3.0));
                painter.rect_filled(bar, Rounding::same(1.5), Color32::from_gray(90));
                let done = (now - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * done, 3.0)), Rounding::same(1.5), Color32::WHITE);
                after = painter.text(Pos2::new(bar.right() + 12.0, row), Align2::LEFT_CENTER, format!("{} min", (p.stop - now + 59) / 60), FontId::proportional(LINE), dim).right() + 22.0;
            } else {
                after += 8.0;
            }
        }
        let group = if !self.guide_group.is_empty() && self.guide_group != "History" { self.guide_group.clone() } else { channel.map(|c| c.group.clone()).unwrap_or_default() };
        if !group.is_empty() {
            let font = FontId::proportional(LINE);
            let fitted = crate::emoji::truncate_to_width(painter.ctx(), &group, &font, (right - after - 220.0).max(120.0));
            after = crate::emoji::text(painter, Pos2::new(after, row), Align2::LEFT_CENTER, &fitted, font, Color32::WHITE).right() + 14.0;
        }
        if self.flag("info_media") && status.height > 0 {
            let mut labels = vec![if self.flag("info_res") { format!("{}x{}", status.width, status.height) } else { size_label(status.height).to_string() }];
            if status.fps > 0 {
                labels.push(format!("{} FPS", status.fps));
            }
            for label in labels.into_iter().filter(|l| !l.is_empty()) {
                let galley = painter.layout_no_wrap(label, theme::bold(12.0), Color32::from_gray(40));
                let badge = Rect::from_min_size(Pos2::new(after, row - 9.0), Vec2::new(galley.size().x + 9.0, 18.0));
                if badge.right() > right {
                    break;
                }
                painter.rect_filled(badge, Rounding::same(3.0), Color32::from_gray(190));
                painter.galley(Pos2::new(badge.left() + 4.5, row - galley.size().y / 2.0), galley, Color32::from_gray(40));
                after = badge.right() + 9.0;
            }
        }

        let mut y = row + 24.0;
        if let Some(g) = &desc {
            crate::emoji::paint(painter, Pos2::new(x, y - 4.0), g);
            y += g.size().y + 6.0;
        }
        if let Some(n) = &next {
            let at = painter.text(Pos2::new(x, y + 2.0), Align2::LEFT_CENTER, range_text(n.start, n.stop), FontId::proportional(LINE), dim).right() + 14.0;
            crate::emoji::text(&painter.with_clip_rect(Rect::from_min_max(Pos2::new(at, y - 14.0), Pos2::new(right, y + 18.0))), Pos2::new(at, y + 2.0), Align2::LEFT_CENTER, &n.title, FontId::proportional(LINE), Color32::from_gray(210));
        }
        card.bottom()
    }

    /// How far the program has got, as a line across with a knob.
    fn osd_progress(&self, painter: &egui::Painter, t: &Theme, screen: Rect, y: f32, channel: Option<&Channel>, status: &tv::VideoStatus) {
        let done = if self.player_live || !tv::INSIDE {
            let now = util::now_ts();
            channel.and_then(|c| self.now_program(c)).map(|p| (now - p.start) as f32 / (p.stop - p.start).max(1) as f32).unwrap_or(0.0)
        } else if status.duration_ms > 0 {
            status.position_ms as f32 / status.duration_ms as f32
        } else {
            0.0
        };
        let track = Rect::from_min_max(Pos2::new(screen.left() + LEFT, y - 1.3), Pos2::new(screen.right() - RIGHT_EDGE, y + 1.3));
        painter.rect_filled(track, Rounding::same(1.3), Color32::from_gray(140));
        let knob = track.left() + track.width() * done.clamp(0.0, 1.0);
        painter.rect_filled(Rect::from_min_max(track.min, Pos2::new(knob, track.bottom())), Rounding::same(1.3), t.accent);
        painter.circle_filled(Pos2::new(knob, y), 6.0, Color32::from_gray(200));
    }

    fn osd_tiles_row(&mut self, painter: &egui::Painter, t: &Theme, screen: Rect, top: f32, chosen: Option<usize>) {
        let tiles = self.osd_tiles();
        let shift = chosen.map(|c| (LEFT + c as f32 * TILE_PITCH + TILE.x + 40.0 - screen.width()).max(0.0)).unwrap_or(0.0);
        let now = util::now_ts();
        for (i, tile) in tiles.iter().enumerate() {
            let on = chosen == Some(i);
            let base = Rect::from_min_size(Pos2::new(screen.left() + LEFT + i as f32 * TILE_PITCH - shift, top), TILE);
            let area = if on { Rect::from_center_size(base.center(), TILE * 1.127) } else { base };
            if area.right() < screen.left() || area.left() > screen.right() {
                continue;
            }
            painter.rect_filled(area, Rounding::same(6.0), if on { t.bg_light } else { t.bg.gamma_multiply(0.92) });
            let icon = Pos2::new(area.center().x, area.top() + area.height() * 0.37);
            let label_y = area.top() + area.height() * 0.755;
            let font = FontId::proportional(if on { 22.7 } else { 21.3 });
            let white = Color32::WHITE;
            match tile {
                Tile::Guide => {
                    for row in 0..3 {
                        let y = icon.y - 13.0 + row as f32 * 9.6;
                        painter.rect_filled(Rect::from_min_size(Pos2::new(icon.x - 24.0, y), Vec2::new(10.0, 7.4)), Rounding::ZERO, white);
                        painter.rect_filled(Rect::from_min_size(Pos2::new(icon.x - 11.0, y), Vec2::new(35.0, 7.4)), Rounding::ZERO, white);
                    }
                    painter.text(Pos2::new(area.center().x, label_y), Align2::CENTER_CENTER, "TV guide", font, white);
                }
                Tile::History => {
                    painter.circle_stroke(icon + Vec2::new(2.0, 0.0), 19.0, Stroke::new(3.2_f32, white));
                    triangle(painter, icon + Vec2::new(-24.0, -2.0), icon + Vec2::new(-12.0, -2.0), icon + Vec2::new(-18.0, 6.0), white);
                    line(painter, &[icon + Vec2::new(2.0, -10.0), icon + Vec2::new(2.0, 1.0), icon + Vec2::new(10.0, 7.0)], white, 3.2);
                    painter.text(Pos2::new(area.center().x, label_y), Align2::CENTER_CENTER, "History", font, white);
                }
                Tile::Clear => {
                    painter.rect_filled(Rect::from_center_size(icon + Vec2::new(0.0, 3.0), Vec2::new(24.0, 26.0)), Rounding::same(2.0), white);
                    painter.rect_filled(Rect::from_center_size(icon + Vec2::new(0.0, -13.0), Vec2::new(32.0, 4.0)), Rounding::same(1.0), white);
                    painter.rect_filled(Rect::from_center_size(icon + Vec2::new(0.0, -16.0), Vec2::new(10.0, 4.0)), Rounding::same(1.0), white);
                    painter.text(Pos2::new(area.center().x, label_y), Align2::CENTER_CENTER, "Clear", font, white);
                }
                Tile::Recent(channel) => {
                    let logo_box = Rect::from_center_size(icon, Vec2::new(area.width() - 40.0, 52.0));
                    let address = self.channel_logo(channel);
                    match self.image(&address) {
                        Some(texture) => {
                            let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                            painter.image(texture.id(), fit_rect(texture.size(), logo_box), uv, Color32::WHITE);
                        }
                        None => placeholder_tile(painter, Rect::from_center_size(icon, Vec2::new(80.0, 52.0)), &channel.name, t),
                    }
                    let program = self.now_program(channel);
                    let text = program.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| self.shown_name(&channel.name));
                    painter.with_clip_rect(area.shrink(4.0)).text(Pos2::new(area.left() + 10.0, area.bottom() - 25.0), Align2::LEFT_CENTER, text, FontId::proportional(17.0), t.accent_light);
                    if let Some(p) = program {
                        let bar = Rect::from_min_size(Pos2::new(area.left() + 2.0, area.bottom() - 4.0), Vec2::new(area.width() - 4.0, 2.7));
                        painter.rect_filled(bar, Rounding::ZERO, Color32::from_gray(90));
                        let done = (now - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                        painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * done.clamp(0.0, 1.0), 2.7)), Rounding::ZERO, Color32::from_gray(200));
                    }
                }
            }
        }
    }

    /// Draws the overlay. On a computer there's no picture behind it, since that plays in its own window.
    pub fn osd_draw(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect, status: &tv::VideoStatus) {
        let painter = ui.painter_at(screen);
        let channel = self.osd_channel();
        let level = self.osd_level;
        let shade_from = match level {
            0 => 330.0,
            1 => 380.0,
            _ => 520.0,
        };
        let shade = Rect::from_min_max(Pos2::new(screen.left(), screen.top() + shade_from), screen.max);
        gradient(&painter, Rect::from_min_size(shade.min, Vec2::new(screen.width(), 70.0)), Color32::TRANSPARENT, Color32::from_black_alpha(190));
        painter.rect_filled(Rect::from_min_max(shade.min + Vec2::new(0.0, 70.0), shade.max), Rounding::ZERO, Color32::from_black_alpha(190));
        match level {
            0 => {
                self.osd_card(&painter, t, screen, 20.0, false, channel.as_ref(), status, false);
                self.osd_progress(&painter, t, screen, screen.top() + 517.3, channel.as_ref(), status);
                self.osd_tiles_row(&painter, t, screen, screen.top() + 541.3, Some(self.osd_cursor));
                // A small arrow says there's more below.
                let c = Pos2::new(screen.center().x, screen.top() + 690.7);
                line(&painter, &[c + Vec2::new(-9.0, -4.0), c + Vec2::new(0.0, 4.0), c + Vec2::new(9.0, -4.0)], Color32::from_gray(150), 2.0);
            }
            1 => {
                self.osd_card(&painter, t, screen, 20.0, false, channel.as_ref(), status, false);
                self.osd_progress(&painter, t, screen, screen.top() + 573.3, channel.as_ref(), status);
                let row = screen.top() + 615.3;
                // Where in the program it is, against its length.
                let (spent, length) = if self.player_live || !tv::INSIDE {
                    let now = util::now_ts();
                    channel.as_ref().and_then(|c| self.now_program(c)).map(|p| (now - p.start, p.stop - p.start)).unwrap_or((0, 0))
                } else {
                    (status.position_ms / 1000, status.duration_ms.max(0) / 1000)
                };
                let at = painter.text(Pos2::new(screen.left() + LEFT, row), Align2::LEFT_CENTER, span(spent), FontId::proportional(21.3), Color32::WHITE);
                painter.text(at.right_center(), Align2::LEFT_CENTER, format!(" / {}", span(length)), FontId::proportional(21.3), Color32::from_gray(185));
                for (i, control) in CONTROLS.iter().enumerate() {
                    let center = if *control == Control::Record {
                        Pos2::new(screen.right() - 74.7, row)
                    } else {
                        Pos2::new(screen.center().x + (i as f32 - 2.0) * CONTROL_PITCH, row)
                    };
                    let works = self.control_works(*control);
                    let on = self.osd_cursor == i;
                    let color = if on {
                        Color32::from_gray(30)
                    } else if works {
                        Color32::WHITE
                    } else {
                        Color32::from_gray(120)
                    };
                    if on {
                        painter.circle_filled(center, 26.7, Color32::WHITE);
                    }
                    let icon_color = if *control == Control::Record && on { theme::LIVE_RED } else if *control == Control::Record { Color32::from_gray(200) } else { color };
                    control_icon(&painter, *control, center, icon_color, status.paused);
                }
                if self.player_live || !tv::INSIDE {
                    let badge = Rect::from_center_size(Pos2::new(screen.right() - 146.7, row), Vec2::new(38.0, 22.0));
                    painter.rect_stroke(badge, Rounding::same(3.0), Stroke::new(1.5_f32, Color32::from_gray(210)));
                    painter.text(badge.center(), Align2::CENTER_CENTER, "LIVE", theme::bold(12.0), Color32::from_gray(210));
                }
                // The tiles wait just below, at the bottom edge.
                self.osd_tiles_row(&painter, t, screen, screen.top() + 680.0, None);
            }
            _ => {
                let buttons = self.visible_buttons();
                let first = screen.left() + 92.0;
                let shift = (first + self.osd_cursor as f32 * BAR_PITCH + 92.0 - screen.right()).max(0.0);
                for (i, (key, label)) in buttons.iter().enumerate() {
                    let c = Pos2::new(first + i as f32 * BAR_PITCH - shift, screen.top() + 628.7);
                    if c.x < screen.left() - 80.0 || c.x > screen.right() + 80.0 {
                        continue;
                    }
                    let on = self.osd_cursor == i;
                    if on {
                        painter.circle_filled(c, 26.7, Color32::from_gray(225));
                    }
                    bar_icon(&painter, key, c, if on { Color32::from_gray(30) } else { Color32::from_gray(200) });
                    // Shows what's chosen now for the picture's size.
                    let text = if key == "video" && status.height > 0 { format!("{} × {}", status.width, status.height) } else { label.clone() };
                    painter.text(Pos2::new(c.x, screen.top() + 673.3), Align2::CENTER_CENTER, truncate(&text, 22), FontId::proportional(17.3), if on { Color32::WHITE } else { Color32::from_gray(175) });
                }
            }
        }
    }

    /// The banner while switching channels: the same block as the overlay, with the description, at the bottom
    /// (or the top, when the setting asks for that).
    pub fn osd_banner(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect, status: &tv::VideoStatus, at_top: bool, description: bool) {
        let painter = ui.painter_at(screen);
        let channel = self.osd_channel();
        if at_top {
            self.osd_card(&painter, t, screen, 20.0, false, channel.as_ref(), status, description);
        } else {
            self.osd_card(&painter, t, screen, 20.0, true, channel.as_ref(), status, description);
        }
    }
}

/// The label for a picture's size, as the info panel shows it.
pub fn size_label(height: i64) -> &'static str {
    match height {
        h if h >= 2000 => "4K",
        h if h >= 1000 => "FHD",
        h if h >= 700 => "HD",
        h if h > 0 => "SD",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::span;

    #[test]
    fn lengths_read_in_hours_and_minutes() {
        assert_eq!(span(17 * 60 + 59), "17:59");
        assert_eq!(span(2 * 3600), "2:00:00");
        assert_eq!(span(-5), "0:00");
    }
}
