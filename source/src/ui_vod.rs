//! Movies and shows, from the provider's library or from Stremio add-ons.

use crate::tv::{self, TextField};
use crate::app::*;
use crate::model::*;
use crate::stremio::{self, StreamKind};
use crate::theme::{self, Theme};
use crate::ui_guide::{placeholder_tile, truncate};
use egui::{Align2, Color32, FontId, Pos2, Rect, RichText, Rounding, Sense, Vec2};

const CARD_W: f32 = 140.0;
const CARD_H: f32 = 236.0;
const POSTER_H: f32 = 196.0;
// The same sizes as the TV guide's group list.
const MENU_WIDTH: f32 = 339.0;
const MENU_ROW: f32 = 51.0;
const MENU_FONT: f32 = 21.0;
const MENU_HEADING: f32 = 19.0;
const DETAIL_FONT: f32 = 19.0;

/// One row of a Movies or TV shows sub menu, drawn like a row of the guide's group list.
fn menu_row(ui: &mut egui::Ui, t: &Theme, label: &str, selected: bool, focused: bool) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), MENU_ROW), Sense::click());
    let (fill, text) = if selected {
        (Some(t.selection), t.selection_text)
    } else if response.hovered() {
        (Some(t.bg_light), Color32::WHITE)
    } else {
        (None, Color32::WHITE)
    };
    if let Some(fill) = fill {
        ui.painter().rect_filled(rect, Rounding::same(8.0), fill);
    }
    ui.painter_at(rect).text(
        rect.left_center() + Vec2::new(16.0, 0.0),
        Align2::LEFT_CENTER,
        label,
        FontId::proportional(MENU_FONT),
        text,
    );
    if focused {
        ui.painter().rect_stroke(rect, Rounding::same(8.0), egui::Stroke::new(2.0_f32, t.accent));
        ui.scroll_to_rect(rect, None);
    }
    response
}

fn menu_heading(ui: &mut egui::Ui, text: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.0), Sense::hover());
    ui.painter_at(rect).text(
        rect.left_center() + Vec2::new(16.0, 0.0),
        Align2::LEFT_CENTER,
        text,
        theme::bold(MENU_HEADING),
        theme::TEXT_DIM,
    );
}

