//! Finds the same movie or show in the provider's library and among the Stremio add-ons, so VOD can offer
//! the provider's copy first and the add-ons' streams after it.
//!
//! Most titles match by TMDB id: Dispatcharr and many Xtream panels give it with each title, and Cinemeta's
//! details give it as `moviedb_id`. Where one side has none, titles match by name and year, cleaned of the
//! provider's tags (`4K-AMZ - `, `EN - `, `(US)`, `[4K]`), and only when both are equal; a wrong match would
//! play someone else's film, so a doubtful one is no match.
//!
//! A provider title needs an IMDb id before the add-ons can be asked for it. That comes from Cinemeta's search,
//! checked against the TMDB id where there is one, and is remembered (`Store.vod_links`).

use crate::model::*;
use crate::stremio;
use std::collections::HashMap;
use std::sync::Arc;

pub const CINEMETA: &str = "https://v3-cinemeta.strem.io";

/// Words that describe the copy, not the title.
const QUALITY: &[&str] = &[
    "4k", "8k", "uhd", "fhd", "hd", "sd", "hevc", "x264", "x265", "h264", "h265", "hdr", "hdr10", "dv", "multi", "sub", "subs", "dub", "dubbed", "1080p", "720p", "2160p",
];

/// The title as a person would read it, without the provider's tags, and the year found in it.
pub fn clean_title(raw: &str) -> (String, Option<u32>) {
    let mut text = strip_brackets(raw, '[', ']');
    // "|EN| Title"
    if let Some(rest) = text.trim_start().strip_prefix('|') {
        if let Some(end) = rest.find('|').filter(|n| *n <= 10) {
            text = rest[end + 1..].to_string();
        }
    }
    // "4K-AMZ - Title", "EN - Title": a short tag before " - ".
    if let Some(at) = text.find(" - ") {
        let tag = text[..at].trim();
        let short = !tag.is_empty() && tag.len() <= 9 && !tag.contains(' ') && tag.split('-').all(|p| !p.is_empty() && p.len() <= 4 && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '+'));
        if short {
            text = text[at + 3..].to_string();
        }
    }
    // "NL: Title"
    let trimmed = text.trim_start();
    if let Some(colon) = trimmed.find(": ").filter(|n| (2..=3).contains(n)) {
        if trimmed[..colon].chars().all(|c| c.is_ascii_uppercase()) {
            text = trimmed[colon + 2..].to_string();
        }
    }
    // The year: the last "(1997)", or a year at the end ("Title.1997").
    let mut year = None;
    let mut rest = String::new();
    let mut depth = 0;
    let mut group = String::new();
    for c in text.chars() {
        match c {
            '(' => {
                depth += 1;
                group.clear();
            }
            ')' if depth > 0 => {
                depth -= 1;
                if let Some(y) = as_year(group.trim()) {
                    year = Some(y);
                }
            }
            _ if depth > 0 => group.push(c),
            _ => rest.push(c),
        }
    }
    // Dots and underscores between words, as in "L.A.Confidential.1997".
    let spaced = if !rest.trim().contains(' ') && rest.matches('.').count() >= 2 { rest.replace(['.', '_'], " ") } else { rest.replace('_', " ") };
    let mut words: Vec<&str> = spaced.split_whitespace().collect();
    if year.is_none() && words.len() > 1 {
        if let Some(y) = words.last().and_then(|w| as_year(w)) {
            year = Some(y);
            words.pop();
        }
    }
    words.retain(|w| !QUALITY.contains(&w.to_lowercase().trim_matches(|c: char| !c.is_alphanumeric())));
    (words.join(" ").trim_matches(|c: char| c == '-' || c == ':' || c.is_whitespace()).to_string(), year)
}

fn strip_brackets(text: &str, open: char, close: char) -> String {
    let mut out = String::new();
    let mut depth = 0;
    for c in text.chars() {
        if c == open {
            depth += 1;
        } else if c == close && depth > 0 {
            depth -= 1;
        } else if depth == 0 {
            out.push(c);
        }
    }
    out
}

fn as_year(text: &str) -> Option<u32> {
    let digits: String = text.chars().take(4).collect();
    (text.len() >= 4 && digits.chars().all(|c| c.is_ascii_digit()) && (text.len() == 4 || !text.as_bytes()[4].is_ascii_digit()))
        .then(|| digits.parse().ok())
        .flatten()
        .filter(|y| (1900..=2100).contains(y))
}

/// The first year in a year field: "1997", "2008–2013", "2021-10-08".
pub fn year_of(text: &str) -> Option<u32> {
    as_year(text.trim())
}

/// What two titles are compared by: letters and digits only, without accents or a leading "The" or "A".
pub fn title_key(title: &str) -> String {
    let lower = title.to_lowercase();
    let lower = lower.trim();
    let lower = ["the ", "a ", "an "].iter().find_map(|a| lower.strip_prefix(a)).unwrap_or(lower);
    lower.chars().map(fold).filter(|c| c.is_alphanumeric()).collect()
}

