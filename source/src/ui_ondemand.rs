//! VOD (On-Demand until 2026-11-23): movies and TV shows in one place, from the provider's library and the
//! Stremio add-ons together. When both have a title, the provider's copy is the first source (see
//! `vodmatch`). Laid out after Nuvio, an open-source Stremio player for TVs:
//! - the home: a large backdrop for the chosen title with its name, details and description, over rows of
//!   posters, one row per catalog or group. The chosen row sits just under the backdrop, its chosen poster first;
//! - a title's page: the backdrop across the whole screen, Play and My list, the description and details,
//!   then for a show its seasons and a row of episode cards;
//! - the sources page: the title on the left, and on the right chips to show every add-on's sources or just
//!   one add-on's, over the list of sources.
//! Only the layout follows Nuvio; nothing of its code or artwork is used.

use crate::app::*;
use crate::model::*;
use crate::stremio::{self, Stream, StreamKind};
use crate::theme::{self, Theme};
use crate::tv;
use crate::ui_guide::{fit_rect, placeholder_tile, truncate};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Shape, Stroke, Vec2};
use std::collections::HashMap;
use std::sync::Arc;

/// The sources page's chip, and the add-on name, for the provider's own copies.
pub const PROVIDER_CHIP: &str = "Provider";

const PAD: f32 = 31.0;
const POSTER: Vec2 = Vec2::new(114.0, 171.0);
const POSTER_PITCH: f32 = 126.0;
const ROW_TOP: f32 = 374.0;
const ROW_PITCH: f32 = 228.7;
const EPISODE: Vec2 = Vec2::new(300.0, 169.0);
const EPISODE_PITCH: f32 = 316.0;

/// Where a row's titles come from.
#[derive(Clone)]
pub enum OdSource {
    Continue,
    MyList,
    /// Shared, since a provider's group can hold thousands of titles and rows are read every frame.
    Provider(Arc<Vec<VodItem>>),
    /// Titles scrob recommends (Settings > Watch sync).
    Scrob(Arc<Vec<VodItem>>),
    Addon { key: String, base: String, kind: String, id: String, name: String },
}

#[derive(Clone)]
pub struct OdRow {
    pub title: String,
    pub source: OdSource,
}

#[derive(Clone, Default)]
pub struct OdRowData {
    pub items: Arc<Vec<VodItem>>,
    pub loading: bool,
    pub error: String,
}

/// What the page of a title offers, in the order the remote meets them.
#[derive(Clone)]
pub(crate) enum Episode {
    Addon(stremio::Video),
    Provider(crate::playlist::ProviderEpisode),
}

impl Episode {
    pub(crate) fn id(&self) -> String {
        match self {
            Episode::Addon(v) => v.id.clone(),
            Episode::Provider(e) => format!("prov:{}:{}", e.season, e.number),
        }
    }
    pub(crate) fn number(&self) -> u32 {
        match self {
            Episode::Addon(v) => v.episode_no(),
            Episode::Provider(e) => e.number,
        }
    }
    pub(crate) fn title(&self) -> String {
        match self {
            Episode::Addon(v) => v.label(),
            Episode::Provider(e) => e.title.clone(),
        }
    }
}

fn kind_word(kind: VodKind) -> &'static str {
    match kind {
        VodKind::Movie => "Movie",
        VodKind::Show => "Series",
    }
}

/// A shade across, from one color on the left to another on the right.
/// The theme's background, see-through by `alpha`, for darkening a picture into the page.
fn shade(t: &Theme, alpha: u8) -> Color32 {
    let [r, g, b, _] = t.bg_dark.to_array();
    Color32::from_rgba_unmultiplied(r, g, b, alpha)
}

fn hfade(painter: &egui::Painter, rect: Rect, left: Color32, right: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), left);
    mesh.colored_vertex(rect.right_top(), right);
    mesh.colored_vertex(rect.left_bottom(), left);
    mesh.colored_vertex(rect.right_bottom(), right);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
}

/// A shade down, from one color at the top to another at the bottom.
pub fn vfade(painter: &egui::Painter, rect: Rect, top: Color32, bottom: Color32) {
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(rect.left_top(), top);
    mesh.colored_vertex(rect.right_top(), top);
    mesh.colored_vertex(rect.left_bottom(), bottom);
    mesh.colored_vertex(rect.right_bottom(), bottom);
    mesh.add_triangle(0, 1, 2);
    mesh.add_triangle(1, 3, 2);
    painter.add(Shape::mesh(mesh));
}

/// The part of a picture that covers a box without stretching it.
fn cover_uv(size: [usize; 2], area: Rect) -> Rect {
    let (w, h) = (size[0].max(1) as f32, size[1].max(1) as f32);
    let (box_ratio, ratio) = (area.width() / area.height().max(1.0), w / h);
    if ratio > box_ratio {
        let keep = box_ratio / ratio;
        Rect::from_min_max(Pos2::new((1.0 - keep) / 2.0, 0.0), Pos2::new((1.0 + keep) / 2.0, 1.0))
    } else {
        let keep = ratio / box_ratio;
        Rect::from_min_max(Pos2::new(0.0, (1.0 - keep) / 2.0), Pos2::new(1.0, (1.0 + keep) / 2.0))
    }
}

/// A picture with rounded corners, covering its box.
pub fn rounded_picture(painter: &egui::Painter, texture: &egui::TextureHandle, area: Rect, rounding: f32) {
    let mut shape = egui::epaint::RectShape::filled(area, Rounding::same(rounding), Color32::WHITE);
    shape.fill_texture_id = texture.id();
    shape.uv = cover_uv(texture.size(), area);
    painter.add(shape);
}

/// Turns a mostly dark logo (pixels as red, green, blue, alpha) light, keeping its shape.
fn lighten_if_dark(pixels: &mut [u8]) {
    let (mut sum, mut count) = (0u64, 0u64);
    for p in pixels.chunks(4).filter(|p| p.len() == 4 && p[3] > 128) {
        sum += (p[0] as u64 * 3 + p[1] as u64 * 6 + p[2] as u64) / 10;
        count += 1;
    }
    if count > 0 && sum / count < 70 {
        for p in pixels.chunks_mut(4).filter(|p| p.len() == 4) {
            p[0] = 235;
            p[1] = 235;
            p[2] = 235;
        }
    }
}

/// Source details often hold emoji with invisible joiners and style marks that the app's font draws as boxes.
fn plain(text: &str) -> String {
    text.chars().filter(|c| !matches!(*c, '\u{FE0F}' | '\u{FE0E}' | '\u{200D}' | '\u{20E3}')).collect()
}

/// A title's logo, sitting at the bottom left of its box.
fn logo_in(painter: &egui::Painter, texture: &egui::TextureHandle, area: Rect) {
    let fitted = fit_rect(texture.size(), area);
    let placed = Rect::from_min_size(Pos2::new(area.left(), area.bottom() - fitted.height()), fitted.size());
    painter.image(texture.id(), placed, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
}

pub(crate) fn play_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    painter.add(Shape::convex_polygon(vec![c + Vec2::new(-6.0, -9.0), c + Vec2::new(-6.0, 9.0), c + Vec2::new(9.0, 0.0)], color, Stroke::NONE));
}

impl App {
    // --- Provider and add-ons together ---

    /// The provider's titles indexed for matching. A new index is built in the background when the libraries
    /// change; until it's ready the old one answers.
    pub(crate) fn vod_index(&mut self) -> Arc<crate::vodmatch::Index> {
        let libraries: Vec<Arc<Vec<VodItem>>> = self.store.playlists.iter().filter(|p| p.enabled_vod && !p.vod.is_empty()).map(|p| p.vod.clone()).collect();
        let key: String = libraries.iter().map(|l| format!("{:p}:{};", Arc::as_ptr(l), l.len())).collect();
        if key != self.vod_index_key {
            self.vod_index_key = key.clone();
            self.spawn(move || JobResult::VodIndex { key, index: Arc::new(crate::vodmatch::Index::build(libraries)) });
        }
        self.vod_index.clone()
    }

