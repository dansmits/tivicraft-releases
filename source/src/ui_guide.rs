//! The window frame, the TV guide and the recordings list.

use crate::tv::{self, TextField};
use crate::app::*;
use crate::model::*;
use crate::theme::{self, Theme};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Stroke, Vec2};

const NAV_WIDTH: f32 = 75.0;
const NAV_OPEN_WIDTH: f32 = 293.0;
const GROUP_WIDTH: f32 = 339.0;
pub const PREVIEW_HEIGHT: f32 = 274.0;
const TILE_TOP: f32 = 16.0;
pub const TILE_WIDTH: f32 = 427.0;

/// Where the picture sits in a preview band that starts at `top_left`.
pub fn preview_tile_rect(top_left: Pos2) -> Rect {
    Rect::from_min_size(top_left + Vec2::new(0.0, TILE_TOP), Vec2::new(TILE_WIDTH, TILE_WIDTH * 9.0 / 16.0))
}
const TIME_BAR_HEIGHT: f32 = 34.0;
const ROW_GAP_BELOW_BAR: f32 = 5.0;
const GROUP_ROW: f32 = 51.3;
const ROW_HEIGHT: f32 = 52.0;
const CHANNEL_WIDTH: f32 = 339.0;
const PIXELS_PER_MINUTE: f32 = 7.11;
pub const GUIDE_FONT: f32 = 20.0;

/// The guide's cell colours, worked out from the theme's shades.
pub fn plain_cell(t: &Theme) -> Color32 {
    t.bg_dark.lerp_to_gamma(t.bg, 0.5)
}
pub fn selected_row_cell(t: &Theme) -> Color32 {
    t.bg_light.lerp_to_gamma(Color32::WHITE, 0.073)
}
pub fn selected_cell(t: &Theme) -> Color32 {
    t.bg_light.lerp_to_gamma(Color32::WHITE, 0.108)
}

/// Fits a picture inside a box without stretching it.
pub fn fit_rect(size: [usize; 2], area: Rect) -> Rect {
    let (w, h) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let scale = (area.width() / w).min(area.height() / h);
    Rect::from_center_size(area.center(), Vec2::new(w * scale, h * scale))
}

/// A plain colour tile with initials, used in place of a logo or poster.
pub fn placeholder_tile(painter: &egui::Painter, rect: Rect, name: &str, t: &Theme) {
    let seed = name.bytes().fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
    let mix = (seed % 40) as f32 / 100.0;
    let color = t.bg_light.lerp_to_gamma(Color32::WHITE, 0.04 + mix * 0.2);
    painter.rect_filled(rect, Rounding::same(4.0), color);
    let initials: String = name
        .split_whitespace()
        .filter_map(|w| w.chars().next())
        .take(2)
        .flat_map(|c| c.to_uppercase())
        .collect();
    painter.text(
        rect.center(),
        Align2::CENTER_CENTER,
        initials,
        FontId::proportional((rect.height() * 0.32).clamp(11.0, 34.0)),
        Color32::WHITE,
    );
}

pub fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max_chars.saturating_sub(1)).collect();
        format!("{cut}…")
    }
}

/// Paints text over up to two lines, centered in its rectangle.
fn two_line_text(painter: &egui::Painter, rect: Rect, text: &str, font: FontId, color: Color32) {
    let galley = crate::emoji::layout(painter.ctx(), text, font.clone(), color, rect.width());
    let height = galley.size().y.min(painter.ctx().fonts(|f| f.row_height(&font)) * 2.0);
    crate::emoji::paint(&painter.with_clip_rect(Rect::from_min_size(Pos2::new(rect.left(), rect.center().y - height / 2.0), Vec2::new(rect.width(), height))), Pos2::new(rect.left(), rect.center().y - height / 2.0), &galley);
}

/// Paints text cut to fit a width, inside its own clip.
pub fn clipped_text(painter: &egui::Painter, rect: Rect, pos: Pos2, text: &str, font: FontId, color: Color32) {
    crate::emoji::text(&painter.with_clip_rect(rect.intersect(painter.clip_rect())), pos, Align2::LEFT_CENTER, text, font, color);
}

/// Shown on a device tied to a management server, wherever it says so.
pub const MANAGED_TEXT: &str = "Managed Remotely";

impl App {
    /// What the remote needs before anything is drawn: which controls it can move to, and when to stop.
    /// The channel "Autoplay channels" should start: the one the remote rests on, unless it's playing already.
    fn autoplay_target(&self) -> Option<String> {
        let key = match self.screen {
            Screen::Guide => self.selected_channel.clone(),
            Screen::Sports if self.sports_focus == 1 => self.sports_matches.get(self.sports_cursor)?.channel_key.clone(),
            _ => return None,
        };
        (!key.is_empty() && key != self.playing).then_some(key)
    }

    fn prepare_for_remote(&mut self, ctx: &egui::Context) {
        // Autoplay channels, and the timeout that goes to full screen on its own.
        let now = ctx.input(|i| i.time);
        if self.autoplay_at.is_some_and(|at| now >= at) {
            match self.autoplay_target() {
                Some(key) => self.actions.push(Action::Play(key)),
                None => self.autoplay_at = None,
            }
        }
        let timeout: f64 = self.opt("preview_timeout").parse().unwrap_or(0.0);
        if timeout > 0.0 && self.on_preview_screen() && self.video_open && self.player_live && self.flag("preview_on") && self.popup.is_none() && now - self.last_key_time >= timeout {
            self.player_return = self.screen;
            self.screen = Screen::Player;
            self.enter_full_screen();
        }
        if self.autoplay_at.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        if self.video_open && !matches!(self.screen, Screen::Guide | Screen::Sports | Screen::Settings | Screen::Player) && !self.search_keeps_picture() {
            self.stop_video();
        }
        let focused = ctx.memory(|m| m.focused());
        // Nothing can be done on the invisible starting point, so don't stay there.
        let anchor: Option<egui::Id> = ctx.data(|d| d.get_temp(egui::Id::new("tv_anchor")));
        if focused.is_some() && focused == anchor {
            self.press_tab = Some(false);
            ctx.request_repaint();
        }
        let slider: Option<egui::Id> = ctx.data(|d| d.get_temp(egui::Id::new("tv_slider")));
        // A control that stayed chosen after Left had nothing further left, unless it's a slider using the key.
        self.left_edge = self.left_from.take().is_some_and(|from| focused == Some(from) && slider != Some(from));
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if pressed(egui::Key::ArrowLeft) && focused.is_some() {
            self.left_from = focused;
            ctx.request_repaint();
        }
        // Nothing lies straight below or above: go on to the next or previous control on the page instead.
        if let Some((from, up)) = self.vertical_from.take() {
            if focused == Some(from) && !ctx.memory(|m| m.any_popup_open()) {
                self.press_tab = Some(up);
                ctx.request_repaint();
            }
        }
        let (up, down) = (pressed(egui::Key::ArrowUp), pressed(egui::Key::ArrowDown));
        if let (Some(from), true, false) = (focused, up || down, focused == anchor) {
            self.vertical_from = Some((from, up));
            ctx.request_repaint();
        }
        if focused.is_some() {
            return;
        }
        let up_down = pressed(egui::Key::ArrowUp) || pressed(egui::Key::ArrowDown);
        let wants_a_control = match self.screen {
            _ if self.pin_prompt.is_some() => up_down,
            // The side menu has the keys while it's open.
            _ if self.menu_level == 2 => false,
            Screen::Recordings => up_down,
            Screen::MyList => pressed(egui::Key::ArrowRight),
            _ => false,
        };
        if wants_a_control {
            self.focus_first = true;
            ctx.request_repaint();
        }
    }

