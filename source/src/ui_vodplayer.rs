//! Playing On-Demand titles, with controls laid out after Nuvio's player, and subtitles from OpenSubtitles.
//! Also the My list posters, which open a title's On-Demand page.
//!
//! The controls: OK pauses and shows them; they hide after the Panels timeout while playing. Along the bottom
//! are the title, the episode and the source, a progress bar, and a row of buttons: play or pause, next
//! episode, subtitles, audio, sources, display mode, episodes and more. A clock and the time it will end sit
//! at the top right. Up from the buttons reaches the progress bar, where Left and Right wind.

use crate::app::*;
use crate::model::*;
use crate::options::step_seconds;
use crate::playlist::ProviderEpisode;
use crate::stremio::{self, StreamKind, Video};
use crate::theme::Theme;
use crate::tv::{self, VideoState};
use crate::ui_guide::{placeholder_tile, truncate};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};


/// What's playing from On-Demand, so the controls can name it and find what comes next.
#[derive(Clone, Debug, Default)]
pub struct OdPlaying {
    pub item: VodItem,
    pub stream: Option<stremio::Stream>,
    pub url: String,
    pub title: String,
    pub video: String,
    pub addon: String,
    pub episode: String,
    pub via: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FoundSubtitle {
    pub label: String,
    pub url: String,
    pub lang: String,
    /// The add-on it came from.
    pub addon: String,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Button {
    PlayPause,
    Next,
    Subtitles,
    Audio,
    Sources,
    Display,
    Episodes,
    More,
}

pub(crate) enum NextEpisode {
    Addon(Video),
    Provider(ProviderEpisode),
}

/// A language's name from the three-letter (or two-letter) code subtitle services use.
pub fn language_name(code: &str) -> String {
    let name = match code.to_ascii_lowercase().as_str() {
        "eng" | "en" => "English",
        "spa" | "es" | "spn" => "Spanish",
        "fre" | "fra" | "fr" => "French",
        "ger" | "deu" | "de" => "German",
        "ita" | "it" => "Italian",
        "por" | "pt" => "Portuguese",
        "pob" | "pb" => "Portuguese (Brazil)",
        "dut" | "nld" | "nl" => "Dutch",
        "rus" | "ru" => "Russian",
        "pol" | "pl" => "Polish",
        "tur" | "tr" => "Turkish",
        "ara" | "ar" => "Arabic",
        "chi" | "zho" | "zh" | "zht" | "zhs" => "Chinese",
        "jpn" | "ja" => "Japanese",
        "kor" | "ko" => "Korean",
        "swe" | "sv" => "Swedish",
        "nor" | "no" | "nob" => "Norwegian",
        "dan" | "da" => "Danish",
        "fin" | "fi" => "Finnish",
        "gre" | "ell" | "el" => "Greek",
        "heb" | "he" => "Hebrew",
        "hun" | "hu" => "Hungarian",
        "cze" | "ces" | "cs" => "Czech",
        "rum" | "ron" | "ro" => "Romanian",
        "hrv" | "hr" => "Croatian",
        "srp" | "sr" | "scc" => "Serbian",
        "bul" | "bg" => "Bulgarian",
        "ukr" | "uk" => "Ukrainian",
        "vie" | "vi" => "Vietnamese",
        "tha" | "th" => "Thai",
        "ind" | "id" => "Indonesian",
        "may" | "msa" | "ms" => "Malay",
        "hin" | "hi" => "Hindi",
        "per" | "fas" | "fa" => "Persian",
        "slo" | "slk" | "sk" => "Slovak",
        "slv" | "sl" => "Slovenian",
        "est" | "et" => "Estonian",
        "lav" | "lv" => "Latvian",
        "lit" | "lt" => "Lithuanian",
        _ => "",
    };
    if name.is_empty() {
        code.to_uppercase()
    } else {
        name.to_string()
    }
}

/// Puts English first, then the rest by language, and numbers several of the same language.
pub fn label_subtitles(found: Vec<(String, String, String)>) -> Vec<FoundSubtitle> {
    let mut named: Vec<(String, String, String, String)> = found.into_iter().map(|(url, lang, addon)| (language_name(&lang), url, lang, addon)).collect();
    named.sort_by(|a, b| (a.0 != "English", &a.0).cmp(&(b.0 != "English", &b.0)));
    let mut out: Vec<FoundSubtitle> = Vec::new();
    for (name, url, lang, addon) in named {
        if out.iter().any(|s| s.url == url) {
            continue;
        }
        let count = out.iter().filter(|s| s.lang == lang).count();
        let label = if count == 0 { name } else { format!("{name} {}", count + 1) };
        out.push(FoundSubtitle { label, url, lang, addon });
    }
    out.truncate(60);
    out
}

fn clock(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    }
}

fn tri(painter: &egui::Painter, points: [Pos2; 3], color: Color32) {
    painter.add(Shape::convex_polygon(points.to_vec(), color, Stroke::NONE));
}

fn button_icon(painter: &egui::Painter, button: Button, c: Pos2, color: Color32, paused: bool) {
    let at = |x: f32, y: f32| c + Vec2::new(x, y);
    let stroke = Stroke::new(2.2_f32, color);
    match button {
        Button::PlayPause if paused => tri(painter, [at(-6.0, -10.0), at(-6.0, 10.0), at(10.0, 0.0)], color),
        Button::PlayPause => {
            painter.rect_filled(Rect::from_center_size(at(-5.0, 0.0), Vec2::new(5.0, 18.0)), Rounding::same(1.0), color);
            painter.rect_filled(Rect::from_center_size(at(5.0, 0.0), Vec2::new(5.0, 18.0)), Rounding::same(1.0), color);
        }
        Button::Next => {
            tri(painter, [at(-8.0, -8.0), at(-8.0, 8.0), at(5.0, 0.0)], color);
            painter.rect_filled(Rect::from_center_size(at(7.5, 0.0), Vec2::new(2.6, 16.0)), Rounding::ZERO, color);
        }
        Button::Subtitles => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(24.0, 18.0)), Rounding::same(5.0), stroke);
            painter.text(c, Align2::CENTER_CENTER, "CC", crate::theme::bold(10.0), color);
        }
        Button::Audio => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(14.0, 22.0)), Rounding::same(3.0), stroke);
            painter.circle_filled(at(0.0, -5.0), 2.2, color);
            painter.circle_stroke(at(0.0, 4.0), 3.6, Stroke::new(1.8_f32, color));
        }
        Button::Sources => {
            painter.circle_stroke(at(-5.0, 2.0), 5.0, stroke);
            painter.circle_stroke(at(1.5, -2.5), 6.5, stroke);
            painter.circle_stroke(at(7.0, 2.5), 4.5, stroke);
            painter.line_segment([at(-10.0, 7.0), at(11.0, 7.0)], stroke);
        }
        Button::Display => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(24.0, 16.0)), Rounding::same(2.0), stroke);
            painter.add(Shape::line(vec![at(-7.0, -1.0), at(-7.0, -4.5), at(-3.5, -4.5)], Stroke::new(1.8_f32, color)));
            painter.add(Shape::line(vec![at(7.0, 1.0), at(7.0, 4.5), at(3.5, 4.5)], Stroke::new(1.8_f32, color)));
        }
        Button::Episodes => {
            painter.rect_stroke(Rect::from_min_size(at(-10.0, -5.0), Vec2::new(15.0, 15.0)), Rounding::same(2.0), stroke);
            painter.add(Shape::line(vec![at(-5.0, -5.0), at(-5.0, -10.0), at(10.0, -10.0), at(10.0, 5.0), at(5.0, 5.0)], stroke));
        }
        Button::More => {
            painter.add(Shape::line(vec![at(-4.0, -9.0), at(5.0, 0.0), at(-4.0, 9.0)], Stroke::new(2.6_f32, color)));
        }
    }
}