impl App {
    fn vod_label(kind: VodKind) -> &'static str {
        match kind {
            VodKind::Movie => "movies",
            VodKind::Show => "shows",
        }
    }

    /// What the older Movies and TV shows grids browse (only reached in computer screenshot runs now that
    /// VOD shows both): the provider's library when there is one, else the add-ons.
    pub fn grid_source(&self) -> VodSource {
        if self.sample_mode || self.store.playlists.iter().any(|p| p.enabled_vod && !p.vod.is_empty()) {
            VodSource::Provider
        } else {
            VodSource::Addons
        }
    }

    pub fn vod_screen(&mut self, ctx: &egui::Context, t: &Theme, kind: VodKind) {
        // Switching screens or source starts from a clean view.
        let key = format!("{:?}{:?}", kind, self.grid_source());
        if key != self.vod_view_key {
            self.vod_view_key = key;
            self.vod_group = "All".into();
            self.vod_catalog = None;
            self.vod_items.clear();
            self.vod_error.clear();
            self.vod_loading = false;
            self.vod_search.clear();
            self.detail = None;
            self.vod_focus = 0;
            self.vod_cursor = 0;
            if self.grid_source() == VodSource::Addons {
                self.open_first_catalog(kind);
            }
        }

        if self.vod_search_pending && !ctx.input(|i| i.key_pressed(egui::Key::Enter)) {
            self.vod_search_pending = false;
            self.focus_vod_search = true;
        }
        if !ctx.wants_keyboard_input() && self.pin_prompt.is_none() && self.popup.is_none() && self.description.is_none() {
            self.vod_keys(ctx, kind);
        }

        egui::SidePanel::left("vod_groups")
            .exact_width(MENU_WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(t.bg_dark).inner_margin(egui::Margin { left: 21.0, right: 25.0, top: 16.0, bottom: 0.0 }))
            .show(ctx, |ui| match self.grid_source() {
                VodSource::Provider => self.provider_groups(ui, t, kind),
                VodSource::Addons => self.addon_groups(ui, t, kind),
            });

        if self.detail.is_some() {
            egui::SidePanel::right("vod_detail")
                .exact_width(420.0)
                .resizable(false)
                .frame(egui::Frame::none().fill(t.bg).inner_margin(12.0))
                .show(ctx, |ui| self.detail_panel(ui, t));
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg_dark).inner_margin(12.0))
            .show(ctx, |ui| self.vod_grid(ui, t, kind));
    }

    fn open_first_catalog(&mut self, kind: VodKind) {
        let kind_name = stremio_kind(kind);
        let first = self
            .store
            .addons
            .iter()
            .filter(|a| a.enabled)
            .filter_map(|a| a.manifest.as_ref().map(|m| (a, m)))
            .find_map(|(a, m)| {
                m.catalogs
                    .iter()
                    .find(|c| c.kind == kind_name && !c.needs_input())
                    .map(|c| (stremio::base_url(&a.manifest_url), c.id.clone(), m.name.clone()))
            });
        if let Some((base, id, name)) = first {
            self.vod_catalog = Some((base.clone(), id.clone()));
            self.load_catalog(base, kind_name.to_string(), id, None, name);
        }
    }

    fn provider_groups(&mut self, ui: &mut egui::Ui, t: &Theme, kind: VodKind) {
        menu_heading(ui, "From your provider");
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut groups: Vec<String> = if self.sample_mode {
            sample_vod().into_iter().filter(|v| v.kind == kind).map(|v| v.group).collect()
        } else {
            self.store.provider_vod(kind).into_iter().map(|v| v.group).collect()
        };
        groups.sort();
        groups.dedup();
        crate::tv::scroll_area().id_salt("vod_groups_scroll").auto_shrink([false; 2]).show(ui, |ui| {
            for (i, name) in ["All".to_string(), "My list".to_string()].into_iter().chain(groups).enumerate() {
                let selected = self.vod_group == name;
                let focused = self.vod_focus == 1 && i == self.vod_cursor;
                let resp = menu_row(ui, t, &truncate(&name, 26), selected, focused);
                if resp.clicked() {
                    self.vod_group = name;
                }
            }
        });
    }

    fn addon_groups(&mut self, ui: &mut egui::Ui, t: &Theme, kind: VodKind) {
        menu_heading(ui, "From your add-ons");
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut row = 0usize;
        let resp = menu_row(ui, t, "My list", self.vod_group == "My list", self.vod_focus == 1 && row == self.vod_cursor);
        row += 1;
        if resp.clicked() {
            self.vod_group = "My list".into();
            self.vod_catalog = None;
        }
        let kind_name = stremio_kind(kind);
        let mut open = None;
        crate::tv::scroll_area().id_salt("addon_groups_scroll").auto_shrink([false; 2]).show(ui, |ui| {
            for addon in self.store.addons.iter().filter(|a| a.enabled) {
                let Some(manifest) = &addon.manifest else { continue };
                let catalogs: Vec<_> = manifest
                    .catalogs
                    .iter()
                    .filter(|c| c.kind == kind_name && (!c.needs_input() || c.supports_search()))
                    .collect();
                if catalogs.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                menu_heading(ui, &truncate(&manifest.name, 26));
                let base = stremio::base_url(&addon.manifest_url);
                for catalog in catalogs {
                    let selected = self.vod_catalog.as_ref() == Some(&(base.clone(), catalog.id.clone()));
                    let name = if catalog.name.is_empty() { &catalog.id } else { &catalog.name };
                    let focused = self.vod_focus == 1 && row == self.vod_cursor;
                    let resp = menu_row(ui, t, &truncate(name, 26), selected, focused);
                    row += 1;
                    if resp.clicked() {
                        open = Some((base.clone(), catalog.id.clone(), manifest.name.clone()));
                    }
                }
            }
        });
        if let Some((base, id, name)) = open {
            self.vod_group = "Catalog".into();
            self.vod_catalog = Some((base.clone(), id.clone()));
            self.detail = None;
            self.load_catalog(base, kind_name.to_string(), id, None, name);
        }
    }

    fn vod_grid(&mut self, ui: &mut egui::Ui, t: &Theme, kind: VodKind) {
        let source = self.grid_source();
        let mut run_search = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new(capitalize(Self::vod_label(kind))).font(theme::bold(24.0)));
            ui.add_space(12.0);
            let field = TextField::new(&mut self.vod_search)
                .hint(RichText::new("Search").size(DETAIL_FONT))
                .font(FontId::proportional(DETAIL_FONT))
                .width(260.0)
                .open_now(std::mem::take(&mut self.focus_vod_search))
                .show(ui);
            if self.vod_focus == 3 {
                ui.painter().rect_stroke(field.rect.expand(3.0), Rounding::same(6.0), egui::Stroke::new(2.0_f32, t.accent));
            }
            let entered = tv::submitted(ui, &field);
            if source == VodSource::Addons {
                let search_button = ui.button(RichText::new("Search").size(DETAIL_FONT));
                if (search_button.clicked() || entered) && !self.vod_search.trim().is_empty() {
                    run_search = true;
                }
            }
            // After a search, the remote goes on to the results.
            if entered && self.vod_focus == 3 {
                self.vod_focus = 0;
                self.vod_cursor = 0;
            }
        });
        if run_search {
            self.vod_group = "Results".into();
            self.vod_catalog = None;
            let query = self.vod_search.trim().to_string();
            self.search_addons(stremio_kind(kind), query);
        }
        ui.add_space(8.0);

        let search = self.vod_search.to_lowercase();
        let items: Vec<VodItem> = if self.vod_group == "My list" {
            self.store
                .my_list
                .iter()
                .filter(|v| v.kind == kind && v.title.to_lowercase().contains(&search))
                .cloned()
                .collect()
        } else if source == VodSource::Provider {
            let mut base: Vec<VodItem> = if self.sample_mode {
                self.sample_titles(kind)
            } else {
                self.store.provider_vod(kind)
            };
            base.retain(|v| (self.vod_group == "All" || v.group == self.vod_group) && v.title.to_lowercase().contains(&search));
            base
        } else {
            self.vod_items.clone()
        };

        if self.vod_loading {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(RichText::new("Loading…").size(DETAIL_FONT));
            });
            return;
        }
        if !self.vod_error.is_empty() {
            ui.colored_label(theme::LIVE_RED, RichText::new(&self.vod_error).size(DETAIL_FONT));
            return;
        }
        if items.is_empty() {
            ui.add_space(30.0);
            ui.vertical_centered(|ui| {
                let label = Self::vod_label(kind);
                let text = if self.vod_group == "My list" {
                    "Your list is empty".to_string()
                } else if source == VodSource::Provider {
                    format!("No {label} from your provider yet. Add a playlist that includes them in Settings.")
                } else if self.store.addons.iter().any(|a| a.enabled && a.manifest.is_some()) {
                    format!("No {label} here. Pick a catalog on the left or search.")
                } else {
                    format!("No add-ons yet. Add a Stremio add-on's address in Settings to browse {label}.")
                };
                ui.label(RichText::new(text).size(DETAIL_FONT).color(theme::TEXT_DIM));
                if ui.button(RichText::new("Open settings").size(DETAIL_FONT)).clicked() {
                    self.screen = Screen::Settings;
                    self.settings_tab = SettingsTab::Vod;
                    self.settings_detail = true;
                }
            });
            return;
        }

        let columns = (((ui.available_width() + 10.0) / (CARD_W + 10.0)).floor() as usize).max(1);
        self.vod_columns = columns;
        let rows = items.len().div_ceil(columns);
        let mut chosen = None;
        if self.vod_focus == 0 {
            self.vod_cursor = self.vod_cursor.min(items.len() - 1);
        }

        // Only the rows in view get drawn, so the selected tile can't scroll itself into view from
        // outside. Work out the position here instead, and only when the selection moves to another
        // row, so the mouse wheel can still look around.
        let focus_row = (self.vod_focus == 0).then(|| self.vod_cursor / columns);
        let mut area = crate::tv::scroll_area().id_salt("vod_scroll").auto_shrink([false; 2]);
        if focus_row != self.vod_followed_row {
            if let Some(row) = focus_row {
                let row_height = CARD_H + 10.0 + ui.spacing().item_spacing.y;
                area = area.vertical_scroll_offset(offset_showing_row(row, row_height, ui.available_height(), self.vod_grid_offset));
            }
            self.vod_followed_row = focus_row;
        }
        let output = area.show_rows(
            ui,
            CARD_H + 10.0,
            rows,
            |ui, range| {
                for row in range {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 10.0;
                        for (col, item) in items.iter().skip(row * columns).take(columns).enumerate() {
                            let index = row * columns + col;
                            let focused = self.vod_focus == 0 && index == self.vod_cursor;
                            if self.vod_card(ui, t, item, focused) {
                                chosen = Some((index, item.clone()));
                            }
                        }
                    });
                    ui.add_space(10.0);
                }
            },
        );
        self.vod_grid_offset = output.state.offset.y;
        if let Some((index, item)) = chosen {
            self.vod_focus = 0;
            self.vod_cursor = index;
            self.open_detail(item);
        }
    }

    // --- Keyboard / remote navigation -------------------------------------

    /// Arrow keys, Enter and Back for the Movies/Shows screens.
    /// focus 0 = poster grid, 1 = groups list, 2 = detail panel, 3 = the search box above the grid.
    fn vod_keys(&mut self, ctx: &egui::Context, kind: VodKind) {
        let (up, down, left, right, enter, back) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::ArrowUp),
                i.key_pressed(egui::Key::ArrowDown),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::Enter),
                i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::Backspace),
            )
        });
        if !(up || down || left || right || enter || back) {
            return;
        }

        // The search box: OK opens it, Down goes to the titles, Left or Back to the sub menu.
        if self.vod_focus == 3 {
            if back || left {
                self.vod_focus = 1;
                self.vod_cursor = self.vod_group_row(kind);
            } else if down {
                if self.vod_grid_items(kind).is_empty() {
                    self.vod_focus = 1;
                    self.vod_cursor = self.vod_group_row(kind);
                } else {
                    self.vod_focus = 0;
                    self.vod_cursor = 0;
                }
            } else if enter {
                self.vod_search_pending = true;
                ctx.request_repaint();
            }
            return;
        }

        // Left only moves within the poster grid. Anywhere else it does exactly what Back does.
        let moves_in_grid = self.vod_focus == 0 && self.vod_cursor % self.vod_columns.max(1) != 0;
        let back = back || (left && !moves_in_grid);

        // Back steps outward one level at a time: details, posters, this sub menu, the side menu.
        if back {
            if self.detail.is_some() {
                self.detail = None;
                if self.vod_focus != 0 {
                    self.vod_cursor = self.vod_return_cursor;
                }
                self.vod_focus = 0;
            } else if self.vod_focus == 1 {
                self.back_to_rail();
            } else {
                self.vod_focus = 1;
                self.vod_cursor = self.vod_group_row(kind);
            }
            return;
        }

        let rows = match self.vod_focus {
            0 => self.vod_grid_items(kind).len(),
            1 => self.vod_group_rows(kind),
            _ => self.detail.as_ref().map(|d| Self::vod_detail_rows(d)).unwrap_or(0),
        };

        if up {
            // Up from the top row of titles, or the top of the sub menu, reaches the search box.
            let top = match self.vod_focus {
                0 => self.vod_cursor < self.vod_columns.max(1),
                1 => self.vod_cursor == 0,
                _ => false,
            };
            if top {
                self.vod_focus = 3;
            } else if self.vod_focus == 0 {
                self.vod_cursor = self.vod_cursor.saturating_sub(self.vod_columns.max(1));
            } else {
                self.vod_cursor = self.vod_cursor.saturating_sub(1);
            }
            return;
        }
        if down {
            if rows > 0 {
                let step = if self.vod_focus == 0 { self.vod_columns.max(1) } else { 1 };
                self.vod_cursor = (self.vod_cursor + step).min(rows - 1);
            }
            return;
        }
        if left {
            self.vod_cursor -= 1;
            return;
        }
        if right {
            match self.vod_focus {
                0 => {
                    let len = self.vod_grid_items(kind).len();
                    if self.detail.is_some() && self.vod_columns > 0 && self.vod_cursor % self.vod_columns == self.vod_columns - 1 {
                        self.vod_return_cursor = self.vod_cursor;
                        self.vod_focus = 2;
                        self.vod_cursor = 0;
                    } else if self.vod_cursor + 1 < len {
                        self.vod_cursor += 1;
                    }
                }
                1 => {
                    self.vod_focus = 0;
                    self.vod_cursor = 0;
                }
                _ => {}
            }
            return;
        }
        if enter {
            match self.vod_focus {
                0 => {
                    let items = self.vod_grid_items(kind);
                    if let Some(item) = items.get(self.vod_cursor).cloned() {
                        self.open_detail(item);
                        if self.detail.is_some() {
                            self.vod_return_cursor = self.vod_cursor;
                            self.vod_focus = 2;
                            self.vod_cursor = 0;
                        }
                    }
                }
                1 => self.vod_activate_group_row(kind),
                _ => self.vod_activate_detail_row(),
            }
        }
    }

    /// The items the grid is showing right now (same filter as vod_grid).
    fn vod_grid_items(&self, kind: VodKind) -> Vec<VodItem> {
        let source = self.grid_source();
        let search = self.vod_search.to_lowercase();
        if self.vod_group == "My list" {
            self.store
                .my_list
                .iter()
                .filter(|v| v.kind == kind && v.title.to_lowercase().contains(&search))
                .cloned()
                .collect()
        } else if source == VodSource::Provider {
            let mut base: Vec<VodItem> = if self.sample_mode {
                self.sample_titles(kind)
            } else {
                self.store.provider_vod(kind)
            };
            base.retain(|v| (self.vod_group == "All" || v.group == self.vod_group) && v.title.to_lowercase().contains(&search));
            base
        } else {
            self.vod_items.clone()
        }
    }

    /// The placeholder titles shown before a playlist is added. Test runs can ask for a long list.
    fn sample_titles(&self, kind: VodKind) -> Vec<VodItem> {
        let base: Vec<VodItem> = sample_vod().into_iter().filter(|v| v.kind == kind).collect();
        if !self.sample_long {
            return base;
        }
        (1..=8)
            .flat_map(|round| {
                base.iter().map(move |v| VodItem {
                    id: format!("{}-{round}", v.id),
                    title: format!("{} {round}", v.title),
                    ..v.clone()
                })
            })
            .collect()
    }

    fn provider_group_names(&self, kind: VodKind) -> Vec<String> {
        let mut groups: Vec<String> = if self.sample_mode {
            sample_vod().into_iter().filter(|v| v.kind == kind).map(|v| v.group).collect()
        } else {
            self.store.provider_vod(kind).into_iter().map(|v| v.group).collect()
        };
        groups.sort();
        groups.dedup();
        groups
    }

    /// (base, catalog id, manifest name) for each add-on catalog row shown.
    fn addon_catalog_rows(&self, kind: VodKind) -> Vec<(String, String, String)> {
        let kind_name = stremio_kind(kind);
        let mut rows = Vec::new();
        for addon in self.store.addons.iter().filter(|a| a.enabled) {
            let Some(manifest) = &addon.manifest else { continue };
            let base = stremio::base_url(&addon.manifest_url);
            for catalog in manifest.catalogs.iter().filter(|c| c.kind == kind_name && (!c.needs_input() || c.supports_search())) {
                rows.push((base.clone(), catalog.id.clone(), manifest.name.clone()));
            }
        }
        rows
    }

    fn vod_group_rows(&self, kind: VodKind) -> usize {
        if self.grid_source() == VodSource::Provider {
            2 + self.provider_group_names(kind).len()
        } else {
            1 + self.addon_catalog_rows(kind).len()
        }
    }

    /// Cursor position in the groups list matching the current selection.
    fn vod_group_row(&self, kind: VodKind) -> usize {
        if self.grid_source() == VodSource::Provider {
            let mut rows = vec!["All".to_string(), "My list".to_string()];
            rows.extend(self.provider_group_names(kind));
            rows.iter().position(|n| *n == self.vod_group).unwrap_or(0)
        } else if self.vod_group == "My list" {
            0
        } else if let Some((base, id)) = &self.vod_catalog {
            1 + self
                .addon_catalog_rows(kind)
                .iter()
                .position(|(b, i, _)| b == base && i == id)
                .unwrap_or(0)
        } else {
            0
        }
    }

    fn vod_activate_group_row(&mut self, kind: VodKind) {
        if self.grid_source() == VodSource::Provider {
            let mut rows = vec!["All".to_string(), "My list".to_string()];
            rows.extend(self.provider_group_names(kind));
            if let Some(name) = rows.get(self.vod_cursor) {
                self.vod_group = name.clone();
            }
        } else if self.vod_cursor == 0 {
            self.vod_group = "My list".into();
            self.vod_catalog = None;
        } else if let Some((base, id, name)) = self.addon_catalog_rows(kind).get(self.vod_cursor - 1).cloned() {
            self.vod_group = "Catalog".into();
            self.vod_catalog = Some((base.clone(), id.clone()));
            self.detail = None;
            let needs_query = self
                .store
                .addons
                .iter()
                .filter_map(|a| a.manifest.as_ref())
                .flat_map(|m| m.catalogs.iter())
                .any(|c| c.id == id && c.kind == stremio_kind(kind) && c.needs_input());
            if needs_query {
                // Search-only catalog: open the search box instead of loading.
                self.vod_items.clear();
                self.vod_focus = 3;
                self.vod_search_pending = true;
                return;
            } else {
                self.load_catalog(base, stremio_kind(kind).to_string(), id, None, name);
            }
        }
        self.vod_focus = 0;
        self.vod_cursor = 0;
    }

    /// Opens a title found in Search on its own screen, with its details showing.
    /// Back from its page returns to the results, as in Nuvio.
    pub fn open_vod_result(&mut self, item: VodItem, query: &str) {
        let _ = query;
        self.od_open(item);
        self.od_return_to = Some(Screen::Search);
    }

    /// How many rows the detail panel offers, in the same order as drawn.
    fn vod_detail_rows(detail: &VodDetail) -> usize {
        let mut rows = 0;
        if !detail.item.url.is_empty() {
            rows += 1; // Play
        }
        rows += 1; // My-list toggle
        if !detail.provider_episodes.is_empty() {
            let mut seasons: Vec<u32> = detail.provider_episodes.iter().map(|e| e.season).collect();
            seasons.dedup();
            rows += seasons.len();
            rows += detail.provider_episodes.iter().filter(|e| e.season == detail.season).count();
        }
        let videos = detail.meta.as_ref().map(|m| m.videos.clone()).unwrap_or_default();
        if detail.item.kind == VodKind::Show && !detail.item.addon_base.is_empty() && !videos.is_empty() {
            let mut seasons: Vec<u32> = videos.iter().map(|v| v.season).collect();
            seasons.sort();
            seasons.dedup();
            rows += seasons.len();
            rows += videos.iter().filter(|v| v.season == detail.season).count();
        }
        if !detail.item.addon_base.is_empty() {
            rows += detail.streams.iter().filter(|s| s.kind() != StreamKind::Unsupported).count();
        }
        rows
    }

    fn vod_activate_detail_row(&mut self) {
        let Some(detail) = self.detail.clone() else { return };
        let mut row = 0usize;
        let mut season_pick: Option<u32> = None;
        let mut load_streams_for: Option<String> = None;

        if !detail.item.url.is_empty() {
            if self.vod_cursor == row {
                self.actions.push(Action::PlayVod(detail.item.clone()));
                return;
            }
            row += 1;
        }
        if self.vod_cursor == row {
            let in_list = self.store.my_list.iter().any(|v| v.id == detail.item.id);
            if in_list {
                self.store.my_list.retain(|v| v.id != detail.item.id);
            } else {
                self.store.my_list.push(detail.item.clone());
            }
            self.mark_dirty();
            return;
        }
        row += 1;

        if !detail.provider_episodes.is_empty() {
            let mut seasons: Vec<u32> = detail.provider_episodes.iter().map(|e| e.season).collect();
            seasons.dedup();
            for s in &seasons {
                if self.vod_cursor == row {
                    season_pick = Some(*s);
                    break;
                }
                row += 1;
            }
            if season_pick.is_none() {
                for episode in detail.provider_episodes.iter().filter(|e| e.season == detail.season) {
                    if self.vod_cursor == row {
                        self.actions.push(Action::PlayUrl {
                            url: episode.url.clone(),
                            title: format!("{} - {}", detail.item.title, episode.title),
                        });
                        return;
                    }
                    row += 1;
                }
            }
        }

        let videos = detail.meta.as_ref().map(|m| m.videos.clone()).unwrap_or_default();
        if season_pick.is_none() && detail.item.kind == VodKind::Show && !detail.item.addon_base.is_empty() && !videos.is_empty() {
            let mut seasons: Vec<u32> = videos.iter().map(|v| v.season).collect();
            seasons.sort();
            seasons.dedup();
            for s in &seasons {
                if self.vod_cursor == row {
                    season_pick = Some(*s);
                    break;
                }
                row += 1;
            }
            if season_pick.is_none() {
                for video in videos.iter().filter(|v| v.season == detail.season) {
                    if self.vod_cursor == row {
                        load_streams_for = Some(video.id.clone());
                        break;
                    }
                    row += 1;
                }
            }
        }

        if season_pick.is_none() && load_streams_for.is_none() && !detail.item.addon_base.is_empty() {
            let service = self.store.settings.debrid_service;
            for stream in &detail.streams {
                let kind = stream.kind();
                if kind == StreamKind::Unsupported {
                    continue;
                }
                if self.vod_cursor == row {
                    let enabled = !(kind == StreamKind::NeedsDebrid && service == DebridService::None);
                    if enabled {
                        self.actions.push(Action::PlayStream {
                            stream: stream.clone(),
                            title: detail.item.title.clone(),
                        });
                    }
                    return;
                }
                row += 1;
            }
        }

        if let Some(season) = season_pick {
            if let Some(current) = self.detail.as_mut().filter(|d| d.token == detail.token) {
                current.season = season;
            }
        }
        if let Some(id) = load_streams_for {
            self.load_streams(id);
        }
    }

    fn vod_card(&mut self, ui: &mut egui::Ui, t: &Theme, item: &VodItem, focused: bool) -> bool {
        let (rect, response) = ui.allocate_exact_size(Vec2::new(CARD_W, CARD_H), Sense::click());
        let poster_rect = Rect::from_min_size(rect.min, Vec2::new(CARD_W, POSTER_H));
        let texture = self.image(&item.poster);
        let painter = ui.painter_at(rect);
        match texture {
            Some(texture) => {
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                painter.image(texture.id(), poster_rect, uv, Color32::WHITE);
            }
            None => placeholder_tile(&painter, poster_rect, &item.title, t),
        }
        if response.hovered() {
            painter.rect_stroke(poster_rect, Rounding::same(4.0), egui::Stroke::new(2.0_f32, t.accent_light));
        }
        if focused {
            painter.rect_stroke(poster_rect.shrink(2.0), Rounding::same(4.0), egui::Stroke::new(4.0_f32, t.accent));
        }
        painter.text(
            Pos2::new(rect.left(), poster_rect.bottom() + 12.0),
            Align2::LEFT_CENTER,
            truncate(&item.title, 19),
            theme::bold(15.0),
            Color32::WHITE,
        );
        painter.text(
            Pos2::new(rect.left(), poster_rect.bottom() + 30.0),
            Align2::LEFT_CENTER,
            truncate(&[item.year.as_str(), item.rating.as_str()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("  ·  "), 22),
            FontId::proportional(12.0),
            theme::TEXT_DIM,
        );
        response.clicked()
    }

    fn detail_panel(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let Some(mut detail) = self.detail.clone() else { return };
        let mut close = false;
        let mut load_streams_for = None;
        let mut row = 0usize;
        let focus_row = if self.vod_focus == 2 { Some(self.vod_cursor) } else { None };
        // Follow the selection only when it moves, so the mouse wheel can still look around.
        let follow = focus_row != self.vod_followed_detail;
        self.vod_followed_detail = focus_row;

        let mut area = crate::tv::scroll_area().id_salt("detail_scroll").auto_shrink([false; 2]);
        if follow && focus_row == Some(0) {
            area = area.vertical_scroll_offset(0.0); // The title and description sit above the first row.
        }
        area.show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(RichText::new(truncate(&detail.item.title, 26)).font(theme::bold(24.0)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(RichText::new("Close").size(DETAIL_FONT)).clicked() {
                        close = true;
                    }
                });
            });
            let description = detail
                .meta
                .as_ref()
                .map(|m| m.description.clone())
                .filter(|d| !d.is_empty())
                .unwrap_or_else(|| detail.item.description.clone());
            if !detail.item.year.is_empty() || !detail.item.rating.is_empty() {
                ui.label(RichText::new(format!("{}   {}", detail.item.year, detail.item.rating)).size(DETAIL_FONT).color(t.accent_light));
            }
            if !description.is_empty() {
                ui.label(RichText::new(description).size(DETAIL_FONT).color(theme::TEXT_DIM));
            }
            ui.add_space(6.0);

            let in_list = self.store.my_list.iter().any(|v| v.id == detail.item.id);
            ui.horizontal(|ui| {
                if !detail.item.url.is_empty() {
                    let play = egui::Button::new(RichText::new("Play").size(DETAIL_FONT).strong()).fill(t.accent);
                    let resp = ui.add(play);
                    if focus_row == Some(row) {
                        outline_focused(ui, resp.rect, follow, t);
                    }
                    row += 1;
                    if resp.clicked() {
                        self.actions.push(Action::PlayVod(detail.item.clone()));
                    }
                }
                let resp = ui.button(RichText::new(if in_list { "Remove from My list" } else { "Add to My list" }).size(DETAIL_FONT));
                if focus_row == Some(row) {
                    outline_focused(ui, resp.rect, follow, t);
                }
                row += 1;
                if resp.clicked() {
                    if in_list {
                        self.store.my_list.retain(|v| v.id != detail.item.id);
                    } else {
                        self.store.my_list.push(detail.item.clone());
                    }
                    self.mark_dirty();
                }
            });
            if !detail.error.is_empty() {
                ui.colored_label(theme::LIVE_RED, RichText::new(&detail.error).size(DETAIL_FONT));
            }
            if detail.loading {
                ui.spinner();
            }

            // Provider show
            if !detail.provider_episodes.is_empty() {
                let mut seasons: Vec<u32> = detail.provider_episodes.iter().map(|e| e.season).collect();
                seasons.dedup();
                season_picker(ui, &seasons, &mut detail.season, &mut row, focus_row, follow, t);
                for episode in detail.provider_episodes.iter().filter(|e| e.season == detail.season) {
                    let label = format!("{}. {}", episode.number, truncate(&episode.title, 34));
                    let resp = ui.button(RichText::new(label).size(DETAIL_FONT));
                    if focus_row == Some(row) {
                        outline_focused(ui, resp.rect, follow, t);
                    }
                    row += 1;
                    if resp.clicked() {
                        self.actions.push(Action::PlayUrl {
                            url: episode.url.clone(),
                            title: format!("{} - {}", detail.item.title, episode.title),
                        });
                    }
                }
            }

            // Add-on show
            let videos = detail.meta.as_ref().map(|m| m.videos.clone()).unwrap_or_default();
            if detail.item.kind == VodKind::Show && !detail.item.addon_base.is_empty() && !videos.is_empty() {
                let mut seasons: Vec<u32> = videos.iter().map(|v| v.season).collect();
                seasons.sort();
                seasons.dedup();
                season_picker(ui, &seasons, &mut detail.season, &mut row, focus_row, follow, t);
                for video in videos.iter().filter(|v| v.season == detail.season) {
                    let label = format!("{}. {}", video.episode_no(), truncate(&video.label(), 34));
                    let resp = ui.selectable_label(detail.selected_video == video.id, RichText::new(label).size(DETAIL_FONT));
                    if focus_row == Some(row) {
                        outline_focused(ui, resp.rect, follow, t);
                    }
                    row += 1;
                    if resp.clicked() {
                        load_streams_for = Some(video.id.clone());
                    }
                }
            }

            // Streams
            if !detail.item.addon_base.is_empty() {
                ui.add_space(10.0);
                ui.label(RichText::new("Sources").font(theme::bold(DETAIL_FONT)));
                if detail.streams_loading {
                    ui.spinner();
                }
                for error in &detail.stream_errors {
                    ui.label(RichText::new(error).size(DETAIL_FONT).color(theme::TEXT_DIM));
                }
                if !detail.streams_loading && detail.streams.is_empty() && detail.stream_errors.is_empty() {
                    let is_unpicked_show = detail.item.kind == VodKind::Show && detail.selected_video.is_empty();
                    let hint = if is_unpicked_show && detail.loading {
                        "Loading episodes…"
                    } else if is_unpicked_show && videos.is_empty() {
                        "No episode list is available for this show."
                    } else if is_unpicked_show {
                        "Pick an episode to see its sources."
                    } else {
                        "No sources found."
                    };
                    ui.label(RichText::new(hint).size(DETAIL_FONT).color(theme::TEXT_DIM));
                }
                let service = self.store.settings.debrid_service;
                for stream in &detail.streams {
                    let kind = stream.kind();
                    if kind == StreamKind::Unsupported {
                        continue;
                    }
                    let tag = match kind {
                        StreamKind::Direct => "Direct".to_string(),
                        StreamKind::NeedsDebrid if service == DebridService::None => "Needs debrid".to_string(),
                        StreamKind::NeedsDebrid => service.label().to_string(),
                        _ => "Opens in browser".to_string(),
                    };
                    let frame = egui::Frame::none().fill(t.bg_dark).rounding(4.0).inner_margin(6.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(RichText::new(truncate(&stream.label(), 110)).size(DETAIL_FONT));
                        ui.horizontal(|ui| {
                            let enabled = !(kind == StreamKind::NeedsDebrid && service == DebridService::None);
                            if ui.add_enabled(enabled, egui::Button::new(RichText::new("Play").size(DETAIL_FONT))).clicked() {
                                self.actions.push(Action::PlayStream {
                                    stream: stream.clone(),
                                    title: detail.item.title.clone(),
                                });
                            }
                            ui.label(RichText::new(tag).size(DETAIL_FONT).color(t.accent_light));
                        });
                    });
                    if focus_row == Some(row) {
                        outline_focused(ui, frame.response.rect, follow, t);
                    }
                    row += 1;
                    ui.add_space(3.0);
                }
            }
        });

        if close {
            self.detail = None;
            if self.vod_focus == 2 {
                self.vod_focus = 0;
                self.vod_cursor = self.vod_return_cursor;
            }
            return;
        }
        // Keep the season choice, but only if results haven't replaced this view.
        if let Some(current) = self.detail.as_mut().filter(|d| d.token == detail.token) {
            current.season = detail.season;
        }
        if let Some(id) = load_streams_for {
            self.load_streams(id);
        }
    }
}