    pub fn draw(&mut self, ctx: &egui::Context) {
        if tv::INSIDE {
            // In picture-in-picture only the video shows, in the TV's own small window.
            let pip = self.video_open && tv::in_pip();
            if pip != self.was_in_pip {
                self.was_in_pip = pip;
                tv::forget_rects();
            }
            if pip {
                ctx.request_repaint_after(std::time::Duration::from_millis(500));
                return;
            }
            self.prepare_for_remote(ctx);
        }
        let t = self.theme();
        if self.welcome_showing() {
            self.welcome_screen(ctx, &t);
            self.draw_windows(ctx, &t);
            return;
        }
        let in_settings = self.screen == Screen::Settings;
        if in_settings {
            // The menu can grow while Settings is open, when a playlist or add-on brings movies.
            self.rail_cursor = self.rail_entries().len();
        }
        self.rail_keys(ctx);
        // A title's page and its sources fill the screen, as in Nuvio.
        let full_page = self.screen == Screen::OnDemand && self.od_view > 0;
        let show_rail = !full_page && (self.screen != Screen::Search || self.menu_level == 2) && self.screen != Screen::Player && (self.screen != Screen::Guide || self.menu_level > 0);
        if show_rail {
            let expanded = in_settings || self.menu_level == 2 || self.rail_hover;
            let width = if expanded { NAV_OPEN_WIDTH } else { NAV_WIDTH };
            egui::SidePanel::left("nav")
                .exact_width(width)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::none().fill(t.bg))
                .show(ctx, |ui| self.nav(ui, &t, expanded));
            self.rail_hover = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.x < width);
        } else {
            self.rail_hover = false;
        }

        // On the My list posters, Left and Back step back within that screen first.
        let my_grid = self.screen == Screen::MyList && self.ml_in_grid;
        let screen_at_start = self.screen;
        match self.screen {
            Screen::Guide | Screen::Settings => self.guide_screen(ctx, &t),
            Screen::Movies => self.vod_screen(ctx, &t, VodKind::Movie),
            Screen::Shows => self.vod_screen(ctx, &t, VodKind::Show),
            Screen::Recordings => self.recordings_screen(ctx, &t),
            Screen::Sports => self.sports_screen(ctx, &t),
            Screen::Search => self.search_screen(ctx, &t),
            Screen::OnDemand => self.ondemand_screen(ctx, &t),
            Screen::MyList => self.my_list_screen(ctx, &t),
            Screen::Player => self.player_screen(ctx, &t),
        }

        // Back or Left steps out to the side menu from the simple screens. Movies, TV shows and
        // Sports handle these keys themselves, because they have levels of their own.
        // Only on a screen that was showing when the key came: Back that just left the player mustn't count twice.
        if matches!(self.screen, Screen::Recordings | Screen::Search | Screen::MyList) && !my_grid && self.screen == screen_at_start {
            let left = self.left_is_back(ctx);
            let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Backspace));
            // While typing in Search, Left moves the cursor unless there's nothing typed yet.
            let empty_search = self.screen == Screen::Search && self.search_text.is_empty();
            let typing = ctx.wants_keyboard_input() && !tv::INSIDE;
            if (!typing && (left || back)) || (empty_search && left) {
                self.back_to_rail();
            }
        }

        if in_settings {
            self.settings_overlay(ctx, &t);
        }
        self.popup_overlay(ctx, &t);
        self.draw_windows(ctx, &t);
    }

    /// The windows that can show over any screen.
    fn draw_windows(&mut self, ctx: &egui::Context, t: &Theme) {
        self.exit_window(ctx, t);
        self.description_window(ctx);
        self.pin_window(ctx);
        self.phone_window(ctx, t);
        self.scrob_window(ctx, t);
        if self.phone.is_none() {
            self.phone_was_open = false;
        }
        self.menu_text_window(ctx);
        self.group_menu_window(ctx, t);
        self.admin_message_window(ctx, t);
        self.reminder_window(ctx, t);
        self.draw_toasts(ctx, t);
    }

    /// Steps out of a screen to the side menu, with that screen's entry chosen.
    pub fn back_to_rail(&mut self) {
        // Before any playlist there's no side menu: Back from Settings returns to the first-run screen.
        if self.welcome_showing() {
            self.welcome_return();
            return;
        }
        let entries = self.rail_entries();
        let label = match self.screen {
            Screen::Movies | Screen::Shows | Screen::OnDemand => "VOD",
            Screen::Sports => "Sports",
            Screen::Recordings => "Recordings",
            Screen::MyList => "My list",
            Screen::Search => "Search",
            _ => "TV",
        };
        self.rail_cursor = if self.screen == Screen::Settings {
            entries.len()
        } else {
            entries.iter().position(|e| *e == label).unwrap_or(1)
        };
        self.menu_level = 2;
        // The screen stays behind the menu. Settings and the player have none to show.
        self.search_focus_list = false;
        self.search_on_mic = false;
        if matches!(self.screen, Screen::Settings | Screen::Player) {
            self.screen = Screen::Guide;
        }
        self.od_view = 0;
        self.ml_in_grid = false;
    }

    /// The side menu's keys, on any screen. The screen beside it follows the highlighted entry, and these keys
    /// go no further, so the screen behind doesn't act on them too.
    fn rail_keys(&mut self, ctx: &egui::Context) {
        let busy = self.pin_prompt.is_some() || self.popup.is_some() || self.description.is_some() || self.exit_ask.is_some() || self.menu_text.is_some() || self.phone.is_some();
        let full_page = self.screen == Screen::OnDemand && self.od_view > 0;
        if self.menu_level != 2 || busy || full_page || ctx.wants_keyboard_input() || matches!(self.screen, Screen::Settings | Screen::Player) {
            return;
        }
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (up, down, left, right, enter) = (
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowRight),
            pressed(egui::Key::Enter),
        );
        let back = pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);
        if !(up || down || left || right || enter || back) {
            return;
        }
        let entries = self.rail_entries();
        if up || down {
            self.rail_cursor = if up { self.rail_cursor.saturating_sub(1) } else { (self.rail_cursor + 1).min(entries.len()) };
            match entries.get(self.rail_cursor).copied() {
                Some(entry) => self.rail_preview(entry),
                // Settings open over the TV guide, so the guide shows beside the menu there,
                // and Right from it goes back to the guide.
                None => self.rail_preview("TV"),
            }
        } else if enter || right {
            match entries.get(self.rail_cursor).copied() {
                Some(entry) => self.rail_go(entry),
                // Only OK opens Settings. Right goes back to the screen behind the menu.
                None if right => {
                    let behind = entries.iter().copied().find(|e| self.rail_is_current(e)).unwrap_or("TV");
                    self.rail_go(behind);
                }
                None => self.rail_go("Settings"),
            }
        } else if left {
            // Left does nothing on the side menu. Only Back offers to leave the app.
        } else {
            // Back from the side menu would leave the app, so it asks first. Cancel is chosen to begin with,
            // so pressing Back or OK over and over never quits by accident.
            self.exit_ask = Some((1, true));
        }
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. })));
    }

    /// Shows the screen of the highlighted side menu entry, without going into it.
    fn rail_preview(&mut self, entry: &str) {
        match entry {
            "Search" => {
                self.screen = Screen::Search;
                self.search_focus_list = false;
                self.search_on_mic = false;
            }
            "TV" => self.screen = Screen::Guide,
            "VOD" => {
                self.screen = Screen::OnDemand;
                self.od_view = 0;
            }
            "Sports" => {
                self.screen = Screen::Sports;
                if self.games.is_empty() {
                    self.refresh_sports();
                }
            }
            "Recordings" => self.screen = Screen::Recordings,
            "My list" => {
                self.screen = Screen::MyList;
                self.ml_in_grid = false;
            }
            _ => {}
        }
    }

    pub fn rail_entries(&self) -> Vec<&'static str> {
        let has_vod = self.store.addons.iter().any(|a| a.enabled) || self.store.playlists.iter().any(|p| p.enabled_vod && !p.vod.is_empty());
        let mut entries = vec!["Search", "TV"];
        if has_vod {
            entries.push("VOD");
        }
        entries.extend(["Sports", "Recordings", "My list"]);
        entries
    }

    fn rail_is_current(&self, entry: &str) -> bool {
        match entry {
            "Search" => self.screen == Screen::Search,
            "TV" => self.screen == Screen::Guide,
            "VOD" => matches!(self.screen, Screen::OnDemand | Screen::Movies | Screen::Shows),
            "Sports" => self.screen == Screen::Sports,
            "Recordings" => self.screen == Screen::Recordings,
            "My list" => self.screen == Screen::MyList,
            _ => self.screen == Screen::Settings,
        }
    }

    pub fn rail_go(&mut self, entry: &str) {
        match entry {
            "Search" => {
                self.screen = Screen::Search;
                self.menu_level = 1;
                self.search_focus_list = false;
                self.search_on_mic = false;
                self.focus_search = true;
            }
            "TV" => {
                self.screen = Screen::Guide;
                self.menu_level = 1;
            }
            "VOD" => {
                self.screen = Screen::OnDemand;
                self.od_view = 0;
                self.od_return_to = None;
                self.menu_level = 1;
            }
            "Sports" => {
                self.screen = Screen::Sports;
                self.menu_level = 1;
                if self.games.is_empty() {
                    self.refresh_sports();
                }
            }
            "Recordings" => {
                self.screen = Screen::Recordings;
                self.menu_level = 1;
            }
            "My list" => {
                self.screen = Screen::MyList;
                self.menu_level = 1;
            }
            _ if self.flag("pin_settings") && self.pin_needed_for_settings() => {
                self.pin_prompt = Some(Action::OpenSettings);
            }
            _ => {
                self.screen = Screen::Settings;
                self.settings_detail = false;
                self.menu_stack.clear();
            }
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui, t: &Theme, expanded: bool) {
        let rect = ui.max_rect();
        if expanded {
            ui.painter().text(
                rect.left_top() + Vec2::new(33.0, 49.0),
                Align2::LEFT_CENTER,
                // The wordmark, in lowercase.
                "tivicraft",
                theme::bold(26.0),
                t.accent,
            );
        } else {
            ui.painter().text(
                rect.left_top() + Vec2::new(37.0, 49.0),
                Align2::CENTER_CENTER,
                "tv",
                theme::bold(26.0),
                t.accent,
            );
        }
        let entries = self.rail_entries();
        // 64 apart for a short list, and 58.7 apart from higher up for a long one.
        let (first, pitch) = if entries.len() > 5 { (183.0, 58.7) } else { (263.0, 64.0) };
        for (i, entry) in entries.iter().enumerate() {
            let y = rect.top() + first + i as f32 * pitch;
            self.nav_entry(ui, entry, y, pitch, expanded, i);
        }
        let settings_y = rect.bottom() - 49.0;
        self.nav_entry(ui, "Settings", settings_y, 64.0, expanded, entries.len());

        // Anyone using a managed device can always see that it's managed: "Managed
        // Remotely", rather than the server's organisation name.
        if self.store.managed.is_some() {
            let area = Rect::from_min_size(Pos2::new(rect.left() + 4.0, settings_y - 76.0), Vec2::new(rect.width() - 8.0, 40.0));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
                let text = RichText::new(MANAGED_TEXT).size(11.0).color(t.accent_light);
                if ui.add(egui::Label::new(text).wrap().sense(Sense::click())).clicked() {
                    self.screen = Screen::Settings;
                    self.settings_tab = SettingsTab::Remote;
                    self.settings_detail = true;
                }
            });
        }
    }

    fn nav_entry(&mut self, ui: &mut egui::Ui, entry: &str, y: f32, pitch: f32, expanded: bool, index: usize) {
        let rect = ui.max_rect();
        let area = if expanded {
            Rect::from_center_size(Pos2::new(rect.left() + 146.5, y), Vec2::new(251.0, 53.0))
        } else {
            Rect::from_center_size(Pos2::new(rect.left() + 37.5, y), Vec2::new(75.0, pitch))
        };
        let response = ui.interact(area, ui.id().with(("rail", entry)), tv::sense_click());
        let t = self.theme();
        let highlighted = if self.menu_level == 2 {
            self.rail_cursor == index
        } else {
            self.rail_is_current(entry)
        };
        let painter = ui.painter();
        if expanded {
            let color = if highlighted { t.selection_text } else { Color32::WHITE };
            if highlighted {
                painter.rect_filled(area, Rounding::same(8.0), t.selection);
            } else if response.hovered() {
                painter.rect_filled(area, Rounding::same(8.0), self.theme().bg_light);
            }
            nav_icon(painter, Pos2::new(rect.left() + 50.0, y), entry, color);
            painter.text(Pos2::new(rect.left() + 80.0, y), Align2::LEFT_CENTER, entry, FontId::proportional(21.0), color);
        } else {
            let color = if highlighted || response.hovered() { Color32::WHITE } else { Color32::from_gray(120) };
            nav_icon(painter, Pos2::new(rect.left() + 37.0, y), entry, color);
        }
        if response.clicked() {
            self.rail_go(entry);
        }
    }

    fn draw_toasts(&mut self, ctx: &egui::Context, t: &Theme) {
        let now = ctx.input(|i| i.time);
        self.toasts.retain(|(_, until)| *until > now);
        if self.toasts.is_empty() {
            return;
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(500));
        egui::Area::new(egui::Id::new("toasts"))
            .anchor(Align2::RIGHT_BOTTOM, Vec2::new(-16.0, -16.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                for (text, _) in self.toasts.iter().rev().take(4) {
                    egui::Frame::none()
                        .fill(t.bg_light)
                        .rounding(4.0)
                        .inner_margin(10.0)
                        .show(ui, |ui| {
                            ui.set_max_width(360.0);
                            ui.label(text);
                        });
                    ui.add_space(4.0);
                }
            });
    }

    /// While the administrator's message is on screen the remote belongs to it: OK, Back or Left dismiss it,
    /// and no key reaches what's beneath.
    pub fn message_keys(&mut self, ctx: &egui::Context) {
        if !self.message_shown {
            return;
        }
        let mut dismiss = false;
        let mut any = false;
        ctx.input(|i| {
            for e in &i.events {
                if let egui::Event::Key { key, pressed: true, .. } = e {
                    any = true;
                    dismiss |= matches!(key, egui::Key::Enter | egui::Key::Space | egui::Key::Escape | egui::Key::Backspace | egui::Key::ArrowLeft);
                }
            }
        });
        if any {
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. })));
        }
        if dismiss {
            self.dismiss_message();
        }
    }

    fn dismiss_message(&mut self) {
        if let Some(state) = self.store.managed.as_mut() {
            self.message_seen = state.message.clone();
            state.message.clear();
        }
        self.message_shown = false;
        self.mark_dirty();
    }

    fn admin_message_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(state) = self.store.managed.clone() else { return };
        if state.message.is_empty() || state.message == self.message_seen {
            self.message_shown = false;
            return;
        }
        self.message_shown = true;
        egui::Area::new(egui::Id::new("admin_message")).anchor(Align2::CENTER_CENTER, Vec2::ZERO).order(egui::Order::Foreground).show(ctx, |ui| {
            egui::Frame::none().fill(Color32::from_rgb(28, 30, 33)).rounding(12.0).inner_margin(28.0).stroke(egui::Stroke::new(1.0, Color32::from_gray(70))).show(ui, |ui| {
                ui.set_width(560.0);
                ui.label(egui::RichText::new(format!("Message from {}", state.org_name)).size(22.0).strong());
                ui.add_space(14.0);
                ui.label(egui::RichText::new(&state.message).size(20.0));
                ui.add_space(22.0);
                let (rect, response) = ui.allocate_exact_size(Vec2::new(140.0, 48.0), egui::Sense::click());
                ui.painter().rect_filled(rect, Rounding::same(10.0), t.selection);
                ui.painter().text(rect.center(), Align2::CENTER_CENTER, "OK", FontId::proportional(21.0), t.selection_text);
                if response.clicked() {
                    self.dismiss_message();
                }
            });
        });
    }

    // --- TV guide ---

    fn guide_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        let in_settings = self.screen == Screen::Settings;
        // Unless someone has moved along it, the timeline keeps up with the clock. It used to stay where it
        // was when the app opened, so a TV left on overnight still showed the evening before.
        let now_slot = half_hour_floor(util::now_ts());
        if self.guide_scrolled && self.guide_start <= now_slot {
            self.guide_scrolled = false;
        }
        if self.selected_program.is_none() && !self.guide_scrolled && self.guide_start != now_slot {
            self.guide_start = now_slot;
        }
        if !in_settings {
            self.guide_keys(ctx);
            // Moving the pointer to the left edge brings the menu in, the way Left does on a remote.
            if self.menu_level == 0 && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.x < 8.0) {
                self.menu_level = 1;
            }
        }
        if self.menu_level > 0 || in_settings {
            egui::SidePanel::left("groups")
                .exact_width(GROUP_WIDTH)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::none().fill(t.bg_dark))
                .show(ctx, |ui| self.group_list(ui, t));
        }
        let left = if self.menu_level > 0 || in_settings { 17.0 } else { 22.0 };
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg_dark).inner_margin(egui::Margin { left, right: 0.0, top: 0.0, bottom: 0.0 }))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                self.guide_preview(ui, t);
                self.guide_time_bar(ui, t);
                ui.add_space(ROW_GAP_BELOW_BAR);
                self.guide_rows(ui, t);
            });
    }

    /// Arrow keys, Enter and Back work like a TV remote's. Left steps out from the guide to the
    /// groups and then to the full menu; Right steps back in. M opens the channel menu.
    fn guide_keys(&mut self, ctx: &egui::Context) {
        // Settings sit in front of the guide, and have the keys to themselves.
        if self.screen != Screen::Guide || ctx.wants_keyboard_input() || self.pin_prompt.is_some() || self.popup.is_some() || self.description.is_some() || self.exit_ask.is_some() {
            return;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (up, down, left, right) = (
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowRight),
        );
        let (enter, back, menu) = (pressed(egui::Key::Enter), pressed(egui::Key::Escape) || pressed(egui::Key::Backspace), pressed(egui::Key::M));

        // The side menu has its own keys, on every screen.
        if self.menu_level == 2 {
            return;
        }
        if self.menu_level == 1 {
            if menu && !self.sample_mode && !matches!(self.guide_group.as_str(), "All channels" | "All playlists" | "Favorites" | "History") {
                let group = self.guide_group.clone();
                self.ask_group_menu(group);
                return;
            }
            if (up || down) && !self.group_names.is_empty() {
                // The group list wraps too: Down on the last group goes to the first.
                let count = self.group_names.len();
                let at = self.group_names.iter().position(|g| *g == self.guide_group).unwrap_or(0);
                let next = if up { (at + count - 1) % count } else { (at + 1) % count };
                if let Some(name) = self.group_names.get(next) {
                    self.guide_group = name.clone();
                    self.view_dirty = true;
                }
            }
            if left || back {
                self.menu_level = 2;
                self.rail_cursor = self.rail_entries().iter().position(|e| *e == "TV").unwrap_or(1);
            } else if right || enter {
                self.menu_level = 0;
            }
            return;
        }

        // Left is read event by event: on the current program with nothing to step back to, a short press
        // opens the groups when it's let go, and holding it steps back into past programs.
        let (left_down, left_repeat, left_up) = ctx.input(|i| {
            let (mut down, mut repeat, mut up) = (false, false, false);
            for e in &i.events {
                if let egui::Event::Key { key: egui::Key::ArrowLeft, pressed, repeat: again, .. } = e {
                    match (*pressed, *again) {
                        (true, false) => down = true,
                        (true, true) => repeat = true,
                        (false, _) => up = true,
                    }
                }
            }
            (down, repeat, up)
        });
        let time = ctx.input(|i| i.time);
        // A press whose release went missing (another screen took the keys) is forgotten.
        if self.left_hold.is_some_and(|at| time - at > 3.0) {
            self.left_hold = None;
        }

        if back {
            let now = util::now_ts();
            let away = self.selected_program.is_some() || self.guide_scrolled || self.guide_start != half_hour_floor(now);
            if away && self.flag("guide_back_current") {
                self.guide_follow_now();
            } else {
                self.menu_level = 1;
            }
            return;
        }
        if self.view_channels.is_empty() {
            return;
        }
        let at = self.view_channels.iter().position(|c| c.key == self.selected_channel).unwrap_or(0);
        let (page_up, page_down) = (pressed(egui::Key::PageUp), pressed(egui::Key::PageDown));
        if up || down || page_up || page_down {
            // The list wraps: Down on the last channel goes to the first, Up on the first
            // goes to the last. Channel up and down move a page at a time, and wrap at the ends the same way.
            let count = self.view_channels.len();
            let page = self.guide_page_rows.max(1);
            let next = if up {
                (at + count - 1) % count
            } else if down {
                (at + 1) % count
            } else if page_up {
                if at == 0 { count - 1 } else { at.saturating_sub(page) }
            } else if at + 1 >= count {
                0
            } else {
                (at + page).min(count - 1)
            };
            self.selected_channel = self.view_channels[next].key.clone();
            self.selected_program = None;
            self.scroll_to = Some(next);
            self.scroll_page = page_up || page_down;
            if self.flag("preview_on") && self.flag("preview_autoplay") {
                self.autoplay_at = Some(ctx.input(|i| i.time) + 0.8);
            }
        }
        let channel = self.view_channels[at].clone();
        let now = util::now_ts();
        let list: Vec<Program> = self
            .epg
            .for_channel(&channel.tvg_id, &channel.name)
            .cloned()
            .unwrap_or_default();
        let current = self
            .selected_program
            .clone()
            .or_else(|| list.iter().find(|p| p.start <= now && now < p.stop).cloned());

        let on_now = self.selected_program.is_none() && !self.guide_scrolled;
        if left_down && on_now {
            if left_up {
                // Pressed and let go together (a computer's screenshot runs do this).
                self.menu_level = 1;
            } else {
                self.left_hold = Some(time);
            }
        } else if left_down {
            self.guide_step_left(&list, false);
            self.left_step_at = time;
        } else if left_up && self.left_hold.take().is_some() {
            self.menu_level = 1;
        }
        if left_repeat && time - self.left_step_at >= 0.25 {
            // Held: no groups when it's let go, and one program further back each step.
            self.left_hold = None;
            self.left_step_at = time;
            self.guide_step_left(&list, true);
        }
        if left_down || left_repeat {
            self.selected_channel = channel.key.clone();
        }
        if right {
            let next = match (&self.selected_program, self.guide_scrolled) {
                (Some(p), _) => list.iter().find(|n| n.start > p.start),
                (None, true) => list.iter().find(|n| n.start >= self.guide_start),
                (None, false) => list.iter().find(|n| n.start > now),
            }
            .cloned();
            match next {
                Some(next) => self.guide_select(next),
                None => {
                    // Nothing more listed: the timeline still moves on, half an hour a press.
                    if self.guide_start + 1800 <= now + 7 * 86_400 {
                        self.guide_start += 1800;
                    }
                    self.selected_program = None;
                    self.guide_scrolled = true;
                }
            }
            self.selected_channel = channel.key.clone();
        }
        if enter {
            match &self.selected_program {
                Some(p) if p.stop <= now && channel.catchup.is_some() => {
                    self.actions.push(Action::PlayCatchup(channel.key.clone(), p.clone()));
                }
                _ => self.actions.push(Action::Play(channel.key.clone())),
            }
        }
        if menu && !self.sample_mode {
            let program = self.selected_program.clone().or(current);
            self.ask_channel_menu(channel, program);
        }
    }

    /// Back to the current time: nothing chosen, and the timeline following the clock.
    pub fn guide_follow_now(&mut self) {
        self.selected_program = None;
        self.guide_scrolled = false;
        self.guide_start = half_hour_floor(util::now_ts());
    }

    /// Chooses a program in the guide and brings it into view. The one on now means following the clock.
    fn guide_select(&mut self, program: Program) {
        let now = util::now_ts();
        if program.start <= now && now < program.stop {
            self.guide_follow_now();
            return;
        }
        // The chosen program stays near the start of the timeline.
        if program.start < self.guide_start || program.start >= self.guide_start + 3600 {
            self.guide_start = half_hour_floor(program.start);
        }
        self.guide_scrolled = false;
        self.selected_program = Some(program);
    }

    /// Left in the guide: the program before the chosen one, or the timeline back toward now. `held` is
    /// holding Left, which also steps from the current program into the past (catch-up, where the channel
    /// has it).
    fn guide_step_left(&mut self, list: &[Program], held: bool) {
        let now = util::now_ts();
        match self.selected_program.clone() {
            Some(chosen) => match list.iter().rev().find(|p| p.start < chosen.start).cloned() {
                Some(previous) => self.guide_select(previous),
                None if chosen.start > now => self.guide_follow_now(),
                None => {}
            },
            None if self.guide_scrolled => {
                self.guide_start -= 1800;
                if self.guide_start <= half_hour_floor(now) {
                    self.guide_follow_now();
                }
            }
            None if held => {
                if let Some(previous) = list.iter().rev().find(|p| p.stop <= now).cloned() {
                    self.guide_select(previous);
                }
            }
            None => {}
        }
    }

    fn group_list(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let mut names: Vec<String> = Vec::new();
        if self.sample_mode {
            names.push("All channels".into());
            for channel in sample_channels() {
                if !names.contains(&channel.group) {
                    names.push(channel.group);
                }
            }
        } else {
            let playlists = self.store.playlists.iter().filter(|p| p.enabled_tv).count();
            if playlists > 1 && self.flag("show_all_playlists") {
                names.push("All playlists".into());
            }
            if self.store.settings.show_favorites_category {
                names.push("Favorites".into());
            }
            if self.store.settings.show_all_channels_category {
                names.push("All channels".into());
            }
            names.push("History".into());
            names.extend(self.store.custom_groups.keys().cloned());
            names.extend(self.groups());
        }
        self.group_names = names.clone();

        // The chosen group always sits in the middle of the screen, and the list moves around it.
        let rect = ui.max_rect();
        let at = names.iter().position(|n| *n == self.guide_group).unwrap_or(0);
        if ui.rect_contains_pointer(rect) {
            self.group_scroll += ui.input(|i| i.smooth_scroll_delta.y);
            if self.group_scroll.abs() >= GROUP_ROW {
                let next = if self.group_scroll > 0.0 { at.saturating_sub(1) } else { (at + 1).min(names.len().saturating_sub(1)) };
                self.group_scroll = 0.0;
                self.guide_group = names[next].clone();
                self.view_dirty = true;
            }
        }
        let bright = self.menu_level == 1 && self.screen == Screen::Guide;
        let painter = ui.painter_at(rect);
        if self.store.playlists.len() > 1 {
            let y = rect.center().y - (at as f32 + 1.0) * GROUP_ROW;
            painter.text(Pos2::new(rect.left() + 37.0, y), Align2::LEFT_CENTER, "All playlists", theme::bold(19.0), Color32::WHITE);
        }
        for (i, name) in names.iter().enumerate() {
            let y = rect.center().y + (i as f32 - at as f32) * GROUP_ROW;
            if y < rect.top() - GROUP_ROW || y > rect.bottom() + GROUP_ROW {
                continue;
            }
            let pill = Rect::from_center_size(Pos2::new(rect.left() + 167.5, y), Vec2::new(293.0, 51.0));
            let response = ui.interact(pill, ui.id().with(("group", i)), tv::sense_click());
            let blocked = self.store.blocked_groups.contains(name);
            let label = if blocked { format!("{name} (blocked)") } else { name.clone() };
            let selected = i == at;
            let (fill, text) = if selected && bright {
                (Some(t.selection), t.selection_text)
            } else if selected {
                (Some(t.bg), Color32::WHITE)
            } else if response.hovered() {
                (Some(t.bg_light), Color32::WHITE)
            } else {
                (None, Color32::WHITE)
            };
            if let Some(fill) = fill {
                painter.rect_filled(pill, Rounding::same(8.0), fill);
            }
            {
                let font = FontId::proportional(21.0);
                let fitted = crate::emoji::truncate_to_width(ui.ctx(), &label, &font, pill.width() - 32.0);
                crate::emoji::text(&painter, pill.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, &fitted, font, text);
            }
            if response.clicked() {
                self.menu_level = 1;
                if !selected {
                    self.guide_group = name.clone();
                    self.view_dirty = true;
                }
            }
            if !self.sample_mode && !["All channels", "Favorites", "History"].contains(&name.as_str()) {
                response.context_menu(|ui| {
                    if self.store.custom_groups.contains_key(name) {
                        if ui.button("Delete group").clicked() {
                            self.store.custom_groups.remove(name);
                            if self.guide_group == *name {
                                self.guide_group = "All channels".into();
                            }
                            self.mark_dirty();
                            ui.close_menu();
                        }
                    } else {
                        if ui.button("Hide group").clicked() {
                            self.store.hidden_groups.insert(name.clone());
                            self.mark_dirty();
                            ui.close_menu();
                        }
                        let (text, action) = if blocked {
                            ("Unblock group", Action::UnblockGroup(name.clone()))
                        } else {
                            ("Block group", Action::BlockGroup(name.clone()))
                        };
                        if ui.button(text).clicked() {
                            self.actions.push(action);
                            ui.close_menu();
                        }
                    }
                });
            }
        }
        if !self.multiview.is_empty() {
            let area = Rect::from_min_size(Pos2::new(rect.left() + 21.0, rect.bottom() - 40.0), Vec2::new(293.0, 32.0));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(format!("Multiview: {} of 4", self.multiview.len())).color(t.accent_light));
                    if ui.button("Watch together").clicked() {
                        self.actions.push(Action::StartMultiview);
                    }
                    if ui.button("Clear").clicked() {
                        self.multiview.clear();
                    }
                });
            });
        }
    }

    pub fn selected_channel_data(&self) -> Option<Channel> {
        self.view_channels
            .iter()
            .find(|c| c.key == self.selected_channel)
            .or_else(|| self.view_channels.first())
            .cloned()
    }

    /// The picture: the video playing in a window cut in the app's drawing, or, with nothing playing, the
    /// channel's logo or name. The guide and the Sports hub draw the same tile.
    pub fn video_tile(&mut self, painter: &egui::Painter, tile: Rect, channel: Option<&Channel>, t: &Theme) {
        let ctx = painter.ctx().clone();
        let ctx = &ctx;
        self.tile_rect = Some(tile);
        let rounding = Rounding::same(10.0);
        let shadow = egui::Shadow { offset: Vec2::ZERO, blur: 14.0, spread: 0.0, color: Color32::from_black_alpha(90) };
        painter.add(shadow.as_shape(tile, rounding));
        painter.rect_filled(tile, rounding, Color32::BLACK);
        if self.video_open {
            // The picture itself: the video shows through a window cut in the app's drawing.
            let status = tv::status(0);
            // "Show black screen when switching channels" keeps the old picture out of sight until the new one starts.
            if !(self.flag("black_switch") && status.state == tv::VideoState::Loading) {
                tv::punch_hole(&painter, tile);
            }
            tv::set_rect(0, tv::rect_in_pixels(ctx, tile));
            match status.state {
                tv::VideoState::Loading => {
                    if status.error.is_empty() {
                        painter.text(tile.center(), Align2::CENTER_CENTER, "Loading…", FontId::proportional(20.0), Color32::WHITE);
                    } else {
                        // Reconnecting a lost live stream: the note can be long, so it wraps inside the picture.
                        let galley = painter.layout(status.error.clone(), FontId::proportional(17.0), Color32::WHITE, tile.width() - 32.0);
                        painter.galley(tile.center() - galley.size() / 2.0, galley, Color32::WHITE);
                    }
                    ctx.request_repaint_after(std::time::Duration::from_millis(250));
                }
                tv::VideoState::Failed => {
                    let galley = painter.layout(format!("This couldn't be played: {}", status.error), FontId::proportional(17.0), Color32::WHITE, tile.width() - 32.0);
                    painter.galley(tile.left_top() + Vec2::new(16.0, 16.0), galley, Color32::WHITE);
                }
                _ => {}
            }
        } else if let Some(channel) = channel {
            if self.playing == channel.key {
                let c = tile.center();
                painter.add(egui::Shape::convex_polygon(
                    vec![c + Vec2::new(-18.0, -26.0), c + Vec2::new(22.0, 0.0), c + Vec2::new(-18.0, 26.0)],
                    t.accent,
                    Stroke::NONE,
                ));
                painter.text(
                    Pos2::new(c.x, tile.bottom() - 26.0),
                    Align2::CENTER_CENTER,
                    "Playing",
                    FontId::proportional(16.0),
                    t.accent_light,
                );
            } else if !self.channel_logo(channel).is_empty() {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                let address = self.channel_logo(channel);
                match self.image(&address) {
                    Some(texture) => {
                        painter.image(texture.id(), fit_rect(texture.size(), tile), uv, Color32::WHITE);
                    }
                    None => placeholder_tile(&painter, tile, &channel.name, t),
                }
            } else {
                painter.text(
                    tile.center(),
                    Align2::CENTER_CENTER,
                    truncate(&channel.name, 24),
                    FontId::proportional(24.0),
                    theme::TEXT_DIM,
                );
            }
        }

    }

    fn guide_preview(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let channel = self.selected_channel_data();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), PREVIEW_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);
        let tile = preview_tile_rect(rect.min);
        self.video_tile(&painter, tile, channel.as_ref(), t);

        let top = rect.top();
        // The details keep their full-screen layout; the menu simply slides them along.
        let screen_width = ui.ctx().screen_rect().width();
        let x = tile.right() + 29.0;
        let right = rect.left() + screen_width - 22.0 - 32.0;
        let info_width = (right - x).max(40.0);

        if self.store.managed.is_some() {
            // Anyone using a managed device can always see that it's managed, even with the menu closed.
            painter.text(
                Pos2::new(right.min(rect.right() - 12.0), top + 12.0),
                Align2::RIGHT_CENTER,
                MANAGED_TEXT,
                FontId::proportional(12.0),
                t.accent_light,
            );
        }

        let Some(channel) = channel else {
            painter.text(
                Pos2::new(x, top + 43.0),
                Align2::LEFT_CENTER,
                "No channels here yet",
                FontId::proportional(GUIDE_FONT),
                theme::TEXT_DIM,
            );
            return;
        };

        // With the timeline moved on and nothing chosen, the details are for what's at its start.
        let program = match (&self.selected_program, self.guide_scrolled) {
            (Some(p), _) => Some(p.clone()),
            (None, true) => {
                let at = self.guide_start;
                self.epg.for_channel(&channel.tvg_id, &channel.name).and_then(|l| l.iter().find(|p| p.start <= at && at < p.stop).cloned())
            }
            (None, false) => self.now_program(&channel),
        };

        // The star shows and changes whether this channel is a favorite.
        let star_center = Pos2::new(right - 11.0, top + 44.0);
        let star_rect = Rect::from_center_size(star_center, Vec2::splat(28.0));
        let is_favorite = self.store.favorites.contains(&channel.key);
        let star = ui.interact(star_rect, ui.id().with("favorite_star"), tv::sense_click());
        draw_star(&painter, star_center, 12.0, is_favorite, if is_favorite { t.accent_light } else { Color32::from_gray(190) });
        if star.on_hover_text(if is_favorite { "Remove from Favorites" } else { "Add to Favorites" }).clicked() && !self.sample_mode {
            self.actions.push(Action::ToggleFavorite(channel.key.clone()));
        }

        let title = program.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| "No information".to_string());
        let title_room = Rect::from_min_max(Pos2::new(x, top), Pos2::new(star_rect.left() - 8.0, top + 70.0));
        clipped_text(&painter, title_room, Pos2::new(x, top + 43.0), &title, theme::bold(27.0), Color32::WHITE);

        let row_y = top + 81.0;
        let mut times_end = x;
        if let Some(p) = &program {
            let now = util::now_ts();
            let time_rect = painter.text(
                Pos2::new(x, row_y),
                Align2::LEFT_CENTER,
                range_text(p.start, p.stop),
                FontId::proportional(GUIDE_FONT),
                theme::TEXT_DIM,
            );
            times_end = time_rect.right();
            // Only a program on now shows a bar and the minutes left.
            if p.start <= now && now < p.stop {
                let after = time_rect.right() + 16.0;
                let bar = Rect::from_center_size(Pos2::new(after + 27.0, row_y), Vec2::new(54.0, 3.0));
                painter.rect_filled(bar, Rounding::same(1.5), t.bg_light);
                let done = (now - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                painter.rect_filled(
                    Rect::from_min_size(bar.min, Vec2::new(54.0 * done, 3.0)),
                    Rounding::same(1.5),
                    Color32::from_gray(230),
                );
                times_end = painter
                    .text(
                        Pos2::new(bar.right() + 16.0, row_y),
                        Align2::LEFT_CENTER,
                        format!("{} min", (p.stop - now) / 60),
                        FontId::proportional(GUIDE_FONT),
                        theme::TEXT_DIM,
                    )
                    .right();
            }
            let galley = crate::emoji::layout(painter.ctx(), &p.description.replace('\n', " "), FontId::proportional(19.5), theme::TEXT_DIM, info_width);
            let room = Rect::from_min_max(Pos2::new(x, top + 100.0), Pos2::new(rect.right(), tile.bottom()));
            crate::emoji::paint(&painter.with_clip_rect(room), Pos2::new(x, top + 103.0), &galley);
        }

        let place_font = FontId::proportional(GUIDE_FONT);
        let place_text = crate::emoji::truncate_to_width(painter.ctx(), &channel.group, &place_font, 360.0);
        let place = crate::emoji::layout(painter.ctx(), &place_text, place_font, Color32::WHITE, f32::INFINITY);
        if right - place.size().x > times_end + 16.0 {
            crate::emoji::paint(&painter, Pos2::new(right - place.size().x, row_y - place.size().y / 2.0), &place);
        }

        if self.sample_mode {
            painter.text(
                Pos2::new(x, tile.bottom() - 10.0),
                Align2::LEFT_CENTER,
                "Sample data. Add your own playlist in Settings to start watching.",
                FontId::proportional(13.0),
                t.accent_light,
            );
        }
    }

    fn guide_time_bar(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), TIME_BAR_HEIGHT), Sense::hover());
        let painter = ui.painter_at(rect);

        let date = {
            let day = day_label(self.guide_start);
            if day == "Today" && self.store.settings.show_clock {
                chrono::Local::now().format("%a, %b %-d, %I:%M %p").to_string()
            } else {
                day
            }
        };
        painter.text(rect.left_center(), Align2::LEFT_CENTER, date, theme::bold(GUIDE_FONT), t.accent_light);

        let timeline_left = rect.left() + CHANNEL_WIDTH;

        // Mouse controls appear only when the pointer is over the bar; a remote moves with its arrows.
        if response.hovered() || ui.rect_contains_pointer(rect) {
            let controls = Rect::from_min_max(Pos2::new(timeline_left - 92.0, rect.top()), Pos2::new(timeline_left - 40.0, rect.bottom()));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(controls), |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    if ui.small_button("◀").on_hover_text("Earlier").clicked() {
                        self.guide_start -= 1800;
                        self.guide_scrolled = true;
                    }
                    if ui.small_button("Now").clicked() {
                        self.guide_follow_now();
                    }
                    if ui.small_button("▶").on_hover_text("Later").clicked() {
                        self.guide_start += 1800;
                        self.guide_scrolled = true;
                    }
                });
            });
        }

        let width = rect.right() - timeline_left;
        let px_per_30 = PIXELS_PER_MINUTE * 30.0;
        let slots = (width / px_per_30).ceil() as i64 + 1;
        for i in 0..slots {
            let x = timeline_left + i as f32 * px_per_30;
            painter.text(
                Pos2::new(x, rect.center().y),
                Align2::CENTER_CENTER,
                clock_text(self.guide_start + i * 1800),
                FontId::proportional(GUIDE_FONT),
                theme::TEXT_DIM,
            );
        }
        painter.hline(rect.x_range(), rect.bottom() - 1.0, Stroke::new(1.5_f32, t.bg_light));
    }

    fn guide_rows(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let total = self.view_channels.len();
        if total == 0 {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("Nothing in this group").size(GUIDE_FONT).color(theme::TEXT_DIM));
            });
            return;
        }
        let mut clicked: Option<(String, Option<Program>)> = None;
        let mut double: Option<String> = None;
        let guide_rect = ui.available_rect_before_wrap();

        let mut area = crate::tv::scroll_area().id_salt("guide_scroll").auto_shrink([false; 2]);
        self.guide_page_rows = ((guide_rect.height() / ROW_HEIGHT).floor() as usize).max(1);
        if let Some(row) = self.scroll_to.take() {
            // Never past the end of the list: asking for more made the rows jump and snap back on every
            // press at the last channel. Channel up and down turn a whole page, so their row goes to the top.
            let end = (total as f32 * ROW_HEIGHT - guide_rect.height()).max(0.0);
            let first = if std::mem::take(&mut self.scroll_page) { row } else { row.saturating_sub(2) };
            area = area.vertical_scroll_offset((first as f32 * ROW_HEIGHT).min(end));
        }
        area.show_rows(ui, ROW_HEIGHT, total, |ui, range| {
            for row in range {
                let channel = self.view_channels[row].clone();
                self.guide_row(ui, t, &channel, &mut clicked, &mut double);
            }
        });

        // A thin "now" line runs through every row, with a dot where it meets the time bar.
        let now = util::now_ts();
        let x = guide_rect.left() + CHANNEL_WIDTH + (now - self.guide_start) as f32 / 60.0 * PIXELS_PER_MINUTE;
        if x > guide_rect.left() + CHANNEL_WIDTH && x < guide_rect.right() {
            let dot_y = guide_rect.top() - ROW_GAP_BELOW_BAR - 1.0;
            let line = Color32::from_rgba_unmultiplied(t.accent_light.r(), t.accent_light.g(), t.accent_light.b(), 46);
            let line_end = if self.flag("guide_full_height_now") { guide_rect.bottom() } else { guide_rect.top() + 4.0 };
            ui.painter().vline(x, dot_y..=line_end, Stroke::new(1.5_f32, line));
            ui.painter().circle_filled(Pos2::new(x, dot_y), 3.5, t.accent_light);
        }

        if clicked.is_some() || double.is_some() {
            // Choosing something in the guide puts the menu away.
            self.menu_level = 0;
        }
        if let Some((key, program)) = clicked {
            self.selected_channel = key;
            self.selected_program = program;
        }
        if let Some(key) = double {
            self.actions.push(Action::Play(key));
        }
    }

    fn guide_row(
        &mut self,
        ui: &mut egui::Ui,
        t: &Theme,
        channel: &Channel,
        clicked: &mut Option<(String, Option<Program>)>,
        double: &mut Option<String>,
    ) {
        let (row_rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
        let chosen = self.selected_channel == channel.key;
        let selected = chosen || (self.selected_channel.is_empty() && self.view_channels.first().is_some_and(|c| c.key == channel.key));
        // The white cell shows only while the guide itself has the focus.
        let focused = selected && self.menu_level == 0 && self.screen == Screen::Guide;
        let painter = ui.painter_at(row_rect);

        // Channel cell: number, logo and name. The channel you moved to stays blue.
        let cell = Rect::from_min_size(row_rect.min, Vec2::new(CHANNEL_WIDTH, ROW_HEIGHT));
        let cell_response = ui.interact(cell, ui.id().with(("channel", &channel.key)), tv::sense_click());
        let name_color = if (chosen || focused) && self.flag("guide_highlight_channel") { t.accent } else { Color32::WHITE };
        if self.store.settings.show_channel_numbers {
            painter.text(
                cell.left_center() + Vec2::new(19.0, 0.0),
                Align2::CENTER_CENTER,
                channel.number.to_string(),
                FontId::proportional(GUIDE_FONT),
                name_color,
            );
        }
        let logo = Rect::from_center_size(Pos2::new(cell.left() + 78.0, cell.center().y), Vec2::new(40.0, 40.0));
        let logo_address = self.channel_logo(channel);
        match self.image(&logo_address) {
            Some(texture) => {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                let wide = Rect::from_center_size(logo.center(), Vec2::new(60.0, 40.0));
                painter.image(texture.id(), fit_rect(texture.size(), wide), uv, Color32::WHITE);
            }
            None => placeholder_tile(&painter, logo, &channel.name, t),
        }
        let text_rect = Rect::from_min_max(Pos2::new(cell.left() + 121.0, cell.top()), cell.right_bottom() - Vec2::new(24.0, 0.0));
        let mut marks = Vec::new();
        if self.store.favorites.contains(&channel.key) {
            marks.push("favorite");
        }
        // Catch-up is a circular arrow beside the name; two-line names keep the word.
        let replay_icon = channel.catchup.is_some() && self.flag("guide_catchup_icon");
        if replay_icon && self.flag("guide_two_line_names") {
            marks.push("replay");
        }
        if self.store.blocked_channels.contains(&channel.key) || self.store.blocked_groups.contains(&channel.group) {
            marks.push("blocked");
        }
        if self.multiview.contains(&channel.key) {
            marks.push("multiview");
        }
        let name_y = if marks.is_empty() { cell.center().y } else { cell.center().y - 9.0 };
        if self.flag("guide_names") {
            let shown = self.shown_name(&channel.name);
            if self.flag("guide_two_line_names") {
                two_line_text(&painter, text_rect, &shown, theme::bold(GUIDE_FONT - 2.0), name_color);
            } else {
                let font = theme::bold(GUIDE_FONT);
                let icon_room = if replay_icon { 26.0 } else { 0.0 };
                let name_rect = Rect::from_min_max(text_rect.min, Pos2::new(text_rect.right() - icon_room, text_rect.bottom()));
                clipped_text(&painter, name_rect, Pos2::new(text_rect.left(), name_y), &shown, font.clone(), name_color);
                if replay_icon {
                    let width = crate::emoji::width(painter.ctx(), &shown, &font).min(name_rect.width());
                    replay_mark(&painter, Pos2::new(text_rect.left() + width + 14.0, name_y), 7.0, name_color);
                }
            }
        } else if replay_icon {
            replay_mark(&painter, Pos2::new(text_rect.left() + 10.0, name_y), 7.0, name_color);
        }
        if !marks.is_empty() {
            clipped_text(
                &painter,
                text_rect,
                Pos2::new(text_rect.left(), cell.center().y + 12.0),
                &marks.join(" · "),
                FontId::proportional(12.0),
                t.accent_light,
            );
        }
        // The triangle marks the channel that's playing.
        if self.playing == channel.key {
            let c = Pos2::new(cell.right() - 16.0, cell.center().y);
            painter.add(egui::Shape::convex_polygon(
                vec![c + Vec2::new(-5.0, -7.0), c + Vec2::new(6.0, 0.0), c + Vec2::new(-5.0, 7.0)],
                t.accent,
                Stroke::NONE,
            ));
        }

        if cell_response.clicked() {
            *clicked = Some((channel.key.clone(), None));
        }
        if cell_response.double_clicked() {
            *double = Some(channel.key.clone());
        }
        self.channel_menu(&cell_response, channel, None);

        // Programs
        let timeline = Rect::from_min_max(Pos2::new(row_rect.left() + CHANNEL_WIDTH, row_rect.top()), row_rect.right_bottom());
        let now = util::now_ts();
        let view_start = self.guide_start;
        let view_end = view_start + (timeline.width() / PIXELS_PER_MINUTE * 60.0) as i64;
        let programs: Vec<Program> = self
            .epg
            .for_channel(&channel.tvg_id, &channel.name)
            .map(|list| list.iter().filter(|p| p.stop > view_start && p.start < view_end).cloned().collect())
            .unwrap_or_default();

        if programs.is_empty() {
            let area = timeline.shrink2(Vec2::new(0.0, 2.0));
            let fill = if focused {
                t.selection
            } else if selected {
                selected_cell(t)
            } else {
                plain_cell(t)
            };
            painter.rect_filled(area, Rounding::same(3.0), fill);
            let inner = area.shrink2(Vec2::new(16.0, 0.0));
            let text = if focused { t.selection_text } else { theme::TEXT_DIM };
            clipped_text(&painter, inner, inner.left_center(), "No information", FontId::proportional(GUIDE_FONT), text);
            let response = ui.interact(area, ui.id().with(("empty", &channel.key)), tv::sense_click());
            if response.clicked() {
                *clicked = Some((channel.key.clone(), None));
            }
            if response.double_clicked() {
                *double = Some(channel.key.clone());
            }
            self.channel_menu(&response, channel, None);
            return;
        }

        for program in programs {
            let start_x = timeline.left() + (program.start - view_start) as f32 / 60.0 * PIXELS_PER_MINUTE;
            let stop_x = timeline.left() + (program.stop - view_start) as f32 / 60.0 * PIXELS_PER_MINUTE;
            // A program that began before the timeline sits flush against its edge.
            let left = if start_x <= timeline.left() { timeline.left() } else { start_x + 2.0 };
            let cell = Rect::from_min_max(
                Pos2::new(left, timeline.top() + 2.0),
                Pos2::new((stop_x - 2.0).min(timeline.right()), timeline.bottom() - 2.0),
            );
            if cell.width() < 2.0 {
                continue;
            }
            let is_now = program.start <= now && now < program.stop;
            let is_past = program.stop <= now;
            let is_selected = selected
                && match &self.selected_program {
                    Some(chosen) => *chosen == program,
                    None => is_now,
                };
            let response = ui.interact(cell, ui.id().with(("program", &channel.key, program.start)), tv::sense_click());

            let fill = if is_selected && focused {
                t.selection
            } else if is_selected {
                selected_cell(t)
            } else if selected {
                selected_row_cell(t)
            } else if response.hovered() {
                t.bg_light
            } else if is_now && self.store.settings.highlight_current {
                t.bg
            } else {
                plain_cell(t)
            };
            // "Highlight progress only" lights just the part of the program that has passed.
            if is_now && !is_selected && !selected && self.store.settings.highlight_current && self.flag("guide_progress_only") {
                painter.rect_filled(cell, Rounding::same(3.0), plain_cell(t));
                let x = (timeline.left() + (now - view_start) as f32 / 60.0 * PIXELS_PER_MINUTE).clamp(cell.left(), cell.right());
                painter.rect_filled(Rect::from_min_max(cell.min, Pos2::new(x, cell.bottom())), Rounding::same(3.0), fill);
            } else {
                painter.rect_filled(cell, Rounding::same(3.0), fill);
            }
            let text_color = if is_selected && focused {
                t.selection_text
            } else if selected {
                Color32::WHITE
            } else if is_past && self.store.settings.dim_past_programs {
                Color32::from_gray(128)
            } else {
                Color32::from_rgb(0xaa, 0xab, 0xac)
            };
            let inner = cell.shrink2(Vec2::new(16.0, 0.0));
            if self.flag("guide_two_line_titles") {
                two_line_text(&painter, inner, &program.title, FontId::proportional(GUIDE_FONT - 2.0), text_color);
            } else {
                clipped_text(&painter, inner, inner.left_center(), &program.title, FontId::proportional(GUIDE_FONT), text_color);
            }

            if response.clicked() {
                *clicked = Some((channel.key.clone(), Some(program.clone())));
            }
            if response.double_clicked() {
                if is_now {
                    *double = Some(channel.key.clone());
                } else if is_past && channel.catchup.is_some() {
                    self.actions.push(Action::PlayCatchup(channel.key.clone(), program.clone()));
                }
            }
            self.channel_menu(&response, channel, Some(&program));
        }
    }

    /// Right-click opens the channel menu, like holding OK on a remote.
    fn channel_menu(&mut self, response: &egui::Response, channel: &Channel, program: Option<&Program>) {
        if self.sample_mode || !response.secondary_clicked() {
            return;
        }
        let chosen = program.cloned().or_else(|| self.now_program(channel));
        self.ask_channel_menu(channel.clone(), chosen);
    }

    fn popup_items(&self, channel: &Channel, program: &Option<Program>) -> Vec<PopupItem> {
        let now = util::now_ts();
        let key = channel.key.clone();
        let mut items = vec![
            PopupItem::Entry("Search".into(), PopupAction::Search),
            PopupItem::Entry("Settings".into(), PopupAction::Settings),
            PopupItem::Line,
        ];
        if let Some(p) = program {
            items.push(PopupItem::Heading(p.title.clone()));
            let replayable = channel.catchup.as_ref().is_some_and(|c| p.start < now && p.start >= now - c.days as i64 * 86_400);
            if replayable {
                items.push(PopupItem::Entry("Watch from start".into(), PopupAction::Run(Action::PlayCatchup(key.clone(), p.clone()))));
            }
            if p.start > now {
                items.push(PopupItem::Entry("Remind".into(), PopupAction::Run(Action::Remind(key.clone(), p.clone()))));
            }
            if p.stop > now {
                items.push(PopupItem::Entry("Record".into(), PopupAction::Run(Action::Record(key.clone(), p.clone()))));
            }
            items.push(PopupItem::Entry("Add to My list".into(), PopupAction::Run(Action::AddProgramToList(key.clone(), p.clone()))));
            items.push(PopupItem::Entry("Program description".into(), PopupAction::Describe(p.title.clone(), p.description.clone())));
            items.push(PopupItem::Line);
        }
        items.push(PopupItem::Heading(channel.name.clone()));
        let favorite = self.store.favorites.contains(&key);
        items.push(PopupItem::Entry(
            if favorite { "Remove from Favorites" } else { "Add to Favorites" }.into(),
            PopupAction::Run(Action::ToggleFavorite(key.clone())),
        ));
        let in_multiview = self.multiview.contains(&key);
        items.push(PopupItem::Entry(
            if in_multiview { "Remove from multiview" } else { "Add to multiview" }.into(),
            PopupAction::Run(Action::ToggleMultiview(key.clone())),
        ));
        if tv::INSIDE && !self.multiview.is_empty() {
            items.push(PopupItem::Entry(format!("Watch {} together", self.multiview.len()), PopupAction::Run(Action::StartMultiview)));
        }
        items.push(PopupItem::Entry("Record now".into(), PopupAction::Run(Action::RecordNow(key.clone()))));
        for group in self.store.custom_groups.keys() {
            items.push(PopupItem::Entry(format!("Add to {group}"), PopupAction::Run(Action::AddToGroup(group.clone(), key.clone()))));
        }
        let blocked = self.store.blocked_channels.contains(&key);
        items.push(PopupItem::Entry(
            if blocked { "Unblock channel" } else { "Block channel" }.into(),
            PopupAction::Run(if blocked { Action::Unblock(key.clone()) } else { Action::Block(key.clone()) }),
        ));
        items.push(PopupItem::Entry("Hide channel".into(), PopupAction::Run(Action::Hide(key))));
        items
    }

    /// The channel menu: a panel on the right, with everything behind it dimmed.
    fn popup_overlay(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((channel, program)) = self.popup.clone() else { return };
        let items = self.popup_items(&channel, &program);
        let entries: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|(_, item)| matches!(item, PopupItem::Entry(..)))
            .map(|(i, _)| i)
            .collect();
        let screen = ctx.screen_rect();

        let mut close = dim_layer(ctx, "popup_dim");
        let mut chosen: Option<PopupAction> = None;
        let mut key_moved = false;
        if !ctx.wants_keyboard_input() {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            if pressed(egui::Key::ArrowUp) {
                self.popup_cursor = self.popup_cursor.saturating_sub(1);
                key_moved = true;
            }
            if pressed(egui::Key::ArrowDown) {
                self.popup_cursor = (self.popup_cursor + 1).min(entries.len().saturating_sub(1));
                key_moved = true;
            }
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
                close = true;
            }
            if pressed(egui::Key::Enter) {
                if let Some(PopupItem::Entry(_, action)) = entries.get(self.popup_cursor).and_then(|i| items.get(*i)) {
                    chosen = Some(action.clone());
                }
            }
        }

        egui::Area::new(egui::Id::new("popup_panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(screen.right() - 352.0, screen.top() + 21.0))
            .show(ctx, |ui| {
                egui::Frame::none().fill(t.bg).rounding(12.0).inner_margin(egui::Margin::symmetric(11.0, 11.0)).show(ui, |ui| {
                    ui.set_width(309.0);
                    ui.spacing_mut().item_spacing.y = 0.0;
                    crate::tv::scroll_area()
                        .id_salt("popup_scroll")
                        .max_height(screen.height() - 64.0)
                        .show(ui, |ui| {
                            let mut entry_index = 0;
                            let group_form = !self.store.custom_groups.is_empty();
                            for item in &items {
                                match item {
                                    PopupItem::Line => {
                                        ui.add_space(8.0);
                                        ui.separator();
                                        ui.add_space(8.0);
                                    }
                                    PopupItem::Heading(text) => {
                                        let (rect, _) = ui.allocate_exact_size(Vec2::new(309.0, 40.0), Sense::hover());
                                        clipped_text(ui.painter(), rect, rect.left_center() + Vec2::new(16.0, 0.0), text, theme::bold(17.0), t.accent);
                                    }
                                    PopupItem::Entry(text, action) => {
                                        let (rect, response) = ui.allocate_exact_size(Vec2::new(309.0, 53.0), Sense::click());
                                        if response.hovered() {
                                            self.popup_cursor = entry_index;
                                        }
                                        let on = entry_index == self.popup_cursor;
                                        if on {
                                            ui.painter().rect_filled(rect, Rounding::same(8.0), t.selection);
                                            if key_moved {
                                                ui.scroll_to_rect(rect, None);
                                            }
                                        }
                                        ui.painter().text(
                                            rect.left_center() + Vec2::new(16.0, 0.0),
                                            Align2::LEFT_CENTER,
                                            text,
                                            FontId::proportional(21.0),
                                            if on { t.selection_text } else { Color32::WHITE },
                                        );
                                        if response.clicked() {
                                            chosen = Some(action.clone());
                                        }
                                        entry_index += 1;
                                    }
                                }
                            }
                            ui.add_space(8.0);
                            ui.horizontal(|ui| {
                                let hint = if group_form { "New group" } else { "Add to a new group" };
                                TextField::new(&mut self.new_group_name).hint(hint).width(210.0).show(ui);
                                if ui.button("Create").clicked() && !self.new_group_name.trim().is_empty() {
                                    let name = self.new_group_name.trim().to_string();
                                    self.new_group_name.clear();
                                    chosen = Some(PopupAction::Run(Action::AddToGroup(name, channel.key.clone())));
                                }
                            });
                        });
                });
            });

        if let Some(action) = chosen {
            close = true;
            match action {
                PopupAction::Search => self.rail_go("Search"),
                PopupAction::Settings => self.rail_go("Settings"),
                PopupAction::Run(action) => self.actions.push(action),
                PopupAction::Describe(title, text) => self.description = Some((title, text)),
            }
        }
        if close {
            self.popup = None;
        }
    }

    fn description_window(&mut self, ctx: &egui::Context) {
        let Some((title, text)) = self.description.clone() else { return };
        let mut close = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::ArrowLeft));
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_max_width(520.0);
                ui.label(RichText::new(if text.is_empty() { "No information".to_string() } else { text }).size(17.0));
                ui.add_space(8.0);
                close |= ui.button("OK").clicked();
            });
        if close {
            self.description = None;
        }
    }

    /// "Exit Channelboard?" with Exit and Cancel, drawn like the app's other small menus.
    fn exit_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some((mut cursor, opened_now)) = self.exit_ask else { return };
        let mut answer: Option<bool> = None;
        // The press that asked the question mustn't also answer it.
        if !opened_now {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
                answer = Some(false);
            } else if pressed(egui::Key::ArrowUp) {
                cursor = 0;
            } else if pressed(egui::Key::ArrowDown) {
                cursor = 1;
            } else if pressed(egui::Key::Enter) {
                answer = Some(cursor == 0);
            }
        }
        let screen = ctx.screen_rect();
        let panel = Rect::from_center_size(screen.center(), Vec2::new(480.0, 236.0));
        dim_layer(ctx, "exit_dim");
        egui::Area::new(egui::Id::new("exit_window")).order(egui::Order::Tooltip).fixed_pos(panel.min).show(ctx, |ui| {
            ui.set_min_size(panel.size());
            let painter = ui.painter();
            painter.rect_filled(panel, Rounding::same(10.0), t.bg);
            painter.text(panel.left_top() + Vec2::new(32.0, 48.0), Align2::LEFT_CENTER, format!("Exit {}?", util::APP_NAME), theme::bold(24.0), Color32::WHITE);
            for (i, label) in ["Exit", "Cancel"].iter().enumerate() {
                let row = Rect::from_min_size(panel.left_top() + Vec2::new(10.67, 92.0 + i as f32 * 64.0), Vec2::new(panel.width() - 21.33, 60.0));
                let on = cursor == i;
                if on {
                    painter.rect_filled(row, Rounding::same(8.0), t.selection);
                }
                painter.text(row.left_center() + Vec2::new(21.33, 0.0), Align2::LEFT_CENTER, *label, FontId::proportional(18.9), if on { t.selection_text } else { Color32::WHITE });
                if ui.interact(row, ui.id().with(("exit_row", i)), tv::sense_click()).clicked() {
                    answer = Some(i == 0);
                }
            }
        });
        match answer {
            Some(true) => {
                self.exit_ask = None;
                self.stop_video();
                self.store.save();
                if tv::INSIDE {
                    tv::exit_app();
                } else {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
            Some(false) => self.exit_ask = None,
            None => self.exit_ask = Some((cursor, false)),
        }
    }

    // --- My list ---

    fn my_list_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        let has_vod = self.rail_entries().contains(&"VOD");
        let mut tabs = vec!["My TV programs"];
        if has_vod {
            tabs.extend(["My movies", "My shows"]);
        }
        tabs.push("My reminders");
        if self.my_tab >= tabs.len() {
            self.my_tab = 0;
        }
        if !ctx.wants_keyboard_input() && !self.ml_in_grid {
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowUp)) {
                self.my_tab = self.my_tab.saturating_sub(1);
            }
            if ctx.input(|i| i.key_pressed(egui::Key::ArrowDown)) {
                self.my_tab = (self.my_tab + 1).min(tabs.len() - 1);
            }
        }
        // My movies and My shows are posters: Right goes onto them.
        let grid_kind = match tabs[self.my_tab] {
            "My movies" => Some(VodKind::Movie),
            "My shows" => Some(VodKind::Show),
            _ => None,
        };
        if grid_kind.is_some() {
            // The posters keep their own place, so nothing else may hold the remote's focus here.
            ctx.memory_mut(|m| {
                if let Some(id) = m.focused() {
                    m.surrender_focus(id);
                }
            });
        }
        match grid_kind {
            Some(kind) if !ctx.wants_keyboard_input() => self.my_list_keys(ctx, kind),
            Some(_) => {}
            None => self.ml_in_grid = false,
        }
        if self.screen != Screen::MyList {
            return;
        }
        egui::SidePanel::left("my_tabs")
            .exact_width(GROUP_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(t.bg_dark))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                for (i, tab) in tabs.iter().enumerate() {
                    let y = rect.center().y + (i as f32 - self.my_tab as f32) * GROUP_ROW;
                    let pill = Rect::from_center_size(Pos2::new(rect.left() + 167.5, y), Vec2::new(293.0, 51.0));
                    let response = ui.interact(pill, ui.id().with(("my_tab", i)), tv::sense_click());
                    let on = i == self.my_tab;
                    if on {
                        ui.painter().rect_filled(pill, Rounding::same(8.0), t.selection);
                    } else if response.hovered() {
                        ui.painter().rect_filled(pill, Rounding::same(8.0), t.bg_light);
                    }
                    ui.painter().text(
                        pill.left_center() + Vec2::new(21.0, 0.0),
                        Align2::LEFT_CENTER,
                        *tab,
                        FontId::proportional(21.0),
                        if on { t.selection_text } else { Color32::WHITE },
                    );
                    if response.clicked() {
                        self.my_tab = i;
                    }
                }
            });
        let tab = tabs[self.my_tab];
        egui::CentralPanel::default().frame(egui::Frame::none().fill(t.bg_dark).inner_margin(16.0)).show(ctx, |ui| {
            let wanted = std::mem::take(&mut self.focus_first);
            if grid_kind.is_none() {
                tv::focus_anchor(ui, wanted);
            }
            let empty = |ui: &mut egui::Ui, text: &str| {
                let area = ui.ctx().screen_rect();
                ui.painter().text(
                    Pos2::new(area.right() - 230.0, area.center().y),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(GUIDE_FONT),
                    theme::TEXT_DIM,
                );
            };
            match tab {
                "My TV programs" => {
                    if self.store.my_programs.is_empty() {
                        return empty(ui, "No programs");
                    }
                    let mut remove = None;
                    for (i, p) in self.store.my_programs.iter().enumerate() {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}  ·  {}  ·  {}", p.title, p.channel_name, day_clock_text(p.start))).size(17.0));
                            if ui.small_button("Remove").clicked() {
                                remove = Some(i);
                            }
                        });
                    }
                    if let Some(i) = remove {
                        self.store.my_programs.remove(i);
                        self.store_dirty = true;
                    }
                }
                "My reminders" => {
                    let upcoming: Vec<Reminder> = self.store.reminders.iter().filter(|r| !r.fired).cloned().collect();
                    if upcoming.is_empty() {
                        return empty(ui, "No reminders");
                    }
                    for r in upcoming {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(format!("{}  ·  {}  ·  {}", day_clock_text(r.start), r.channel_name, r.title)).size(17.0));
                            if ui.small_button("Delete reminder").clicked() {
                                self.store.reminders.retain(|x| !(x.start == r.start && x.channel_key == r.channel_key));
                                self.store_dirty = true;
                            }
                        });
                    }
                }
                _ => {
                    let kind = if tab == "My movies" { VodKind::Movie } else { VodKind::Show };
                    if !self.store.my_list.iter().any(|v| v.kind == kind) {
                        return empty(ui, if kind == VodKind::Movie { "No movies" } else { "No shows" });
                    }
                    self.focus_first = false;
                    self.my_list_grid(ui, t, kind);
                }
            }
        });
    }

    // --- Recordings ---

    fn recordings_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg_dark).inner_margin(16.0))
            .show(ctx, |ui| {
                if self.store.recordings.is_empty() {
                    let area = ui.ctx().screen_rect();
                    ui.painter().text(
                        Pos2::new(area.right() - 230.0, area.center().y),
                        Align2::CENTER_CENTER,
                        "No recordings",
                        FontId::proportional(GUIDE_FONT),
                        theme::TEXT_DIM,
                    );
                    return;
                }
                let wanted = std::mem::take(&mut self.focus_first);
                tv::focus_anchor(ui, wanted);
                ui.heading("Recordings");
                ui.label(
                    RichText::new(format!("Recordings run while the app is open. {} a program in the TV guide to add one.", tv::MENU_GESTURE))
                        .color(theme::TEXT_DIM),
                );
                ui.add_space(10.0);
                let mut stop = None;
                let mut remove = None;
                let mut reveal = None;
                crate::tv::scroll_area().auto_shrink([false; 2]).show(ui, |ui| {
                    tv::follow_focus(ui);
                    if self.store.recordings.is_empty() {
                        ui.label("No recordings");
                    }
                    for recording in self.store.recordings.iter().rev() {
                        egui::Frame::none().fill(t.bg_dark).rounding(4.0).inner_margin(10.0).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal(|ui| {
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(&recording.title).strong());
                                    ui.label(
                                        RichText::new(format!(
                                            "{}  ·  {} to {}",
                                            recording.channel_name,
                                            day_clock_text(recording.start),
                                            clock_text(recording.stop)
                                        ))
                                        .size(12.0)
                                        .color(theme::TEXT_DIM),
                                    );
                                });
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    match &recording.state {
                                        RecordingState::Running => {
                                            if ui.button("Stop").clicked() {
                                                stop = Some(recording.id.clone());
                                            }
                                            ui.colored_label(theme::LIVE_RED, "Recording");
                                        }
                                        RecordingState::Scheduled => {
                                            if ui.button("Cancel").clicked() {
                                                remove = Some(recording.id.clone());
                                            }
                                            ui.label("Scheduled");
                                        }
                                        RecordingState::Done | RecordingState::Cancelled => {
                                            if ui.button("Remove from list").clicked() {
                                                remove = Some(recording.id.clone());
                                            }
                                            if ui.button("Play").clicked() {
                                                reveal = Some(recording.file.clone());
                                            }
                                            ui.label(if recording.state == RecordingState::Done { "Done" } else { "Stopped" });
                                        }
                                        RecordingState::Failed(why) => {
                                            if ui.button("Remove from list").clicked() {
                                                remove = Some(recording.id.clone());
                                            }
                                            ui.colored_label(theme::LIVE_RED, capitalize(why));
                                        }
                                    }
                                });
                            });
                        });
                        ui.add_space(4.0);
                    }
                });
                if let Some(id) = stop {
                    self.stop_recording(&id);
                }
                if let Some(id) = remove {
                    self.store.recordings.retain(|r| r.id != id);
                    self.mark_dirty();
                }
                if let Some(file) = reveal {
                    self.play_local_file(&file);
                }
            });
    }

    /// The in-app playback page: a full-screen video area with an info band along the bottom,
    /// like a TV player's view. The video itself still decodes in the external player
    /// program (the app ships no decoder); this page launches and tracks it.
    fn player_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        if tv::INSIDE {
            self.player_screen_tv(ctx, t);
            return;
        }
        // Enter brings up the same overlay as OK on a TV, and its keys come first while it shows.
        let now = ctx.input(|i| i.time);
        if self.osd_showing(now) {
            self.osd_keys(ctx, now);
            if self.screen != Screen::Player {
                return;
            }
        } else {
            let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Backspace) || i.key_pressed(egui::Key::ArrowLeft));
            if back {
                self.playing.clear();
                self.now_playing.clear();
                self.screen = Screen::Guide;
                return;
            }
            if ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.osd_open(0, now);
            } else if ctx.input(|i| i.key_pressed(egui::Key::M)) {
                self.osd_open(2, now);
            }
        }
        if self.osd_showing(now) {
            let screen = ctx.screen_rect();
            egui::Area::new(egui::Id::new("player_overlay")).order(egui::Order::Foreground).fixed_pos(screen.min).show(ctx, |ui| {
                ui.set_min_size(screen.size());
                let status = tv::status(0);
                self.osd_draw(ui, t, screen, &status);
            });
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        let channel = self.selected_channel_data();
        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg_dark).inner_margin(0.0))
            .show(ctx, |ui| {
                let rect = ui.max_rect();
                // While the overlay shows, it takes the place of the info band.
                let band_h = if self.osd_showing(now) { 0.0 } else { (rect.height() * 0.38).clamp(200.0, 420.0) };
                let video_rect = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.bottom() - band_h));
                let band = Rect::from_min_max(video_rect.left_bottom(), rect.max);
                let name = if !self.now_playing.is_empty() {
                    self.now_playing.clone()
                } else {
                    channel.as_ref().map(|c| c.name.clone()).unwrap_or_else(|| "Sample Channel".to_string())
                };
                // The video area: the channel logo (or a placeholder) on black, with the honest note
                // that the picture itself plays in the external player program.
                let painter = ui.painter_at(video_rect);
                painter.rect_filled(video_rect, Rounding::ZERO, Color32::BLACK);
                let logo = channel.as_ref().map(|c| c.logo.clone()).unwrap_or_default();
                if !logo.is_empty() {
                    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                    let inner = video_rect.shrink(40.0);
                    match self.image(&logo) {
                        Some(texture) => {
                            painter.image(texture.id(), fit_rect(texture.size(), inner), uv, Color32::WHITE);
                        }
                        None => placeholder_tile(&painter, inner, &name, t),
                    }
                } else {
                    painter.text(
                        video_rect.center(),
                        Align2::CENTER_CENTER,
                        truncate(&name, 24),
                        FontId::proportional(32.0),
                        theme::TEXT_DIM,
                    );
                }
                painter.text(
                    Pos2::new(video_rect.center().x, video_rect.bottom() - 22.0),
                    Align2::CENTER_CENTER,
                    "Playing in the external player (VLC or mpv)",
                    FontId::proportional(14.0),
                    t.accent_light,
                );
                // The info band along the bottom mirrors the guide preview: title, times,
                // progress, description and the channel's group.
                let painter = ui.painter_at(band);
                painter.rect_filled(band, Rounding::ZERO, t.bg);
                let x = band.left() + 32.0;
                let right = band.right() - 32.0;
                let top = band.top();
                let program = channel.as_ref().and_then(|c| self.now_program(c));
                let title = if !self.now_playing.is_empty() {
                    self.now_playing.clone()
                } else {
                    program.as_ref().map(|p| p.title.clone()).unwrap_or_else(|| name.clone())
                };
                clipped_text(
                    &painter,
                    Rect::from_min_max(Pos2::new(x, top), Pos2::new(right, top + 70.0)),
                    Pos2::new(x, top + 46.0),
                    &title,
                    theme::bold(27.0),
                    Color32::WHITE,
                );
                let row_y = top + 92.0;
                let mut times_end = x;
                if let Some(p) = &program {
                    let now = util::now_ts();
                    let time_rect = painter.text(
                        Pos2::new(x, row_y),
                        Align2::LEFT_CENTER,
                        range_text(p.start, p.stop),
                        FontId::proportional(GUIDE_FONT),
                        theme::TEXT_DIM,
                    );
                    times_end = time_rect.right();
                    if p.start <= now && now < p.stop {
                        let after = time_rect.right() + 16.0;
                        let bar = Rect::from_center_size(Pos2::new(after + 27.0, row_y), Vec2::new(54.0, 3.0));
                        painter.rect_filled(bar, Rounding::same(1.5), t.bg_light);
                        let done = (now - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                        painter.rect_filled(
                            Rect::from_min_size(bar.min, Vec2::new(54.0 * done, 3.0)),
                            Rounding::same(1.5),
                            Color32::from_gray(230),
                        );
                        times_end = painter
                            .text(
                                Pos2::new(bar.right() + 16.0, row_y),
                                Align2::LEFT_CENTER,
                                format!("{} min", (p.stop - now) / 60),
                                FontId::proportional(GUIDE_FONT),
                                theme::TEXT_DIM,
                            )
                            .right();
                    }
                    let galley = painter.layout(
                        p.description.replace('\n', " "),
                        FontId::proportional(19.5),
                        theme::TEXT_DIM,
                        (right - x).max(40.0),
                    );
                    let room = Rect::from_min_max(Pos2::new(x, top + 112.0), Pos2::new(right, band.bottom() - 30.0));
                    painter.with_clip_rect(room).galley(Pos2::new(x, top + 116.0), galley, theme::TEXT_DIM);
                } else {
                    painter.text(
                        Pos2::new(x, row_y),
                        Align2::LEFT_CENTER,
                        "No program information",
                        FontId::proportional(GUIDE_FONT),
                        theme::TEXT_DIM,
                    );
                }
                if let Some(c) = channel.as_ref() {
                    let place_font = FontId::proportional(GUIDE_FONT);
                    let place_text = crate::emoji::truncate_to_width(painter.ctx(), &c.group, &place_font, 360.0);
                    let place = crate::emoji::layout(painter.ctx(), &place_text, place_font, Color32::WHITE, f32::INFINITY);
                    if right - place.size().x > times_end + 16.0 {
                        crate::emoji::paint(&painter, Pos2::new(right - place.size().x, row_y - place.size().y / 2.0), &place);
                    }
                }
                painter.text(
                    Pos2::new(x, band.bottom() - 14.0),
                    Align2::LEFT_CENTER,
                    "Esc — back to the guide",
                    FontId::proportional(13.0),
                    theme::TEXT_DIM,
                );
            });
    }

    fn play_local_file(&mut self, file: &str) {
        if tv::INSIDE {
            self.open_file_inside(file, "Recording");
            return;
        }
        let Some(player) = crate::player::find_player(&self.store.settings.player_path) else {
            self.toast("No media player found: install VLC or mpv, or choose one in Settings");
            return;
        };
        if std::process::Command::new(player).arg(file).spawn().is_err() {
            self.toast("The media player couldn't be started");
        }
    }
}