fn fold(c: char) -> char {
    match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        '&' => 'a', // "and" and "&" differ in too many ways to match; folding keeps them both letters
        _ => c,
    }
}

/// The provider's titles, found by TMDB id or by name and year. It points into the playlists' own lists
/// rather than copying tens of thousands of titles.
#[derive(Default)]
pub struct Index {
    libraries: Vec<Arc<Vec<VodItem>>>,
    by_tmdb: HashMap<(bool, u64), Vec<(usize, usize)>>,
    by_name: HashMap<(bool, String), Vec<(Option<u32>, usize, usize)>>,
}

impl Index {
    /// Takes a moment for a large library (each name is cleaned), so it's built away from the screen's thread.
    pub fn build(libraries: Vec<Arc<Vec<VodItem>>>) -> Index {
        let mut index = Index::default();
        for (l, library) in libraries.iter().enumerate() {
            for (i, item) in library.iter().enumerate() {
                let movie = item.kind == VodKind::Movie;
                if let Some(id) = item.tmdb_id {
                    index.by_tmdb.entry((movie, id)).or_default().push((l, i));
                }
                let (name, year) = clean_title(&item.title);
                let year = year.or_else(|| year_of(&item.year));
                let key = title_key(&name);
                if !key.is_empty() {
                    index.by_name.entry((movie, key)).or_default().push((year, l, i));
                }
            }
        }
        index.libraries = libraries;
        index
    }

    fn item(&self, l: usize, i: usize) -> &VodItem {
        &self.libraries[l][i]
    }

    /// The provider's copies of a title: by TMDB id, or else by a name and year that are both equal.
    pub fn find(&self, kind: VodKind, tmdb: Option<u64>, title: &str, year: Option<u32>) -> Vec<VodItem> {
        let movie = kind == VodKind::Movie;
        if let Some(found) = tmdb.and_then(|id| self.by_tmdb.get(&(movie, id))) {
            return found.iter().map(|(l, i)| self.item(*l, *i).clone()).collect();
        }
        let Some(year) = year else { return Vec::new() };
        let (name, _) = clean_title(title);
        self.by_name
            .get(&(movie, title_key(&name)))
            .map(|list| {
                list.iter()
                    .map(|(y, l, i)| (y, self.item(*l, *i)))
                    // A provider copy with its own TMDB id that differs is another film of the same name.
                    .filter(|(y, item)| y.is_some_and(|y| y.abs_diff(year) <= 1) && (tmdb.is_none() || item.tmdb_id.is_none()))
                    .map(|(_, item)| item.clone())
                    .collect()
            })
            .unwrap_or_default()
    }
}

/// What a provider title's IMDb lookup is remembered by: its TMDB id when it has one, so every playlist's
/// copy shares it, else the provider's own id.
pub fn link_key(item: &VodItem) -> String {
    let kind = if item.kind == VodKind::Movie { "movie" } else { "tv" };
    match item.tmdb_id {
        Some(id) => format!("tmdb:{kind}:{id}"),
        None => item.id.clone(),
    }
}

/// A lookup that found nothing is tried again after this long, in case Cinemeta has added the title.
pub const RETRY_SECONDS: i64 = 7 * 24 * 3600;