impl App {
    // --- What's playing ---

    /// Notes what On-Demand has started playing.
    pub fn od_mark_playing(&mut self, video: String, addon: String, via: String, episode: String) {
        let title = self.detail.as_ref().map(|d| d.item.title.clone()).unwrap_or_default();
        let item = self.detail.as_ref().map(|d| d.item.clone()).unwrap_or_default();
        self.od_playing = Some(OdPlaying { item, title, video, addon, episode, via, ..Default::default() });
        self.pending_seek = None;
        self.vp_focus = 0;
        self.vp_cursor = 0;
    }

    /// Notes the source chosen on the sources page.
    pub fn od_mark_stream(&mut self, stream: &stremio::Stream) {
        let Some(detail) = self.detail.clone() else { return };
        let episode = if detail.item.kind == VodKind::Show { self.od_subtitle.replace("  ·  ", "  •  ") } else { String::new() };
        self.od_mark_playing(detail.selected_video.clone(), stream.addon.clone(), Self::via_text(stream), episode);
        if let Some(p) = self.od_playing.as_mut() {
            p.stream = Some(stream.clone());
        }
        if let Some((video, at)) = self.od_resume.take() {
            if video == detail.selected_video && at > 0 {
                self.pending_seek = Some(at);
            }
        }
    }