    /// True when an add-on can be asked for streams of movies or shows by IMDb id.
    fn stream_addons_on(&self, kind: VodKind) -> bool {
        let kind = stremio_kind(kind);
        self.store.addons.iter().filter(|a| a.enabled).filter_map(|a| a.manifest.as_ref()).any(|m| m.supports("stream", kind, "tt0000001"))
    }

    /// For an add-on title: finds the provider's copies, once its TMDB id or name and year are known.
    pub(crate) fn od_find_provider_copies(&mut self) {
        let Some(d) = self.detail.as_ref() else { return };
        if d.item.addon_base.is_empty() || !d.provider.is_empty() {
            return;
        }
        let (kind, tmdb) = (d.item.kind, d.item.tmdb_id);
        let (title, year) = match &d.meta {
            Some(m) => (m.name.clone(), crate::vodmatch::year_of(&stremio::value_text(&m.release_info))),
            None => (d.item.title.clone(), crate::vodmatch::year_of(&d.item.year)),
        };
        let found = self.vod_index().find(kind, tmdb, &title, year);
        if found.is_empty() {
            return;
        }
        if let Some(d) = self.detail.as_mut() {
            d.provider = found;
        }
        self.od_fetch_provider_episodes();
        self.od_refresh_provider_streams();
    }

    /// For an add-on show the provider also has: its episodes, for the sources of each.
    pub(crate) fn od_fetch_provider_episodes(&mut self) {
        let Some(d) = self.detail.as_ref() else { return };
        if d.item.kind != VodKind::Show || !d.provider_episodes.is_empty() {
            return;
        }
        let Some(first) = d.provider.iter().find(|p| self.store.playlist(&p.playlist_id).is_some()).cloned() else { return };
        let token = d.token;
        self.spawn_provider_episodes(&first, token);
    }

    /// For a provider title: looks for the same title among the add-ons, so their streams can be offered too.
    pub(crate) fn od_find_addon_twin(&mut self) {
        let Some(d) = self.detail.as_ref() else { return };
        let item = d.item.clone();
        let token = d.token;
        if !item.addon_base.is_empty() || !self.stream_addons_on(item.kind) {
            return;
        }
        let key = crate::vodmatch::link_key(&item);
        match self.store.vod_links.get(&key) {
            Some(link) if !link.imdb.is_empty() => {
                let imdb = link.imdb.clone();
                self.od_link_to_addons(imdb);
            }
            Some(link) if util::now_ts() - link.checked < crate::vodmatch::RETRY_SECONDS => {}
            _ if self.offline => {}
            _ => self.spawn(move || JobResult::VodLink { token, key, result: crate::vodmatch::find_imdb(&item) }),
        }
    }

    /// Turns the open provider title into its add-on twin: the add-ons' details, episodes and streams, with
    /// the provider's copies kept as the first sources.
    pub(crate) fn od_link_to_addons(&mut self, imdb: String) {
        let Some(d) = self.detail.as_ref() else { return };
        let original = d.item.clone();
        let mut copies = self.vod_index().find(original.kind, original.tmdb_id, &original.title, crate::vodmatch::year_of(&original.year));
        if !copies.iter().any(|c| c.id == original.id) {
            copies.insert(0, original.clone());
        }
        let (title, _) = crate::vodmatch::clean_title(&original.title);
        let twin = VodItem {
            id: imdb.clone(),
            title: if title.is_empty() { original.title.clone() } else { title },
            group: original.group.clone(),
            kind: original.kind,
            poster: original.poster.clone(),
            description: original.description.clone(),
            year: original.year.clone(),
            rating: original.rating.clone(),
            addon_base: crate::vodmatch::CINEMETA.to_string(),
            background: original.background.clone(),
            genres: original.genres.clone(),
            tmdb_id: original.tmdb_id,
            ..Default::default()
        };
        if let Some(d) = self.detail.as_mut() {
            d.item = twin;
            d.provider = copies;
            d.error.clear();
        }
        self.load_meta();
        if original.kind == VodKind::Movie {
            self.load_streams(imdb);
        } else {
            self.od_fetch_provider_episodes();
        }
    }

    /// The provider's copies of what's chosen on the sources page: the movie, or the chosen episode.
    fn provider_streams(&self) -> Vec<Stream> {
        let Some(d) = self.detail.as_ref() else { return Vec::new() };
        let quality = |title: &str, group: &str| {
            let text = format!("{title} {group}").to_uppercase();
            if text.contains("8K") {
                "8K"
            } else if text.contains("4K") || text.contains("UHD") || text.contains("2160") || text.contains('⁴') {
                "4K"
            } else if text.contains("FHD") || text.contains("1080") {
                "1080p"
            } else {
                ""
            }
        };
        let name_of = |item: &VodItem| self.store.playlist(&item.playlist_id).map(|p| p.name.clone()).unwrap_or_else(|| PROVIDER_CHIP.to_string());
        let make = |item: &VodItem, url: &str, title: &str| {
            let q = quality(&item.title, &item.group);
            Stream {
                name: if q.is_empty() { name_of(item) } else { format!("{}\n{q}", name_of(item)) },
                title: title.to_string(),
                url: url.to_string(),
                addon: PROVIDER_CHIP.to_string(),
                provider: true,
                ..Default::default()
            }
        };
        if d.item.kind == VodKind::Movie {
            return d.provider.iter().filter(|p| !p.url.is_empty()).map(|p| make(p, &p.url, &p.title)).collect();
        }
        // An episode's id ends in ":season:episode".
        let parts: Vec<&str> = d.selected_video.rsplit(':').take(2).collect();
        let (Some(Ok(episode)), Some(Ok(season))) = (parts.first().map(|p| p.parse::<u32>()), parts.get(1).map(|p| p.parse::<u32>())) else {
            return Vec::new();
        };
        let Some(show) = d.provider.first() else { return Vec::new() };
        d.provider_episodes
            .iter()
            .filter(|e| e.season == season && e.number == episode && !e.url.is_empty())
            // Providers often name an episode "Show - S01E02 - Name"; the last part is its own name.
            .map(|e| make(show, &e.url, &format!("{}  ·  S{} E{}  {}", show.title, e.season, e.number, e.title.rsplit(" - ").next().unwrap_or(&e.title).trim())))
            .collect()
    }

    /// Puts the provider's copies at the top of the open title's sources.
    pub(crate) fn od_refresh_provider_streams(&mut self) {
        let fresh = self.provider_streams();
        let Some(d) = self.detail.as_mut() else { return };
        if d.item.addon_base.is_empty() || d.selected_video.is_empty() {
            return;
        }
        d.streams.retain(|s| !s.provider);
        let had_errors = !fresh.is_empty();
        d.streams.splice(0..0, fresh);
        if had_errors {
            d.stream_errors.retain(|e| !e.starts_with("None of your add-ons"));
        }
    }

    // --- Data ---

