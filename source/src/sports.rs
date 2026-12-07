//! Sports hub: scores and fixtures from public sports data, matched to the person's channels.

use crate::epg::Epg;
use crate::model::{Channel, Program};
use crate::util;
use serde_json::Value;
use std::collections::BTreeMap;

pub const ESPN_LEAGUES: [(&str, &str); 12] = [
    ("football/nfl", "NFL"),
    ("football/college-football", "College football"),
    ("basketball/nba", "NBA"),
    ("basketball/wnba", "WNBA"),
    ("basketball/mens-college-basketball", "College basketball"),
    ("baseball/mlb", "MLB"),
    ("hockey/nhl", "NHL"),
    ("soccer/eng.1", "Premier League"),
    ("soccer/esp.1", "La Liga"),
    ("soccer/ger.1", "Bundesliga"),
    ("soccer/usa.1", "MLS"),
    ("soccer/uefa.champions", "Champions League"),
];

/// Sports the second data provider can list by day.
pub const SPORTSDB_SPORTS: [&str; 6] = ["Soccer", "Basketball", "American Football", "Ice Hockey", "Baseball", "Rugby"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum GameState {
    Live,
    Upcoming,
    Final,
}

/// Picture addresses from the data provider, loaded while the app runs. The dark versions are for dark backgrounds.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameLogos {
    pub league: String,
    pub league_dark: String,
    pub home: String,
    pub home_dark: String,
    pub away: String,
    pub away_dark: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Game {
    pub id: String,
    pub league: String,
    pub home: String,
    pub away: String,
    pub home_score: String,
    pub away_score: String,
    pub state: GameState,
    pub status: String,
    pub start: i64,
    pub broadcasts: Vec<String>,
    /// Other names for each team, such as "Jazz" or "Man City", as a guide may word them.
    pub home_names: Vec<String>,
    pub away_names: Vec<String>,
    /// Where each team is from, such as "Utah". Too loose to trust in a long description.
    pub home_place: String,
    pub away_place: String,
    pub logos: GameLogos,
}

fn text(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// A picture's address, if it really is a web address.
fn picture(v: Option<&Value>) -> String {
    let address = text(v);
    if util::is_web_url(&address) {
        address
    } else {
        String::new()
    }
}

/// The league's logo for light and for dark backgrounds.
fn league_logos(value: &Value) -> (String, String) {
    let (mut light, mut dark) = (String::new(), String::new());
    for logo in value.pointer("/leagues/0/logos").and_then(Value::as_array).into_iter().flatten() {
        let is_dark = logo.get("rel").and_then(Value::as_array).is_some_and(|rel| rel.iter().any(|r| r.as_str() == Some("dark")));
        let slot = if is_dark { &mut dark } else { &mut light };
        if slot.is_empty() {
            *slot = picture(logo.get("href"));
        }
    }
    (light, dark)
}

pub fn parse_espn(value: &Value, fallback_league: &str) -> Vec<Game> {
    let (league_logo, league_logo_dark) = league_logos(value);
    let league = value
        .pointer("/leagues/0/abbreviation")
        .and_then(Value::as_str)
        .unwrap_or(fallback_league)
        .to_string();
    let mut out = Vec::new();
    for event in value.get("events").and_then(Value::as_array).into_iter().flatten() {
        let Some(comp) = event.pointer("/competitions/0") else { continue };
        let competitors = comp.get("competitors").and_then(Value::as_array);
        let side = |which: &str| {
            competitors.and_then(|list| {
                list.iter().find(|c| c.get("homeAway").and_then(Value::as_str) == Some(which))
            })
        };
        let (Some(home), Some(away)) = (side("home"), side("away")) else { continue };
        let status = comp.get("status").or_else(|| event.get("status"));
        let state = status
            .and_then(|s| s.pointer("/type/state"))
            .and_then(Value::as_str)
            .unwrap_or("pre");
        let detail = text(status.and_then(|s| s.pointer("/type/shortDetail")));
        let start = text(event.get("date"));
        let mut broadcasts = Vec::new();
        for group in comp.get("broadcasts").and_then(Value::as_array).into_iter().flatten() {
            for name in group.get("names").and_then(Value::as_array).into_iter().flatten() {
                if let Some(n) = name.as_str() {
                    broadcasts.push(n.to_string());
                }
            }
        }
        for geo in comp.get("geoBroadcasts").and_then(Value::as_array).into_iter().flatten() {
            let n = text(geo.pointer("/media/shortName"));
            if !n.is_empty() {
                broadcasts.push(n);
            }
        }
        broadcasts.sort();
        broadcasts.dedup();
        let names = |side: &Value| {
            let mut list = vec![text(side.pointer("/team/shortDisplayName")), text(side.pointer("/team/name"))];
            list.retain(|n| !n.is_empty());
            list
        };
        out.push(Game {
            logos: GameLogos {
                league: league_logo.clone(),
                league_dark: league_logo_dark.clone(),
                home: picture(home.pointer("/team/logo")),
                home_dark: picture(home.pointer("/team/logoDark")),
                away: picture(away.pointer("/team/logo")),
                away_dark: picture(away.pointer("/team/logoDark")),
            },
            home_names: names(home),
            away_names: names(away),
            home_place: text(home.pointer("/team/location")),
            away_place: text(away.pointer("/team/location")),
            id: format!("espn:{}", text(event.get("id"))),
            league: league.clone(),
            home: text(home.pointer("/team/displayName")),
            away: text(away.pointer("/team/displayName")),
            home_score: text(home.get("score")),
            away_score: text(away.get("score")),
            state: match state {
                "in" => GameState::Live,
                "post" => GameState::Final,
                _ => GameState::Upcoming,
            },
            status: detail,
            start: parse_iso(&start).unwrap_or(0),
            broadcasts,
        });
    }
    out
}

pub fn parse_iso(s: &str) -> Option<i64> {
    if let Ok(t) = chrono::DateTime::parse_from_rfc3339(s) {
        return Some(t.timestamp());
    }
    // These feeds often leave out the seconds or the zone.
    for format in ["%Y-%m-%dT%H:%MZ", "%Y-%m-%dT%H:%M:%S", "%Y-%m-%d %H:%M:%S"] {
        if let Ok(t) = chrono::NaiveDateTime::parse_from_str(s, format) {
            return Some(t.and_utc().timestamp());
        }
    }
    None
}

pub fn parse_sportsdb(value: &Value) -> Vec<Game> {
    let mut out = Vec::new();
    for e in value.get("events").and_then(Value::as_array).into_iter().flatten() {
        let status = text(e.get("strStatus"));
        let upper = status.to_ascii_uppercase();
        let state = match upper.as_str() {
            "" | "NS" | "NOT STARTED" | "TBD" | "PST" | "POSTPONED" => GameState::Upcoming,
            "FT" | "AET" | "PEN" | "AOT" | "MATCH FINISHED" | "FINISHED" | "CANC" => GameState::Final,
            _ => GameState::Live,
        };
        let stamp = text(e.get("strTimestamp"));
        out.push(Game {
            id: format!("tsdb:{}", text(e.get("idEvent"))),
            league: text(e.get("strLeague")),
            home: text(e.get("strHomeTeam")),
            away: text(e.get("strAwayTeam")),
            home_score: text(e.get("intHomeScore")),
            away_score: text(e.get("intAwayScore")),
            state,
            status,
            start: parse_iso(&stamp).unwrap_or(0),
            broadcasts: Vec::new(),
            home_names: Vec::new(),
            away_names: Vec::new(),
            home_place: String::new(),
            away_place: String::new(),
            logos: GameLogos {
                league: picture(e.get("strLeagueBadge")),
                home: picture(e.get("strHomeTeamBadge")),
                away: picture(e.get("strAwayTeamBadge")),
                ..Default::default()
            },
        });
    }
    out
}

/// Days ahead to list. The scoreboard service only answers for one day at a time.
pub const DAYS_AHEAD: i64 = 7;

/// Puts games in display order and keeps one copy of each.
pub fn tidy(games: &mut Vec<Game>) {
    let mut seen = std::collections::HashSet::new();
    games.retain(|g| seen.insert(g.id.clone()));
    games.sort_by_key(|g| (g.state, g.start));
}

/// Updates the games already listed with newer scores, adding any new ones.
pub fn merge(current: &mut Vec<Game>, newer: Vec<Game>) {
    for game in newer {
        match current.iter_mut().find(|g| g.id == game.id) {
            Some(existing) => *existing = game,
            None => current.push(game),
        }
    }
    tidy(current);
}

/// Gets today's games, plus the coming days when `upcoming` is set.
/// A league that fails is reported, not fatal.
pub fn fetch(provider: &str, key: &str, leagues: &[String], upcoming: bool) -> (Vec<Game>, Vec<String>) {
    let mut games = Vec::new();
    let mut errors = Vec::new();
    let now = chrono::Utc::now();
    if provider == "thesportsdb" {
        let key = if key.trim().is_empty() { "3" } else { key.trim() };
        for sport in leagues {
            for day in 0..if upcoming { 3 } else { 1 } {
                let date = (now + chrono::Duration::days(day)).format("%Y-%m-%d");
                let url = format!(
                    "https://www.thesportsdb.com/api/v1/json/{}/eventsday.php?d={date}&s={}",
                    util::percent_encode(key),
                    util::percent_encode(sport)
                );
                match util::get_json(&url, &[]) {
                    Ok(v) => games.extend(parse_sportsdb(&v)),
                    Err(e) => errors.push(format!("{sport}: {e}")),
                }
            }
        }
    } else {
        for league in leagues {
            let base = format!("https://site.api.espn.com/apis/site/v2/sports/{league}/scoreboard");
            let mut urls = vec![base.clone()];
            if upcoming {
                for day in 1..=DAYS_AHEAD {
                    let date = (now + chrono::Duration::days(day)).format("%Y%m%d");
                    urls.push(format!("{base}?dates={date}&limit=300"));
                }
            }
            for url in urls {
                match util::get_json(&url, &[]) {
                    Ok(v) => games.extend(parse_espn(&v, league)),
                    Err(e) => errors.push(format!("{league}: {e}")),
                }
            }
        }
    }
    tidy(&mut games);
    errors.sort();
    errors.dedup();
    (games, errors)
}

/// A channel likely to be showing a game, and why it was picked.
#[derive(Clone, Debug, PartialEq)]
pub struct ChannelMatch {
    pub channel_key: String,
    pub channel_name: String,
    pub reason: String,
    pub score: u32,
}

fn tokens(text: &str) -> Vec<String> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(str::to_lowercase)
        .collect()
}

fn contains_run(haystack: &[String], needle: &[String]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

/// The last word of a team name ("Jazz"), unless it's too short or too common to identify a team.
fn team_short(team: &str) -> Option<String> {
    const COMMON: [&str; 10] = ["city", "united", "town", "county", "club", "state", "athletic", "rovers", "real", "sport"];
    let last = team.split_whitespace().last()?.to_lowercase();
    (last.len() >= 4 && !COMMON.contains(&last.as_str())).then_some(last)
}

fn has_words(haystack: &[String], words: &str) -> bool {
    contains_run(haystack, &tokens(words))
}

/// A listing counts only if it starts around kickoff, so replays and earlier shows don't match.
const KICKOFF_SLACK_SECONDS: i64 = 30 * 60;

/// Shows about a game rather than the game itself, going by their titles.
fn is_not_the_game(title: &[String]) -> bool {
    const WORDS: [&str; 9] = [
        "pregame", "postgame", "preview", "highlights", "recap", "replay", "countdown", "reaction", "encore",
    ];
    const PHRASES: [&str; 4] = ["pre game", "post game", "game today", "next game"];
    title.iter().any(|t| WORDS.contains(&t.as_str())) || PHRASES.iter().any(|p| has_words(title, p))
}

/// Whether some words name a team: its full name, one of its other names, or its nickname alone.
fn named_in(words: &[String], full: &str, names: &[String]) -> bool {
    (!full.is_empty() && has_words(words, full))
        || names.iter().any(|n| has_words(words, n) && team_short(n).is_some())
        || team_short(full).is_some_and(|w| words.contains(&w))
}

/// How sure a guide listing is that it's this game: both teams must be named in it.
fn listing_score(game: &Game, program: &Program) -> Option<u32> {
    if (program.start - game.start).abs() > KICKOFF_SLACK_SECONDS {
        return None;
    }
    let title = tokens(&program.title);
    if is_not_the_game(&title) {
        return None;
    }
    let description = tokens(&program.description);
    let in_title = |full: &str, names: &[String], place: &str| {
        named_in(&title, full, names) || (!place.is_empty() && has_words(&title, place))
    };
    let home_title = in_title(&game.home, &game.home_names, &game.home_place);
    let away_title = in_title(&game.away, &game.away_names, &game.away_place);
    if home_title && away_title {
        return Some(100);
    }
    let home = home_title || named_in(&description, &game.home, &game.home_names);
    let away = away_title || named_in(&description, &game.away, &game.away_names);
    (home && away).then_some(90)
}

/// Each league's names, as the data providers word them, and the words that mark its own group in a
/// playlist ("🏀 NBA League Pass", "🏒 NHL Center Ice", "⚽️ MLS Direct Kick").
const LEAGUE_GROUPS: [(&[&str], &[&str]); 12] = [
    (&["nfl", "national football league"], &["nfl", "sunday ticket"]),
    (&["ncaaf", "college football", "ncaa football"], &["college football", "ncaaf", "cfb"]),
    (&["nba", "national basketball association"], &["nba"]),
    (&["wnba"], &["wnba"]),
    (&["ncaam", "college basketball", "ncaa men s basketball"], &["college basketball", "ncaab", "ncaam"]),
    (&["mlb", "major league baseball"], &["mlb"]),
    (&["nhl", "national hockey league"], &["nhl", "center ice"]),
    (&["premier league", "epl"], &["epl", "premier league"]),
    (&["laliga", "la liga"], &["la liga", "laliga"]),
    (&["bundesliga"], &["bundesliga"]),
    (&["mls", "major league soccer"], &["mls", "direct kick"]),
    (&["champions league", "ucl"], &["uefa", "champions league", "ucl"]),
];

/// Whether a playlist group is the game's league's own group, going by its name.
pub fn league_group(game: &Game, group: &str) -> bool {
    let league = tokens(&game.league);
    let group = tokens(group);
    LEAGUE_GROUPS
        .iter()
        .filter(|(names, _)| names.iter().any(|n| has_words(&league, n)))
        .any(|(_, marks)| marks.iter().any(|m| has_words(&group, m)))
}

/// The game's number at its data provider, as event channels carry it at the end of their guide id
/// ("teamarr-event-401909989" for "espn:401909989").
fn event_id(game: &Game) -> Option<&str> {
    let id = game.id.strip_prefix("espn:")?;
    (!id.is_empty()).then_some(id)
}

fn has_event_id(game: &Game, channel: &Channel) -> bool {
    // A Dispatcharr channel's guide is matched by its number, so its own guide id is kept apart.
    event_id(game).is_some_and(|id| {
        [&channel.tvg_id, &channel.provider_tvg_id].into_iter().any(|tvg| {
            tvg == id || tvg.strip_suffix(id).is_some_and(|rest| rest.ends_with(['-', '_', '.', ':']))
        })
    })
}

/// A channel's name without a leading slot label ("NBA 01: ", "MLS 20 | ") or notes in brackets ("(Backup)").
fn bare_name(name: &str) -> String {
    let mut rest = name;
    for mark in [": ", " | "] {
        if let Some((_, after)) = rest.split_once(mark) {
            rest = after;
        }
    }
    let mut out = String::new();
    let mut depth = 0;
    for c in rest.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' => depth = (depth as i32 - 1).max(0) as usize,
            _ if depth == 0 => out.push(c),
            _ => {}
        }
    }
    out.trim().to_string()
}