/// A click-blocking dark layer over everything; true when it's clicked.
pub fn dim_layer(ctx: &egui::Context, id: &str) -> bool {
    let screen = ctx.screen_rect();
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Middle)
        .fixed_pos(screen.min)
        .show(ctx, |ui| {
            let (rect, response) = ui.allocate_exact_size(screen.size(), tv::sense_click());
            ui.painter().rect_filled(rect, Rounding::ZERO, Color32::from_black_alpha(170));
            response.clicked()
        })
        .inner
}

/// A star outline, filled in when `filled` is set.
/// The catch-up mark: a circle of arrow, open at the top right, with its head pointing round clockwise.
pub fn replay_mark(painter: &egui::Painter, c: Pos2, radius: f32, color: Color32) {
    use std::f32::consts::PI;
    let stroke = Stroke::new(1.8, color);
    // From just past the top, round anticlockwise (on screen) to a little before it again.
    let (from, to) = (-PI / 2.0 + 0.55, -PI / 2.0 + 2.0 * PI - 0.35);
    let steps = 24;
    let points: Vec<Pos2> = (0..=steps)
        .map(|i| {
            let a = from + (to - from) * i as f32 / steps as f32;
            c + Vec2::new(a.cos(), a.sin()) * radius
        })
        .collect();
    let tip = *points.last().unwrap_or(&c);
    painter.add(egui::Shape::line(points, stroke));
    // The head at the arc's end, pointing along the way it turns.
    let a = to;
    let along = Vec2::new(-a.sin(), a.cos());
    let outward = Vec2::new(a.cos(), a.sin());
    let size = radius * 0.6;
    painter.add(egui::Shape::convex_polygon(
        vec![tip + along * size, tip - along * size * 0.2 + outward * size * 0.8, tip - along * size * 0.2 - outward * size * 0.8],
        color,
        Stroke::NONE,
    ));
}

