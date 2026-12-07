//! Reads XMLTV guide files, the guide format this app accepts.

use crate::model::Program;
use crate::util;
use quick_xml::events::Event;
use quick_xml::Reader;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct Epg {
    /// Each channel's listings, shared so a copy of the guide made for merging costs little memory.
    pub programs: HashMap<String, Arc<Vec<Program>>>,
    /// Simplified channel name to guide id, for playlists without guide ids.
    pub names: HashMap<String, String>,
    /// Each guide channel's logo, for "Prefer logos from EPG".
    #[serde(default)]
    pub icons: HashMap<String, String>,
    /// Which priority of source each channel's listings came from; a lower number wins.
    #[serde(default)]
    pub ranks: HashMap<String, u32>,
    /// Which source's address each channel's listings came from, so a source's next update replaces them.
    #[serde(default)]
    pub sources: HashMap<String, String>,
}

static GUIDE_SLOT: util::SaveSlot = util::SaveSlot::new();

impl Epg {
    fn path() -> std::path::PathBuf {
        util::data_dir().join("guide.json")
    }

    pub fn load_cache() -> Epg {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default()
    }

    /// A place in the order of saves, taken where this copy of the guide was made.
    pub fn save_ticket() -> u64 {
        GUIDE_SLOT.ticket()
    }

    pub fn save_with_ticket(&self, ticket: u64) {
        GUIDE_SLOT.write(ticket, &Self::path(), self);
    }

    pub fn save_in_background(epg: std::sync::Arc<Epg>) {
        let ticket = GUIDE_SLOT.ticket();
        std::thread::spawn(move || epg.save_with_ticket(ticket));
    }

    pub fn merge(&mut self, other: Epg) {
        self.merge_from(other, 0, "");
    }

    /// Adds a source's listings. A channel with listings from a higher priority source keeps them.
    /// A source's new listings replace what it gave before, rather than being added to them, and channels it
    /// no longer lists lose its listings: otherwise a channel moved to another guide shows both schedules.
    pub fn merge_from(&mut self, other: Epg, rank: u32, source: &str) {
        if !source.is_empty() {
            let gone: Vec<String> = self
                .sources
                .iter()
                .filter(|(id, from)| from.as_str() == source && !other.programs.contains_key(id.as_str()))
                .map(|(id, _)| id.clone())
                .collect();
            for id in gone {
                self.programs.remove(&id);
                self.ranks.remove(&id);
                self.sources.remove(&id);
            }
        }
        for (id, list) in other.programs {
            let held = self.ranks.get(&id).copied();
            if held.is_some_and(|r| r < rank) {
                continue;
            }
            let held_from = self.sources.get(&id).map(String::as_str);
            // Listings saved before sources were noted (no source) are replaced too.
            let replace = held.is_some_and(|r| r > rank) || (!source.is_empty() && held_from.is_none_or(|f| f == source));
            let list = Arc::unwrap_or_clone(list);
            if replace || !self.programs.contains_key(&id) {
                self.programs.insert(id.clone(), Arc::new(list));
            } else {
                let slot = Arc::make_mut(self.programs.get_mut(&id).expect("checked above"));
                slot.extend(list);
            }
            let slot = Arc::make_mut(self.programs.get_mut(&id).expect("just put in"));
            slot.sort_by_key(|p| p.start);
            slot.dedup_by(|a, b| a.start == b.start && a.title == b.title);
            self.ranks.insert(id.clone(), rank);
            if !source.is_empty() {
                self.sources.insert(id, source.to_string());
            }
        }
        self.names.extend(other.names);
        self.icons.extend(other.icons);
    }

    /// Applies a source's own settings: its time offset, and whether descriptions are kept.
    pub fn adjust(&mut self, offset: i64, keep_descriptions: bool) {
        for list in self.programs.values_mut() {
            for program in Arc::make_mut(list).iter_mut() {
                program.start += offset;
                program.stop += offset;
                if !keep_descriptions {
                    program.description.clear();
                }
            }
        }
    }