    /// What On-Demand is playing, if it's still what the player has.
    pub(crate) fn od_now(&self) -> Option<OdPlaying> {
        self.od_playing.clone().filter(|p| !self.player_live && self.screen == Screen::Player && (self.now_playing == p.title || self.now_playing.starts_with(&format!("{} - ", p.title))))
    }

    pub(crate) fn vp_next(&self) -> Option<NextEpisode> {
        let playing = self.od_now()?;
        let detail = self.detail.as_ref()?;
        if detail.meta.as_ref().map_or(true, |m| m.videos.is_empty()) {
            let mut episodes = detail.provider_episodes.clone();
            episodes.sort_by_key(|e| (e.season, e.number));
            let at = episodes.iter().position(|e| format!("prov:{}:{}", e.season, e.number) == playing.video)?;
            return episodes.get(at + 1).cloned().map(NextEpisode::Provider);
        }
        let mut videos: Vec<Video> = detail.meta.as_ref()?.videos.iter().filter(|v| v.season > 0).cloned().collect();
        videos.sort_by_key(|v| (v.season, v.episode_no()));
        let at = videos.iter().position(|v| v.id == playing.video)?;
        videos.get(at + 1).cloned().map(NextEpisode::Addon)
    }

    fn vp_buttons(&self) -> Vec<Button> {
        let od = self.od_now();
        let is_show = self.detail.as_ref().is_some_and(|d| d.item.kind == VodKind::Show) && od.is_some();
        let from_addon = self.detail.as_ref().is_some_and(|d| !d.item.addon_base.is_empty()) && od.is_some();
        let mut buttons = vec![Button::PlayPause];
        if self.vp_next().is_some() {
            buttons.push(Button::Next);
        }
        buttons.extend([Button::Subtitles, Button::Audio]);
        if from_addon {
            buttons.push(Button::Sources);
        }
        buttons.push(Button::Display);
        if is_show {
            buttons.push(Button::Episodes);
        }
        buttons.push(Button::More);
        buttons
    }

