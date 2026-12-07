//! The list of Settings pages. The pages themselves are in `ui_menu` and `ui_menu_more`.

use crate::app::*;
use crate::model::*;
use crate::stremio;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_menu::MenuPage;

impl App {
    /// Settings slide in from the right over the dimmed guide: first the list, then the chosen page.
    pub fn settings_overlay(&mut self, ctx: &egui::Context, t: &Theme) {
        // The usual pages come first; Movies and shows, Watch sync, Sports and Remote administration
        // follow, and About is last.
        let pages: [(&str, MenuPage, SettingsTab); 12] = [
            ("General", MenuPage::General, SettingsTab::Backup),
            ("Playlists", MenuPage::Playlists, SettingsTab::Playlists),
            ("EPG", MenuPage::Epg, SettingsTab::Guide),
            ("Appearance", MenuPage::Appearance, SettingsTab::Appearance),
            ("Playback", MenuPage::Playback, SettingsTab::Player),
            ("Parental controls", MenuPage::Parental, SettingsTab::Parental),
            ("Other", MenuPage::Other, SettingsTab::Other),
            ("Movies and shows", MenuPage::Movies, SettingsTab::Vod),
            ("Watch sync", MenuPage::WatchSync, SettingsTab::WatchSync),
            ("Sports", MenuPage::Sports, SettingsTab::Sports),
            ("Remote administration", MenuPage::Remote, SettingsTab::Remote),
            ("About", MenuPage::About, SettingsTab::About),
        ];
        // Anything that opens Settings straight on a page goes to it.
        if self.settings_detail && self.menu_stack.is_empty() {
            if let Some((_, page, _)) = pages.iter().find(|(_, _, tab)| *tab == self.settings_tab) {
                self.menu_open(page.clone());
            }
        }
        if !self.menu_stack.is_empty() {
            self.menu_panel(ctx, t);
            return;
        }
        crate::ui_guide::dim_layer(ctx, "settings_dim");
        let screen = ctx.screen_rect();
        let width = 480.0;

        let open = |app: &mut App, index: usize| {
            let (_, page, _) = &pages[index];
            let locked = match page {
                MenuPage::Playlists => app.flag("pin_playlists"),
                MenuPage::Epg => app.flag("pin_epg"),
                _ => false,
            } && app.pin_needed_for_settings();
            if locked {
                app.pin_prompt = Some(Action::OpenMenu(page.clone()));
            } else {
                app.settings_detail = true;
                app.menu_open(page.clone());
            }
        };

        if self.pin_prompt.is_none() {
            let pressed = |key| ctx.input(|i| i.key_pressed(key));
            // Left and Right do nothing here; Back returns to the side menu.
            if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) {
                self.back_to_rail();
            } else {
                if pressed(egui::Key::ArrowUp) {
                    self.settings_cursor = self.settings_cursor.saturating_sub(1);
                }
                if pressed(egui::Key::ArrowDown) {
                    self.settings_cursor = (self.settings_cursor + 1).min(pages.len() - 1);
                }
                if pressed(egui::Key::Enter) {
                    open(self, self.settings_cursor);
                }
            }
        }

        let origin = egui::pos2(screen.right() - width, screen.top());
        let mut chosen = None;
        egui::Area::new(egui::Id::new("settings_panel"))
            .order(egui::Order::Foreground)
            .fixed_pos(origin)
            .show(ctx, |ui| {
                let panel = egui::Rect::from_min_size(origin, egui::vec2(width, screen.height()));
                ui.painter().rect_filled(panel, 0.0, t.bg);
                let header = egui::Rect::from_min_size(panel.min, egui::vec2(width, 96.0));
                ui.painter().rect_filled(header, 0.0, t.bg_light);
                ui.set_min_size(panel.size());
                ui.painter().text(header.left_center() + egui::vec2(32.0, 0.0), egui::Align2::LEFT_CENTER, "Settings", theme::bold(27.0), egui::Color32::WHITE);
                // More pages than fit: the list moves up just enough to keep the chosen one in view, under the header.
                let lowest = 137.0 + self.settings_cursor as f32 * 60.0 + 30.0 + 11.0;
                let shift = (lowest - panel.height()).max(0.0);
                let rows_area = egui::Rect::from_min_max(egui::pos2(panel.left(), header.bottom()), panel.max);
                let painter = ui.painter().with_clip_rect(rows_area);
                for (i, (label, _, _)) in pages.iter().enumerate() {
                    let center = panel.left_top() + egui::vec2(width / 2.0, 137.0 + i as f32 * 60.0 - shift);
                    let row = egui::Rect::from_center_size(center, egui::vec2(width - 22.0, 60.0));
                    if !rows_area.intersects(row) {
                        continue;
                    }
                    let response = ui.interact(row.intersect(rows_area), ui.id().with(("settings_row", i)), tv::sense_click());
                    let on = self.settings_cursor == i;
                    if on {
                        painter.rect_filled(row, 8.0, t.selection);
                    }
                    painter.text(
                        row.left_center() + egui::vec2(21.0, 0.0),
                        egui::Align2::LEFT_CENTER,
                        *label,
                        egui::FontId::proportional(18.9),
                        if on { t.selection_text } else { egui::Color32::WHITE },
                    );
                    if response.clicked() {
                        chosen = Some(i);
                    }
                }
            });
        if let Some(i) = chosen {
            self.settings_cursor = i;
            open(self, i);
        }
    }

    pub fn add_addon(&mut self) {
        match stremio::manifest_url(&self.addon_input) {
            Ok(url) => {
                if self.store.addons.iter().any(|a| a.manifest_url == url) {
                    self.toast("That add-on is already in your list");
                    return;
                }
                self.store.addons.push(AddonEntry {
                    manifest_url: url.clone(),
                    enabled: true,
                    managed: false,
                    manifest: None,
                });
                self.addon_input.clear();
                self.mark_dirty();
                self.fetch_manifest(url);
            }
            Err(e) => self.toast(capitalize(&e)),
        }
    }

    /// Replaces this device's data with a backup's, keeping what a backup mustn't change.
    pub fn apply_restored(&mut self, mut restored: Store) {
        // A backup can't enroll this device or bring in anything marked as managed.
        restored.managed = self.store.managed.clone();
        restored.playlists.retain(|p| !p.managed);
        restored.addons.retain(|a| !a.managed);
        restored.epg_sources.retain(|e| !e.managed);
        for playlist in self.store.playlists.iter().filter(|p| p.managed) {
            restored.playlists.push(playlist.clone());
        }
        for addon in self.store.addons.iter().filter(|a| a.managed) {
            restored.addons.push(addon.clone());
        }
        restored.settings.debrid_key = self.store.settings.debrid_key.clone();
        // A backup file can't choose which program this computer launches.
        restored.settings.player_path = self.store.settings.player_path.clone();
        restored.settings.extra_player_args = self.store.settings.extra_player_args.clone();
        self.store = restored;
        self.vod_view_key.clear();
        self.mark_dirty();
        self.toast("Data restored successfully");
    }

}
