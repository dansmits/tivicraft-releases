//! The reminder popup, as Settings > Other > Reminders sets it up: it shows when a reminder
//! is due, over any screen, with Watch, Watch later and Dismiss. "Default action" is the button chosen to
//! begin with, and the one carried out when "Popup timeout" runs out (None waits for a key).
//! "Watch later" asks again in 5 minutes; that meaning is this app's reading of the name.
//! "Wake up from sleep mode" asks Android for an alarm at each coming reminder (`ReminderWakeReceiver`).

use crate::app::*;
use crate::model::Reminder;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_guide::dim_layer;
use crate::ui_menu::REMIND_ACTIONS;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};

/// How long "Watch later" waits before asking again.
const SNOOZE_SECONDS: i64 = 5 * 60;
/// A reminder found this long after its program started (the app wasn't running) is dropped quietly.
const STALE_SECONDS: i64 = 3600;
/// Android keeps at most this many wake-up alarms (`ReminderWakeReceiver.MAX`).
const MAX_WAKES: usize = 16;

/// When a reminder should go off: its snooze time, or its start less the lead time.
fn due_at(reminder: &Reminder, lead: i64) -> i64 {
    if reminder.snooze_until > 0 { reminder.snooze_until } else { reminder.start - lead }
}

/// The wake-up times for the reminders still to come, earliest first.
fn wake_times(reminders: &[Reminder], lead: i64, now: i64) -> Vec<i64> {
    let mut times: Vec<i64> = reminders.iter().filter(|r| !r.fired).map(|r| due_at(r, lead)).filter(|at| *at > now).collect();
    times.sort_unstable();
    times.dedup();
    times.truncate(MAX_WAKES);
    times
}

impl App {
    /// Once a second: puts due reminders up, drops old ones, and keeps Android's wake-up alarms in step.
    pub fn reminders_tick(&mut self, now: i64) {
        let lead = self.store.settings.remind_before_min as i64 * 60;
        let mut changed = false;
        for reminder in self.store.reminders.iter_mut() {
            if reminder.fired || due_at(reminder, lead) > now {
                continue;
            }
            reminder.fired = true;
            changed = true;
            if now - reminder.start < STALE_SECONDS && !self.reminder_due.iter().any(|r| r.channel_key == reminder.channel_key && r.start == reminder.start) {
                self.reminder_due.push(reminder.clone());
            }
        }
        let before = self.store.reminders.len();
        self.store.reminders.retain(|r| !r.fired || now - r.start < STALE_SECONDS);
        if changed || self.store.reminders.len() != before {
            self.mark_dirty();
        }
        if tv::INSIDE {
            let times = if self.flag("remind_wake") { wake_times(&self.store.reminders, lead, now) } else { Vec::new() };
            if self.wake_times_sent.as_ref() != Some(&times) {
                tv::schedule_wake(&times);
                self.wake_times_sent = Some(times);
            }
        }
    }

    fn reminder_default(&self) -> usize {
        let action = self.opt("remind_action");
        REMIND_ACTIONS.iter().position(|a| *a == action).unwrap_or(0)
    }

    fn reminder_timeout(&self) -> f64 {
        self.opt("remind_popup_timeout").parse().unwrap_or(0.0)
    }

