//! The subtitle panel for On-Demand titles: languages, the subtitles in the chosen language, and the style
//! of the text. Its functions follow Nuvio's subtitle panel; its look is this app's own (Settings pages' colours).
//! Style ranges, steps, defaults and colours are Nuvio's (PlayerSettingsDataStore.kt, SubtitleColorPresets.kt),
//! GPL-3.0; the bottom-offset formula is from its player layout code.

use crate::app::App;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_vodplayer::language_name;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Stroke, Vec2};

pub const COLORS: [&str; 6] = ["#FFFFFF", "#D9D9D9", "#FFD700", "#00E5FF", "#FF5C5C", "#00FF88"];
pub const OUTLINE_COLORS: [&str; 4] = ["#000000", "#FFFFFF", "#00E5FF", "#FF5C5C"];
const DELAY_LIMIT_MS: i64 = 180_000;

#[derive(Clone, Debug, PartialEq)]
pub struct SubEntry {
    pub lang: String,
    pub chip: String,
    pub name: String,
    pub id: String,
    pub value: String,
}

#[derive(Clone, Debug, Default)]
pub struct SubsPanel {
    /// 0 languages, 1 subtitles, 2 style.
    pub column: u8,
    pub lang: usize,
    pub entry: usize,
    pub style: usize,
    pub entries: Vec<SubEntry>,
    pub langs: Vec<String>,
}

/// Rows of the style column.
#[derive(Clone, Copy, PartialEq)]
enum Row {
    Delay,
    Size,
    Bold,
    Color,
    Opacity,
    Outline,
    OutlineColor,
    Bottom,
    Reset,
}
const ROWS: [Row; 9] = [Row::Delay, Row::Size, Row::Bold, Row::Color, Row::Opacity, Row::Outline, Row::OutlineColor, Row::Bottom, Row::Reset];

fn row_height(row: Row) -> f32 {
    match row {
        Row::Delay => 52.0,
        Row::Color | Row::OutlineColor => 96.0,
        Row::Reset => 64.0,
        _ => 100.0,
    }
}

/// The gap above the bottom of the picture, as a fraction of its height, for Nuvio's bottom offset (a percentage).
pub fn bottom_fraction(offset: f32) -> f32 {
    let p = (offset / 400.0).max(0.0);
    p + (1.0 - p) * (0.06 + offset / 250.0).clamp(0.0, 0.4)
}

fn parse_color(hex: &str) -> Color32 {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0xFFFFFF);
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

impl App {
    fn sub_int(&self, key: &str) -> i32 {
        self.opt(key).parse().unwrap_or(0)
    }

    /// The text of what the subtitle view is told: style, where it sits, and whether it shows.
    pub fn sub_style_text(&self, raise_to: f32, show: bool) -> String {
        let bottom = bottom_fraction(self.sub_int("sub_bottom") as f32).max(raise_to);
        format!(
            "size={};bold={};color={};opacity={};outline={};outline_color={};bottom={};show={}",
            self.opt("sub_size"),
            self.opt("sub_bold"),
            self.opt("sub_color"),
            self.opt("sub_opacity"),
            self.opt("sub_outline"),
            self.opt("sub_outline_color"),
            bottom,
            if show { 1 } else { 0 }
        )
    }

    fn sub_apply(&mut self) {
        let text = self.sub_style_text(0.0, true);
        tv::subtitle_style(&text);
        self.sub_style_sent = text;
    }

    pub fn sub_set_delay(&mut self, ms: i64) {
        self.sub_delay_ms = ms.clamp(-DELAY_LIMIT_MS, DELAY_LIMIT_MS);
        tv::subtitle_delay(self.sub_delay_ms);
    }

