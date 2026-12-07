//! The window frame and the side rail, which is slim or shows labels.

use crate::app::*;
use crate::model::*;
use crate::theme::{self, Theme};
use crate::ui_guide::{nav_icon, PILL, PILL_TEXT};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Vec2};

const NAV_WIDTH: f32 = 75.0;
const NAV_OPEN_WIDTH: f32 = 293.0;

impl App {
    pub fn draw(&mut self, ctx: &egui::Context) {
        let t = self.theme();
        let in_settings = self.screen == Screen::Settings;
        let show_rail = self.screen != Screen::Search && (self.screen != Screen::Guide || self.menu_level > 0);
        if show_rail {
            let expanded = in_settings || self.menu_level == 2 || self.rail_hover;
            let width = if expanded { NAV_OPEN_WIDTH } else { NAV_WIDTH };
            egui::SidePanel::left("nav")
                .exact_width(width)
                .resizable(false)
                .show_separator_line(false)
                .frame(egui::Frame::none().fill(t.bg))
                .show(ctx, |ui| self.nav(ui, &t, expanded));
            self.rail_hover = !self.offline && ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| p.x < width);
        } else {
            self.rail_hover = false;
        }

        match self.screen {
            Screen::Guide | Screen::Settings => self.guide_screen(ctx, &t),
            Screen::Movies => self.vod_screen(ctx, &t, VodKind::Movie),
            Screen::Shows => self.vod_screen(ctx, &t, VodKind::Show),
            Screen::Recordings => self.recordings_screen(ctx, &t),
            Screen::Sports => self.sports_screen(ctx, &t),
            Screen::Search => self.search_screen(ctx, &t),
            Screen::MyList => self.my_list_screen(ctx, &t),
        }

        // Back returns to the guide from the other screens.
        let other = !matches!(self.screen, Screen::Guide | Screen::Settings);
        if other && !ctx.wants_keyboard_input() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.screen = Screen::Guide;
        }

        if in_settings {
            self.settings_overlay(ctx, &t);
        }
        self.popup_overlay(ctx, &t);
        self.description_window(ctx);
        self.pin_window(ctx);
        self.admin_message_window(ctx, &t);
        self.reminder_window(ctx, &t);
        self.draw_toasts(ctx, &t);
    }

    pub fn rail_entries(&self) -> Vec<&'static str> {
        let has_vod = self.store.settings.vod_source == VodSource::Addons
            || !self.store.addons.is_empty()
            || self.store.playlists.iter().any(|p| p.enabled_vod && !p.vod.is_empty())
            || self.sample_mode;
        let mut entries = vec!["Search", "TV"];
        if has_vod {
            entries.extend(["Movies", "TV shows"]);
        }
        entries.extend(["Sports", "Recordings", "My list"]);
        entries
    }

    fn rail_is_current(&self, entry: &str) -> bool {
        match entry {
            "Search" => self.screen == Screen::Search,
            "TV" => self.screen == Screen::Guide,
            "Movies" => self.screen == Screen::Movies,
            "TV shows" => self.screen == Screen::Shows,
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
                self.focus_search = true;
            }
            "TV" => {
                self.screen = Screen::Guide;
                self.menu_level = 1;
            }
            "Movies" => self.screen = Screen::Movies,
            "TV shows" => self.screen = Screen::Shows,
            "Sports" => {
                self.screen = Screen::Sports;
                if self.games.is_empty() {
                    self.refresh_sports();
                }
            }
            "Recordings" => self.screen = Screen::Recordings,
            "My list" => self.screen = Screen::MyList,
            _ => {
                self.screen = Screen::Settings;
                self.settings_detail = false;
            }
        }
    }

    fn nav(&mut self, ui: &mut egui::Ui, t: &Theme, expanded: bool) {
        let rect = ui.max_rect();
        if expanded {
            ui.painter().text(
                rect.left_top() + Vec2::new(33.0, 49.0),
                Align2::LEFT_CENTER,
                util::APP_NAME,
                theme::bold(26.0),
                t.accent,
            );
        } else {
            ui.painter().text(
                rect.left_top() + Vec2::new(37.0, 49.0),
                Align2::CENTER_CENTER,
                "CB",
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

        // Anyone using a managed device can always see that it's managed, and by whom.
        if let Some(org) = self.store.managed.as_ref().map(|m| m.org_name.clone()) {
            let area = Rect::from_min_size(Pos2::new(rect.left() + 4.0, settings_y - 76.0), Vec2::new(rect.width() - 8.0, 40.0));
            ui.allocate_new_ui(egui::UiBuilder::new().max_rect(area), |ui| {
                let text = RichText::new(format!("Managed by {org}")).size(11.0).color(t.accent_light);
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
        let response = ui.interact(area, ui.id().with(("rail", entry)), Sense::click());
        let highlighted = if self.menu_level == 2 && self.screen == Screen::Guide {
            self.rail_cursor == index
        } else {
            self.rail_is_current(entry)
        };
        let painter = ui.painter();
        if expanded {
            let color = if highlighted { PILL_TEXT } else { Color32::WHITE };
            if highlighted {
                painter.rect_filled(area, Rounding::same(8.0), PILL);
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
}
