//! What's been watched in On-Demand, and the menus for marking it.
//!
//! - A title's page: once it's partly played, Play becomes Resume, with Play from start and Mark as watched
//!   beside it, then My list.
//! - Holding OK (or Menu) on a movie, show or episode tile opens a small menu: mark as watched or unwatched,
//!   and add to or remove from My list. On a computer, M or a right click does the same.
//! - Holding OK on a season opens a menu to mark the whole season watched or unwatched.
//! Marking an episode watched puts the next one in Continue watching, as finishing it would.

use crate::app::*;
use crate::model::*;
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_guide::truncate;
use crate::ui_ondemand::OdSource;
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};

/// How a watched movie or episode is remembered: the title, then the movie or episode.
pub fn watch_key(item_id: &str, video: &str) -> String {
    format!("{item_id}#{video}")
}

/// The same, where a movie is always remembered by its own name, whichever source played it.
pub fn watch_key_for(item: &VodItem, video: &str) -> String {
    if item.kind == VodKind::Movie {
        watch_key(&item.id, &item.id)
    } else {
        watch_key(&item.id, video)
    }
}

#[derive(Clone, Debug)]
pub enum OdMenuAction {
    Watched { item: VodItem, video: String, on: bool },
    List { item: VodItem },
    Season { season: u32, on: bool },
    /// Forgets the channel the person linked to a game in the Sports hub.
    SportsUnlink { game: String },
}

#[derive(Clone, Debug)]
pub struct OdMenu {
    pub title: String,
    pub options: Vec<(String, OdMenuAction)>,
    pub cursor: usize,
    pub fresh: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum DetailButton {
    Play(String),
    Resume(String),
    Start,
    Watched,
    /// Plays the title's trailer from YouTube.
    Trailer,
    List,
}

/// A small round mark with a tick, at a tile's top right corner.
pub fn watched_badge(painter: &egui::Painter, area: Rect) {
    let c = Pos2::new(area.right() - 16.0, area.top() + 16.0);
    painter.circle_filled(c, 11.0, Color32::from_black_alpha(190));
    painter.add(Shape::line(vec![c + Vec2::new(-5.0, 0.0), c + Vec2::new(-1.5, 4.0), c + Vec2::new(5.5, -4.0)], Stroke::new(2.2_f32, Color32::WHITE)));
}

impl App {
    pub fn is_watched(&self, item_id: &str, video: &str) -> bool {
        self.store.watched.contains(&watch_key(item_id, video))
    }

    /// The Continue watching entry this page's title is part way through, if any.
    fn od_partial(&self) -> Option<usize> {
        let id = &self.detail.as_ref()?.item.id;
        self.store.continue_watching.iter().position(|w| &w.item.id == id && !w.up_next)
    }

    pub fn od_buttons(&self) -> Vec<DetailButton> {
        let Some(detail) = &self.detail else { return Vec::new() };
        let mut buttons = if let Some(i) = self.od_partial() {
            let episode = self.store.continue_watching[i].label.split("  •  ").next().unwrap_or("").to_string();
            let resume = if episode.is_empty() { "Resume".to_string() } else { format!("Resume {episode}") };
            vec![DetailButton::Resume(resume), DetailButton::Start, DetailButton::Watched]
        } else {
            let play = match (detail.item.kind == VodKind::Show, self.od_episodes().first()) {
                (true, Some(first)) => format!("Play S{} E{}", detail.season, first.number()),
                _ => "Play".to_string(),
            };
            vec![DetailButton::Play(play)]
        };
        if self.od_trailer().is_some() {
            buttons.push(DetailButton::Trailer);
        }
        buttons.push(DetailButton::List);
        buttons
    }

    /// The open title's trailer on YouTube, from its details (Cinemeta lists them).
    fn od_trailer(&self) -> Option<String> {
        self.detail.as_ref()?.meta.as_ref()?.trailer()
    }