    /// Every subtitle on offer for what's playing, with in-video ones first.
    fn sub_entries(&self) -> Vec<SubEntry> {
        let mut out = Vec::new();
        for (label, id) in tv::tracks("captions").into_iter().filter(|(_, id)| id != "off") {
            let (lang, name) = match label.split_once(" · ") {
                Some((l, n)) => (l.to_string(), n.to_string()),
                None => (label.clone(), label.clone()),
            };
            out.push(SubEntry { lang, chip: "Built in".into(), name, id: String::new(), value: format!("t:{id}") });
        }
        for (i, sub) in self.vp_subs.iter().enumerate() {
            let lang = language_name(&sub.lang);
            let id = sub.url.split(['?', '#']).next().unwrap_or("").rsplit('/').next().unwrap_or("").split('.').next().unwrap_or("").to_string();
            out.push(SubEntry { lang: if lang.is_empty() { "Unknown".into() } else { lang }, chip: sub.addon.clone(), name: sub.label.clone(), id, value: format!("u:{i}") });
        }
        out
    }

    pub fn subs_panel_open(&mut self) {
        let entries = self.sub_entries();
        let mut langs: Vec<String> = Vec::new();
        for e in &entries {
            if !langs.contains(&e.lang) {
                langs.push(e.lang.clone());
            }
        }
        langs.sort_by(|a, b| (a != "English", a).cmp(&(b != "English", b)));
        let active = entries.iter().find(|e| e.value == self.sub_active);
        let lang = active.and_then(|e| langs.iter().position(|l| *l == e.lang)).map(|i| i + 1).unwrap_or(0);
        let entry = active
            .map(|a| entries.iter().filter(|e| e.lang == a.lang).position(|e| e.value == a.value).unwrap_or(0))
            .unwrap_or(0);
        self.subs_panel = Some(SubsPanel { column: if lang == 0 { 0 } else { 1 }, lang, entry, style: 0, entries, langs });
    }

    fn sub_in_lang(p: &SubsPanel) -> Vec<&SubEntry> {
        match p.lang.checked_sub(1).and_then(|i| p.langs.get(i)) {
            Some(l) => p.entries.iter().filter(|e| e.lang == *l).collect(),
            None => Vec::new(),
        }
    }

    fn sub_step(&mut self, row: Row, dir: i32) {
        match row {
            Row::Delay => {
                let d = self.sub_delay_ms + dir as i64 * 100;
                self.sub_set_delay(d);
            }
            Row::Size => {
                let v = (self.sub_int("sub_size") + dir * 10).clamp(50, 200);
                self.set_opt("sub_size", &v.to_string());
            }
            Row::Opacity => {
                let v = (self.sub_int("sub_opacity") + dir * 10).clamp(10, 100);
                self.set_opt("sub_opacity", &v.to_string());
            }
            Row::Bottom => {
                let v = (self.sub_int("sub_bottom") + dir * 5).clamp(-20, 50);
                self.set_opt("sub_bottom", &v.to_string());
            }
            Row::Bold => {
                let v = if self.flag("sub_bold") { "0" } else { "1" };
                self.set_opt("sub_bold", v);
            }
            Row::Outline => {
                let v = if self.flag("sub_outline") { "0" } else { "1" };
                self.set_opt("sub_outline", v);
            }
            Row::Color | Row::OutlineColor => {
                let (key, list): (&str, &[&str]) = if row == Row::Color { ("sub_color", &COLORS) } else { ("sub_outline_color", &OUTLINE_COLORS) };
                let at = list.iter().position(|c| c.eq_ignore_ascii_case(&self.opt(key))).unwrap_or(0) as i32;
                let next = (at + dir).clamp(0, list.len() as i32 - 1) as usize;
                self.set_opt(key, list[next]);
            }
            Row::Reset => {
                for key in ["sub_size", "sub_bold", "sub_color", "sub_opacity", "sub_outline", "sub_outline_color", "sub_bottom"] {
                    let d = crate::options::default_of(key).to_string();
                    self.set_opt(key, &d);
                }
                self.sub_set_delay(0);
            }
        }
        self.mark_dirty();
        self.sub_apply();
    }

