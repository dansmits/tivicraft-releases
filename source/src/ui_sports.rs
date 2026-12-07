//! The sports hub: scores, upcoming games and a switch to the channel showing them.
//! It's drawn like the Settings pages: the same header band, rows, chosen-row fill and font sizes.

use crate::app::*;
use crate::model::Channel;
use crate::sports::{self, Game, GameState};
use crate::theme::{self, Theme};
use crate::tv;
use crate::util;
use crate::emoji;
use crate::ui_watched::{OdMenu, OdMenuAction};
use crate::ui_guide::{clipped_text, fit_rect, placeholder_tile, preview_tile_rect, range_text, truncate, GUIDE_FONT, PREVIEW_HEIGHT};
use crate::ui_menu::{header_row, item, note_row, Act, Kind, Row};
use crate::ui_menu_draw::{HEADER, LABEL_FONT, ROW_INSET, TEXT_X, VALUE_FONT, WIDTH};
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};

const GAME_ROW: f32 = 88.0;
const GROUP_HEADER: f32 = 56.0;
const ERROR_LINE: f32 = 28.0;
/// The two teams at the top of a game's page.
const MATCHUP: f32 = 128.0;
const TEAM_LOGO: f32 = 30.0;
const LEAGUE_LOGO: f32 = 50.0;