    /// The popup has the keys to itself while it shows: Up and Down choose, OK does, and Back or Left dismisses.
    pub fn reminder_keys(&mut self, ctx: &egui::Context) {
        if self.reminder_due.is_empty() {
            return;
        }
        let time = ctx.input(|i| i.time);
        if self.reminder_opened == 0.0 {
            self.reminder_opened = time;
            self.reminder_cursor = self.reminder_default();
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let mut chosen = None;
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) {
            chosen = Some(2);
        } else if pressed(egui::Key::ArrowUp) {
            self.reminder_cursor = self.reminder_cursor.saturating_sub(1);
        } else if pressed(egui::Key::ArrowDown) {
            self.reminder_cursor = (self.reminder_cursor + 1).min(REMIND_ACTIONS.len() - 1);
        } else if pressed(egui::Key::Enter) {
            chosen = Some(self.reminder_cursor);
        }
        ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Key { .. })));
        let timeout = self.reminder_timeout();
        if chosen.is_none() && timeout > 0.0 && time - self.reminder_opened >= timeout {
            chosen = Some(self.reminder_default());
        }
        if let Some(action) = chosen {
            self.reminder_act(action);
        }
        ctx.request_repaint_after(std::time::Duration::from_millis(250));
    }

    fn reminder_act(&mut self, action: usize) {
        if self.reminder_due.is_empty() {
            return;
        }
        let reminder = self.reminder_due.remove(0);
        self.reminder_opened = 0.0;
        match REMIND_ACTIONS.get(action).copied() {
            Some("Watch") => {
                self.start_full = true;
                self.actions.push(Action::Play(reminder.channel_key));
            }
            Some("Watch later") => {
                let again = crate::util::now_ts() + SNOOZE_SECONDS;
                let mut stored = reminder.clone();
                if let Some(r) = self.store.reminders.iter_mut().find(|r| r.channel_key == reminder.channel_key && r.start == reminder.start) {
                    r.fired = false;
                    r.snooze_until = again;
                } else {
                    stored.fired = false;
                    stored.snooze_until = again;
                    self.store.reminders.push(stored);
                }
                self.mark_dirty();
                self.toast("Reminding you again in 5 minutes");
            }
            _ => {}
        }
    }

    /// The popup: the program, its channel and time, and the three buttons, the default counting down.
    pub fn reminder_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(reminder) = self.reminder_due.first().cloned() else { return };
        let now = crate::util::now_ts();
        let time = ctx.input(|i| i.time);
        let opened = if self.reminder_opened == 0.0 { time } else { self.reminder_opened };
        let timeout = self.reminder_timeout();
        let default = self.reminder_default();
        let when = if reminder.start > now {
            let minutes = (reminder.start - now + 59) / 60;
            format!("Starts at {} (in {} min)", clock_text(reminder.start), minutes)
        } else {
            format!("Started at {}", clock_text(reminder.start))
        };
        let screen = ctx.screen_rect();
        let panel = Rect::from_center_size(screen.center(), Vec2::new(560.0, 372.0));
        dim_layer(ctx, "reminder_dim");
        let mut clicked = None;
        egui::Area::new(egui::Id::new("reminder_window")).order(egui::Order::Tooltip).fixed_pos(panel.min).show(ctx, |ui| {
            ui.set_min_size(panel.size());
            let painter = ui.painter();
            painter.rect_filled(panel, Rounding::same(10.0), t.bg);
            painter.text(panel.left_top() + Vec2::new(32.0, 40.0), Align2::LEFT_CENTER, "Reminder", FontId::proportional(18.0), theme::TEXT_DIM);
            let title = painter.layout_no_wrap(reminder.title.clone(), theme::bold(24.0), Color32::WHITE);
            let title_pos = Pos2::new(panel.left() + 32.0, panel.top() + 62.0);
            painter.with_clip_rect(Rect::from_min_size(title_pos, Vec2::new(panel.width() - 64.0, 32.0))).galley(title_pos, title, Color32::WHITE);
            painter.text(panel.left_top() + Vec2::new(32.0, 118.0), Align2::LEFT_CENTER, format!("{}  ·  {}", reminder.channel_name, when), FontId::proportional(18.0), theme::TEXT_DIM);
            for (i, label) in REMIND_ACTIONS.iter().enumerate() {
                let row = Rect::from_min_size(panel.left_top() + Vec2::new(10.67, 152.0 + i as f32 * 64.0), Vec2::new(panel.width() - 21.33, 60.0));
                let on = self.reminder_cursor == i;
                if on {
                    painter.rect_filled(row, Rounding::same(8.0), t.selection);
                }
                let mut text = label.to_string();
                if i == default && timeout > 0.0 {
                    let left = (timeout - (time - opened)).ceil().max(0.0);
                    text = format!("{text} ({left})");
                }
                painter.text(row.left_center() + Vec2::new(21.33, 0.0), Align2::LEFT_CENTER, text, FontId::proportional(18.9), if on { t.selection_text } else { Color32::WHITE });
                if ui.interact(row, ui.id().with(("reminder_row", i)), tv::sense_click()).clicked() {
                    clicked = Some(i);
                }
            }
        });
        if let Some(action) = clicked {
            self.reminder_act(action);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reminder(start: i64, fired: bool, snooze: i64) -> Reminder {
        Reminder { channel_key: "c".into(), channel_name: "C".into(), title: "T".into(), start, fired, snooze_until: snooze }
    }

    #[test]
    fn due_time_uses_the_lead_unless_snoozed() {
        assert_eq!(due_at(&reminder(1_000, false, 0), 120), 880);
        assert_eq!(due_at(&reminder(1_000, false, 1_300), 120), 1_300);
    }

    #[test]
    fn wake_times_skip_fired_and_past_reminders() {
        let list = vec![reminder(5_000, false, 0), reminder(3_000, false, 0), reminder(4_000, true, 0), reminder(500, false, 0)];
        assert_eq!(wake_times(&list, 60, 1_000), vec![2_940, 4_940]);
    }
}