    pub fn subs_panel_keys(&mut self, ctx: &egui::Context) {
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let Some(mut p) = self.subs_panel.take() else { return };
        let (left, right, up, down) = (pressed(egui::Key::ArrowLeft), pressed(egui::Key::ArrowRight), pressed(egui::Key::ArrowUp), pressed(egui::Key::ArrowDown));
        let (enter, back) = (pressed(egui::Key::Enter), pressed(egui::Key::Escape) || pressed(egui::Key::Backspace));
        match p.column {
            0 => {
                if back || left {
                    self.sub_apply_hidden_reset();
                    return;
                }
                if up {
                    p.lang = p.lang.saturating_sub(1);
                    p.entry = 0;
                }
                if down {
                    p.lang = (p.lang + 1).min(p.langs.len());
                    p.entry = 0;
                }
                if right && p.lang > 0 {
                    p.column = 1;
                } else if right {
                    p.column = 2;
                }
                if enter && p.lang == 0 {
                    self.vp_choose_subtitle("off");
                    self.sub_active = "off".into();
                }
            }
            1 => {
                let count = Self::sub_in_lang(&p).len();
                if back || left {
                    p.column = 0;
                } else if right {
                    p.column = 2;
                }
                if up {
                    p.entry = p.entry.saturating_sub(1);
                }
                if down {
                    p.entry = (p.entry + 1).min(count.saturating_sub(1));
                }
                if enter {
                    if let Some(value) = Self::sub_in_lang(&p).get(p.entry).map(|e| e.value.clone()) {
                        self.vp_choose_subtitle(&value);
                        self.sub_active = value;
                    }
                }
            }
            _ => {
                if back {
                    p.column = if p.lang == 0 { 0 } else { 1 };
                }
                if up {
                    p.style = p.style.saturating_sub(1);
                }
                if down {
                    p.style = (p.style + 1).min(ROWS.len() - 1);
                }
                let row = ROWS[p.style];
                if left {
                    self.sub_step(row, -1);
                }
                if right {
                    self.sub_step(row, 1);
                }
                if enter && matches!(row, Row::Bold | Row::Outline | Row::Reset) {
                    self.sub_step(row, 1);
                }
            }
        }
        self.subs_panel = Some(p);
    }

    /// Closing the panel: nothing to undo, since each style change was applied as it was made.
    fn sub_apply_hidden_reset(&mut self) {
        self.subs_panel = None;
    }