enum Line<'a> {
    Error(String),
    Group(&'static str),
    Game(&'a Game),
}

fn draw_picture(painter: &egui::Painter, texture: &egui::TextureHandle, area: Rect) {
    let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
    painter.image(texture.id(), fit_rect(texture.size(), area), uv, Color32::WHITE);
}

impl App {
    pub fn sports_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        if self.selected_game.is_none() {
            self.selected_game = self.games.first().map(|g| g.id.clone());
        }
        self.menu_keep_typed_text();
        self.sports_keys(ctx);
        if self.screen != Screen::Sports {
            return;
        }
        let selected = self.games.iter().find(|g| Some(&g.id) == self.selected_game.as_ref()).cloned();

        egui::SidePanel::right("sports_detail")
            .exact_width(WIDTH)
            .resizable(false)
            .show_separator_line(false)
            .frame(egui::Frame::none().fill(t.bg))
            .show(ctx, |ui| match &selected {
                Some(game) => self.game_detail(ui, t, game),
                None => {
                    let panel = ui.max_rect();
                    ui.painter().rect_filled(Rect::from_min_size(panel.min, Vec2::new(WIDTH, HEADER)), 0.0, t.bg_light);
                    let spot = panel.left_top() + Vec2::new(TEXT_X, HEADER + 24.0);
                    ui.painter().text(spot, Align2::LEFT_TOP, "Pick a game to see where it's on.", FontId::proportional(VALUE_FONT), theme::TEXT_DIM);
                }
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(t.bg_dark))
            .show(ctx, |ui| self.sports_list(ui, t));
        self.od_menu_draw(ctx, t);
    }

    /// The games in the order they're shown, for moving through them with the arrow keys.
    fn sports_order(&self) -> Vec<String> {
        [GameState::Live, GameState::Upcoming, GameState::Final]
            .iter()
            .flat_map(|state| self.games.iter().filter(move |g| g.state == *state))
            .map(|g| g.id.clone())
            .collect()
    }

    /// Up and Down move, Right or Enter goes in, and Left or Back steps out one level:
    /// channels, then games, then the side menu.
    fn sports_keys(&mut self, ctx: &egui::Context) {
        if self.menu_text.is_some() || self.pin_prompt.is_some() || self.popup.is_some() || self.description.is_some() {
            return;
        }
        if self.od_menu_keys(ctx) {
            return;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (up, down, right, enter) = (
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::ArrowRight),
            pressed(egui::Key::Enter),
        );
        let back = pressed(egui::Key::ArrowLeft) || pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);

        match self.sports_focus {
            0 => {
                if back {
                    self.back_to_rail();
                    return;
                }
                let order = self.sports_order();
                let at = order.iter().position(|id| Some(id) == self.selected_game.as_ref());
                if up && at.unwrap_or(0) == 0 {
                    self.sports_focus = 2;
                    self.sports_cursor = 0;
                } else if up || down {
                    let index = at.unwrap_or(0);
                    let next = if up { index - 1 } else { (index + 1).min(order.len().saturating_sub(1)) };
                    if let Some(id) = order.get(next) {
                        self.selected_game = Some(id.clone());
                        self.sports_filter.clear();
                        self.sports_cursor = 0;
                        self.sports_detail_scroll = 0.0;
                    }
                } else if (right || enter) && self.selected_game.is_some() {
                    self.sports_focus = 1;
                    self.sports_cursor = 0;
                }
            }
            1 => {
                let rows = self.sports_matches.len() + 1 + self.sports_hits.len();
                if back {
                    self.sports_focus = 0;
                } else if up || down {
                    self.sports_cursor = if up { self.sports_cursor.saturating_sub(1) } else { (self.sports_cursor + 1).min(rows - 1) };
                    if self.flag("preview_on") && self.flag("preview_autoplay") && self.sports_cursor < self.sports_matches.len() {
                        self.autoplay_at = Some(ctx.input(|i| i.time) + 0.8);
                    }
                } else if enter {
                    self.sports_activate(self.sports_cursor);
                } else if pressed(egui::Key::M) {
                    self.sports_hold(self.sports_cursor);
                }
            }
            _ => {
                if back || down {
                    self.sports_focus = 0;
                } else if right || up {
                    self.sports_cursor = 1 - self.sports_cursor.min(1);
                } else if enter {
                    self.sports_button(self.sports_cursor);
                }
            }
        }
    }

    fn sports_button(&mut self, which: usize) {
        if which == 0 {
            self.open_league_settings();
        } else {
            self.sports_fetched = 0;
            self.refresh_sports();
        }
    }

    /// A channel plays, the search row asks for a name, and a channel it found is linked and played.
    fn sports_activate(&mut self, cursor: usize) {
        let channels = self.sports_matches.len();
        if cursor < channels {
            let key = self.sports_matches[cursor].channel_key.clone();
            self.actions.push(Action::Play(key));
        } else if cursor == channels {
            self.menu_run(Act::Text { key: "sports:filter".into(), title: "Channel name".into(), password: false });
        } else if let Some(key) = self.sports_hits.get(cursor - channels - 1).cloned() {
            self.link_channel_to_game(key);
        }
    }

    /// The picture band: the channel playing (or the one the remote rests on) in the guide's tile, with its
    /// details beside it, or the chosen game when no channel is in view.
    fn sports_preview(&mut self, ui: &mut egui::Ui, t: &Theme, band: Rect) {
        let painter = ui.painter_at(band);
        painter.rect_filled(band, 0.0, t.bg_dark);
        let tile = preview_tile_rect(band.min + Vec2::new(22.0, 0.0));
        let playing = (self.video_open && self.player_live && !self.playing.is_empty()).then(|| self.player_channel()).flatten();
        let resting = (self.sports_focus == 1)
            .then(|| self.sports_matches.get(self.sports_cursor))
            .flatten()
            .and_then(|m| match self.sample_mode {
                true => sample_channels().into_iter().find(|c| c.key == m.channel_key),
                false => self.store.find_channel(&m.channel_key).cloned(),
            });
        let channel = playing.or(resting);
        self.video_tile(&painter, tile, channel.as_ref(), t);

        let x = tile.right() + 29.0;
        let right = band.right() - 24.0;
        // With the side menu open the column is too narrow for the details; the picture is enough then.
        if right - x < 160.0 {
            return;
        }
        let room = Rect::from_min_max(Pos2::new(x, band.top()), Pos2::new(right, tile.bottom()));
        let top = band.top();
        let dim = FontId::proportional(GUIDE_FONT);
        match channel {
            Some(channel) => {
                clipped_text(&painter, room, Pos2::new(x, top + 43.0), &channel.name, theme::bold(27.0), Color32::WHITE);
                clipped_text(&painter, room, Pos2::new(x, top + 81.0), &channel.group, dim.clone(), theme::TEXT_DIM);
                if let Some(p) = self.now_program(&channel) {
                    let title = emoji::layout_rows(ui.ctx(), &p.title, FontId::proportional(21.0), Color32::WHITE, right - x, 2);
                    emoji::paint(&painter.with_clip_rect(room), Pos2::new(x, top + 104.0), &title);
                    let y = top + 116.0 + title.size().y;
                    let times = painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, range_text(p.start, p.stop), dim.clone(), theme::TEXT_DIM);
                    let now = util::now_ts();
                    if p.start <= now && now < p.stop && times.right() + 70.0 < right {
                        let bar = Rect::from_center_size(Pos2::new(times.right() + 43.0, y), Vec2::new(54.0, 3.0));
                        painter.rect_filled(bar, Rounding::same(1.5), t.bg_light);
                        let done = (now - p.start) as f32 / (p.stop - p.start).max(1) as f32;
                        painter.rect_filled(Rect::from_min_size(bar.min, Vec2::new(54.0 * done, 3.0)), Rounding::same(1.5), Color32::from_gray(230));
                    }
                }
            }
            None => {
                let Some(game) = self.games.iter().find(|g| Some(&g.id) == self.selected_game.as_ref()).cloned() else { return };
                let matchup = emoji::layout_rows(ui.ctx(), &format!("{} at {}", game.away, game.home), theme::bold(27.0), Color32::WHITE, right - x, 2);
                emoji::paint(&painter.with_clip_rect(room), Pos2::new(x, top + 26.0), &matchup);
                let mut y = top + 46.0 + matchup.size().y;
                let when = match game.state {
                    GameState::Upcoming => day_clock_text(game.start),
                    _ => format!("{} - {}   {}", game.away_score, game.home_score, game.status),
                };
                let color = if game.state == GameState::Live { theme::LIVE_RED } else { theme::TEXT_DIM };
                clipped_text(&painter, room, Pos2::new(x, y), &when, dim.clone(), color);
                y += 34.0;
                let hint = match self.sports_matches.len() {
                    0 => "No channels yet".to_string(),
                    1 => "1 channel".to_string(),
                    n if n >= 500 => "500+ channels".to_string(),
                    n => format!("{n} channels"),
                };
                clipped_text(&painter, room, Pos2::new(x, y), &hint, dim, theme::TEXT_DIM);
            }
        }
    }

    /// Back from full screen: the game's panel, on the channel that's playing.
    pub fn sports_follow_playing(&mut self) {
        if let Some(at) = self.sports_matches.iter().position(|m| m.channel_key == self.playing) {
            self.sports_focus = 1;
            self.sports_cursor = at;
        }
    }

    /// Holding OK (or Menu) on the channel linked to this game offers to forget the link.
    fn sports_hold(&mut self, cursor: usize) {
        let Some(game) = self.selected_game.clone() else { return };
        let Some(found) = self.sports_matches.get(cursor) else { return };
        if self.store.settings.sports_links.get(&game) != Some(&found.channel_key) {
            return;
        }
        self.od_menu = Some(OdMenu {
            title: found.channel_name.clone(),
            options: vec![("Unlink from this game".to_string(), OdMenuAction::SportsUnlink { game })],
            cursor: 0,
            fresh: true,
        });
    }

    fn open_league_settings(&mut self) {
        self.screen = Screen::Settings;
        self.settings_tab = SettingsTab::Sports;
        self.settings_detail = true;
    }

    /// Remembers a channel for the chosen game only, and starts watching it.
    fn link_channel_to_game(&mut self, channel_key: String) {
        if let Some(game) = self.selected_game.clone() {
            self.store.settings.sports_links.insert(game, channel_key.clone());
            self.store_dirty = true;
        }
        self.actions.push(Action::Play(channel_key));
    }

    /// The logo that suits the row's fill, or its other version until that one has loaded.
    fn sports_logo(&mut self, dark: &str, light: &str, on_light: bool) -> Option<egui::TextureHandle> {
        let (wanted, other) = if on_light { (light, dark) } else { (dark, light) };
        let unusable = wanted.is_empty() || matches!(self.images.get(wanted), Some(None));
        if unusable {
            return self.logo_image(other);
        }
        self.logo_image(wanted).or_else(|| self.images.get(other).cloned().flatten())
    }

    fn sports_list(&mut self, ui: &mut egui::Ui, t: &Theme) {
        let panel = ui.max_rect();
        // The picture band sits between the header and the games, as it sits above the guide.
        let band = Rect::from_min_size(Pos2::new(panel.left(), panel.top() + HEADER), Vec2::new(panel.width(), PREVIEW_HEIGHT));
        self.sports_preview(ui, t, band);
        let body = Rect::from_min_max(Pos2::new(panel.left(), band.bottom()), panel.max);
        let games = self.games.clone();

        let mut lines = Vec::new();
        for error in &self.sports_errors {
            lines.push(Line::Error(truncate(&capitalize(error), 90)));
        }
        for (state, title) in [(GameState::Live, "Live now"), (GameState::Upcoming, "Upcoming"), (GameState::Final, "Final")] {
            let mut group = games.iter().filter(|g| g.state == state).peekable();
            if group.peek().is_some() {
                lines.push(Line::Group(title));
                lines.extend(group.map(Line::Game));
            }
        }

        let mut y = 10.67;
        let mut tops = Vec::with_capacity(lines.len());
        for line in &lines {
            tops.push(y);
            y += match line {
                Line::Error(_) => ERROR_LINE,
                Line::Group(_) => GROUP_HEADER,
                Line::Game(_) => GAME_ROW,
            };
        }
        let total = y + 16.0;

        // The list moves only as far as a newly chosen game needs, so the mouse wheel still works.
        let chosen = self.selected_game.clone().unwrap_or_default();
        if chosen != self.sports_followed {
            let at = lines.iter().position(|l| matches!(l, Line::Game(g) if g.id == chosen));
            if let Some(top) = at.map(|i| tops[i]) {
                if top - self.sports_list_scroll < 8.0 {
                    // A group's heading comes into view with its first game.
                    let above = if at.is_some_and(|i| i > 0 && matches!(lines[i - 1], Line::Group(_))) { GROUP_HEADER } else { 0.0 };
                    self.sports_list_scroll = top - above - 8.0;
                }
                if top + GAME_ROW - self.sports_list_scroll > body.height() - 8.0 {
                    self.sports_list_scroll = top + GAME_ROW - body.height() + 8.0;
                }
            }
            self.sports_followed = chosen.clone();
        }
        if ui.rect_contains_pointer(body) {
            self.sports_list_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.sports_list_scroll = self.sports_list_scroll.clamp(0.0, (total - body.height()).max(0.0));

        let painter = ui.painter_at(body);
        let mut clicked = None;
        for (i, line) in lines.iter().enumerate() {
            let top = body.top() + tops[i] - self.sports_list_scroll;
            let x = panel.left() + TEXT_X;
            match line {
                Line::Error(text) => {
                    painter.text(Pos2::new(x, top + ERROR_LINE / 2.0), Align2::LEFT_CENTER, text, FontId::proportional(VALUE_FONT), theme::LIVE_RED);
                }
                Line::Group(title) => {
                    painter.text(Pos2::new(x, top + GROUP_HEADER - 12.0), Align2::LEFT_BOTTOM, *title, theme::bold(17.0), t.accent);
                }
                Line::Game(game) => {
                    let area = Rect::from_min_size(Pos2::new(panel.left() + ROW_INSET, top), Vec2::new(panel.width() - ROW_INSET * 2.0, GAME_ROW - 4.0));
                    if area.bottom() < body.top() || area.top() > body.bottom() {
                        continue;
                    }
                    let response = ui.interact(area.intersect(body), ui.id().with(("sports_game", game.id.as_str())), tv::sense_click());
                    if response.clicked() {
                        clicked = Some(game.id.clone());
                    }
                    self.game_row(&painter, t, game, area);
                }
            }
        }
        if games.is_empty() && !self.sports_loading {
            let spot = Pos2::new(body.center().x, body.top() + 60.0);
            painter.text(spot, Align2::CENTER_CENTER, "No games found for your leagues.", FontId::proportional(LABEL_FONT), theme::TEXT_DIM);
        }

        // The same header band as the Settings pages, with its two actions.
        let band = Rect::from_min_size(panel.min, Vec2::new(panel.width(), HEADER));
        let top = ui.painter().clone();
        top.rect_filled(band, 0.0, t.bg_light);
        let title_at = band.left_center() + Vec2::new(TEXT_X, 0.0);
        let title = top.text(title_at, Align2::LEFT_CENTER, "Sports", theme::bold(27.0), Color32::WHITE);
        if self.sports_sample {
            top.text(Pos2::new(title.right() + 14.0, band.center().y), Align2::LEFT_CENTER, "Sample scores", FontId::proportional(VALUE_FONT), t.accent_light);
        }
        let mut right = band.right() - ROW_INSET;
        let mut pressed = None;
        for (which, label) in [(1, "Refresh"), (0, "Choose leagues")] {
            let on = self.sports_focus == 2 && self.sports_cursor == which;
            let color = if on { t.selection_text } else { Color32::WHITE };
            let galley = ui.fonts(|f| f.layout_no_wrap(label.to_string(), FontId::proportional(LABEL_FONT), color));
            let width = galley.size().x + 40.0;
            let area = Rect::from_center_size(Pos2::new(right - width / 2.0, band.center().y), Vec2::new(width, 60.0));
            if on {
                top.rect_filled(area, Rounding::same(8.0), t.selection);
            }
            top.galley(Pos2::new(area.left() + 20.0, area.center().y - galley.size().y / 2.0), galley, color);
            if ui.interact(area, ui.id().with(("sports_button", which)), tv::sense_click()).clicked() {
                pressed = Some(which);
            }
            right = area.left() - 6.0;
        }
        if self.sports_loading {
            let spot = Rect::from_center_size(Pos2::new(right - 18.0, band.center().y), Vec2::splat(24.0));
            ui.put(spot, egui::Spinner::new().color(Color32::WHITE));
        }

        if let Some(which) = pressed {
            self.sports_button(which);
        }
        if let Some(id) = clicked {
            self.selected_game = Some(id);
            self.sports_filter.clear();
            self.sports_focus = 0;
            self.sports_cursor = 0;
            self.sports_detail_scroll = 0.0;
        }
    }

    /// One game: the league's logo, each team's logo, name and score, and when it is.
    fn game_row(&mut self, painter: &egui::Painter, t: &Theme, game: &Game, area: Rect) {
        let selected = self.selected_game.as_ref() == Some(&game.id);
        let on = selected && self.sports_focus == 0;
        if on {
            painter.rect_filled(area, Rounding::same(8.0), t.selection);
        } else if selected {
            painter.rect_filled(area, Rounding::same(8.0), t.bg_light);
        }
        let text = if on { t.selection_text } else { Color32::WHITE };
        let dim = if on { t.selection_text } else { theme::TEXT_DIM };

        let left = area.left() + TEXT_X - ROW_INSET;
        let league_box = Rect::from_center_size(Pos2::new(left + LEAGUE_LOGO / 2.0, area.center().y), Vec2::splat(LEAGUE_LOGO));
        match self.sports_logo(&game.logos.league_dark, &game.logos.league, on) {
            Some(logo) => draw_picture(painter, &logo, league_box),
            None => {
                // Only until a logo has loaded, or for a league that has none.
                let galley = painter.layout(game.league.clone(), FontId::proportional(VALUE_FONT), dim, LEAGUE_LOGO + 8.0);
                painter.galley(Pos2::new(league_box.left(), area.center().y - galley.size().y / 2.0), galley, dim);
            }
        }

        let team_x = left + LEAGUE_LOGO + 22.0;
        let score_x = area.right() - 190.0;
        let lines = [
            (&game.away, &game.away_score, &game.logos.away_dark, &game.logos.away, area.top() + 24.0),
            (&game.home, &game.home_score, &game.logos.home_dark, &game.logos.home, area.bottom() - 24.0),
        ];
        for (name, score, dark, light, y) in lines {
            let spot = Rect::from_center_size(Pos2::new(team_x + TEAM_LOGO / 2.0, y), Vec2::splat(TEAM_LOGO));
            match self.sports_logo(dark, light, on) {
                Some(logo) => draw_picture(painter, &logo, spot),
                None => placeholder_tile(painter, spot, name, t),
            }
            painter.text(Pos2::new(spot.right() + 12.0, y), Align2::LEFT_CENTER, truncate(name, 30), FontId::proportional(LABEL_FONT), text);
            if game.state != GameState::Upcoming {
                painter.text(Pos2::new(score_x, y), Align2::RIGHT_CENTER, score, theme::bold(LABEL_FONT), text);
            }
        }

        let status = match game.state {
            GameState::Upcoming => day_clock_text(game.start),
            _ => game.status.clone(),
        };
        let status_color = if game.state == GameState::Live && !on { theme::LIVE_RED } else { dim };
        painter.text(Pos2::new(area.right() - 21.0, area.center().y), Align2::RIGHT_CENTER, truncate(&status, 24), FontId::proportional(VALUE_FONT), status_color);
    }

    fn all_channels(&self) -> Vec<Channel> {
        if self.sample_mode {
            sample_channels()
        } else {
            self.store.channels().cloned().collect()
        }
    }

    /// The chosen game's page, in the same rows as Settings.
    fn game_detail(&mut self, ui: &mut egui::Ui, t: &Theme, game: &Game) {
        let panel = ui.max_rect();
        let body = Rect::from_min_max(Pos2::new(panel.left(), panel.top() + HEADER), panel.max);

        let channels = self.all_channels();
        // Searching the whole guide is too slow to repeat on every frame.
        let link = self.store.settings.sports_links.get(&game.id).cloned().unwrap_or_default();
        // The hour is part of the key, because names alone count only near kickoff.
        let now = util::now_ts();
        let key = format!("{}|{}|{}|{}|{}|{}", game.id, game.start, std::sync::Arc::as_ptr(&self.epg) as usize, channels.len(), link, now / 3600);
        if key != self.sports_match_key {
            self.sports_match_key = key;
            self.sports_matches = if self.sports_sample {
                let sample = sample_game_listing(game);
                sports::find_channels(game, &channels, &sample, &self.store.settings.sports_links, now)
            } else {
                sports::find_channels(game, &channels, &self.epg, &self.store.settings.sports_links, now)
            };
        }
        let filter = self.sports_filter.to_lowercase();
        self.sports_hits.clear();

        let mut rows: Vec<Row> = Vec::new();
        // The rows the arrow keys can reach, in order, by their place in `rows`.
        let mut picks: Vec<usize> = Vec::new();
        if !game.broadcasts.is_empty() {
            rows.push(note_row(format!("Networks: {}", game.broadcasts.join(", "))));
        }
        rows.push(header_row("Channels showing this game"));
        for found in &self.sports_matches {
            picks.push(rows.len());
            rows.push(item(found.channel_name.clone(), Act::None).with_value(found.reason.clone()));
        }
        if self.sports_matches.is_empty() {
            rows.push(note_row("Your TV guide doesn't list this game on any channel. If you know where it's on, find the channel below and it'll be remembered."));
        }
        rows.push(header_row("Not listed? Link a channel to this game"));
        picks.push(rows.len());
        let shown = if self.sports_filter.is_empty() { "Type a channel name".to_string() } else { self.sports_filter.clone() };
        rows.push(item("Channel name", Act::None).with_value(shown));
        if filter.len() >= 2 {
            for channel in channels.iter().filter(|c| c.name.to_lowercase().contains(&filter)).take(12) {
                self.sports_hits.push(channel.key.clone());
                picks.push(rows.len());
                rows.push(item(channel.name.clone(), Act::None).with_value("Link and watch"));
            }
        }

        let layouts: Vec<_> = rows.iter().map(|r| self.row_layout(ui, r)).collect();
        let mut y = 10.67 + MATCHUP;
        let mut tops = Vec::with_capacity(rows.len());
        for layout in &layouts {
            tops.push(y);
            y += layout.2;
        }
        let total = y + 16.0;
        let chosen = if self.sports_focus == 1 { picks.get(self.sports_cursor).copied() } else { None };
        if let Some(i) = chosen {
            if tops[i] - self.sports_detail_scroll < 8.0 {
                self.sports_detail_scroll = tops[i] - 8.0;
            }
            if tops[i] + layouts[i].2 - self.sports_detail_scroll > body.height() - 8.0 {
                self.sports_detail_scroll = tops[i] + layouts[i].2 - body.height() + 8.0;
            }
        }
        if ui.rect_contains_pointer(body) {
            self.sports_detail_scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        self.sports_detail_scroll = self.sports_detail_scroll.clamp(0.0, (total - body.height()).max(0.0));

        let painter = ui.painter_at(body);
        let x = panel.left() + TEXT_X;

        // The two teams, with the score beside them.
        let first = body.top() + 10.67 - self.sports_detail_scroll;
        let teams = [
            (&game.away, &game.away_score, &game.logos.away_dark, &game.logos.away, first + 32.0),
            (&game.home, &game.home_score, &game.logos.home_dark, &game.logos.home, first + 92.0),
        ];
        for (name, score, dark, light, center) in teams {
            let spot = Rect::from_center_size(Pos2::new(x + 24.0, center), Vec2::splat(48.0));
            match self.sports_logo(dark, light, false) {
                Some(logo) => draw_picture(&painter, &logo, spot),
                None => placeholder_tile(&painter, spot, name, t),
            }
            painter.text(Pos2::new(spot.right() + 14.0, center), Align2::LEFT_CENTER, truncate(name, 26), FontId::proportional(LABEL_FONT), Color32::WHITE);
            if game.state != GameState::Upcoming {
                painter.text(Pos2::new(panel.right() - TEXT_X, center), Align2::RIGHT_CENTER, score, theme::bold(27.0), Color32::WHITE);
            }
        }

        let mut clicked = None;
        for (i, row) in rows.iter().enumerate() {
            let (label, value, height) = &layouts[i];
            let top = body.top() + tops[i] - self.sports_detail_scroll;
            let area = Rect::from_min_size(Pos2::new(panel.left() + ROW_INSET, top), Vec2::new(WIDTH - ROW_INSET * 2.0, *height));
            if area.bottom() < body.top() || area.top() > body.bottom() {
                continue;
            }
            match row.kind {
                Kind::Header => {
                    emoji::paint_color(&painter, Pos2::new(x, area.bottom() - label.size().y - 12.0), label, t.accent);
                    continue;
                }
                Kind::Note => {
                    emoji::paint(&painter, Pos2::new(x, area.top() + 8.0), label);
                    continue;
                }
                _ => {}
            }
            let on = chosen == Some(i);
            if ui.interact(area.intersect(body), ui.id().with(("sports_channel", i)), tv::sense_click()).clicked() {
                clicked = picks.iter().position(|p| *p == i);
            }
            if on {
                painter.rect_filled(area, Rounding::same(8.0), t.selection);
            }
            let block = label.size().y + value.as_ref().map(|v| v.size().y + 2.0).unwrap_or(0.0);
            let start = area.center().y - block / 2.0;
            // Channel and group names often carry emoji ("🏀 NBA League Pass"), drawn in colour.
            let room = WIDTH - TEXT_X - 32.0;
            let ctx = ui.ctx();
            let name = emoji::layout(ctx, &row.label, FontId::proportional(LABEL_FONT), if on { t.selection_text } else { Color32::WHITE }, room);
            emoji::paint(&painter, Pos2::new(x, start), &name);
            if let Some(text) = row.value.as_ref().filter(|_| value.is_some()) {
                let why = emoji::layout(ctx, text, FontId::proportional(VALUE_FONT), if on { t.selection_text } else { theme::TEXT_DIM }, room);
                emoji::paint(&painter, Pos2::new(x, start + label.size().y + 2.0), &why);
            }
        }

        // The header band: the league's logo where a page's title would be, and when the game is.
        let top = ui.painter().clone();
        let band = Rect::from_min_size(panel.min, Vec2::new(WIDTH, HEADER));
        top.rect_filled(band, 0.0, t.bg_light);
        let logo_box = Rect::from_min_size(band.left_center() + Vec2::new(TEXT_X, -34.0), Vec2::splat(68.0));
        match self.sports_logo(&game.logos.league_dark, &game.logos.league, false) {
            Some(logo) => draw_picture(&top, &logo, logo_box),
            None => {
                top.text(band.left_center() + Vec2::new(TEXT_X, 0.0), Align2::LEFT_CENTER, truncate(&game.league, 16), theme::bold(27.0), Color32::WHITE);
            }
        }
        let when = match game.state {
            GameState::Upcoming => day_clock_text(game.start),
            _ => game.status.clone(),
        };
        let color = if game.state == GameState::Live { theme::LIVE_RED } else { Color32::WHITE };
        top.text(band.right_center() - Vec2::new(TEXT_X, 0.0), Align2::RIGHT_CENTER, truncate(&when, 24), FontId::proportional(LABEL_FONT), color);

        if let Some(pick) = clicked {
            self.sports_focus = 1;
            self.sports_cursor = pick;
            self.sports_activate(pick);
        }
    }
}
