//! Asking for the PIN, with a digit picker or the keyboard. Also the small menu a group has.

use crate::app::*;
use crate::theme::{self, Theme};
use crate::tv;
use crate::util;
use egui::{Align2, Color32, FontId, Rect, Rounding, Stroke, Vec2};

const PIN_TEXT_ID: u64 = 7_003;

pub enum PinResult {
    Waiting,
    Entered(String),
    Cancelled,
}

impl App {
    pub fn pin_entry_reset(&mut self) {
        self.pin_digits = [0; 4];
        self.pin_pos = 0;
        self.pin_input.clear();
        self.pin_ask = true;
    }

    /// Draws the digits or the box, and reads the keys.
    fn pin_entry(&mut self, ui: &mut egui::Ui, t: &Theme) -> PinResult {
        let ctx = ui.ctx().clone();
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if self.opt("pin_method") == "Keyboard" {
            if tv::INSIDE {
                if std::mem::take(&mut self.pin_ask) {
                    tv::ask_text(PIN_TEXT_ID, "Enter PIN", "", true, false);
                }
                if let Some(text) = tv::take_text(PIN_TEXT_ID) {
                    return PinResult::Entered(text.trim().to_string());
                }
                if tv::text_dialog_cancelled() {
                    return PinResult::Cancelled;
                }
                ui.label("Press OK to enter PIN");
                if pressed(egui::Key::Enter) {
                    self.pin_ask = true;
                }
            } else {
                let field = ui.add(egui::TextEdit::singleline(&mut self.pin_input).password(true).desired_width(160.0));
                field.request_focus();
                if pressed(egui::Key::Enter) {
                    return PinResult::Entered(std::mem::take(&mut self.pin_input));
                }
            }
            return if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) { PinResult::Cancelled } else { PinResult::Waiting };
        }