    pub fn od_press(&mut self, index: usize) {
        let buttons = self.od_buttons();
        let partial = self.od_partial();
        match buttons.get(index) {
            Some(DetailButton::Play(_)) => self.od_play(),
            Some(DetailButton::Resume(_)) => {
                if let Some(i) = partial {
                    self.od_continue(i);
                }
            }
            Some(DetailButton::Start) => {
                if let Some(i) = partial {
                    self.od_continue(i);
                    self.pending_seek = None;
                }
            }
            Some(DetailButton::Watched) => {
                if let Some(watch) = partial.and_then(|i| self.store.continue_watching.get(i).cloned()) {
                    self.od_apply(OdMenuAction::Watched { item: watch.item, video: watch.video, on: true });
                    self.od_cursor = 0;
                }
            }
            Some(DetailButton::Trailer) => {
                if let Some(id) = self.od_trailer() {
                    let title = self.detail.as_ref().map(|d| d.meta.as_ref().map(|m| m.name.clone()).filter(|n| !n.is_empty()).unwrap_or_else(|| d.item.title.clone())).unwrap_or_default();
                    if !tv::play_trailer(&id, &title) {
                        self.toast("Trailers play on the TV");
                    }
                }
            }
            Some(DetailButton::List) => self.od_toggle_list(),
            None => {}
        }
    }

    /// Draws Play (or Resume, Play from start, Mark as watched) and the My list button. Gives back a clicked one.
    pub fn od_button_row(&mut self, ui: &egui::Ui, painter: &egui::Painter, x: f32, row_y: f32) -> Option<usize> {
        let buttons = self.od_buttons();
        let in_list = self.detail.as_ref().is_some_and(|d| self.store.my_list.iter().any(|v| v.id == d.item.id));
        let fill = Color32::from_rgba_unmultiplied(45, 45, 45, 230);
        let dark = Color32::from_gray(25);
        let mut left = x;
        let mut hit = None;
        for (i, button) in buttons.iter().enumerate() {
            let on = self.od_zone == 0 && self.od_cursor == i;
            let ink = if on { dark } else { Color32::WHITE };
            let area = if *button == DetailButton::List {
                let c = Pos2::new(left + 24.0, row_y);
                painter.circle_filled(c, 24.0, if on { Color32::WHITE } else { fill });
                if in_list {
                    painter.add(Shape::line(vec![c + Vec2::new(-8.0, 0.0), c + Vec2::new(-2.5, 6.0), c + Vec2::new(9.0, -7.0)], Stroke::new(2.6_f32, ink)));
                } else {
                    painter.line_segment([c + Vec2::new(-9.0, 0.0), c + Vec2::new(9.0, 0.0)], Stroke::new(2.6_f32, ink));
                    painter.line_segment([c + Vec2::new(0.0, -9.0), c + Vec2::new(0.0, 9.0)], Stroke::new(2.6_f32, ink));
                }
                Rect::from_center_size(c, Vec2::splat(48.0))
            } else {
                let (text, icon) = match button {
                    DetailButton::Play(t) | DetailButton::Resume(t) => (t.clone(), true),
                    DetailButton::Start => ("Play from start".to_string(), false),
                    DetailButton::Trailer => ("Trailer".to_string(), false),
                    _ => ("Mark as watched".to_string(), false),
                };
                let galley = painter.layout_no_wrap(text, FontId::proportional(19.0), ink);
                let pad = if icon { 56.0 } else { 26.0 };
                let area = Rect::from_min_size(Pos2::new(left, row_y - 26.5), Vec2::new(galley.size().x + pad + 26.0, 53.0));
                painter.rect_filled(area, Rounding::same(26.5), if on { Color32::WHITE } else { fill });
                if icon {
                    let c = Pos2::new(area.left() + 36.0, row_y);
                    crate::ui_ondemand::play_icon(painter, c, ink);
                }
                painter.galley(Pos2::new(area.left() + pad, row_y - galley.size().y / 2.0), galley, ink);
                area
            };
            if ui.interact(area, ui.id().with(("od_button", i)), tv::sense_click()).clicked() {
                hit = Some(i);
            }
            left = area.right() + 12.0;
        }
        hit
    }

    // --- Marking ---

    /// Every episode of the open show in order (specials left out), with its label and the provider's address.
    fn od_all_episodes(&self) -> Vec<(String, String, String)> {
        let Some(detail) = &self.detail else { return Vec::new() };
        if !detail.provider_episodes.is_empty() {
            let mut list = detail.provider_episodes.clone();
            list.sort_by_key(|e| (e.season, e.number));
            return list.into_iter().map(|e| (format!("prov:{}:{}", e.season, e.number), format!("S{} E{}  •  {}", e.season, e.number, e.title), e.url)).collect();
        }
        let mut videos: Vec<crate::stremio::Video> = detail.meta.as_ref().map(|m| m.videos.iter().filter(|v| v.season > 0).cloned().collect()).unwrap_or_default();
        videos.sort_by_key(|v| (v.season, v.episode_no()));
        videos.into_iter().map(|v| (v.id.clone(), format!("S{} E{}  •  {}", v.season, v.episode_no(), v.label()), String::new())).collect()
    }