/// Finds a provider title's IMDb id through Cinemeta's search. Only the cleaned title is sent.
pub fn find_imdb(item: &VodItem) -> Result<Option<String>, String> {
    let kind = if item.kind == VodKind::Movie { "movie" } else { "series" };
    let (name, year) = clean_title(&item.title);
    let year = year.or_else(|| year_of(&item.year));
    if name.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return Ok(None);
    }
    let key = title_key(&name);
    let metas = stremio::fetch_catalog(CINEMETA, kind, "top", &[("search", name.clone())])?;
    let candidates: Vec<&stremio::Meta> = metas.iter().filter(|m| m.id.starts_with("tt")).collect();
    let same_name = |m: &&&stremio::Meta| title_key(&m.name) == key;
    let near_year = |m: &&&stremio::Meta| match (year, year_of(&stremio::value_text(&m.release_info))) {
        (Some(a), Some(b)) => a.abs_diff(b) <= 1,
        _ => false,
    };
    if let Some(tmdb) = item.tmdb_id {
        // Check the likeliest few against the TMDB id: same name and year first, then same name, then the rest.
        let mut order: Vec<&&stremio::Meta> = candidates.iter().filter(|m| same_name(m) && near_year(m)).collect();
        order.extend(candidates.iter().filter(|m| same_name(m) && !near_year(m)));
        order.extend(candidates.iter().filter(|m| !same_name(m)).take(2));
        for meta in order.into_iter().take(4) {
            if let Ok(full) = stremio::fetch_meta(CINEMETA, kind, &meta.id) {
                if full.tmdb() == Some(tmdb) {
                    return Ok(Some(meta.id.clone()));
                }
            }
        }
        return Ok(None);
    }
    let matches: Vec<&&stremio::Meta> = candidates.iter().filter(|m| same_name(m) && near_year(m)).collect();
    Ok(match matches.as_slice() {
        [one] => Some(one.id.clone()),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(title: &str, year: &str, tmdb: Option<u64>) -> VodItem {
        VodItem { id: format!("p:{title}"), title: title.into(), year: year.into(), tmdb_id: tmdb, ..Default::default() }
    }

    #[test]
    fn provider_names_are_cleaned() {
        let cases = [
            ("4K-AMZ - Bones and All (2022)", "Bones and All", Some(2022)),
            ("4K-TOP - Ice Road: Vengeance (2025)", "Ice Road: Vengeance", Some(2025)),
            ("4K-A+ - 9/11: Inside the President's War Room (2021)", "9/11: Inside the President's War Room", Some(2021)),
            ("EN - A Clüsterfünke Christmas  (2021)", "A Clüsterfünke Christmas", Some(2021)),
            ("EN - A Clear Shot", "A Clear Shot", None),
            ("4K-AMZ - Blue Cave (Mavi Magara) (2024)", "Blue Cave", Some(2024)),
            ("4K-AMZ - Those About to Die (2024) (US)", "Those About to Die", Some(2024)),
            ("4K-AMZ - 007: Road to a Million", "007: Road to a Million", None),
            ("4K-AMZ - Wedding.con", "Wedding.con", None),
            ("123.L.A.Confidential.1997", "123 L A Confidential", Some(1997)),
            ("|EN| The Matrix [4K] HEVC (1999)", "The Matrix", Some(1999)),
            ("NL: De Tweeling (2002)", "De Tweeling", Some(2002)),
            ("9-1-1: Lone Star (2020)", "9-1-1: Lone Star", Some(2020)),
            ("Mission - Impossible", "Mission - Impossible", None),
        ];
        for (raw, name, year) in cases {
            assert_eq!(clean_title(raw), (name.to_string(), year), "{raw}");
        }
    }

    #[test]
    fn keys_ignore_case_accents_punctuation_and_articles() {
        assert_eq!(title_key("L.A. Confidential"), title_key("LA Confidential"));
        assert_eq!(title_key("The Matrix"), title_key("Matrix"));
        assert_eq!(title_key("Amélie"), title_key("Amelie"));
        assert_ne!(title_key("American Pie 2"), title_key("American Pie"));
    }

    #[test]
    fn titles_match_by_tmdb_id_first() {
        let library = [item("123.L.A.Confidential.1997", "1997", Some(2118)), item("4K-TOP - Grease (1978)", "1978", None)];
        let index = Index::build(vec![Arc::new(library.to_vec())]);
        assert_eq!(index.find(VodKind::Movie, Some(2118), "L.A. Confidential", Some(1997)).len(), 1);
        assert_eq!(index.find(VodKind::Movie, None, "Grease", Some(1978)).len(), 1);
        // A show is never a movie.
        assert!(index.find(VodKind::Show, Some(2118), "L.A. Confidential", Some(1997)).is_empty());
    }

    #[test]
    fn doubtful_names_do_not_match() {
        let library = [
            item("EN - American Outlaws  (2001)", "2001", None),
            item("EN - American Outlaws  (2023)", "2023", None),
            item("EN - A Clear Shot", "", None),
            item("4K-AMZ - Brothers (2024)", "2024", Some(1210938)),
        ];
        let index = Index::build(vec![Arc::new(library.to_vec())]);
        // Same name, different year: only the right one.
        let found = index.find(VodKind::Movie, None, "American Outlaws", Some(2023));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].year, "2023");
        // No year on the provider's copy: no match by name.
        assert!(index.find(VodKind::Movie, None, "A Clear Shot", Some(2019)).is_empty());
        // No year on ours: no match either.
        assert!(index.find(VodKind::Movie, None, "American Outlaws", None).is_empty());
        // Another "Brothers" with a different TMDB id isn't this one.
        assert!(index.find(VodKind::Movie, Some(42), "Brothers", Some(2024)).is_empty());
        // A different film of a similar name.
        assert!(index.find(VodKind::Movie, None, "American Outlaws 2", Some(2023)).is_empty());
    }

    #[test]
    fn link_keys_share_a_tmdb_id() {
        assert_eq!(link_key(&item("x", "", Some(2118))), "tmdb:movie:2118");
        assert_eq!(link_key(&item("x", "", None)), "p:x");
    }

    #[test]
    #[ignore]
    fn live_cinemeta_lookup() {
        let found = find_imdb(&item("123.L.A.Confidential.1997", "1997", Some(2118))).unwrap();
        assert_eq!(found.as_deref(), Some("tt0119488"));
        let show = VodItem { kind: VodKind::Show, ..item("4K-AMZ - Upload (2020) (US)", "2020", None) };
        println!("Upload: {:?}", find_imdb(&show));
        let wrong = find_imdb(&item("EN - American Outlaws  (2001)", "2001", Some(1))).unwrap();
        assert_eq!(wrong, None);
    }
}