    pub(crate) fn vp_play_next(&mut self) {
        match self.vp_next() {
            Some(NextEpisode::Provider(e)) => {
                let title = self.detail.as_ref().map(|d| d.item.title.clone()).unwrap_or_default();
                self.od_mark_playing(format!("prov:{}:{}", e.season, e.number), String::new(), String::new(), format!("S{} E{}  •  {}", e.season, e.number, e.title));
                if let Some(p) = self.od_playing.as_mut() {
                    p.url = e.url.clone();
                }
                self.actions.push(Action::PlayUrl { url: e.url.clone(), title: format!("{title} - {}", e.title) });
            }
            Some(NextEpisode::Addon(v)) => {
                self.od_subtitle = format!("S{} E{}  ·  {}", v.season, v.episode_no(), v.label());
                if let Some(d) = self.detail.as_mut() {
                    d.season = v.season;
                }
                self.od_autoplay = Some(v.id.clone());
                self.load_streams(v.id.clone());
                self.toast("Finding the next episode…");
            }
            None => {}
        }
    }

    /// When the next episode's sources arrive, plays one from the same add-on as before if it can.
    pub fn od_streams_arrived(&mut self, video: &str) {
        if self.od_autoplay.as_deref() != Some(video) {
            return;
        }
        self.od_autoplay = None;
        let Some(detail) = self.detail.clone() else { return };
        let before = self.od_playing.as_ref().map(|p| p.addon.clone()).unwrap_or_default();
        let service = self.store.settings.debrid_service;
        let playable = |s: &&stremio::Stream| match s.kind() {
            StreamKind::Direct => true,
            StreamKind::NeedsDebrid => service != DebridService::None,
            _ => false,
        };
        let chosen = detail.streams.iter().filter(playable).find(|s| s.addon == before).or_else(|| detail.streams.iter().find(playable)).cloned();
        match chosen {
            Some(stream) => {
                let via = Self::via_text(&stream);
                let episode = self.od_subtitle.replace("  ·  ", "  •  ");
                self.od_mark_playing(video.to_string(), stream.addon.clone(), via, episode);
                if let Some(p) = self.od_playing.as_mut() {
                    p.stream = Some(stream.clone());
                }
                self.actions.push(Action::PlayStream { stream, title: detail.item.title.clone() });
            }
            None => self.toast("No source could be found for the next episode"),
        }
    }

    pub fn via_text(stream: &stremio::Stream) -> String {
        let lines: Vec<&str> = stream.name.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        if lines.is_empty() {
            format!("via {}", stream.addon)
        } else {
            format!("via {}", lines.join(" · "))
        }
    }

    // --- Subtitles ---

    /// Asks OpenSubtitles, and any add-on that offers subtitles, about what's playing. Once per title.
    fn vp_find_subtitles(&mut self) {
        let Some(playing) = self.od_now() else { return };
        if self.vp_subs_for == playing.video || self.offline {
            return;
        }
        self.vp_subs_for = playing.video.clone();
        self.vp_subs.clear();
        // A new title: its own delay and choice, and the style sent again to its new player.
        self.sub_active.clear();
        self.sub_style_sent.clear();
        if self.sub_delay_ms != 0 {
            self.sub_set_delay(0);
        }
        let Some(detail) = &self.detail else { return };
        let kind = stremio_kind(detail.item.kind).to_string();
        let id = playing.video.clone();
        if id.starts_with("prov:") {
            return;
        }
        let mut bases: Vec<(String, String)> = Vec::new();
        for addon in self.store.addons.iter().filter(|a| a.enabled) {
            if let Some(m) = &addon.manifest {
                let base = stremio::base_url(&addon.manifest_url);
                if m.supports("subtitles", &kind, &id) && !bases.iter().any(|(b, _)| *b == base) {
                    bases.push((base, m.name.clone()));
                }
            }
        }
        if bases.is_empty() {
            return;
        }
        self.vp_subs_loading = true;
        self.spawn(move || {
            let mut found = Vec::new();
            for (base, name) in bases {
                if let Ok(list) = stremio::fetch_subtitles(&base, &kind, &id) {
                    found.extend(list.into_iter().map(|(url, lang)| (url, lang, name.clone())));
                }
            }
            JobResult::Subtitles { video: id, list: label_subtitles(found) }
        });
    }