    /// Puts the first episode after `video` that isn't watched into Continue watching.
    fn od_queue_next(&mut self, item: &VodItem, video: &str) {
        let all = self.od_all_episodes();
        let Some(at) = all.iter().position(|(id, _, _)| id == video) else { return };
        let next = all.into_iter().skip(at + 1).find(|(id, _, _)| !self.is_watched(&item.id, id));
        self.store.continue_watching.retain(|w| w.item.id != item.id);
        if let Some((id, label, url)) = next {
            self.store.continue_watching.push(WatchState { item: item.clone(), video: id, label, url, up_next: true, updated: util::now_ts(), ..Default::default() });
            self.store.continue_watching.sort_by(|a, b| b.updated.cmp(&a.updated));
            self.store.continue_watching.truncate(20);
        }
    }

    pub fn od_apply(&mut self, action: OdMenuAction) {
        match action {
            OdMenuAction::SportsUnlink { game } => {
                self.store.settings.sports_links.remove(&game);
                self.store_dirty = true;
                return;
            }
            OdMenuAction::Watched { item, video, on } => {
                let key = watch_key_for(&item, &video);
                self.scrob_watched(&item, &video, on);
                if on {
                    self.store.watched.insert(key);
                    if item.kind == VodKind::Show && self.detail.as_ref().is_some_and(|d| d.item.id == item.id) {
                        self.od_queue_next(&item, &video);
                    } else {
                        self.store.continue_watching.retain(|w| !(w.item.id == item.id && (w.video == video || item.kind == VodKind::Movie)));
                    }
                    self.toast("Marked as watched");
                } else {
                    self.store.watched.remove(&key);
                    self.toast("Marked as unwatched");
                }
            }
            OdMenuAction::List { item } => {
                if self.store.my_list.iter().any(|v| v.id == item.id) {
                    self.store.my_list.retain(|v| v.id != item.id);
                    self.toast("Removed from My list");
                } else {
                    self.store.my_list.push(item);
                    self.toast("Added to My list");
                }
            }
            OdMenuAction::Season { season, on } => {
                let Some(item) = self.detail.as_ref().map(|d| d.item.clone()) else { return };
                let all = self.od_all_episodes();
                let in_season: Vec<String> = all
                    .iter()
                    .filter(|(id, label, _)| label.starts_with(&format!("S{season} E")) || id.starts_with(&format!("prov:{season}:")))
                    .map(|(id, _, _)| id.clone())
                    .collect();
                for id in &in_season {
                    self.scrob_watched(&item, id, on);
                    let key = watch_key(&item.id, id);
                    if on {
                        self.store.watched.insert(key);
                    } else {
                        self.store.watched.remove(&key);
                    }
                }
                if on {
                    if let Some(last) = in_season.last().cloned() {
                        self.od_queue_next(&item, &last);
                    }
                    self.toast(format!("Season {season} marked as watched"));
                } else {
                    self.toast(format!("Season {season} marked as unwatched"));
                }
            }
        }
        self.mark_dirty();
    }

    // --- The menu ---

    fn watched_option(&self, item: &VodItem, video: &str) -> (String, OdMenuAction) {
        let on = !self.store.watched.contains(&watch_key_for(item, video));
        let label = if on { "Mark as watched" } else { "Mark as unwatched" };
        (label.to_string(), OdMenuAction::Watched { item: item.clone(), video: video.to_string(), on })
    }

    fn list_option(&self, item: &VodItem) -> (String, OdMenuAction) {
        let label = if self.store.my_list.iter().any(|v| v.id == item.id) { "Remove from My list" } else { "Add to My list" };
        (label.to_string(), OdMenuAction::List { item: item.clone() })
    }

