//! Colour emoji. egui draws one-colour glyphs only, so each emoji is drawn by Android's own text drawing
//! (the system's Noto Color Emoji) into a small picture, and egui lays the picture out inline with its text.
//! On a computer the lookup finds nothing and text is drawn as before.

use crate::tv;
use egui::epaint::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, Context, FontId, Galley, Painter, Pos2, Rect, TextureHandle, TextureId, Vec2};
use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use unicode_segmentation::UnicodeSegmentation;

const MAX_CACHED: usize = 800;
const PLACEHOLDER: char = '\u{a0}';

#[derive(Debug, PartialEq)]
pub enum Piece<'a> {
    Text(&'a str),
    Emoji(&'a str),
}

fn is_emoji_cluster(g: &str) -> bool {
    if g.chars().any(|c| matches!(c, '\u{fe0f}' | '\u{200d}' | '\u{20e3}' | '\u{1f1e6}'..='\u{1f1ff}')) {
        return true;
    }
    matches!(
        g.chars().next(),
        Some('\u{1f000}'..='\u{1faff}' | '\u{2600}'..='\u{27bf}' | '\u{2b00}'..='\u{2bff}' | '\u{2300}'..='\u{23ff}' | '\u{2190}'..='\u{21ff}' | '\u{25a0}'..='\u{25ff}')
    )
}

/// Cuts text into plain runs and single emoji clusters.
pub fn split(text: &str) -> Vec<Piece<'_>> {
    let mut out = Vec::new();
    let mut run_start: Option<usize> = None;
    for (i, g) in text.grapheme_indices(true) {
        if is_emoji_cluster(g) {
            if let Some(s) = run_start.take() {
                out.push(Piece::Text(&text[s..i]));
            }
            out.push(Piece::Emoji(g));
        } else if run_start.is_none() {
            run_start = Some(i);
        }
    }
    if let Some(s) = run_start {
        out.push(Piece::Text(&text[s..]));
    }
    out
}

struct Glyph {
    texture: TextureHandle,
    /// Size in points.
    size: Vec2,
    colour: bool,
}

#[derive(Default)]
struct Cache {
    map: HashMap<(String, u32), (Option<Glyph>, u64)>,
    tick: u64,
}

thread_local! {
    static CACHE: RefCell<Cache> = RefCell::new(Cache::default());
}

/// The picture for a cluster at a text size in physical pixels, asking Android once.
fn lookup(ctx: &Context, cluster: &str, px: u32) -> Option<(TextureId, Vec2, bool)> {
    CACHE.with(|cache| {
        let mut cache = cache.borrow_mut();
        cache.tick += 1;
        let tick = cache.tick;
        let key = (cluster.to_string(), px);
        if !cache.map.contains_key(&key) {
            if cache.map.len() >= MAX_CACHED {
                let mut ages: Vec<u64> = cache.map.values().map(|v| v.1).collect();
                ages.sort_unstable();
                let cut = ages[ages.len() / 4];
                cache.map.retain(|_, v| v.1 > cut);
            }
            let ppp = ctx.pixels_per_point();
            let glyph = tv::emoji_pixels(cluster, px).and_then(|(w, h, colour, argb)| {
                if w == 0 || h == 0 || argb.len() != (w * h) as usize {
                    return None;
                }
                let rgba: Vec<u8> = argb.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]).collect();
                let image = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &rgba);
                let texture = ctx.load_texture(format!("emoji-{cluster}-{px}"), image, egui::TextureOptions::LINEAR);
                Some(Glyph { texture, size: Vec2::new(w as f32 / ppp, h as f32 / ppp), colour })
            });
            cache.map.insert(key.clone(), (glyph, tick));
        }
        let entry = cache.map.get_mut(&key)?;
        entry.1 = tick;
        entry.0.as_ref().map(|g| (g.texture.id(), g.size, g.colour))
    })
}

/// Laid out text with its emoji pictures, ready to paint.
#[derive(Clone)]
pub struct EmojiGalley {
    pub galley: Arc<Galley>,
    /// Picture, where (relative to the text's top left), its size, and whether to paint it in its own colours.
    pics: Vec<(TextureId, Rect, bool)>,
    color: Color32,
}

impl EmojiGalley {
    pub fn size(&self) -> Vec2 {
        self.galley.size()
    }
}

pub fn layout(ctx: &Context, text: &str, font: FontId, color: Color32, wrap_width: f32) -> EmojiGalley {
    layout_rows(ctx, text, font, color, wrap_width, usize::MAX)
}