    pub fn for_channel(&self, tvg_id: &str, name: &str) -> Option<&Vec<Program>> {
        if !tvg_id.is_empty() {
            if let Some(list) = self.programs.get(tvg_id) {
                return Some(list.as_ref());
            }
        }
        let id = self.names.get(&util::normalize_name(name))?;
        self.programs.get(id).map(|list| list.as_ref())
    }
}

pub fn parse_time(text: &str) -> Option<i64> {
    let text = text.trim();
    if let Ok(t) = chrono::DateTime::parse_from_str(text, "%Y%m%d%H%M%S %z") {
        return Some(t.timestamp());
    }
    let digits: String = text.chars().take(14).collect();
    chrono::NaiveDateTime::parse_from_str(&digits, "%Y%m%d%H%M%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

#[derive(PartialEq)]
enum Field {
    None,
    DisplayName,
    Title,
    Subtitle,
    Desc,
}

pub fn parse_xmltv(bytes: &[u8], keep_after: i64) -> Result<Epg, String> {
    parse_xmltv_from(bytes, keep_after)
}

/// Reads a guide as it arrives, so the whole file is never held at once.
pub fn parse_xmltv_from<R: std::io::BufRead>(input: R, keep_after: i64) -> Result<Epg, String> {
    let mut reader = Reader::from_reader(input);
    let mut buf = Vec::new();
    let mut epg = Epg::default();
    let mut field = Field::None;
    let mut channel_id = String::new();
    let mut prog_channel = String::new();
    let mut current: Option<Program> = None;
    let mut seen_root = false;

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => match e.name().as_ref() {
                b"tv" => seen_root = true,
                b"channel" => {
                    channel_id = attr_value(&e, b"id");
                }
                b"display-name" => field = Field::DisplayName,
                b"programme" => {
                    let start = parse_time(&attr_value(&e, b"start"));
                    let stop = parse_time(&attr_value(&e, b"stop"));
                    prog_channel = attr_value(&e, b"channel");
                    current = match (start, stop) {
                        (Some(start), Some(stop)) if stop >= keep_after && stop > start => {
                            Some(Program { start, stop, ..Default::default() })
                        }
                        _ => None,
                    };
                }
                b"title" => field = Field::Title,
                b"sub-title" => field = Field::Subtitle,
                b"desc" => field = Field::Desc,
                _ => {}
            },
            Ok(Event::Empty(e)) if e.name().as_ref() == b"icon" && !channel_id.is_empty() => {
                let src = attr_value(&e, b"src");
                if !src.is_empty() {
                    epg.icons.insert(channel_id.clone(), src);
                }
            }
            Ok(Event::Text(t)) => {
                let text = t.unescape().map(|c| c.into_owned()).unwrap_or_default();
                match field {
                    Field::DisplayName if !channel_id.is_empty() => {
                        epg.names.insert(util::normalize_name(&text), channel_id.clone());
                    }
                    Field::Title => {
                        if let Some(p) = current.as_mut() {
                            p.title.push_str(&text);
                        }
                    }
                    // A sub-title often names the teams or the episode, so it leads the description.
                    Field::Subtitle => {
                        if let Some(p) = current.as_mut() {
                            p.description.insert_str(0, &format!("{text}. "));
                        }
                    }
                    Field::Desc => {
                        if let Some(p) = current.as_mut() {
                            p.description.push_str(&text);
                        }
                    }
                    _ => {}
                }
            }
            Ok(Event::End(e)) => match e.name().as_ref() {
                b"programme" => {
                    if let Some(p) = current.take() {
                        Arc::make_mut(epg.programs.entry(prog_channel.clone()).or_default()).push(p);
                    }
                }
                b"channel" => channel_id.clear(),
                b"display-name" | b"title" | b"sub-title" | b"desc" => field = Field::None,
                _ => {}
            },
            Ok(Event::Eof) => break,
            Err(quick_xml::Error::Io(_)) => return Err("the download was interrupted".into()),
            Err(_) => return Err("the guide file is damaged or isn't XMLTV".into()),
            _ => {}
        }
        buf.clear();
    }
    if !seen_root {
        return Err("that isn't an XMLTV guide".into());
    }
    for list in epg.programs.values_mut() {
        Arc::make_mut(list).sort_by_key(|p| p.start);
    }
    Ok(epg)
}