    /// Opens the menu for whatever tile the remote is on.
    pub fn od_open_menu(&mut self) {
        let (title, options) = match self.od_view {
            0 => {
                let rows = self.od_rows();
                let Some(row) = rows.get(self.od_row).cloned() else { return };
                let col = self.od_cols.get(self.od_row).copied().unwrap_or(0);
                if matches!(row.source, OdSource::Continue) {
                    let Some(watch) = self.store.continue_watching.get(col).cloned() else { return };
                    let title = if watch.label.is_empty() { watch.item.title.clone() } else { format!("{}  ·  {}", watch.item.title, watch.label.split("  •  ").next().unwrap_or("")) };
                    (title, vec![self.watched_option(&watch.item, &watch.video), self.list_option(&watch.item)])
                } else {
                    let Some(item) = self.od_row_data(&row, false).items.get(col).cloned() else { return };
                    let mut options = Vec::new();
                    if item.kind == VodKind::Movie {
                        options.push(self.watched_option(&item, &item.id));
                    }
                    options.push(self.list_option(&item));
                    (item.title.clone(), options)
                }
            }
            1 if self.od_zone == 1 => {
                let Some(season) = self.od_seasons().get(self.od_cursor).copied() else { return };
                let name = if season == 0 { "Specials".to_string() } else { format!("Season {season}") };
                (name, vec![("Mark season as watched".to_string(), OdMenuAction::Season { season, on: true }), ("Mark season as unwatched".to_string(), OdMenuAction::Season { season, on: false })])
            }
            1 if self.od_zone == 2 => {
                let Some(item) = self.detail.as_ref().map(|d| d.item.clone()) else { return };
                let Some(episode) = self.od_episodes().get(self.od_episode).cloned() else { return };
                let title = format!("E{}  ·  {}", episode.number(), episode.title());
                (title, vec![self.watched_option(&item, &episode.id()), self.list_option(&item)])
            }
            _ => return,
        };
        self.od_menu = Some(OdMenu { title, options, cursor: 0, fresh: true });
    }

    /// The menu's keys. True while it's open.
    pub fn od_menu_keys(&mut self, ctx: &egui::Context) -> bool {
        let Some(mut menu) = self.od_menu.clone() else { return false };
        if menu.fresh {
            menu.fresh = false;
            self.od_menu = Some(menu);
            return true;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) || pressed(egui::Key::M) {
            self.od_menu = None;
            return true;
        }
        if pressed(egui::Key::ArrowUp) {
            menu.cursor = menu.cursor.saturating_sub(1);
        }
        if pressed(egui::Key::ArrowDown) {
            menu.cursor = (menu.cursor + 1).min(menu.options.len().saturating_sub(1));
        }
        if pressed(egui::Key::Enter) {
            self.od_menu = None;
            if let Some((_, action)) = menu.options.get(menu.cursor).cloned() {
                self.od_apply(action);
            }
            return true;
        }
        self.od_menu = Some(menu);
        true
    }

    pub fn od_menu_draw(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(menu) = self.od_menu.clone() else { return };
        let screen = ctx.screen_rect();
        let height = 100.0 + menu.options.len() as f32 * 64.0;
        let panel = Rect::from_center_size(screen.center(), Vec2::new(480.0, height));
        crate::ui_guide::dim_layer(ctx, "od_menu_dim");
        let mut picked = None;
        egui::Area::new(egui::Id::new("od_menu")).order(egui::Order::Tooltip).fixed_pos(panel.min).show(ctx, |ui| {
            ui.set_min_size(panel.size());
            let painter = ui.painter();
            painter.rect_filled(panel, Rounding::same(10.0), t.bg);
            painter.text(panel.left_top() + Vec2::new(32.0, 48.0), Align2::LEFT_CENTER, truncate(&menu.title, 34), theme::bold(22.0), Color32::WHITE);
            for (i, (label, _)) in menu.options.iter().enumerate() {
                let row = Rect::from_min_size(panel.left_top() + Vec2::new(10.67, 88.0 + i as f32 * 64.0), Vec2::new(panel.width() - 21.33, 60.0));
                let on = menu.cursor == i;
                if on {
                    painter.rect_filled(row, Rounding::same(8.0), t.selection);
                }
                painter.text(row.left_center() + Vec2::new(21.33, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(18.9), if on { t.selection_text } else { Color32::WHITE });
                if ui.interact(row, ui.id().with(("od_menu_row", i)), tv::sense_click()).clicked() {
                    picked = Some(i);
                }
            }
        });
        if let Some(i) = picked {
            self.od_menu = None;
            if let Some((_, action)) = menu.options.get(i).cloned() {
                self.od_apply(action);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::watch_key;

    #[test]
    fn the_same_episode_number_in_two_shows_stays_apart() {
        assert_ne!(watch_key("show-a", "prov:1:1"), watch_key("show-b", "prov:1:1"));
    }
}