        // The picker: Up and Down change a digit, Left and Right move between them.
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || (pressed(egui::Key::ArrowLeft) && self.pin_pos == 0) {
            return PinResult::Cancelled;
        }
        if pressed(egui::Key::ArrowUp) {
            self.pin_digits[self.pin_pos] = (self.pin_digits[self.pin_pos] + 1) % 10;
        }
        if pressed(egui::Key::ArrowDown) {
            self.pin_digits[self.pin_pos] = (self.pin_digits[self.pin_pos] + 9) % 10;
        }
        if pressed(egui::Key::ArrowLeft) {
            self.pin_pos -= 1;
        }
        if pressed(egui::Key::ArrowRight) && self.pin_pos < 3 {
            self.pin_pos += 1;
        }
        for (n, key) in [egui::Key::Num0, egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7, egui::Key::Num8, egui::Key::Num9].iter().enumerate() {
            if pressed(*key) {
                self.pin_digits[self.pin_pos] = n as u8;
                self.pin_pos = (self.pin_pos + 1).min(3);
            }
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::new(240.0, 84.0), egui::Sense::hover());
        for i in 0..4 {
            let cell = Rect::from_min_size(rect.min + Vec2::new(i as f32 * 60.0 + 6.0, 6.0), Vec2::new(48.0, 72.0));
            let on = i == self.pin_pos;
            ui.painter().rect_filled(cell, Rounding::same(6.0), if on { t.selection } else { t.bg_dark });
            ui.painter().text(cell.center(), Align2::CENTER_CENTER, self.pin_digits[i].to_string(), FontId::proportional(32.0), if on { t.selection_text } else { Color32::WHITE });
            if on {
                ui.painter().rect_stroke(cell, Rounding::same(6.0), Stroke::new(2.0_f32, t.accent));
            }
        }
        if pressed(egui::Key::Enter) {
            let pin: String = self.pin_digits.iter().map(|d| d.to_string()).collect();
            return PinResult::Entered(pin);
        }
        PinResult::Waiting
    }

    /// Counts a wrong PIN, and makes the person wait after 5 of them.
    fn pin_wrong(&mut self, now: i64) {
        self.pin_tries += 1;
        self.pin_error = "PIN is wrong. Try again.".into();
        if self.pin_tries >= PIN_MAX_TRIES {
            self.pin_tries = 0;
            self.pin_locked_until = now + PIN_LOCK_SECONDS;
        }
    }

    pub fn pin_window(&mut self, ctx: &egui::Context) {
        if self.pin_prompt.is_none() && self.pin_flow.is_none() {
            self.pin_ask = true;
            self.pin_window_open = false;
            return;
        }
        // The OK press that opened this window mustn't also count as entering a PIN.
        if !std::mem::replace(&mut self.pin_window_open, true) {
            ctx.request_repaint();
            return;
        }
        let t = self.theme();
        let now = util::now_ts();
        let title = match &self.pin_flow {
            Some(PinFlow::CreateNew) => "To set parental controls, create PIN",
            Some(PinFlow::CreateConfirm(_)) | Some(PinFlow::ChangeConfirm(_)) => "Confirm PIN",
            Some(PinFlow::Current) => "Enter current PIN",
            Some(PinFlow::ChangeNew) => "Enter new PIN",
            _ => "Enter PIN",
        };
        let mut result = PinResult::Waiting;
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .order(egui::Order::Tooltip)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                if now < self.pin_locked_until {
                    ui.label(format!("You entered the wrong PIN 5 times. Try again in {} sec.", self.pin_locked_until - now));
                    if ui.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Backspace)) {
                        result = PinResult::Cancelled;
                    }
                    ctx.request_repaint_after(std::time::Duration::from_secs(1));
                } else {
                    result = self.pin_entry(ui, &t);
                    if !self.pin_error.is_empty() {
                        ui.colored_label(theme::LIVE_RED, &self.pin_error);
                    }
                }
            });
        match result {
            PinResult::Waiting => {}
            PinResult::Cancelled => {
                self.pin_prompt = None;
                self.pin_flow = None;
                self.pin_error.clear();
                self.pin_entry_reset();
            }
            PinResult::Entered(pin) => self.pin_entered(pin, now),
        }
    }

    fn pin_entered(&mut self, pin: String, now: i64) {
        self.pin_entry_reset();
        if let Some(flow) = self.pin_flow.clone() {
            self.pin_error.clear();
            match flow.clone() {
                PinFlow::TurnOff | PinFlow::Current => {
                    if !self.pin_is_right(&pin) {
                        self.pin_wrong(now);
                    } else if flow == PinFlow::TurnOff {
                        self.pin_tries = 0;
                        self.pin_flow = None;
                        self.set_opt("parental_on", "0");
                    } else {
                        self.pin_tries = 0;
                        self.pin_flow = Some(PinFlow::ChangeNew);
                    }
                }
                PinFlow::CreateNew | PinFlow::ChangeNew => {
                    self.pin_flow = Some(if flow == PinFlow::CreateNew { PinFlow::CreateConfirm(pin) } else { PinFlow::ChangeConfirm(pin) });
                }
                PinFlow::CreateConfirm(first) | PinFlow::ChangeConfirm(first) => {
                    let creating = matches!(flow, PinFlow::CreateConfirm(_));
                    if pin == first {
                        self.set_pin(&pin);
                        if creating {
                            self.set_opt("parental_on", "1");
                        }
                        self.pin_flow = None;
                    } else {
                        self.pin_error = "PIN doesn't match. Try again.".into();
                        self.pin_flow = Some(if creating { PinFlow::CreateNew } else { PinFlow::ChangeNew });
                    }
                }
            }
            return;
        }
        if self.pin_is_right(&pin) {
            self.pin_tries = 0;
            self.pin_error.clear();
            let minutes = self.store.settings.pin_unlock_minutes;
            // "Always require" still lets through the one thing that was asked for.
            self.pin_unlocked_until = if minutes <= 0 { now + 1 } else { now + minutes as i64 * 60 };
            if let Some(action) = self.pin_prompt.take() {
                self.actions.push(action);
            }
        } else {
            self.pin_wrong(now);
        }
    }

    /// What holding OK on a group offers.
    pub fn group_menu_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(group) = self.group_menu.clone() else { return };
        let blocked = self.store.blocked_groups.contains(&group);
        let entries = [if blocked { "Unblock group" } else { "Block group" }, "Hide group"];
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
            self.group_menu = None;
            return;
        }
        if pressed(egui::Key::ArrowUp) {
            self.group_menu_cursor = 0;
        }
        if pressed(egui::Key::ArrowDown) {
            self.group_menu_cursor = 1;
        }
        let run = pressed(egui::Key::Enter);
        let screen = ctx.screen_rect();
        let panel = Rect::from_min_size(egui::pos2(screen.right() - 340.0, 21.0), Vec2::new(330.0, 170.0));
        egui::Area::new(egui::Id::new("group_menu")).order(egui::Order::Foreground).fixed_pos(panel.min).show(ctx, |ui| {
            ui.set_min_size(panel.size());
            ui.painter().rect_filled(panel, Rounding::same(10.0), t.bg);
            ui.painter().text(panel.min + Vec2::new(26.0, 28.0), Align2::LEFT_CENTER, crate::ui_guide::truncate(&group, 24), theme::bold(17.0), t.accent);
            for (i, label) in entries.iter().enumerate() {
                let row = Rect::from_min_size(panel.min + Vec2::new(10.0, 52.0 + i as f32 * 54.0), Vec2::new(310.0, 53.0));
                let on = i == self.group_menu_cursor;
                if on {
                    ui.painter().rect_filled(row, Rounding::same(8.0), t.selection);
                }
                ui.painter().text(row.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, *label, FontId::proportional(20.0), if on { t.selection_text } else { Color32::WHITE });
            }
        });
        if run {
            self.group_menu = None;
            if self.group_menu_cursor == 1 {
                self.store.hidden_groups.insert(group);
                self.mark_dirty();
            } else if blocked {
                self.actions.push(Action::UnblockGroup(group));
            } else {
                self.actions.push(Action::BlockGroup(group));
            }
        }
    }
}