/// Slot channels with nothing on them ("NBA 11: No Game Today", "MLS 20 | No Match Today").
fn is_empty_slot(name: &[String]) -> bool {
    ["no game", "no match", "no event", "no games"].iter().any(|p| has_words(name, p))
}

/// Whether a piece of a channel's name is one team: its full name, another of its names, its town (when
/// allowed), or a shortened full name ("Tottenham" for "Tottenham Hotspur").
fn is_team(words: &[String], full: &str, names: &[String], place: &str, with_place: bool) -> bool {
    const COMMON: [&str; 10] = ["city", "united", "town", "county", "club", "state", "athletic", "rovers", "real", "sport"];
    if words.is_empty() {
        return false;
    }
    let whole = |text: &str| !text.is_empty() && tokens(text) == words;
    if whole(full) || names.iter().any(|n| whole(n)) || (with_place && whole(place)) {
        return true;
    }
    if words.len() == 1 && (COMMON.contains(&words[0].as_str()) || words[0].len() < 4) {
        return false;
    }
    let full_words = tokens(full);
    (full_words.len() > words.len() && full_words.starts_with(words)) || team_short(full).is_some_and(|w| words == [w])
}

/// The two sides of an event channel's name ("Mavericks @ Celtics", "Arsenal vs Chelsea").
fn sides(name: &str) -> Option<(String, String)> {
    let lower = format!(" {} ", name.to_lowercase());
    for mark in [" @ ", " vs. ", " vs ", " v ", " at "] {
        if let Some((a, b)) = lower.split_once(mark) {
            return Some((a.trim().to_string(), b.trim().to_string()));
        }
    }
    None
}