fn draw_star(painter: &egui::Painter, c: Pos2, radius: f32, filled: bool, color: Color32) {
    let points: Vec<Pos2> = (0..10)
        .map(|i| {
            let angle = -std::f32::consts::FRAC_PI_2 + i as f32 * std::f32::consts::PI / 5.0;
            let r = if i % 2 == 0 { radius } else { radius * 0.42 };
            c + Vec2::new(angle.cos(), angle.sin()) * r
        })
        .collect();
    if filled {
        for i in 0..10 {
            painter.add(egui::Shape::convex_polygon(vec![c, points[i], points[(i + 1) % 10]], color, Stroke::NONE));
        }
    }
    painter.add(egui::Shape::closed_line(points, Stroke::new(1.6_f32, color)));
}

/// A small drawn icon for each menu entry.
pub fn nav_icon(painter: &egui::Painter, c: Pos2, entry: &str, color: Color32) {
    let stroke = Stroke::new(1.8_f32, color);
    let rounded = Rounding::same(2.0);
    match entry {
        "Search" => {
            painter.circle_stroke(c + Vec2::new(-2.0, -2.0), 6.5, stroke);
            painter.line_segment([c + Vec2::new(3.0, 3.0), c + Vec2::new(9.0, 9.0)], Stroke::new(2.4_f32, color));
        }
        "TV" => {
            painter.rect_stroke(Rect::from_center_size(c - Vec2::new(0.0, 1.5), Vec2::new(22.0, 15.0)), rounded, Stroke::new(2.2_f32, color));
            painter.line_segment([c + Vec2::new(-5.0, 9.0), c + Vec2::new(5.0, 9.0)], Stroke::new(2.2_f32, color));
        }
        "Movies" | "VOD" => {
            let frame = Rect::from_center_size(c, Vec2::new(20.0, 16.0));
            painter.rect_stroke(frame, rounded, stroke);
            painter.hline(frame.x_range(), frame.top() + 5.0, stroke);
            for dx in [-5.0, 0.0, 5.0] {
                let x = c.x + dx;
                painter.line_segment([Pos2::new(x - 2.0, frame.top()), Pos2::new(x + 1.0, frame.top() + 5.0)], stroke);
            }
        }
        "TV shows" => {
            painter.rect_stroke(Rect::from_center_size(c + Vec2::new(2.0, -2.0), Vec2::new(17.0, 14.0)), rounded, stroke);
            painter.line_segment([c + Vec2::new(-10.0, -4.0), c + Vec2::new(-10.0, 9.0)], stroke);
            painter.line_segment([c + Vec2::new(-10.0, 9.0), c + Vec2::new(6.0, 9.0)], stroke);
            painter.add(egui::Shape::convex_polygon(
                vec![c + Vec2::new(-1.0, -6.0), c + Vec2::new(6.0, -2.0), c + Vec2::new(-1.0, 2.0)],
                color,
                Stroke::NONE,
            ));
        }
        "Sports" => {
            // A trophy: the cup, its two handles, the stem and the base.
            let at = |x: f32, y: f32| c + Vec2::new(x, y);
            let cup = vec![at(-6.5, -9.5), at(6.5, -9.5), at(6.5, -4.0), at(5.5, -1.0), at(3.0, 1.5), at(0.0, 2.5), at(-3.0, 1.5), at(-5.5, -1.0), at(-6.5, -4.0)];
            painter.add(egui::Shape::closed_line(cup, stroke));
            painter.add(egui::Shape::line(vec![at(-6.5, -7.5), at(-10.5, -7.5), at(-10.5, -4.5), at(-8.5, -1.5), at(-5.5, -1.0)], stroke));
            painter.add(egui::Shape::line(vec![at(6.5, -7.5), at(10.5, -7.5), at(10.5, -4.5), at(8.5, -1.5), at(5.5, -1.0)], stroke));
            painter.line_segment([at(0.0, 2.5), at(0.0, 7.5)], stroke);
            painter.line_segment([at(-5.5, 8.5), at(5.5, 8.5)], Stroke::new(2.4_f32, color));
        }
        "Recordings" => {
            painter.rect_stroke(Rect::from_center_size(c, Vec2::new(22.0, 15.0)), rounded, stroke);
            painter.circle_filled(c, 3.5, color);
        }
        "My list" => {
            let points = vec![
                c + Vec2::new(-6.5, -9.0),
                c + Vec2::new(6.5, -9.0),
                c + Vec2::new(6.5, 9.0),
                c + Vec2::new(0.0, 4.5),
                c + Vec2::new(-6.5, 9.0),
            ];
            painter.add(egui::Shape::closed_line(points, stroke));
        }
        _ => {
            // A gear: a thick ring with eight square teeth around it.
            painter.circle_stroke(c, 5.4, Stroke::new(3.4_f32, color));
            for i in 0..8 {
                let angle = i as f32 * std::f32::consts::FRAC_PI_4 + std::f32::consts::FRAC_PI_8;
                let (dir, side) = (Vec2::new(angle.cos(), angle.sin()), Vec2::new(-angle.sin(), angle.cos()));
                let (inner, outer, half) = (6.0, 10.0, 1.9);
                painter.add(egui::Shape::convex_polygon(
                    vec![c + dir * inner - side * half, c + dir * outer - side * half, c + dir * outer + side * half, c + dir * inner + side * half],
                    color,
                    Stroke::NONE,
                ));
            }
        }
    }
}