fn attr_value(e: &quick_xml::events::BytesStart, name: &[u8]) -> String {
    e.attributes()
        .flatten()
        .find(|a| a.key.as_ref() == name)
        .and_then(|a| a.unescape_value().ok().map(|v| v.into_owned()))
        .unwrap_or_default()
}

pub fn fetch(url: &str, past_days: u32) -> Result<Epg, String> {
    let limit = 512 * util::MB;
    let input = if util::is_web_url(url) {
        util::get_reader(url, &[], limit)?
    } else {
        let file = std::fs::File::open(url.trim()).map_err(|_| "that guide file couldn't be opened".to_string())?;
        util::maybe_gunzip_reader(Box::new(std::io::Read::take(file, limit)), limit)
    };
    parse_xmltv_from(input, util::now_ts() - past_days as i64 * 86_400)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_small_guide() {
        let xml = br#"<?xml version="1.0"?><tv>
<channel id="one.example"><display-name>News One</display-name></channel>
<programme start="20300101120000 +0100" stop="20300101130000 +0100" channel="one.example">
<title lang="en">Lunch &amp; News</title><sub-title>Noon</sub-title><desc>Today.</desc></programme></tv>"#;
        let epg = parse_xmltv(xml, 0).unwrap();
        let list = epg.for_channel("", "News One").unwrap();
        assert_eq!(list[0].title, "Lunch & News");
        assert_eq!(list[0].description, "Noon. Today.");
        assert_eq!(list[0].stop - list[0].start, 3600);
    }

    fn listing(start: i64, title: &str) -> Program {
        Program { start, stop: start + 3600, title: title.into(), ..Default::default() }
    }

    fn guide(entries: &[(&str, Vec<Program>)]) -> Epg {
        let mut epg = Epg::default();
        for (id, list) in entries {
            epg.programs.insert(id.to_string(), Arc::new(list.clone()));
        }
        epg
    }

    #[test]
    fn a_sources_update_replaces_its_old_listings() {
        let mut epg = Epg::default();
        epg.merge_from(guide(&[("4846", vec![listing(0, "NFL Football")]), ("old", vec![listing(0, "Gone")])]), 0, "a");
        epg.merge_from(guide(&[("4846", vec![listing(600, "Cardinals @ Chiefs")])]), 0, "a");
        let list = &epg.programs["4846"];
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].title, "Cardinals @ Chiefs");
        assert!(!epg.programs.contains_key("old"));
    }

    #[test]
    fn listings_saved_without_a_source_are_replaced() {
        let mut epg = guide(&[("4846", vec![listing(0, "NFL Football")])]);
        epg.ranks.insert("4846".into(), 0);
        epg.merge_from(guide(&[("4846", vec![listing(600, "Cardinals @ Chiefs")])]), 0, "a");
        assert_eq!(epg.programs["4846"].len(), 1);
    }

    #[test]
    fn a_higher_priority_source_keeps_its_channel() {
        let mut epg = Epg::default();
        epg.merge_from(guide(&[("x", vec![listing(0, "First")])]), 0, "a");
        epg.merge_from(guide(&[("x", vec![listing(0, "Second")])]), 1, "b");
        assert_eq!(epg.programs["x"][0].title, "First");
        // The lower one updating doesn't take the channel away from the higher one.
        epg.merge_from(guide(&[]), 1, "b");
        assert!(epg.programs.contains_key("x"));
    }

    #[test]
    fn reads_a_gzipped_guide_as_it_arrives() {
        use std::io::Write;
        let xml = br#"<tv><programme start="20300101120000 +0000" stop="20300101130000 +0000" channel="a"><title>Zipped</title></programme></tv>"#;
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        zip.write_all(xml).unwrap();
        let input = util::maybe_gunzip_reader(Box::new(std::io::Cursor::new(zip.finish().unwrap())), util::MB);
        let epg = parse_xmltv_from(input, 0).unwrap();
        assert_eq!(epg.programs["a"][0].title, "Zipped");
    }

    #[test]
    fn refuses_other_files() {
        assert!(parse_xmltv(b"<html></html>", 0).is_err());
    }
}