/// An event channel's name names both teams of this game.
fn names_both_teams(game: &Game, name: &str) -> bool {
    let Some((a, b)) = sides(&bare_name(name)) else { return false };
    let (a, b) = (tokens(&a), tokens(&b));
    let home = |w: &[String]| is_team(w, &game.home, &game.home_names, &game.home_place, true);
    let away = |w: &[String]| is_team(w, &game.away, &game.away_names, &game.away_place, true);
    (away(&a) && home(&b)) || (home(&a) && away(&b))
}

/// Which team's own channel this is, by its name: home first.
fn team_feed(game: &Game, name: &str) -> Option<bool> {
    let words = tokens(&bare_name(name));
    if is_team(&words, &game.home, &game.home_names, &game.home_place, false) {
        Some(true)
    } else if is_team(&words, &game.away, &game.away_names, &game.away_place, false) {
        Some(false)
    } else {
        None
    }
}

/// A team channel's guide listing at kickoff that names the other team, so the channel really shows this game.
fn feed_listing<'a>(game: &Game, home: bool, list: &'a [Program]) -> Option<&'a Program> {
    let (other, names, place) = if home {
        (&game.away, &game.away_names, &game.away_place)
    } else {
        (&game.home, &game.home_names, &game.home_place)
    };
    list.iter().find(|p| {
        if (p.start - game.start).abs() > KICKOFF_SLACK_SECONDS {
            return false;
        }
        let title = tokens(&p.title);
        if is_not_the_game(&title) {
            return false;
        }
        let description = tokens(&p.description);
        named_in(&title, other, names)
            || (!place.is_empty() && has_words(&title, place))
            || named_in(&description, other, names)
    })
}