pub fn range_text(start: i64, stop: i64) -> String {
    let (from, to) = (clock_text(start), clock_text(stop));
    // "11:58 — 12:51 PM": the first time only needs AM or PM if it differs.
    match (from.rsplit_once(' '), to.rsplit_once(' ')) {
        (Some((time, a)), Some((_, b))) if a == b => format!("{time} — {to}"),
        _ => format!("{from} — {to}"),
    }
}

fn day_label(ts: i64) -> String {
    use chrono::{Datelike, TimeZone};
    let Some(t) = chrono::Local.timestamp_opt(ts, 0).single() else { return String::new() };
    let today = chrono::Local::now().date_naive();
    let date = t.date_naive();
    if date == today {
        "Today".into()
    } else if date == today.succ_opt().unwrap_or(today) {
        "Tomorrow".into()
    } else if date == today.pred_opt().unwrap_or(today) {
        "Yesterday".into()
    } else {
        format!("{} {}", t.format("%a"), date.day())
    }
}

impl App {
    /// Holding Back over the guide or the Sports hub, with a channel playing in the picture, makes that
    /// channel full screen.
    /// Anywhere else a hold does what one press of Back does, so it is never lost.
    pub fn hold_back_keys(&mut self, ctx: &egui::Context) {
        let held = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Key { key: egui::Key::F12, pressed: true, .. })));
        if !held {
            return;
        }
        let preview = self.on_preview_screen() && self.video_open && self.player_live && self.player_slots == 1 && !self.playing.is_empty();
        if preview {
            self.player_return = self.screen;
            self.screen = Screen::Player;
            self.enter_full_screen();
        } else {
            ctx.input_mut(|i| {
                for pressed in [true, false] {
                    i.events.push(egui::Event::Key { key: egui::Key::Escape, physical_key: None, pressed, repeat: false, modifiers: egui::Modifiers::NONE });
                }
            });
        }
    }
}