    pub fn subtitles_arrived(&mut self, video: String, list: Vec<FoundSubtitle>) {
        if video == self.vp_subs_for {
            self.vp_subs = list;
            self.vp_subs_loading = false;
        }
    }

    /// Carries out a subtitle choice. Gives back false when there was nothing to do.
    pub fn vp_choose_subtitle(&mut self, value: &str) -> bool {
        if value == "off" {
            tv::select_track("captions", "off");
        } else if let Some(id) = value.strip_prefix("t:") {
            tv::select_track("captions", id);
        } else if let Some(sub) = value.strip_prefix("u:").and_then(|i| i.parse::<usize>().ok()).and_then(|i| self.vp_subs.get(i).cloned()) {
            if util::is_web_url(&sub.url) {
                tv::external_subtitle(&sub.url);
                self.toast(format!("{} subtitles", sub.label));
            }
        } else {
            return false;
        }
        true
    }

    // --- Keys ---

    /// The keys over an On-Demand title or any movie. True when the player was left.
    pub fn vp_keys(&mut self, ctx: &egui::Context, status: &tv::VideoStatus, now: f64) -> bool {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (left, right, up, down, enter) = (
            pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowRight),
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::Enter) || pressed(egui::Key::Space),
        );
        let back = pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);
        let menu = pressed(egui::Key::M);
        let (rewind, forward) = (pressed(egui::Key::F8), pressed(egui::Key::F9));
        if !(left || right || up || down || enter || back || menu || rewind || forward) {
            return false;
        }
        let timeout = self.panels_timeout().max(1.0);
        let showing = self.osd_until > now || status.paused;
        let seek = |app: &App, back: bool| step_seconds(&app.opt(if back { "skip_back" } else { "skip_fwd" })) * 1000;
        if rewind || forward {
            let step = step_seconds(&self.opt(if rewind { "skip_rw" } else { "skip_ff" })) * 1000;
            tv::seek_by(if rewind { -step } else { step });
            self.osd_until = now + timeout;
            return false;
        }
        if menu {
            self.vp_open_choice(Button::More);
            return false;
        }
        if !showing {
            if back {
                self.leave_player();
                return true;
            }
            if enter {
                tv::toggle_pause();
                self.vp_focus = 0;
                self.vp_cursor = 0;
            } else if left || right {
                tv::seek_by(if left { -seek(self, true) } else { seek(self, false) });
                self.vp_focus = 1;
            }
            self.osd_until = now + timeout;
            return false;
        }
        self.osd_until = now + timeout;
        if back {
            if status.paused {
                self.leave_player();
                return true;
            }
            self.osd_until = 0.0;
            return false;
        }
        if self.vp_focus == 1 {
            if left || right {
                tv::seek_by(if left { -seek(self, true) } else { seek(self, false) });
            } else if down {
                self.vp_focus = 0;
            } else if enter {
                tv::toggle_pause();
            }
            return false;
        }
        let buttons = self.vp_buttons();
        self.vp_cursor = self.vp_cursor.min(buttons.len() - 1);
        if left {
            self.vp_cursor = self.vp_cursor.saturating_sub(1);
        } else if right {
            self.vp_cursor = (self.vp_cursor + 1).min(buttons.len() - 1);
        } else if up {
            self.vp_focus = 1;
        } else if down {
            self.osd_until = 0.0;
        } else if enter {
            let button = buttons[self.vp_cursor];
            return self.vp_press(button);
        }
        false
    }

    fn vp_press(&mut self, button: Button) -> bool {
        match button {
            Button::PlayPause => tv::toggle_pause(),
            Button::Next => self.vp_play_next(),
            Button::Sources | Button::Episodes => {
                self.leave_player();
                self.screen = Screen::OnDemand;
                if button == Button::Sources {
                    self.od_view = 2;
                    self.od_src_zone = 1;
                } else {
                    self.od_view = 1;
                    self.od_zone = 2;
                }
                return true;
            }
            other => self.vp_open_choice(other),
        }
        false
    }

    fn vp_open_choice(&mut self, button: Button) {
        match button {
            Button::Subtitles => {
                self.subs_panel_open();
            }
            Button::Audio => self.player_button("audio"),
            Button::Display => self.player_button("display"),
            _ => {
                let options = vec![("Video quality".to_string(), "video".to_string()), ("Audio tracks".to_string(), "audio".to_string()), ("Display mode".to_string(), "display".to_string()), ("Sleep timer".to_string(), "sleep".to_string())];
                self.player_choice = Some(("more".to_string(), options, 0));
            }
        }
    }

    // --- Drawing ---

    pub fn vp_draw(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect, status: &tv::VideoStatus, now: f64) {
        self.vp_find_subtitles();
        // Subtitle text sits above the interface, so it is raised clear of the controls and hidden behind side panels.
        let controls = self.osd_until > now || status.paused;
        let style = self.sub_style_text(if controls && self.subs_panel.is_none() { 0.22 } else { 0.0 }, self.player_choice.is_none());
        if style != self.sub_style_sent {
            tv::subtitle_style(&style);
            self.sub_style_sent = style;
        }
        if !(self.osd_until > now || status.paused) || status.state == VideoState::Loading && status.duration_ms <= 0 {
            return;
        }
        let painter = ui.painter_at(screen);
        let od = self.od_now();
        // Shades at the top for the clock, and at the bottom for the controls.
        let top = Rect::from_min_size(screen.min, Vec2::new(screen.width(), 110.0));
        let mut mesh = egui::Mesh::default();
        for (p, c) in [(top.left_top(), Color32::from_black_alpha(150)), (top.right_top(), Color32::from_black_alpha(150)), (top.left_bottom(), Color32::TRANSPARENT), (top.right_bottom(), Color32::TRANSPARENT)] {
            mesh.colored_vertex(p, c);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 3, 2);
        let bottom = Rect::from_min_max(Pos2::new(screen.left(), screen.bottom() - 250.0), screen.max);
        let base = mesh.vertices.len() as u32;
        for (p, c) in [(bottom.left_top(), Color32::TRANSPARENT), (bottom.right_top(), Color32::TRANSPARENT), (bottom.left_bottom(), Color32::from_black_alpha(215)), (bottom.right_bottom(), Color32::from_black_alpha(215))] {
            mesh.colored_vertex(p, c);
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base + 1, base + 3, base + 2);
        painter.add(Shape::mesh(mesh));

        let right = screen.right() - 31.0;
        let local = chrono::Local::now();
        painter.text(Pos2::new(right, screen.top() + 58.0), Align2::RIGHT_CENTER, local.format("%-I:%M %p").to_string(), FontId::proportional(17.0), Color32::WHITE);
        if status.duration_ms > 0 {
            let left_ms = (status.duration_ms - status.position_ms).max(0);
            let ends = local + chrono::Duration::milliseconds(left_ms);
            painter.text(Pos2::new(right, screen.top() + 74.0), Align2::RIGHT_CENTER, format!("Ends at {}", ends.format("%-I:%M %p")), FontId::proportional(12.5), Color32::from_gray(210));
        }

        // The title, the episode and the source.
        let x = screen.left() + 32.0;
        let title = od.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| self.now_playing.clone());
        painter.text(Pos2::new(x, screen.top() + 561.0), Align2::LEFT_CENTER, truncate(&title, 60), FontId::proportional(26.7), Color32::WHITE);
        let mut line_y = screen.top() + 585.0;
        if let Some(p) = &od {
            if !p.episode.is_empty() {
                painter.text(Pos2::new(x, line_y), Align2::LEFT_CENTER, truncate(&p.episode, 70), FontId::proportional(18.7), Color32::from_gray(235));
                line_y += 18.0;
            }
            if !p.via.is_empty() {
                painter.text(Pos2::new(x, line_y), Align2::LEFT_CENTER, truncate(&p.via, 80), FontId::proportional(15.3), Color32::from_gray(190));
            }
        }

        // How far along: white for what's been watched.
        let on_bar = self.vp_focus == 1;
        let bar_h = if on_bar { 7.0 } else { 5.3 };
        let bar = Rect::from_min_max(Pos2::new(x, screen.top() + 627.0 - bar_h / 2.0), Pos2::new(right, screen.top() + 627.0 + bar_h / 2.0));
        painter.rect_filled(bar, Rounding::same(bar_h / 2.0), Color32::from_white_alpha(70));
        let done = if status.duration_ms > 0 { status.position_ms as f32 / status.duration_ms as f32 } else { 0.0 };
        let knob = bar.left() + bar.width() * done.clamp(0.0, 1.0);
        painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(knob.max(bar.left() + bar_h), bar.bottom())), Rounding::same(bar_h / 2.0), Color32::WHITE);
        if on_bar {
            painter.circle_filled(Pos2::new(knob, bar.center().y), 9.0, Color32::WHITE);
        }

        // The buttons, and the time on the right.
        let row = screen.top() + 672.0;
        let buttons = self.vp_buttons();
        self.vp_cursor = self.vp_cursor.min(buttons.len() - 1);
        let mut hit = None;
        for (i, button) in buttons.iter().enumerate() {
            let c = if i == 0 { Pos2::new(screen.left() + 56.0, row) } else { Pos2::new(screen.left() + 108.0 + (i - 1) as f32 * 52.0, row) };
            let focused = self.vp_focus == 0 && self.vp_cursor == i;
            let radius = if i == 0 { 26.7 } else { 22.0 };
            if focused {
                painter.circle_filled(c, radius, Color32::WHITE);
            }
            button_icon(&painter, *button, c, if focused { Color32::from_gray(20) } else { Color32::WHITE }, status.paused);
            if ui.interact(Rect::from_center_size(c, Vec2::splat(radius * 2.0)), ui.id().with(("vp_button", i)), tv::sense_click()).clicked() {
                hit = Some(i);
            }
        }
        let time = if status.duration_ms > 0 { format!("{} / {}", clock(status.position_ms / 1000), clock(status.duration_ms / 1000)) } else { clock(status.position_ms / 1000) };
        painter.text(Pos2::new(right, row), Align2::RIGHT_CENTER, time, FontId::proportional(17.0), Color32::WHITE);
        let _ = t;
        if let Some(i) = hit {
            self.vp_focus = 0;
            self.vp_cursor = i;
            self.osd_until = now + self.panels_timeout().max(1.0);
            self.vp_press(buttons[i]);
        }
    }

    // --- My list ---

    /// The posters of My movies or My shows. OK opens the title's On-Demand page.
    pub fn my_list_keys(&mut self, ctx: &egui::Context, kind: VodKind) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let items: Vec<VodItem> = self.store.my_list.iter().filter(|v| v.kind == kind).cloned().collect();
        if !self.ml_in_grid {
            if pressed(egui::Key::ArrowRight) && !items.is_empty() {
                self.ml_in_grid = true;
                self.ml_cursor = 0;
            }
            return;
        }
        if items.is_empty() {
            self.ml_in_grid = false;
            return;
        }
        let columns = self.ml_columns.max(1);
        self.ml_cursor = self.ml_cursor.min(items.len() - 1);
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || (pressed(egui::Key::ArrowLeft) && self.ml_cursor % columns == 0) {
            self.ml_in_grid = false;
        } else if pressed(egui::Key::ArrowLeft) {
            self.ml_cursor -= 1;
        } else if pressed(egui::Key::ArrowRight) {
            self.ml_cursor = (self.ml_cursor + 1).min(items.len() - 1);
        } else if pressed(egui::Key::ArrowUp) {
            self.ml_cursor = self.ml_cursor.saturating_sub(columns);
        } else if pressed(egui::Key::ArrowDown) {
            self.ml_cursor = (self.ml_cursor + columns).min(items.len() - 1);
        } else if pressed(egui::Key::Enter) {
            if let Some(item) = items.get(self.ml_cursor).cloned() {
                self.od_open(item);
                self.od_return_to = Some(Screen::MyList);
            }
        }
    }

    pub fn my_list_grid(&mut self, ui: &mut egui::Ui, t: &Theme, kind: VodKind) {
        let items: Vec<VodItem> = self.store.my_list.iter().filter(|v| v.kind == kind).cloned().collect();
        let rect = ui.max_rect();
        let painter = ui.painter_at(rect);
        let pitch = Vec2::new(126.0, 236.0);
        let columns = (((rect.width() - 16.0) / pitch.x).floor() as usize).max(1);
        self.ml_columns = columns;
        let chosen_row = self.ml_cursor / columns;
        let first_row = if self.ml_in_grid { chosen_row.saturating_sub(1) } else { 0 };
        let mut clicked = None;
        for (i, item) in items.iter().enumerate().skip(first_row * columns) {
            let (row, col) = (i / columns - first_row, i % columns);
            let area = Rect::from_min_size(rect.left_top() + Vec2::new(16.0 + col as f32 * pitch.x, 24.0 + row as f32 * pitch.y), Vec2::new(114.0, 171.0));
            if area.top() > rect.bottom() {
                break;
            }
            match self.image_sized(&item.poster, 200, 300) {
                Some(texture) => {
                    let mut shape = egui::epaint::RectShape::filled(area, Rounding::same(8.0), Color32::WHITE);
                    shape.fill_texture_id = texture.id();
                    shape.uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    painter.add(shape);
                }
                None => placeholder_tile(&painter, area, &item.title, t),
            }
            if self.ml_in_grid && i == self.ml_cursor {
                painter.rect_stroke(area.expand(2.5), Rounding::same(10.0), Stroke::new(2.7_f32, Color32::WHITE));
            }
            painter.text(Pos2::new(area.left(), area.bottom() + 16.0), Align2::LEFT_CENTER, truncate(&item.title, 15), FontId::proportional(15.0), Color32::WHITE);
            if !item.year.is_empty() {
                painter.text(Pos2::new(area.left(), area.bottom() + 34.0), Align2::LEFT_CENTER, &item.year, FontId::proportional(13.0), Color32::from_gray(170));
            }
            if ui.interact(area, ui.id().with(("my_poster", i)), tv::sense_click()).clicked() {
                clicked = Some((i, item.clone()));
            }
        }
        if let Some((i, item)) = clicked {
            self.ml_in_grid = true;
            self.ml_cursor = i;
            self.od_open(item);
            self.od_return_to = Some(Screen::MyList);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn subtitles_are_named_with_english_first_and_numbered() {
        let found = vec![
            ("https://s/1".to_string(), "spa".to_string(), "A".to_string()),
            ("https://s/2".to_string(), "eng".to_string(), "A".to_string()),
            ("https://s/3".to_string(), "eng".to_string(), "A".to_string()),
            ("https://s/2".to_string(), "eng".to_string(), "A".to_string()),
            ("https://s/4".to_string(), "xyz".to_string(), "A".to_string()),
        ];
        let labels: Vec<String> = label_subtitles(found).into_iter().map(|s| s.label).collect();
        assert_eq!(labels, vec!["English", "English 2", "Spanish", "XYZ"]);
    }

    #[test]
    fn lengths_read_like_a_clock() {
        assert_eq!(clock(32), "0:32");
        assert_eq!(clock(3850), "1:04:10");
    }
}