/// Whether a name alone can be trusted for this game: names like "Lakers @ Suns" come back at every meeting.
fn near_kickoff(game: &Game, now: i64) -> bool {
    game.state == GameState::Live || (now >= game.start - 12 * 3600 && now <= game.start + 6 * 3600)
}

/// The channels likely showing this game, best first:
///
/// | Score | Why |
/// |---|---|
/// | 200 | The person linked it to this game |
/// | 150 | In the league's own group, with the game's number in its guide id (an event channel) |
/// | 140 | In the league's own group, named for both teams (an event channel) |
/// | 120, 115 | In the league's own group, and its guide lists the game (in the title; or title or description) |
/// | 110 | In the league's own group, one team's channel, and its guide lists the game |
/// | 100, 90 | Any other group: an event channel, or its guide lists the game |
///
/// A team's channel or a network's local station doesn't carry every game, so its name alone never counts.
pub fn find_channels(
    game: &Game,
    channels: &[Channel],
    epg: &Epg,
    links: &BTreeMap<String, String>,
    now: i64,
) -> Vec<ChannelMatch> {
    let near = near_kickoff(game, now);
    let linked = links.get(&game.id);
    // Each match with what orders it within its score: backups last, then home before away, then number.
    let mut found: Vec<(ChannelMatch, bool, u8, u32)> = Vec::new();
    for channel in channels {
        let name_words = tokens(&channel.name);
        // An empty slot ("No Game Today") shows nothing, whatever its shared placeholder guide says,
        // unless the person linked it themselves.
        if is_empty_slot(&name_words) && linked != Some(&channel.key) {
            continue;
        }
        let in_league = league_group(game, &channel.group);
        let mut best: Option<(u32, String)> = None;
        let mut side = 0;
        let offer = |score: u32, reason: String, best: &mut Option<(u32, String)>| {
            if best.as_ref().map_or(true, |b| score > b.0) {
                *best = Some((score, reason));
            }
        };
        let label = |what: &str| format!("{}  ·  {what}", channel.group);

        if linked == Some(&channel.key) {
            offer(200, "You linked this channel".to_string(), &mut best);
        }
        if has_event_id(game, channel) {
            offer(if in_league { 150 } else { 100 }, label("Event channel"), &mut best);
        }
        if near && !is_not_the_game(&name_words) && names_both_teams(game, &channel.name) {
            offer(if in_league { 140 } else { 100 }, label("Event channel"), &mut best);
        }
        if let Some(list) = epg.for_channel(&channel.tvg_id, &channel.name) {
            for program in list {
                if let Some(score) = listing_score(game, program) {
                    let at = crate::app::clock_text(program.start);
                    let what = format!("{}  ·  {at}", program.title);
                    match (in_league, score) {
                        (true, 100) => offer(120, label(&what), &mut best),
                        (true, _) => offer(115, label(&what), &mut best),
                        (false, s) => offer(s, what, &mut best),
                    }
                }
            }
            if in_league {
                if let Some(home) = team_feed(game, &channel.name) {
                    if let Some(program) = feed_listing(game, home, list) {
                        let team = if home { &game.home } else { &game.away };
                        offer(110, label(&format!("{team} feed  ·  {}", program.title)), &mut best);
                        side = u8::from(!home);
                    }
                }
            }
        }
        if let Some((score, reason)) = best {
            let backup = name_words.iter().any(|w| w == "backup");
            let side = if score == 110 { side } else { 0 };
            found.push((
                ChannelMatch { channel_key: channel.key.clone(), channel_name: channel.name.clone(), reason, score },
                backup,
                side,
                channel.number,
            ));
        }
    }
    found.sort_by(|a, b| {
        b.0.score
            .cmp(&a.0.score)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
            .then_with(|| a.0.channel_name.cmp(&b.0.channel_name))
    });
    found.truncate(500);
    found.into_iter().map(|f| f.0).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn espn_sample() -> Value {
        json!({"leagues":[{"abbreviation":"NBA","logos":[
             {"href":"https://logos.example/nba.png","rel":["full","default"]},
             {"href":"https://logos.example/nba-dark.png","rel":["full","dark"]}]}],
           "events":[{"id":"1","date":"2026-10-31T19:00Z",
          "competitions":[{"competitors":[
             {"homeAway":"home","score":"90","team":{"displayName":"Utah Jazz","logo":"https://logos.example/uta.png","logoDark":"https://logos.example/uta-dark.png"}},
             {"homeAway":"away","score":"88","team":{"displayName":"Portland Trail Blazers","logo":"C:\\not-a-web-address.png"}}],
           "status":{"type":{"state":"in","shortDetail":"Q4 2:10"}},
           "broadcasts":[{"market":"home","names":["KJZZ-TV","ESPN"]}],
           "geoBroadcasts":[{"media":{"shortName":"KUNP 16"}}]}]}]})
    }

    #[test]
    fn reads_a_scoreboard() {
        let games = parse_espn(&espn_sample(), "x");
        assert_eq!(games.len(), 1);
        let g = &games[0];
        assert_eq!(g.league, "NBA");
        assert_eq!(g.home, "Utah Jazz");
        assert_eq!(g.away_score, "88");
        assert_eq!(g.state, GameState::Live);
        assert!(g.broadcasts.contains(&"KUNP 16".to_string()));
        assert!(g.start > 0);
    }

    #[test]
    fn reads_team_and_league_logos_and_only_web_addresses() {
        let g = parse_espn(&espn_sample(), "x").remove(0);
        assert_eq!(g.logos.league, "https://logos.example/nba.png");
        assert_eq!(g.logos.league_dark, "https://logos.example/nba-dark.png");
        assert_eq!(g.logos.home, "https://logos.example/uta.png");
        assert_eq!(g.logos.home_dark, "https://logos.example/uta-dark.png");
        assert_eq!(g.logos.away, "");
    }

    fn channel(key: &str, name: &str, tvg: &str) -> Channel {
        Channel { key: key.into(), name: name.into(), tvg_id: tvg.into(), ..Default::default() }
    }

    fn listing(start: i64, title: &str, description: &str) -> Program {
        Program { start, stop: start + 10_800, title: title.into(), description: description.into() }
    }

    fn matches_for(game: &Game, programs: Vec<(&str, Program)>) -> Vec<String> {
        let mut epg = Epg::default();
        let mut channels = Vec::new();
        for (id, program) in programs {
            std::sync::Arc::make_mut(epg.programs.entry(id.to_string()).or_default()).push(program);
            channels.push(channel(id, id, id));
        }
        find_channels(game, &channels, &epg, &BTreeMap::new(), game.start).into_iter().map(|m| m.channel_key).collect()
    }

    #[test]
    fn only_guide_listings_of_this_game_count() {
        let game = parse_espn(&espn_sample(), "x").remove(0);
        let at = game.start;
        let found = matches_for(&game, vec![
            ("in_title", listing(at - 600, "NBA: Trail Blazers at Jazz", "")),
            // The real guide's wording: a general title, with the teams in the description.
            ("in_description", listing(at, "NBA Basketball", "The Utah Jazz host the Portland Trail Blazers.")),
            // A channel with the network's name, but nothing in its guide about this game.
            ("ESPN", listing(at, "SportsCenter", "The day's headlines.")),
            ("one_team", listing(at, "NBA Basketball", "The Utah Jazz host the Denver Nuggets.")),
            ("pregame", listing(at, "Pregame Show", "The Utah Jazz host the Portland Trail Blazers.")),
            ("no_game", listing(at, "No Utah Jazz Game Today", "Next game: vs Portland Trail Blazers")),
            ("replay_later", listing(at + 20_000, "NBA Basketball", "The Utah Jazz host the Portland Trail Blazers.")),
            ("earlier_block", listing(at - 3_600, "NBA Basketball", "The Utah Jazz host the Portland Trail Blazers.")),
        ]);
        assert_eq!(found, vec!["in_title", "in_description"]);
    }

    #[test]
    fn a_team_can_be_found_by_its_other_names() {
        let mut game = parse_espn(&espn_sample(), "x").remove(0);
        game.home_place = "Notre Dame".into();
        game.away_place = "Villanova".into();
        game.home = "Notre Dame Fighting Irish".into();
        game.away = "Villanova Wildcats".into();
        let at = game.start;
        let found = matches_for(&game, vec![
            ("places_in_title", listing(at, "College Basketball: Notre Dame vs. Villanova", "")),
            ("places_only_in_description", listing(at, "News", "From Notre Dame to Villanova, the day's stories.")),
        ]);
        assert_eq!(found, vec!["places_in_title"]);
    }

    #[test]
    fn a_channel_the_person_linked_is_kept() {
        let game = parse_espn(&espn_sample(), "x").remove(0);
        let mut links = BTreeMap::new();
        links.insert(game.id.clone(), "mine".to_string());
        // A link saved for a network no longer brings that network along.
        links.insert("ESPN".to_string(), "network".to_string());
        let channels = vec![channel("mine", "My Local", ""), channel("network", "Network", "")];
        let found = find_channels(&game, &channels, &Epg::default(), &links, game.start);
        let keys: Vec<&str> = found.iter().map(|m| m.channel_key.as_str()).collect();
        assert_eq!(keys, vec!["mine"]);
    }

    #[test]
    fn newer_scores_replace_older_ones_without_losing_other_games() {
        let mut current = parse_espn(&espn_sample(), "x");
        let mut later = current[0].clone();
        later.id = "espn:2".into();
        later.state = GameState::Upcoming;
        current.push(later);
        let mut newer = current[0].clone();
        newer.home_score = "95".into();
        merge(&mut current, vec![newer]);
        assert_eq!(current.len(), 2);
        assert_eq!(current[0].home_score, "95");
        assert_eq!(current[1].id, "espn:2");
    }

    #[test]
    fn common_words_in_a_title_dont_count_as_a_match() {
        let game = Game {
            id: "g".into(),
            league: "L".into(),
            home: "North City".into(),
            away: "South Bay".into(),
            home_score: String::new(),
            away_score: String::new(),
            state: GameState::Upcoming,
            status: String::new(),
            start: 1000,
            broadcasts: vec![],
            home_names: vec![],
            away_names: vec![],
            home_place: String::new(),
            away_place: String::new(),
            logos: GameLogos::default(),
        };
        let mut epg = Epg::default();
        epg.programs.insert(
            "x".into(),
            vec![Program { start: 900, stop: 2000, title: "City Lights".into(), description: String::new() }].into(),
        );
        let found = find_channels(&game, &[channel("c", "Films", "x")], &epg, &BTreeMap::new(), game.start);
        assert!(found.is_empty());
    }

    /// Tries the matching on a real guide. Its login stays in environment variables.
    #[test]
    #[ignore]
    fn live_guide_matches() {
        let (Ok(host), Ok(user), Ok(pass)) = (
            std::env::var("CB_XTREAM_HOST"),
            std::env::var("CB_XTREAM_USER"),
            std::env::var("CB_XTREAM_PASS"),
        ) else {
            println!("no test account set, skipped");
            return;
        };
        let url = format!("{host}/xmltv.php?username={user}&password={pass}");
        let epg = crate::epg::fetch(&url, 1).unwrap();
        let channels: Vec<Channel> = epg.programs.keys().map(|id| channel(id, id, id)).collect();
        let leagues: Vec<String> = ["football/nfl", "basketball/nba", "soccer/eng.1", "hockey/nhl", "football/college-football"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let (games, _) = fetch("espn", "", &leagues, true);
        let mut with = 0;
        for game in games.iter().filter(|g| g.state != GameState::Final).take(24) {
            let found = find_channels(game, &channels, &epg, &BTreeMap::new(), crate::util::now_ts());
            with += usize::from(!found.is_empty());
            let sample = found.first().map(|m| m.reason.clone()).unwrap_or_default();
            println!("{} at {} ({}): {} channels  {sample}", game.away, game.home, game.league, found.len());
        }
        println!("{with} games had channels");
    }

    /// Asks the real public service. Run on request with `cargo test -- --ignored`.
    #[test]
    #[ignore]
    fn live_scoreboard_can_be_read() {
        let leagues = ["basketball/nba".to_string()];
        let (games, errors) = fetch("espn", "", &leagues, true);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(!games.is_empty());
        assert!(games.iter().all(|g| !g.home.is_empty() && g.start > 0));
        assert!(games.iter().any(|g| g.state == GameState::Upcoming));
        let (today, errors) = fetch("espn", "", &leagues, false);
        assert!(errors.is_empty(), "{errors:?}");
        assert!(today.len() <= games.len());
    }

    #[test]
    fn reads_the_second_provider() {
        let v = json!({"events":[{"idEvent":"9","strLeague":"Serie A","strHomeTeam":"A","strAwayTeam":"B",
            "intHomeScore":null,"intAwayScore":null,"strStatus":"NS","strTimestamp":"2030-01-01T18:00:00",
            "strHomeTeamBadge":"https://logos.example/a.png"}]});
        let games = parse_sportsdb(&v);
        assert_eq!(games[0].state, GameState::Upcoming);
        assert_eq!(games[0].logos.home, "https://logos.example/a.png");
        assert!(games[0].start > 0);
    }

    // --- League groups, event channels and team feeds, named as playlists commonly name them ---

    fn nba_game() -> Game {
        let mut g = parse_espn(&espn_sample(), "x").remove(0);
        g.id = "espn:401909989".into();
        g.home = "Boston Celtics".into();
        g.home_names = vec!["Celtics".into()];
        g.home_place = "Boston".into();
        g.away = "Dallas Mavericks".into();
        g.away_names = vec!["Mavericks".into()];
        g.away_place = "Dallas".into();
        g.state = GameState::Upcoming;
        g
    }

    fn in_group(key: &str, name: &str, tvg: &str, group: &str, number: u32) -> Channel {
        Channel { key: key.into(), name: name.into(), tvg_id: tvg.into(), group: group.into(), number, ..Default::default() }
    }

    fn keys(found: &[ChannelMatch]) -> Vec<&str> {
        found.iter().map(|m| m.channel_key.as_str()).collect()
    }

    #[test]
    fn league_groups_are_known_by_their_names() {
        let mut g = nba_game();
        assert!(league_group(&g, "🏀 NBA League Pass"));
        assert!(!league_group(&g, "🏀 WNBA League Pass"));
        assert!(!league_group(&g, "🏈 Sport Networks"));
        g.league = "NHL".into();
        assert!(league_group(&g, "🏒 NHL Center Ice"));
        g.league = "Premier League".into();
        assert!(league_group(&g, "⚽️ EPL Premier League"));
        g.league = "English Premier League".into();
        assert!(league_group(&g, "⚽️ EPL Premier League"));
        g.league = "MLB".into();
        assert!(league_group(&g, "⚾️ MLB.tv"));
        assert!(!league_group(&g, "⚾️ MILB.tv"));
        g.league = "NCAAM".into();
        assert!(league_group(&g, "🏟️ College Basketball"));
        g.league = "MLS".into();
        assert!(league_group(&g, "⚽️ MLS Direct Kick"));
        g.league = "NFL".into();
        assert!(league_group(&g, "🏈 NFL Sunday Ticket"));
    }

    #[test]
    fn event_channels_in_the_league_group_come_first() {
        let game = nba_game();
        let at = game.start;
        let nba = "🏀 NBA League Pass";
        let channels = vec![
            in_group("espn", "ESPN", "espn", "🏈 Sport Networks", 30),
            in_group("backup", "Mavericks @ Celtics (Backup)", "teamarr-event-401909989", nba, 7508),
            in_group("main", "Mavericks @ Celtics", "", nba, 7506),
            in_group("slot", "Replay 9", "teamarr-event-401909989", nba, 7577),
            in_group("empty", "NBA 11: No Game Today", "dsx-dummy-nba", nba, 7513),
            in_group("ppv", "Mavericks @ Celtics", "", "⚽️ Sports PPV", 9000),
            in_group("other_game", "Lakers @ Suns", "teamarr-event-401909986", nba, 7502),
        ];
        let mut epg = Epg::default();
        epg.programs.insert("espn".into(), vec![listing(at, "NBA: Mavericks at Celtics", "")].into());
        epg.programs.insert("dsx-dummy-nba".into(), vec![listing(at, "NBA: Mavericks at Celtics", "")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        // The id beats the name, a backup goes after the others with the same evidence, an empty slot is
        // left out even though its shared guide lists the game, and every league-group channel
        // comes before any other group's.
        assert_eq!(keys(&found), vec!["slot", "backup", "main", "espn", "ppv"]);
        assert!(found[0].reason.starts_with("🏀 NBA League Pass"));
    }

    #[test]
    fn an_event_name_alone_counts_only_near_kickoff() {
        let game = nba_game();
        let channels = vec![in_group("main", "Mavericks @ Celtics", "", "🏀 NBA League Pass", 1)];
        let epg = Epg::default();
        assert_eq!(find_channels(&game, &channels, &epg, &BTreeMap::new(), game.start - 3600).len(), 1);
        assert!(find_channels(&game, &channels, &epg, &BTreeMap::new(), game.start - 6 * 86_400).is_empty());
    }

    #[test]
    fn team_channels_need_their_guide_to_show_the_game() {
        let mut game = nba_game();
        game.league = "NHL".into();
        game.home = "Buffalo Sabres".into();
        game.home_names = vec!["Sabres".into()];
        game.home_place = "Buffalo".into();
        game.away = "Boston Bruins".into();
        game.away_names = vec!["Bruins".into()];
        game.away_place = "Boston".into();
        let at = game.start;
        let nhl = "🏒 NHL Center Ice";
        let channels = vec![
            in_group("bruins", "Boston Bruins", "BostonBruins.nhl", nhl, 7650),
            in_group("sabres", "Buffalo Sabres", "BuffaloSabres.nhl", nhl, 7651),
            in_group("flames", "Calgary Flames", "CalgaryFlames.nhl", nhl, 7652),
        ];
        let mut epg = Epg::default();
        epg.programs.insert("BostonBruins.nhl".into(), vec![listing(at, "NHL Hockey", "Bruins visit the Buffalo Sabres.")].into());
        epg.programs.insert("BuffaloSabres.nhl".into(), vec![listing(at, "Sabres Hockey", "Buffalo hosts Boston.")].into());
        epg.programs.insert("CalgaryFlames.nhl".into(), vec![listing(at, "Flames Hockey", "Calgary hosts Edmonton.")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        // Home first. The Sabres' listing names Boston only by its town, which counts in a title only.
        assert_eq!(keys(&found), vec!["bruins"]);
        epg.programs.insert("BuffaloSabres.nhl".into(), vec![listing(at, "Bruins at Sabres", "")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        assert_eq!(keys(&found)[0], "sabres", "both teams in the title is a guide listing: 120");
        // With no listing at kickoff, a team's channel isn't listed at all.
        epg.programs.insert("BostonBruins.nhl".into(), vec![listing(at + 86_400, "NHL Hockey", "Bruins visit the Buffalo Sabres.")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        assert_eq!(keys(&found), vec!["sabres"]);
    }

    #[test]
    fn a_shortened_team_name_is_still_its_channel() {
        let mut game = nba_game();
        game.league = "Premier League".into();
        game.home = "Tottenham Hotspur".into();
        game.home_names = vec!["Spurs".into()];
        game.home_place = "Tottenham".into();
        game.away = "Arsenal".into();
        game.away_names = vec![];
        game.away_place = "Arsenal".into();
        let at = game.start;
        let channels = vec![in_group("spurs", "Tottenham", "TottenhamHotspur.epl", "⚽️ EPL Premier League", 8869)];
        let mut epg = Epg::default();
        epg.programs.insert("TottenhamHotspur.epl".into(), vec![listing(at, "Premier League", "The north London derby against Arsenal.")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        assert_eq!(found[0].score, 110);
    }

    #[test]
    fn local_stations_are_listed_only_when_their_guide_shows_the_game() {
        let mut game = nba_game();
        game.league = "NFL".into();
        game.home = "Pittsburgh Steelers".into();
        game.home_names = vec!["Steelers".into()];
        game.home_place = "Pittsburgh".into();
        game.away = "Baltimore Ravens".into();
        game.away_names = vec!["Ravens".into()];
        game.away_place = "Baltimore".into();
        game.broadcasts = vec!["CBS".into()];
        let at = game.start;
        let ticket = "🏈 NFL Sunday Ticket";
        let channels = vec![
            in_group("cbs_pit", "CBS (Pittsburgh)", "kdka.us", ticket, 4896),
            in_group("fox_pit", "FOX (Pittsburgh)", "wpgh.us", ticket, 4895),
            in_group("espn", "ESPN", "espn", "🏈 Sport Networks", 30),
        ];
        let mut epg = Epg::default();
        epg.programs.insert("kdka.us".into(), vec![listing(at, "NFL Football: Ravens at Steelers", "")].into());
        epg.programs.insert("wpgh.us".into(), vec![listing(at, "NFL Football: Bengals at Browns", "")].into());
        epg.programs.insert("espn".into(), vec![listing(at, "NFL Football: Ravens at Steelers", "")].into());
        let found = find_channels(&game, &channels, &epg, &BTreeMap::new(), at);
        assert_eq!(keys(&found), vec!["cbs_pit", "espn"]);
    }

    #[test]
    fn a_linked_channel_beats_everything() {
        let game = nba_game();
        let channels = vec![
            in_group("event", "Mavericks @ Celtics", "teamarr-event-401909989", "🏀 NBA League Pass", 1),
            in_group("mine", "My Local", "", "📡 Locals", 2),
        ];
        let mut links = BTreeMap::new();
        links.insert(game.id.clone(), "mine".to_string());
        let found = find_channels(&game, &channels, &Epg::default(), &links, game.start);
        assert_eq!(keys(&found), vec!["mine", "event"]);
    }

    #[test]
    fn college_event_names_use_the_schools() {
        let mut game = nba_game();
        game.league = "NCAAM".into();
        game.id = "espn:1".into();
        game.home = "St. John's Red Storm".into();
        game.home_names = vec!["St John's".into(), "Red Storm".into()];
        game.home_place = "St. John's".into();
        game.away = "Syracuse Orange".into();
        game.away_names = vec!["Syracuse".into(), "Orange".into()];
        game.away_place = "Syracuse".into();
        let channels = vec![in_group("e", "Syracuse @ St. John's", "", "🏟️ College Basketball", 7807)];
        let found = find_channels(&game, &channels, &Epg::default(), &BTreeMap::new(), game.start);
        assert_eq!(found.first().map(|m| m.score), Some(140));
    }

}
