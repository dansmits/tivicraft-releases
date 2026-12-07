//! What a fresh install shows until a playlist is added: a line saying the app brings no
//! channels of its own, and buttons to add a playlist or open Settings, with nothing behind them. This app adds
//! a third button for joining a management server, so a TV can be set up from its web page instead.
//!
//! At 1280 by 720: the two lines centred at 288 and 333, the buttons 48 tall and centred at 427, 21 apart.
//! The highlighted button is the selection colour with dark text; the others a shade lighter than the
//! background. Back asks before leaving, as Back from the side menu does.

use crate::app::{App, Screen};
use crate::theme::Theme;
use crate::tv;
use crate::ui_menu::MenuPage;
use crate::util;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};

const SECOND_LINE: Color32 = Color32::from_rgb(0xa7, 0xa8, 0xa9);

impl App {
    /// True while there's no playlist. Screenshot runs show sample channels instead, unless asked for this screen.
    pub fn welcome_showing(&self) -> bool {
        self.store.playlists.is_empty() && (!self.offline || self.welcome_forced)
    }

    fn welcome_buttons(&self) -> [&'static str; 3] {
        let join = if self.store.managed.is_some() { "Management server" } else { "Join management server" };
        ["Add playlist", join, "Settings"]
    }

    pub fn welcome_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        // Settings, and the pages the buttons open, show over this screen.
        let over = self.screen == Screen::Settings;
        if !over && self.screen != Screen::Guide {
            self.screen = Screen::Guide;
        }
        let busy = over || self.exit_ask.is_some() || self.pin_prompt.is_some() || self.menu_text.is_some() || self.phone.is_some();
        let labels = self.welcome_buttons();
        let mut chosen = None;
        if !busy {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            if pressed(egui::Key::ArrowLeft) {
                self.welcome_cursor = self.welcome_cursor.saturating_sub(1);
            } else if pressed(egui::Key::ArrowRight) {
                self.welcome_cursor = (self.welcome_cursor + 1).min(labels.len() - 1);
            } else if pressed(egui::Key::Enter) {
                chosen = Some(self.welcome_cursor);
            } else if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) {
                // Cancel is chosen to begin with, so pressing Back over and over never quits by accident.
                self.exit_ask = Some((1, true));
            }
        }

        let screen = ctx.screen_rect();
        egui::CentralPanel::default().frame(egui::Frame::none().fill(t.bg_dark)).show(ctx, |ui| {
            let painter = ui.painter().clone();
            let center = screen.center().x;
            painter.text(
                Pos2::new(center, 288.0),
                Align2::CENTER_CENTER,
                format!("{} does not provide any content", util::APP_NAME),
                FontId::proportional(24.0),
                Color32::WHITE,
            );
            painter.text(Pos2::new(center, 333.0), Align2::CENTER_CENTER, "Add your own playlist to start watching", FontId::proportional(20.0), SECOND_LINE);

            let font = FontId::proportional(18.9);
            let widths: Vec<f32> = labels.iter().map(|l| painter.layout_no_wrap(l.to_string(), font.clone(), Color32::WHITE).size().x + 34.0).collect();
            let gap = 21.33;
            let mut x = center - (widths.iter().sum::<f32>() + gap * (labels.len() - 1) as f32) / 2.0;
            let off = t.bg.lerp_to_gamma(t.bg_light, 0.25);
            for (i, label) in labels.iter().enumerate() {
                let rect = Rect::from_min_size(Pos2::new(x, 403.0), Vec2::new(widths[i], 48.0));
                x += widths[i] + gap;
                let on = i == self.welcome_cursor && !over;
                painter.rect_filled(rect, Rounding::same(6.67), if on { t.selection } else { off });
                painter.text(rect.center(), Align2::CENTER_CENTER, *label, font.clone(), if on { t.selection_text } else { Color32::WHITE });
                if !busy && ui.interact(rect, ui.id().with(("welcome", i)), tv::sense_click()).clicked() {
                    self.welcome_cursor = i;
                    chosen = Some(i);
                }
            }
        });

        if let Some(i) = chosen {
            self.welcome_open(i);
            // The page that opens mustn't act on the same press.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. })));
        }
        if self.screen == Screen::Settings {
            self.settings_overlay(ctx, t);
        }
    }

    fn welcome_open(&mut self, button: usize) {
        self.screen = Screen::Settings;
        self.menu_stack.clear();
        self.menu_scroll = 0.0;
        if button == 2 {
            self.settings_detail = false;
            self.settings_cursor = 0;
            self.welcome_direct = false;
            return;
        }
        // Back from the first page these open comes straight back here, not to the Settings list.
        self.settings_detail = true;
        self.welcome_direct = true;
        let page = match button {
            0 => MenuPage::AddType,
            _ if self.store.managed.is_some() => MenuPage::Remote,
            _ => MenuPage::RemoteJoin,
        };
        self.menu_open(page);
    }

    /// Leaves the pages opened from this screen, back to it with Add playlist highlighted.
    pub fn welcome_return(&mut self) {
        self.menu_stack.clear();
        self.settings_detail = false;
        self.welcome_direct = false;
        self.welcome_cursor = 0;
        self.screen = Screen::Guide;
    }
}