    /// The rows the home shows: Continue watching, My list, the add-ons' catalogs, then the provider's groups.
    pub(crate) fn od_rows(&mut self) -> Vec<OdRow> {
        let size: usize = self.store.playlists.iter().map(|p| p.vod.len()).sum();
        let addons: String = self.store.addons.iter().filter(|a| a.enabled).map(|a| format!("{}{}", a.manifest_url, a.manifest.is_some())).collect();
        let watched: i64 = self.store.continue_watching.iter().map(|w| w.updated).sum();
        let suggested: String = self.scrob_rows.iter().map(|(h, items)| format!("{h}{};", items.len())).collect();
        let key = format!("{size}|{addons}|{suggested}|{}|{}|{}|{watched}", self.sample_mode, self.store.my_list.len(), self.store.continue_watching.len());
        if key == self.od_rows_key {
            return self.od_rows.clone();
        }
        self.od_rows_key = key;
        let mut rows = Vec::new();
        if !self.store.continue_watching.is_empty() {
            rows.push(OdRow { title: "Continue watching".into(), source: OdSource::Continue });
        }
        if !self.store.my_list.is_empty() {
            rows.push(OdRow { title: "My list".into(), source: OdSource::MyList });
        }
        // What scrob recommends, from what's been watched.
        for (heading, items) in &self.scrob_rows {
            rows.push(OdRow { title: heading.clone(), source: OdSource::Scrob(items.clone()) });
        }
        // The add-ons' catalogs first, as they're chosen; then the provider's groups, which can run to hundreds.
        for addon in self.store.addons.iter().filter(|a| a.enabled) {
            let Some(manifest) = &addon.manifest else { continue };
            let base = stremio::base_url(&addon.manifest_url);
            for catalog in manifest.catalogs.iter().filter(|c| (c.kind == "movie" || c.kind == "series") && !c.needs_input()) {
                let name = if catalog.name.is_empty() { catalog.id.clone() } else { catalog.name.clone() };
                let word = if catalog.kind == "series" { "Series" } else { "Movie" };
                rows.push(OdRow {
                    title: format!("{name} - {word}"),
                    source: OdSource::Addon {
                        key: format!("{base}|{}|{}", catalog.kind, catalog.id),
                        base: base.clone(),
                        kind: catalog.kind.clone(),
                        id: catalog.id.clone(),
                        name: manifest.name.clone(),
                    },
                });
            }
        }
        let library: Vec<VodItem> = if self.sample_mode {
            sample_vod()
        } else {
            self.store.playlists.iter().filter(|p| p.enabled_vod).flat_map(|p| p.vod.iter().cloned()).collect()
        };
        // One pass, since a provider's library can hold tens of thousands of titles.
        let mut groups: std::collections::BTreeMap<(bool, String), Vec<VodItem>> = std::collections::BTreeMap::new();
        for v in library {
            groups.entry((v.kind == VodKind::Show, v.group.clone())).or_default().push(v);
        }
        for ((show, group), items) in groups {
            let name = if group.is_empty() { "Other".to_string() } else { group };
            let kind = if show { VodKind::Show } else { VodKind::Movie };
            rows.push(OdRow { title: format!("{name} - {}", kind_word(kind)), source: OdSource::Provider(Arc::new(items)) });
        }
        self.od_rows = rows.clone();
        rows
    }

    /// A row's titles, asking the add-on for them the first time the row comes near.
    pub(crate) fn od_row_data(&mut self, row: &OdRow, fetch: bool) -> OdRowData {
        match &row.source {
            OdSource::Continue => OdRowData { items: Arc::new(self.store.continue_watching.iter().map(|w| w.item.clone()).collect()), ..Default::default() },
            OdSource::MyList => OdRowData { items: Arc::new(self.store.my_list.clone()), ..Default::default() },
            OdSource::Provider(items) | OdSource::Scrob(items) => OdRowData { items: items.clone(), ..Default::default() },
            OdSource::Addon { key, base, kind, id, name } => {
                if let Some(data) = self.od_row_cache.get(key) {
                    return data.clone();
                }
                if fetch && !self.offline {
                    self.od_row_cache.insert(key.clone(), OdRowData { loading: true, ..Default::default() });
                    let (key, base, kind, id, name) = (key.clone(), base.clone(), kind.clone(), id.clone(), name.clone());
                    self.spawn(move || {
                        let result = stremio::fetch_catalog(&base, &kind, &id, &[]).map(|metas| metas.into_iter().map(|m| meta_to_item(m, &kind, &base, &name)).collect());
                        JobResult::OdRow { key, result }
                    });
                }
                OdRowData { loading: !self.offline, ..Default::default() }
            }
        }
    }

    pub fn od_row_arrived(&mut self, key: String, result: Result<Vec<VodItem>, String>) {
        let data = match result {
            Ok(items) => OdRowData { items: Arc::new(items), ..Default::default() },
            Err(e) => OdRowData { error: capitalize(&e), ..Default::default() },
        };
        self.od_row_cache.insert(key, data);
    }