/// How far to scroll so a row of tiles is fully in view, moving as little as possible.
fn offset_showing_row(row: usize, row_height: f32, view_height: f32, offset: f32) -> f32 {
    let top = row as f32 * row_height;
    let bottom = top + row_height;
    if top < offset || row_height > view_height {
        top
    } else if bottom > offset + view_height {
        bottom - view_height
    } else {
        offset
    }
}

/// Outlines the selected row of the details panel and, when the selection just moved, brings it into view.
fn outline_focused(ui: &mut egui::Ui, rect: Rect, follow: bool, t: &Theme) {
    ui.painter().rect_stroke(rect.expand(2.0), Rounding::same(4.0), egui::Stroke::new(2.0_f32, t.accent));
    if follow {
        ui.scroll_to_rect(rect.expand(4.0), None);
    }
}

fn season_picker(ui: &mut egui::Ui, seasons: &[u32], season: &mut u32, row: &mut usize, focus_row: Option<usize>, follow: bool, t: &Theme) {
    ui.add_space(6.0);
    ui.horizontal_wrapped(|ui| {
        for s in seasons {
            let label = if *s == 0 { "Specials".to_string() } else { format!("Season {s}") };
            let resp = ui.selectable_label(*season == *s, RichText::new(label).size(DETAIL_FONT));
            if focus_row == Some(*row) {
                outline_focused(ui, resp.rect, follow, t);
            }
            *row += 1;
            if resp.clicked() {
                *season = *s;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::offset_showing_row;

    #[test]
    fn a_row_below_the_window_scrolls_up_just_enough() {
        // Rows 100 tall in a window 250 tall: row 3 ends at 400, so 150 of the list goes above.
        assert_eq!(offset_showing_row(3, 100.0, 250.0, 0.0), 150.0);
    }

    #[test]
    fn a_row_above_the_window_scrolls_down_to_it() {
        assert_eq!(offset_showing_row(1, 100.0, 250.0, 150.0), 100.0);
    }

    #[test]
    fn a_row_already_in_view_stays_put() {
        assert_eq!(offset_showing_row(2, 100.0, 250.0, 100.0), 100.0);
    }

    #[test]
    fn a_row_taller_than_the_window_shows_its_top() {
        assert_eq!(offset_showing_row(2, 300.0, 250.0, 0.0), 600.0);
    }
}