/// Like `layout`, cut to a number of rows with "…" at the end.
pub fn layout_rows(ctx: &Context, text: &str, font: FontId, color: Color32, wrap_width: f32, max_rows: usize) -> EmojiGalley {
    let plain = |text: &str| {
        let mut job = LayoutJob::simple(text.to_string(), font.clone(), color, wrap_width);
        job.wrap.max_rows = max_rows;
        job.wrap.overflow_character = Some('…');
        ctx.fonts(|f| f.layout_job(job))
    };
    if !tv::INSIDE || text.is_ascii() {
        return EmojiGalley { galley: plain(text), pics: Vec::new(), color };
    }
    let pieces = split(text);
    if !pieces.iter().any(|p| matches!(p, Piece::Emoji(_))) {
        return EmojiGalley { galley: plain(text), pics: Vec::new(), color };
    }
    let px = (font.size * ctx.pixels_per_point()).round().max(1.0) as u32;
    let gap = ctx.fonts(|f| f.glyph_width(&font, PLACEHOLDER));
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap_width;
    job.wrap.max_rows = max_rows;
    job.wrap.overflow_character = Some('…');
    let mut found: Vec<(TextureId, Vec2, bool)> = Vec::new();
    for piece in &pieces {
        match piece {
            Piece::Text(t) => job.append(&t.replace(PLACEHOLDER, " "), 0.0, TextFormat::simple(font.clone(), color)),
            Piece::Emoji(g) => match lookup(ctx, g, px) {
                Some((id, size, colour)) => {
                    let mut format = TextFormat::simple(font.clone(), color);
                    // egui drops the spacing after a section's last glyph, so two placeholders carry it between them.
                    format.extra_letter_spacing = size.x - 2.0 * gap;
                    job.append(&format!("{PLACEHOLDER}{PLACEHOLDER}"), 0.0, format);
                    found.push((id, size, colour));
                }
                None => job.append(g, 0.0, TextFormat::simple(font.clone(), color)),
            },
        }
    }
    let galley = ctx.fonts(|f| f.layout_job(job));
    let mut pics = Vec::new();
    let mut next = found.iter();
    let mut seen = 0usize;
    for row in &galley.rows {
        for glyph in &row.glyphs {
            if glyph.chr == PLACEHOLDER {
                seen += 1;
                if seen % 2 == 0 {
                    continue;
                }
                if let Some((id, size, colour)) = next.next() {
                    let y = row.rect.center().y - size.y / 2.0;
                    pics.push((*id, Rect::from_min_size(Pos2::new(glyph.pos.x, y), *size), *colour));
                }
            }
        }
    }
    EmojiGalley { galley, pics, color }
}

pub fn paint(painter: &Painter, pos: Pos2, g: &EmojiGalley) {
    painter.galley(pos, g.galley.clone(), g.color);
    for (id, rect, colour) in &g.pics {
        let tint = if *colour { Color32::WHITE } else { g.color };
        painter.image(*id, rect.translate(pos.to_vec2()), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
    }
}

/// Like `paint`, in another colour: for rows whose text turns dark when highlighted. Colour emoji keep
/// their own colours; one-colour ones take the new colour.
pub fn paint_color(painter: &Painter, pos: Pos2, g: &EmojiGalley, color: Color32) {
    painter.galley_with_override_text_color(pos, g.galley.clone(), color);
    for (id, rect, colour) in &g.pics {
        let tint = if *colour { Color32::WHITE } else { color };
        painter.image(*id, rect.translate(pos.to_vec2()), Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), tint);
    }
}

/// Like `Painter::text`: draws on one line, anchored, and gives the rectangle used.
pub fn text(painter: &Painter, pos: Pos2, anchor: Align2, text: &str, font: FontId, color: Color32) -> Rect {
    let g = layout(painter.ctx(), text, font, color, f32::INFINITY);
    let rect = anchor.anchor_size(pos, g.size());
    paint(painter, rect.min, &g);
    rect
}

/// Width of one line of text, emoji pictures included.
pub fn width(ctx: &Context, text: &str, font: &FontId) -> f32 {
    layout(ctx, text, font.clone(), Color32::WHITE, f32::INFINITY).size().x
}

/// Cuts text to fit, on cluster boundaries, adding "…".
pub fn truncate_to_width(ctx: &Context, text: &str, font: &FontId, max_width: f32) -> String {
    if width(ctx, text, font) <= max_width {
        return text.to_string();
    }
    let clusters: Vec<&str> = text.graphemes(true).collect();
    let (mut lo, mut hi) = (0usize, clusters.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        let candidate = format!("{}…", clusters[..mid].concat().trim_end());
        if width(ctx, &candidate, font) <= max_width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    format!("{}…", clusters[..lo].concat().trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<(bool, String)> {
        split(text).into_iter().map(|p| match p { Piece::Text(t) => (false, t.to_string()), Piece::Emoji(e) => (true, e.to_string()) }).collect()
    }

    #[test]
    fn emoji_are_cut_out_whole() {
        assert_eq!(kinds("🏈 NFL"), vec![(true, "🏈".into()), (false, " NFL".into())]);
        assert_eq!(kinds("🇺🇸 TV"), vec![(true, "🇺🇸".into()), (false, " TV".into())]);
        assert_eq!(kinds("1️⃣"), vec![(true, "1️⃣".into())]);
        assert_eq!(kinds("👨‍👩‍👧"), vec![(true, "👨‍👩‍👧".into())]);
        assert_eq!(kinds("⬇️"), vec![(true, "⬇️".into())]);
    }

    #[test]
    fn plain_text_and_nothing_have_no_emoji() {
        assert_eq!(kinds("Hello 1 2"), vec![(false, "Hello 1 2".into())]);
        assert!(split("").is_empty());
    }
}