    pub fn subs_panel_draw(&mut self, ui: &mut egui::Ui, t: &Theme, screen: Rect) {
        let Some(p) = self.subs_panel.clone() else { return };
        let painter = ui.painter_at(screen);
        painter.rect_filled(screen, Rounding::ZERO, Color32::from_black_alpha(205));
        painter.text(Pos2::new(screen.left() + 48.0, screen.top() + 54.0), Align2::LEFT_CENTER, "Subtitles", theme::bold(30.0), Color32::WHITE);
        let w = screen.width();
        let top = screen.top() + 150.0;
        let bottom = screen.bottom() - 40.0;
        let dim = Color32::from_white_alpha(140);
        let pill = Color32::from_white_alpha(26);
        let cols = [
            Rect::from_min_max(Pos2::new(screen.left() + 40.0, top), Pos2::new(screen.left() + w * 0.25, bottom)),
            Rect::from_min_max(Pos2::new(screen.left() + w * 0.27, top), Pos2::new(screen.left() + w * 0.60, bottom)),
            Rect::from_min_max(Pos2::new(screen.left() + w * 0.63, top), Pos2::new(screen.right() - 40.0, bottom)),
        ];
        for (i, name) in ["Languages", "Subtitles", "Subtitle Style"].iter().enumerate() {
            painter.text(Pos2::new(cols[i].left() + 6.0, top - 28.0), Align2::LEFT_CENTER, *name, FontId::proportional(18.0), dim);
        }
        let selected = |focused: bool| if focused { t.selection } else { pill };
        let text_on = |focused: bool| if focused { t.selection_text } else { Color32::WHITE };

        // Languages.
        {
            let c = cols[0];
            let painter = painter.with_clip_rect(c);
            let row_h = 58.0;
            let fits = (c.height() / row_h).floor().max(1.0) as usize;
            let first = p.lang.saturating_sub(fits.saturating_sub(1));
            let total = p.langs.len() + 1;
            for i in first..total.min(first + fits) {
                let area = Rect::from_min_size(Pos2::new(c.left(), c.top() + (i - first) as f32 * row_h), Vec2::new(c.width(), row_h - 6.0));
                let here = i == p.lang;
                if here {
                    painter.rect_filled(area, Rounding::same(10.0), selected(p.column == 0));
                }
                let label = if i == 0 { "None".to_string() } else { p.langs[i - 1].clone() };
                painter.text(area.left_center() + Vec2::new(18.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(20.0), if here { text_on(p.column == 0) } else { Color32::WHITE });
                if i > 0 {
                    let n = p.entries.iter().filter(|e| e.lang == p.langs[i - 1]).count();
                    let badge = Rect::from_center_size(area.right_center() - Vec2::new(24.0, 0.0), Vec2::new(34.0, 26.0));
                    painter.rect_filled(badge, Rounding::same(13.0), t.accent);
                    painter.text(badge.center(), Align2::CENTER_CENTER, n.to_string(), FontId::proportional(15.0), Color32::WHITE);
                }
            }
        }

        // The chosen language's subtitles.
        {
            let c = cols[1];
            let painter = painter.with_clip_rect(c);
            let list = Self::sub_in_lang(&p);
            let row_h = 92.0;
            let fits = (c.height() / row_h).floor().max(1.0) as usize;
            let first = p.entry.saturating_sub(fits.saturating_sub(1));
            if p.lang == 0 {
                painter.text(c.left_top() + Vec2::new(8.0, 20.0), Align2::LEFT_CENTER, "No subtitles", FontId::proportional(18.0), dim);
            }
            for (i, e) in list.iter().enumerate().skip(first).take(fits) {
                let area = Rect::from_min_size(Pos2::new(c.left(), c.top() + (i - first) as f32 * row_h), Vec2::new(c.width(), row_h - 8.0));
                let here = i == p.entry && p.column == 1;
                let active = e.value == self.sub_active;
                if here || active {
                    painter.rect_filled(area, Rounding::same(10.0), if here { t.selection } else { pill });
                }
                let ink = if here { t.selection_text } else { Color32::WHITE };
                let chip = painter.text(area.left_top() + Vec2::new(18.0, 20.0), Align2::LEFT_CENTER, &e.chip, FontId::proportional(14.0), if here { t.selection_text } else { dim });
                painter.rect_stroke(chip.expand2(Vec2::new(8.0, 3.0)), Rounding::same(10.0), Stroke::new(1.0, if here { t.selection_text } else { dim }));
                painter.text(area.left_top() + Vec2::new(18.0, 46.0), Align2::LEFT_CENTER, &e.name, FontId::proportional(20.0), ink);
                if !e.id.is_empty() {
                    painter.text(area.left_top() + Vec2::new(18.0, 68.0), Align2::LEFT_CENTER, &e.id, FontId::proportional(14.0), if here { t.selection_text } else { dim });
                }
                if active {
                    painter.text(area.right_center() - Vec2::new(22.0, 0.0), Align2::CENTER_CENTER, "✓", FontId::proportional(22.0), ink);
                }
            }
        }

        // The style.
        {
            let c = cols[2];
            let painter = painter.with_clip_rect(c);
            let heights: Vec<f32> = ROWS.iter().map(|r| row_height(*r)).collect();
            let tops: Vec<f32> = heights.iter().scan(0.0, |acc, h| { let y = *acc; *acc += h; Some(y) }).collect();
            let total: f32 = heights.iter().sum();
            let mut scroll = 0.0f32;
            let need_bottom = tops[p.style] + heights[p.style];
            if need_bottom > c.height() {
                scroll = (need_bottom - c.height()).min((total - c.height()).max(0.0));
            }
            for (i, row) in ROWS.iter().enumerate() {
                let area = Rect::from_min_size(Pos2::new(c.left(), c.top() + tops[i] - scroll), Vec2::new(c.width(), heights[i] - 6.0));
                if area.bottom() < c.top() || area.top() > c.bottom() {
                    continue;
                }
                let focus = p.column == 2 && p.style == i;
                let label = match row {
                    Row::Delay => "Delay",
                    Row::Size => "Font Size",
                    Row::Bold => "Bold",
                    Row::Color => "Text Color",
                    Row::Opacity => "Text Opacity",
                    Row::Outline => "Outline",
                    Row::OutlineColor => "Outline Color",
                    Row::Bottom => "Bottom Offset",
                    Row::Reset => "",
                };
                let ring = |r: Rect| {
                    if focus {
                        painter.rect_stroke(r.expand(4.0), Rounding::same(14.0), Stroke::new(2.5, Color32::WHITE));
                    }
                };
                let button = |r: Rect, text: &str, on: bool| {
                    painter.rect_filled(r, Rounding::same(12.0), if on { t.accent } else { pill });
                    painter.text(r.center(), Align2::CENTER_CENTER, text, FontId::proportional(20.0), Color32::WHITE);
                };
                if *row == Row::Delay {
                    ring(area);
                    painter.text(area.left_center() + Vec2::new(14.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(20.0), Color32::WHITE);
                    painter.text(area.right_center() - Vec2::new(14.0, 0.0), Align2::RIGHT_CENTER, format!("{}ms", self.sub_delay_ms), FontId::proportional(20.0), Color32::WHITE);
                    continue;
                }
                if *row == Row::Reset {
                    let r = Rect::from_min_size(area.left_top() + Vec2::new(0.0, 6.0), Vec2::new(200.0, 48.0));
                    button(r, "Reset Defaults", false);
                    if focus {
                        painter.rect_stroke(r.expand(3.0), Rounding::same(14.0), Stroke::new(2.5, Color32::WHITE));
                    }
                    continue;
                }
                painter.text(area.left_top() + Vec2::new(2.0, 14.0), Align2::LEFT_CENTER, label, FontId::proportional(18.0), Color32::from_white_alpha(210));
                let control = Rect::from_min_size(area.left_top() + Vec2::new(0.0, 32.0), Vec2::new(area.width().min(230.0), 52.0));
                match row {
                    Row::Size | Row::Opacity | Row::Bottom => {
                        let value = match row {
                            Row::Size => format!("{}%", self.opt("sub_size")),
                            Row::Opacity => format!("{}%", self.opt("sub_opacity")),
                            _ => self.opt("sub_bottom"),
                        };
                        ring(control);
                        button(Rect::from_min_size(control.min, Vec2::new(52.0, 52.0)), "−", false);
                        button(Rect::from_min_size(control.min + Vec2::new(60.0, 0.0), Vec2::new(110.0, 52.0)), &value, false);
                        button(Rect::from_min_size(control.min + Vec2::new(178.0, 0.0), Vec2::new(52.0, 52.0)), "+", false);
                    }
                    Row::Bold | Row::Outline => {
                        let on = self.flag(if *row == Row::Bold { "sub_bold" } else { "sub_outline" });
                        let r = Rect::from_min_size(control.min, Vec2::new(86.0, 52.0));
                        ring(r);
                        button(r, if on { "On" } else { "Off" }, on);
                    }
                    Row::Color | Row::OutlineColor => {
                        let (key, list): (&str, &[&str]) = if *row == Row::Color { ("sub_color", &COLORS) } else { ("sub_outline_color", &OUTLINE_COLORS) };
                        let current = self.opt(key);
                        let wide = Rect::from_min_size(area.left_top() + Vec2::new(0.0, 30.0), Vec2::new(list.len() as f32 * 58.0, 56.0));
                        ring(wide);
                        for (k, hex) in list.iter().enumerate() {
                            let centre = Pos2::new(wide.left() + 28.0 + k as f32 * 58.0, wide.center().y);
                            painter.circle_filled(centre, 20.0, parse_color(hex));
                            if hex.eq_ignore_ascii_case(&current) {
                                painter.circle_stroke(centre, 25.0, Stroke::new(3.0, Color32::from_gray(235)));
                            }
                        }
                    }
                    _ => {}
                }
            }
        }
    }
}