    /// A large picture behind a title. Only a few are kept, since each is the size of the screen, and none is
    /// fetched until the remote has rested on a title for a moment.
    fn od_backdrop(&mut self, url: &str, now: f64) -> Option<egui::TextureHandle> {
        if url.is_empty() || self.offline || !util::is_web_url(url) {
            return None;
        }
        if let Some((_, handle)) = self.od_backdrops.iter().find(|(u, _)| u == url) {
            return handle.clone();
        }
        if now - self.od_focus_since > 0.3 && self.od_backdrop_pending.len() < 2 && !self.od_backdrop_pending.contains(url) {
            self.od_backdrop_pending.insert(url.to_string());
            let url = url.to_string();
            self.spawn(move || {
                let image = util::get_bytes(&url, &[], 5 * util::MB).ok().and_then(|bytes| {
                    let decoded = image::load_from_memory(&bytes).ok()?.thumbnail(1280, 720).to_rgba8();
                    let size = [decoded.width() as usize, decoded.height() as usize];
                    Some(egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw()))
                });
                JobResult::Backdrop { url, image }
            });
        }
        None
    }

    pub fn od_backdrop_arrived(&mut self, ctx: &egui::Context, url: String, image: Option<egui::ColorImage>) {
        self.od_backdrop_pending.remove(&url);
        let handle = image.map(|i| ctx.load_texture(&url, i, egui::TextureOptions::LINEAR));
        self.od_backdrops.retain(|(u, _)| *u != url);
        self.od_backdrops.insert(0, (url, handle));
        self.od_backdrops.truncate(6);
    }

    /// A title's logo. Some add-ons give black logos, made for light backgrounds; those are shown light here.
    fn od_logo(&mut self, url: &str) -> Option<egui::TextureHandle> {
        if url.is_empty() || self.offline || !util::is_web_url(url) {
            return None;
        }
        let key = format!("logo:{url}");
        if let Some(handle) = self.images.get(&key) {
            return handle.clone();
        }
        if self.images_pending.len() < 6 && !self.images_pending.contains(&key) {
            self.images_pending.insert(key.clone());
            let url = url.to_string();
            self.spawn(move || {
                let image = util::get_bytes(&url, &[], 5 * util::MB).ok().and_then(|bytes| {
                    let mut decoded = image::load_from_memory(&bytes).ok()?.thumbnail(500, 200).to_rgba8();
                    lighten_if_dark(&mut decoded);
                    let size = [decoded.width() as usize, decoded.height() as usize];
                    Some(egui::ColorImage::from_rgba_unmultiplied(size, decoded.as_raw()))
                });
                JobResult::Image { url: key, image }
            });
        }
        None
    }

    fn od_wide_picture(item: &VodItem, meta: Option<&stremio::Meta>) -> String {
        let from_meta = meta.map(|m| m.background.clone()).unwrap_or_default();
        [from_meta, item.background.clone(), item.poster.clone()].into_iter().find(|u| !u.is_empty()).unwrap_or_default()
    }

    /// Opens a title's page.
    pub fn od_open(&mut self, item: VodItem) {
        self.screen = Screen::OnDemand;
        self.open_detail(item);
        self.od_view = 1;
        self.od_zone = 0;
        self.od_cursor = 0;
        self.od_episode = 0;
    }

    pub(crate) fn od_seasons(&self) -> Vec<u32> {
        let Some(detail) = &self.detail else { return Vec::new() };
        let mut seasons: Vec<u32> = if detail.meta.as_ref().map_or(true, |m| m.videos.is_empty()) {
            detail.provider_episodes.iter().map(|e| e.season).collect()
        } else {
            detail.meta.as_ref().map(|m| m.videos.iter().map(|v| v.season).collect()).unwrap_or_default()
        };
        seasons.sort();
        seasons.dedup();
        // Specials go last, as most players show them.
        if seasons.first() == Some(&0) && seasons.len() > 1 {
            seasons.remove(0);
            seasons.push(0);
        }
        seasons
    }

    pub(crate) fn od_episodes(&self) -> Vec<Episode> {
        let Some(detail) = &self.detail else { return Vec::new() };
        if detail.meta.as_ref().map_or(true, |m| m.videos.is_empty()) {
            return detail.provider_episodes.iter().filter(|e| e.season == detail.season).cloned().map(Episode::Provider).collect();
        }
        let mut videos: Vec<stremio::Video> = detail.meta.as_ref().map(|m| m.videos.iter().filter(|v| v.season == detail.season).cloned().collect()).unwrap_or_default();
        videos.sort_by_key(|v| v.episode_no());
        videos.into_iter().map(Episode::Addon).collect()
    }

    /// Keeps the chosen season one that the show has.
    fn od_settle_season(&mut self) {
        let seasons = self.od_seasons();
        if let (Some(first), Some(detail)) = (seasons.first().copied(), self.detail.as_mut()) {
            if !seasons.contains(&detail.season) {
                detail.season = first;
            }
        }
    }

    fn od_play_episode(&mut self, episode: Episode) {
        let Some(detail) = self.detail.clone() else { return };
        match episode {
            Episode::Provider(e) => {
                self.od_mark_playing(format!("prov:{}:{}", e.season, e.number), String::new(), String::new(), format!("S{} E{}  •  {}", e.season, e.number, e.title));
                if let Some(p) = self.od_playing.as_mut() {
                    p.url = e.url.clone();
                }
                self.actions.push(Action::PlayUrl { url: e.url.clone(), title: format!("{} - {}", detail.item.title, e.title) });
            }
            Episode::Addon(v) => {
                self.od_subtitle = format!("S{} E{}  ·  {}", v.season, v.episode_no(), v.label());
                self.load_streams(v.id.clone());
                self.od_show_sources();
            }
        }
    }

    pub fn od_show_sources(&mut self) {
        self.od_view = 2;
        self.od_src_zone = 1;
        self.od_src_cursor = 0;
        self.od_src_filter = 1;
        self.od_src_scroll = 0.0;
    }

    pub(crate) fn od_play(&mut self) {
        let Some(detail) = self.detail.clone() else { return };
        if detail.item.kind == VodKind::Show {
            if let Some(first) = self.od_episodes().into_iter().next() {
                self.od_play_episode(first);
            } else {
                self.toast("No episodes are listed for this show yet");
            }
        } else if detail.item.addon_base.is_empty() {
            self.od_mark_playing(detail.item.id.clone(), String::new(), String::new(), String::new());
            if let Some(p) = self.od_playing.as_mut() {
                p.url = detail.item.url.clone();
            }
            self.actions.push(Action::PlayVod(detail.item.clone()));
        } else {
            self.od_subtitle.clear();
            if detail.selected_video != detail.item.id {
                self.load_streams(detail.item.id.clone());
            }
            self.od_show_sources();
        }
    }

    pub(crate) fn od_toggle_list(&mut self) {
        let Some(item) = self.detail.as_ref().map(|d| d.item.clone()) else { return };
        if self.store.my_list.iter().any(|v| v.id == item.id) {
            self.store.my_list.retain(|v| v.id != item.id);
            self.toast("Removed from My list");
        } else {
            self.store.my_list.push(item);
            self.toast("Added to My list");
        }
        self.mark_dirty();
    }

    /// The sources shown with the chosen chip: 0 is reload, 1 is all of them, then one add-on each.
    fn od_source_chips(&self) -> Vec<String> {
        let mut chips = vec!["".to_string(), "All".to_string()];
        if let Some(detail) = &self.detail {
            for stream in &detail.streams {
                if stream.kind() != StreamKind::Unsupported && !chips.contains(&stream.addon) {
                    chips.push(stream.addon.clone());
                }
            }
        }
        chips
    }

    fn od_sources(&self) -> Vec<Stream> {
        let chips = self.od_source_chips();
        let only = chips.get(self.od_src_filter).filter(|_| self.od_src_filter >= 2).cloned();
        self.detail
            .as_ref()
            .map(|d| d.streams.iter().filter(|s| s.kind() != StreamKind::Unsupported && only.as_ref().map_or(true, |a| s.addon == *a)).cloned().collect())
            .unwrap_or_default()
    }

    // --- Keys ---

    fn od_keys(&mut self, ctx: &egui::Context, now: f64) {
        if self.pin_prompt.is_some() || self.popup.is_some() || self.description.is_some() || self.menu_text.is_some() {
            return;
        }
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        let (up, down, left, right, enter) = (
            pressed(egui::Key::ArrowUp),
            pressed(egui::Key::ArrowDown),
            pressed(egui::Key::ArrowLeft),
            pressed(egui::Key::ArrowRight),
            pressed(egui::Key::Enter),
        );
        let back = pressed(egui::Key::Escape) || pressed(egui::Key::Backspace);
        if self.od_menu_keys(ctx) {
            return;
        }
        if pressed(egui::Key::M) {
            self.od_open_menu();
            return;
        }
        if !(up || down || left || right || enter || back) {
            return;
        }
        match self.od_view {
            0 => {
                let rows = self.od_rows();
                self.od_cols.resize(rows.len(), 0);
                let length = rows.get(self.od_row).cloned().map(|r| self.od_row_data(&r, false).items.len()).unwrap_or(0);
                let col = self.od_cols.get(self.od_row).copied().unwrap_or(0);
                if back || (left && col == 0) {
                    self.back_to_rail();
                } else if left {
                    self.od_cols[self.od_row] = col - 1;
                } else if right && col + 1 < length {
                    self.od_cols[self.od_row] = col + 1;
                } else if up {
                    self.od_row = self.od_row.saturating_sub(1);
                } else if down {
                    self.od_row = (self.od_row + 1).min(rows.len().saturating_sub(1));
                } else if enter {
                    let row = rows.get(self.od_row).cloned();
                    if row.as_ref().is_some_and(|r| matches!(r.source, OdSource::Continue)) {
                        self.od_continue(col);
                    } else if let Some(item) = row.and_then(|r| self.od_row_data(&r, false).items.get(col).cloned()) {
                        self.od_open(item);
                    }
                }
            }
            1 => {
                let is_show = self.detail.as_ref().is_some_and(|d| d.item.kind == VodKind::Show);
                let seasons = self.od_seasons();
                let episodes = self.od_episodes();
                let leave = |app: &mut App| {
                    app.od_view = 0;
                    app.detail = None;
                    // A title opened from My list or Search goes back there.
                    if let Some(back) = app.od_return_to.take() {
                        app.screen = back;
                    }
                };
                if back {
                    leave(self);
                    return;
                }
                match self.od_zone {
                    0 => {
                        let count = self.od_buttons().len().max(1);
                        self.od_cursor = self.od_cursor.min(count - 1);
                        if left && self.od_cursor == 0 {
                            leave(self);
                        } else if left {
                            self.od_cursor -= 1;
                        } else if right {
                            self.od_cursor = (self.od_cursor + 1).min(count - 1);
                        } else if down && is_show && !seasons.is_empty() {
                            self.od_zone = 1;
                            self.od_cursor = seasons.iter().position(|s| Some(*s) == self.detail.as_ref().map(|d| d.season)).unwrap_or(0);
                        } else if enter {
                            self.od_press(self.od_cursor);
                        }
                    }
                    1 => {
                        if left && self.od_cursor == 0 {
                            leave(self);
                        } else if left || right {
                            self.od_cursor = if left { self.od_cursor - 1 } else { (self.od_cursor + 1).min(seasons.len().saturating_sub(1)) };
                            // Moving along the seasons shows each one's episodes.
                            if let (Some(season), Some(detail)) = (seasons.get(self.od_cursor).copied(), self.detail.as_mut()) {
                                detail.season = season;
                            }
                            self.od_episode = 0;
                        } else if up {
                            self.od_zone = 0;
                            self.od_cursor = 0;
                        } else if down && !episodes.is_empty() {
                            self.od_zone = 2;
                            self.od_episode = 0;
                        }
                    }
                    _ => {
                        if left && self.od_episode == 0 {
                            leave(self);
                        } else if left {
                            self.od_episode -= 1;
                        } else if right {
                            self.od_episode = (self.od_episode + 1).min(episodes.len().saturating_sub(1));
                        } else if up {
                            self.od_zone = 1;
                            self.od_cursor = seasons.iter().position(|s| Some(*s) == self.detail.as_ref().map(|d| d.season)).unwrap_or(0);
                        } else if enter {
                            if let Some(episode) = episodes.get(self.od_episode).cloned() {
                                self.od_play_episode(episode);
                            }
                        }
                    }
                }
            }
            _ => {
                let chips = self.od_source_chips();
                let sources = self.od_sources();
                if back {
                    self.od_view = 1;
                    return;
                }
                if self.od_src_zone == 0 {
                    if left && self.od_src_cursor == 0 {
                        self.od_view = 1;
                    } else if left || right {
                        self.od_src_cursor = if left { self.od_src_cursor - 1 } else { (self.od_src_cursor + 1).min(chips.len() - 1) };
                        if self.od_src_cursor >= 1 {
                            self.od_src_filter = self.od_src_cursor;
                        }
                    } else if down && !sources.is_empty() {
                        self.od_src_zone = 1;
                        self.od_src_cursor = 0;
                    } else if enter && self.od_src_cursor == 0 {
                        if let Some(video) = self.detail.as_ref().map(|d| d.selected_video.clone()).filter(|v| !v.is_empty()) {
                            self.load_streams(video);
                        }
                    }
                } else if left {
                    self.od_view = 1;
                } else if up && self.od_src_cursor == 0 {
                    self.od_src_zone = 0;
                    self.od_src_cursor = self.od_src_filter;
                } else if up {
                    self.od_src_cursor -= 1;
                } else if down {
                    self.od_src_cursor = (self.od_src_cursor + 1).min(sources.len().saturating_sub(1));
                } else if enter {
                    if let Some(stream) = sources.get(self.od_src_cursor).cloned() {
                        let blocked = stream.kind() == StreamKind::NeedsDebrid && self.store.settings.debrid_service == DebridService::None;
                        if blocked {
                            self.toast("This source needs a debrid service, under Settings > Movies and shows");
                        } else {
                            let title = self.detail.as_ref().map(|d| d.item.title.clone()).unwrap_or_default();
                            self.od_mark_stream(&stream);
                            self.actions.push(Action::PlayStream { stream, title });
                        }
                    }
                }
            }
        }
        let _ = now;
    }

    // --- Drawing ---

    pub fn ondemand_screen(&mut self, ctx: &egui::Context, t: &Theme) {
        let now = ctx.input(|i| i.time);
        // So matching is ready by the time a title is opened.
        let _ = self.vod_index();
        self.od_keys(ctx, now);
        if self.screen != Screen::OnDemand {
            return;
        }
        if self.od_view > 0 && self.detail.is_none() {
            self.od_view = 0;
        }
        egui::CentralPanel::default().frame(egui::Frame::none().fill(t.bg_dark)).show(ctx, |ui| {
            let rect = ui.max_rect();
            match self.od_view {
                0 => self.od_home(ui, t, rect, now),
                1 => self.od_detail(ui, t, rect, now),
                _ => self.od_sources_page(ui, t, rect, now),
            }
        });
        self.od_menu_draw(ctx, t);
        if now - self.od_focus_since < 0.4 {
            ctx.request_repaint_after(std::time::Duration::from_millis(350));
        }
    }

    fn od_home(&mut self, ui: &mut egui::Ui, t: &Theme, rect: Rect, now: f64) {
        let painter = ui.painter_at(rect);
        let rows = self.od_rows();
        self.od_cols.resize(rows.len(), 0);
        self.od_row = self.od_row.min(rows.len().saturating_sub(1));
        let x = rect.left() + PAD;
        if rows.is_empty() {
            let text = "No movies or shows yet. Add a playlist that includes them, or a Stremio add-on in Settings > Movies and shows.";
            painter.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(19.0), theme::TEXT_DIM);
            return;
        }

        // The chosen title fills the top.
        let row = rows[self.od_row].clone();
        let data = self.od_row_data(&row, true);
        let col = self.od_cols[self.od_row].min(data.items.len().saturating_sub(1));
        self.od_cols[self.od_row] = col;
        let hero = data.items.get(col).cloned();
        let hero_id = hero.as_ref().map(|h| h.id.clone()).unwrap_or_default();
        if hero_id != self.od_hero_id {
            self.od_hero_id = hero_id;
            self.od_focus_since = now;
        }
        let backdrop = Rect::from_min_max(Pos2::new(rect.left() + rect.width() * 0.36, rect.top()), Pos2::new(rect.right(), rect.top() + 390.0));
        let dark = t.bg_dark;
        if let Some(item) = &hero {
            let wide = Self::od_wide_picture(item, None);
            if let Some(texture) = self.od_backdrop(&wide, now) {
                painter.image(texture.id(), backdrop, cover_uv(texture.size(), backdrop), Color32::WHITE);
                hfade(&painter, Rect::from_min_size(backdrop.min, Vec2::new(300.0, backdrop.height())), dark, Color32::TRANSPARENT);
                vfade(&painter, Rect::from_min_max(Pos2::new(backdrop.left(), backdrop.bottom() - 130.0), backdrop.max), Color32::TRANSPARENT, dark);
            }
            self.od_title_block(&painter, item, None, Rect::from_min_size(Pos2::new(x, rect.top() + 120.0), Vec2::new(340.0, 80.0)), 36.0);
            let mut y = rect.top() + 239.0;
            let mut parts = vec![kind_word(item.kind).to_string()];
            parts.extend(item.genres.iter().take(2).cloned());
            if !item.year.is_empty() {
                parts.push(item.year.clone());
            }
            painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, parts.join("  •  "), FontId::proportional(15.3), Color32::from_gray(185));
            if !item.rating.is_empty() {
                y += 29.0;
                painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, format!("★ {}", item.rating), FontId::proportional(15.3), Color32::from_gray(225));
            }
            if !item.description.is_empty() {
                let mut job = egui::text::LayoutJob::simple(item.description.replace('\n', " "), FontId::proportional(17.0), Color32::from_gray(225), 470.0);
                job.wrap.max_rows = 3;
                job.wrap.overflow_character = Some('…');
                let galley = painter.layout_job(job);
                painter.galley(Pos2::new(x, y + 18.0), galley, Color32::from_gray(225));
            }
        }

        // The rows: the chosen one just under the title, the others below it.
        let mut clicked = None;
        for (k, row_index) in (self.od_row..rows.len()).enumerate() {
            let title_y = rect.top() + ROW_TOP + k as f32 * ROW_PITCH;
            if title_y > rect.bottom() {
                break;
            }
            let row = rows[row_index].clone();
            let data = self.od_row_data(&row, k < 3);
            painter.text(Pos2::new(x, title_y), Align2::LEFT_CENTER, &row.title, FontId::proportional(21.0), Color32::WHITE);
            let top = title_y + 24.0;
            if data.items.is_empty() {
                let text = if data.loading { "Loading…".to_string() } else if !data.error.is_empty() { data.error.clone() } else { "Nothing here yet".to_string() };
                painter.text(Pos2::new(x, top + 60.0), Align2::LEFT_CENTER, text, FontId::proportional(16.0), theme::TEXT_DIM);
                continue;
            }
            let chosen_col = self.od_cols.get(row_index).copied().unwrap_or(0);
            // The chosen poster stays first; the one before it peeks in at the edge.
            let first = chosen_col.saturating_sub(1);
            // Continue watching has wide cards, the other rows posters.
            let wide = matches!(row.source, OdSource::Continue);
            let (pitch, size) = if wide { (240.0, Vec2::new(228.0, 128.0)) } else { (POSTER_PITCH, POSTER) };
            for (j, item) in data.items.iter().enumerate().skip(first) {
                let left = x + (j as f32 - chosen_col as f32) * pitch;
                if left > rect.right() {
                    break;
                }
                let area = Rect::from_min_size(Pos2::new(left, top), size);
                if wide {
                    self.od_continue_card(&painter, t, j, area);
                } else {
                    match self.image_sized(&item.poster, 200, 300) {
                        Some(texture) => rounded_picture(&painter, &texture, area, 8.0),
                        None => placeholder_tile(&painter, area, &item.title, t),
                    }
                    if item.kind == VodKind::Movie && self.is_watched(&item.id, &item.id) {
                        crate::ui_watched::watched_badge(&painter, area);
                    }
                }
                let focused = k == 0 && j == chosen_col;
                if focused {
                    painter.rect_stroke(area.expand(2.5), Rounding::same(10.0), Stroke::new(2.7_f32, Color32::WHITE));
                }
                let response = ui.interact(area.intersect(rect), ui.id().with(("od_poster", row_index, j)), tv::sense_click());
                // A right click is the computer's hold of OK.
                if response.secondary_clicked() {
                    self.od_row = row_index;
                    self.od_cols[row_index] = j;
                    self.od_open_menu();
                }
                if response.clicked() {
                    clicked = Some((row_index, j, item.clone(), focused));
                }
            }
        }
        if let Some((row_index, j, item, focused)) = clicked {
            if focused && matches!(rows[row_index].source, OdSource::Continue) {
                self.od_continue(j);
            } else if focused {
                self.od_open(item);
            } else {
                self.od_row = row_index;
                self.od_cols[row_index] = j;
            }
        }
    }

    /// The title's logo when the add-on has one, or its name.
    fn od_title_block(&mut self, painter: &egui::Painter, item: &VodItem, meta: Option<&stremio::Meta>, area: Rect, size: f32) {
        let logo = meta.map(|m| m.logo.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| item.logo.clone());
        if let Some(texture) = self.od_logo(&logo) {
            logo_in(painter, &texture, area);
            return;
        }
        let galley = painter.layout(item.title.clone(), theme::bold(size), Color32::WHITE, area.width() + 160.0);
        let at = Pos2::new(area.left(), area.bottom() - galley.size().y);
        painter.galley(at, galley, Color32::WHITE);
    }

    fn od_detail(&mut self, ui: &mut egui::Ui, t: &Theme, rect: Rect, now: f64) {
        self.od_settle_season();
        let Some(detail) = self.detail.clone() else { return };
        let painter = ui.painter_at(rect);
        let wide = Self::od_wide_picture(&detail.item, detail.meta.as_ref());
        if let Some(texture) = self.od_backdrop(&wide, now) {
            painter.image(texture.id(), rect, cover_uv(texture.size(), rect), Color32::WHITE);
        }
        hfade(&painter, Rect::from_min_size(rect.min, Vec2::new(rect.width() * 0.68, rect.height())), shade(t, 235), Color32::TRANSPARENT);
        vfade(&painter, Rect::from_min_max(Pos2::new(rect.left(), rect.top() + rect.height() * 0.5), rect.max), Color32::TRANSPARENT, shade(t, 235));

        // With the episodes chosen, everything moves up to show them.
        let shift = if self.od_zone == 2 { 300.0 } else { 0.0 };
        let x = rect.left() + 48.0;
        let item = &detail.item;
        let meta = detail.meta.as_ref();
        self.od_title_block(&painter, item, meta, Rect::from_min_size(Pos2::new(x, rect.top() + 220.0 - shift), Vec2::new(340.0, 100.0)), 38.0);

        // Play (or Resume, Play from start and Mark as watched), and My list.
        let row_y = rect.top() + 371.0 - shift;
        let is_show = item.kind == VodKind::Show;
        let episodes = self.od_episodes();
        let button_hit = self.od_button_row(ui, &painter, x, row_y);

        // The description, then the details.
        let description = meta.map(|m| m.description.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| item.description.clone());
        let mut y = rect.top() + 430.0 - shift;
        if !description.is_empty() {
            let mut job = egui::text::LayoutJob::simple(description.replace('\n', " "), FontId::proportional(19.0), Color32::from_gray(232), 720.0);
            job.wrap.max_rows = 3;
            job.wrap.overflow_character = Some('…');
            let galley = painter.layout_job(job);
            let height = galley.size().y;
            painter.galley(Pos2::new(x, y), galley, Color32::from_gray(232));
            y += height + 26.0;
        }
        let genres = meta.map(|m| m.genres.clone()).filter(|g| !g.is_empty()).unwrap_or_else(|| item.genres.clone());
        let year = meta.map(|m| stremio::value_text(&m.release_info)).filter(|y| !y.is_empty()).unwrap_or_else(|| item.year.clone());
        let rating = meta.map(|m| stremio::value_text(&m.rating)).filter(|r| !r.is_empty()).unwrap_or_else(|| item.rating.clone());
        let mut parts: Vec<String> = Vec::new();
        if !genres.is_empty() {
            parts.push(genres.iter().take(3).cloned().collect::<Vec<_>>().join(" • "));
        }
        if !year.is_empty() {
            parts.push(year);
        }
        if !rating.is_empty() {
            parts.push(format!("★ {rating}"));
        }
        if !parts.is_empty() {
            painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, parts.join("   •   "), FontId::proportional(17.0), Color32::from_gray(200));
            y += 34.0;
        }
        let runtime = meta.map(|m| m.runtime.clone()).unwrap_or_default();
        if !runtime.is_empty() {
            painter.text(Pos2::new(x, y), Align2::LEFT_CENTER, runtime, FontId::proportional(16.0), Color32::from_gray(200));
        }
        if detail.loading {
            painter.text(Pos2::new(x, rect.top() + 600.0 - shift), Align2::LEFT_CENTER, "Loading details…", FontId::proportional(16.0), theme::TEXT_DIM);
        } else if !detail.error.is_empty() && meta.is_none() && detail.provider_episodes.is_empty() {
            painter.text(Pos2::new(x, rect.top() + 600.0 - shift), Align2::LEFT_CENTER, &detail.error, FontId::proportional(16.0), theme::TEXT_DIM);
        }

        // A show's seasons, then its episodes.
        let mut season_hit = None;
        let mut episode_hit = None;
        if is_show {
            let seasons = self.od_seasons();
            let chips_y = rect.top() + 607.0 - shift;
            let mut cx = x;
            for (i, season) in seasons.iter().enumerate() {
                let text = if *season == 0 { "Specials".to_string() } else { format!("Season {season}") };
                let focused = self.od_zone == 1 && self.od_cursor == i;
                let chosen = detail.season == *season;
                let color = if focused { Color32::from_gray(25) } else { Color32::WHITE };
                let galley = painter.layout_no_wrap(text, FontId::proportional(18.0), color);
                let chip = Rect::from_min_size(Pos2::new(cx, chips_y - 19.5), Vec2::new(galley.size().x + 40.0, 39.0));
                let fill = if focused { Color32::WHITE } else if chosen { Color32::from_rgba_unmultiplied(70, 70, 70, 235) } else { Color32::from_rgba_unmultiplied(40, 40, 40, 220) };
                painter.rect_filled(chip, Rounding::same(19.5), fill);
                painter.galley(Pos2::new(chip.left() + 20.0, chips_y - galley.size().y / 2.0), galley, color);
                let response = ui.interact(chip, ui.id().with(("od_season", i)), tv::sense_click());
                if response.secondary_clicked() {
                    self.od_zone = 1;
                    self.od_cursor = i;
                    self.od_open_menu();
                }
                if response.clicked() {
                    season_hit = Some((i, *season));
                }
                cx = chip.right() + 12.0;
            }
            let cards_y = rect.top() + 650.0 - shift;
            let focus = if self.od_zone == 2 { self.od_episode } else { 0 };
            for (j, episode) in episodes.iter().enumerate().skip(focus.saturating_sub(1)) {
                let left = x + (j as f32 - focus as f32) * EPISODE_PITCH;
                if left > rect.right() {
                    break;
                }
                let card = Rect::from_min_size(Pos2::new(left, cards_y), EPISODE);
                let thumb = match episode {
                    Episode::Addon(v) => v.thumbnail.clone(),
                    Episode::Provider(_) => String::new(),
                };
                match self.image_sized(&thumb, 320, 180) {
                    Some(texture) => rounded_picture(&painter, &texture, card, 10.0),
                    None => {
                        painter.rect_filled(card, Rounding::same(10.0), Color32::from_rgb(38, 38, 40));
                        painter.text(card.center() - Vec2::new(0.0, 14.0), Align2::CENTER_CENTER, format!("E{}", episode.number()), theme::bold(30.0), Color32::from_gray(90));
                    }
                }
                vfade(&painter, Rect::from_min_max(Pos2::new(card.left(), card.bottom() - 70.0), card.max), Color32::TRANSPARENT, Color32::from_black_alpha(210));
                if self.is_watched(&item.id, &episode.id()) {
                    crate::ui_watched::watched_badge(&painter, card);
                }
                let name = format!("E{}  ·  {}", episode.number(), episode.title());
                painter.with_clip_rect(card.shrink(6.0)).text(Pos2::new(card.left() + 14.0, card.bottom() - 22.0), Align2::LEFT_CENTER, name, theme::bold(16.0), Color32::WHITE);
                if self.od_zone == 2 && j == self.od_episode {
                    painter.rect_stroke(card.expand(2.5), Rounding::same(12.0), Stroke::new(2.7_f32, Color32::WHITE));
                }
                let response = ui.interact(card.intersect(rect), ui.id().with(("od_episode", j)), tv::sense_click());
                if response.secondary_clicked() {
                    self.od_zone = 2;
                    self.od_episode = j;
                    self.od_open_menu();
                }
                if response.clicked() {
                    episode_hit = Some((j, episode.clone()));
                }
            }
        }

        if let Some(i) = button_hit {
            self.od_zone = 0;
            self.od_cursor = i;
            self.od_press(i);
        } else if let Some((i, season)) = season_hit {
            self.od_zone = 1;
            self.od_cursor = i;
            if let Some(d) = self.detail.as_mut() {
                d.season = season;
            }
        } else if let Some((j, episode)) = episode_hit {
            self.od_zone = 2;
            self.od_episode = j;
            self.od_play_episode(episode);
        }
    }

    fn od_sources_page(&mut self, ui: &mut egui::Ui, t: &Theme, rect: Rect, now: f64) {
        let Some(detail) = self.detail.clone() else { return };
        let painter = ui.painter_at(rect);
        let wide = Self::od_wide_picture(&detail.item, detail.meta.as_ref());
        if let Some(texture) = self.od_backdrop(&wide, now) {
            painter.image(texture.id(), rect, cover_uv(texture.size(), rect), Color32::WHITE);
        }
        painter.rect_filled(rect, Rounding::ZERO, shade(t, 150));
        hfade(&painter, Rect::from_min_size(rect.min, Vec2::new(rect.width() * 0.45, rect.height())), shade(t, 140), Color32::TRANSPARENT);

        // The title on the left.
        let column = Rect::from_min_size(Pos2::new(rect.left() + 48.0, rect.top() + 250.0), Vec2::new(380.0, 110.0));
        let meta = detail.meta.as_ref();
        let logo = meta.map(|m| m.logo.clone()).filter(|l| !l.is_empty()).unwrap_or_else(|| detail.item.logo.clone());
        match self.od_logo(&logo) {
            Some(texture) => {
                let fitted = fit_rect(texture.size(), column);
                painter.image(texture.id(), fitted, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
            }
            None => {
                let galley = painter.layout(detail.item.title.clone(), theme::bold(34.0), Color32::WHITE, column.width());
                painter.galley(Pos2::new(column.center().x - galley.size().x / 2.0, column.bottom() - galley.size().y), galley, Color32::WHITE);
            }
        }
        let genres = meta.map(|m| m.genres.clone()).filter(|g| !g.is_empty()).unwrap_or_else(|| detail.item.genres.clone());
        let year = meta.map(|m| stremio::value_text(&m.release_info)).filter(|y| !y.is_empty()).unwrap_or_else(|| detail.item.year.clone());
        let mut parts: Vec<String> = genres.into_iter().take(1).collect();
        if !year.is_empty() {
            parts.push(year);
        }
        painter.text(Pos2::new(column.center().x, column.bottom() + 26.0), Align2::CENTER_CENTER, parts.join(" • "), FontId::proportional(18.0), Color32::from_gray(200));
        if !self.od_subtitle.is_empty() && detail.item.kind == VodKind::Show {
            painter.text(Pos2::new(column.center().x, column.bottom() + 56.0), Align2::CENTER_CENTER, truncate(&self.od_subtitle, 44), FontId::proportional(16.0), Color32::from_gray(170));
        }

        // The chips: reload, all sources, then one per add-on.
        let chips = self.od_source_chips();
        self.od_src_filter = self.od_src_filter.min(chips.len() - 1).max(1);
        let chips_y = rect.top() + 94.0;
        let mut cx = rect.left() + 519.0;
        let mut chip_hit = None;
        for (i, chip) in chips.iter().enumerate() {
            let focused = self.od_src_zone == 0 && self.od_src_cursor == i;
            let active = i >= 1 && self.od_src_filter == i;
            let color = if active { Color32::from_gray(25) } else { Color32::WHITE };
            let width = if i == 0 { 53.0 } else { painter.layout_no_wrap(chip.clone(), FontId::proportional(17.0), color).size().x + 46.0 };
            let area = Rect::from_min_size(Pos2::new(cx, chips_y - 18.5), Vec2::new(width, 37.0));
            if area.left() > rect.right() {
                break;
            }
            painter.rect_filled(area, Rounding::same(18.5), if active { Color32::WHITE } else { Color32::from_rgba_unmultiplied(38, 38, 38, 235) });
            if focused {
                painter.rect_stroke(area.expand(2.0), Rounding::same(20.5), Stroke::new(2.2_f32, Color32::WHITE));
            }
            if i == 0 {
                // Reload: a ring that's nearly closed, with an arrowhead.
                let c = area.center();
                let points: Vec<Pos2> = (0..=20).map(|k| {
                    let angle = -0.6 + k as f32 * 0.25;
                    c + Vec2::new(angle.cos(), angle.sin()) * 8.0
                }).collect();
                let end = *points.last().unwrap_or(&c);
                painter.add(Shape::line(points, Stroke::new(2.0_f32, Color32::WHITE)));
                painter.add(Shape::convex_polygon(vec![end + Vec2::new(-4.0, -4.0), end + Vec2::new(4.0, -2.0), end + Vec2::new(-1.0, 4.0)], Color32::WHITE, Stroke::NONE));
            } else {
                painter.text(area.center(), Align2::CENTER_CENTER, chip, FontId::proportional(17.0), color);
            }
            if ui.interact(area, ui.id().with(("od_chip", i)), tv::sense_click()).clicked() {
                chip_hit = Some(i);
            }
            cx = area.right() + 14.0;
        }

        // The list of sources.
        let panel = Rect::from_min_max(Pos2::new(rect.left() + 512.0, rect.top() + 144.0), Pos2::new(rect.right() - 48.0, rect.bottom() - 48.0));
        painter.rect_filled(panel, Rounding::same(16.0), Color32::from_black_alpha(130));
        let sources = self.od_sources();
        self.od_src_cursor = if self.od_src_zone == 1 { self.od_src_cursor.min(sources.len().saturating_sub(1)) } else { self.od_src_cursor };
        let inner = panel.shrink2(Vec2::new(22.0, 16.0));
        let list_painter = painter.with_clip_rect(panel.shrink(2.0));
        let service = self.store.settings.debrid_service;
        let mut layouts = Vec::new();
        for stream in &sources {
            let ctx = list_painter.ctx();
            let name = crate::emoji::layout(ctx, stream.name.trim(), FontId::proportional(18.7), Color32::WHITE, inner.width() - 190.0);
            let body_text = [stream.title.trim(), stream.description.trim()].iter().filter(|s| !s.is_empty()).copied().collect::<Vec<_>>().join("\n");
            let body = crate::emoji::layout_rows(ctx, &body_text, FontId::proportional(15.0), Color32::from_gray(185), inner.width() - 190.0, 5);
            let height = 22.0 + name.size().y + 6.0 + body.size().y + 22.0;
            layouts.push((name, body, height.max(84.0)));
        }
        let mut tops = Vec::new();
        let mut y = 0.0;
        for (_, _, h) in &layouts {
            tops.push(y);
            y += h + 10.0;
        }
        if self.od_src_zone == 1 {
            if let (Some(top), Some((_, _, h))) = (tops.get(self.od_src_cursor), layouts.get(self.od_src_cursor)) {
                if top - self.od_src_scroll < 0.0 {
                    self.od_src_scroll = *top;
                }
                if top + h - self.od_src_scroll > inner.height() {
                    self.od_src_scroll = top + h - inner.height();
                }
            }
        } else {
            self.od_src_scroll = 0.0;
        }
        let mut card_hit = None;
        for (i, (stream, (name, body, h))) in sources.iter().zip(layouts.into_iter()).enumerate() {
            let top = inner.top() + tops[i] - self.od_src_scroll;
            if top > panel.bottom() || top + h < panel.top() {
                continue;
            }
            let card = Rect::from_min_size(Pos2::new(inner.left(), top), Vec2::new(inner.width(), h));
            let focused = self.od_src_zone == 1 && self.od_src_cursor == i;
            list_painter.rect_filled(card, Rounding::same(10.0), if focused { Color32::from_rgb(40, 40, 42) } else { Color32::from_rgb(28, 28, 30) });
            if focused {
                list_painter.rect_stroke(card, Rounding::same(10.0), Stroke::new(2.7_f32, Color32::from_gray(225)));
            }
            let name_height = name.size().y;
            crate::emoji::paint(&list_painter, Pos2::new(card.left() + 24.0, card.top() + 22.0), &name);
            crate::emoji::paint(&list_painter, Pos2::new(card.left() + 24.0, card.top() + 28.0 + name_height), &body);
            crate::emoji::text(&list_painter, Pos2::new(card.right() - 24.0, card.center().y), Align2::RIGHT_CENTER, &crate::emoji::truncate_to_width(list_painter.ctx(), &stream.addon, &FontId::proportional(14.0), 150.0), FontId::proportional(14.0), Color32::from_gray(170));
            let note = match stream.kind() {
                _ if stream.provider => Some(("No debrid needed", t.accent_light)),
                StreamKind::NeedsDebrid if service == DebridService::None => Some(("Needs debrid", theme::LIVE_RED)),
                StreamKind::NeedsDebrid => Some((service.label(), t.accent_light)),
                StreamKind::External => Some(("Opens in browser", Color32::from_gray(170))),
                _ => None,
            };
            if let Some((text, color)) = note {
                list_painter.text(Pos2::new(card.right() - 24.0, card.center().y + 22.0), Align2::RIGHT_CENTER, text, FontId::proportional(13.0), color);
            }
            if ui.interact(card.intersect(panel), ui.id().with(("od_source", i)), tv::sense_click()).clicked() {
                card_hit = Some(i);
            }
        }
        let mut status_y = inner.top() + y - self.od_src_scroll + 16.0;
        if detail.streams_loading {
            list_painter.text(Pos2::new(inner.left() + 8.0, status_y), Align2::LEFT_CENTER, "Finding sources…", FontId::proportional(17.0), theme::TEXT_DIM);
            status_y += 30.0;
        } else if sources.is_empty() && detail.stream_errors.is_empty() {
            list_painter.text(Pos2::new(inner.left() + 8.0, status_y), Align2::LEFT_CENTER, "No sources found.", FontId::proportional(17.0), theme::TEXT_DIM);
            status_y += 30.0;
        }
        for error in &detail.stream_errors {
            list_painter.text(Pos2::new(inner.left() + 8.0, status_y), Align2::LEFT_CENTER, truncate(error, 90), FontId::proportional(14.0), theme::TEXT_DIM);
            status_y += 24.0;
        }

        if let Some(i) = chip_hit {
            self.od_src_zone = 0;
            self.od_src_cursor = i;
            if i == 0 {
                if let Some(video) = self.detail.as_ref().map(|d| d.selected_video.clone()).filter(|v| !v.is_empty()) {
                    self.load_streams(video);
                }
            } else {
                self.od_src_filter = i;
            }
        } else if let Some(i) = card_hit {
            self.od_src_zone = 1;
            self.od_src_cursor = i;
            if let Some(stream) = sources.get(i).cloned() {
                if !(stream.kind() == StreamKind::NeedsDebrid && service == DebridService::None) {
                    let title = detail.item.title.clone();
                    self.od_mark_stream(&stream);
                    self.actions.push(Action::PlayStream { stream, title });
                }
            }
        }
    }
}

/// The row data, kept between visits.
pub type OdRowCache = HashMap<String, OdRowData>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_black_logo_turns_light_and_a_colored_one_stays() {
        let mut black = vec![10, 10, 10, 255, 0, 0, 0, 0];
        lighten_if_dark(&mut black);
        assert_eq!(&black[..4], &[235, 235, 235, 255]);
        let mut red = vec![220, 40, 40, 255];
        lighten_if_dark(&mut red);
        assert_eq!(red, vec![220, 40, 40, 255]);
        assert_eq!(plain("⚙\u{FE0F} 1337x"), "⚙ 1337x");
    }

    #[test]
    fn a_wide_picture_is_cropped_at_its_sides_to_cover_a_square() {
        let uv = cover_uv([200, 100], Rect::from_min_size(Pos2::ZERO, Vec2::splat(50.0)));
        assert!((uv.left() - 0.25).abs() < 0.001 && (uv.right() - 0.75).abs() < 0.001);
        assert_eq!(uv.top(), 0.0);
    }

    #[test]
    fn a_tall_picture_is_cropped_top_and_bottom_to_cover_a_wide_box() {
        let uv = cover_uv([100, 200], Rect::from_min_size(Pos2::ZERO, Vec2::new(100.0, 50.0)));
        assert_eq!(uv.left(), 0.0);
        assert!((uv.top() - 0.375).abs() < 0.001);
    }
}
