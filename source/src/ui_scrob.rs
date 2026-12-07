//! Watch sync with scrob: signing this TV in with a code, testing the connection, and telling the sender what
//! VOD plays and what's marked watched. The network side is in `scrob`.
//!
//! What's played is sent from a minute in: at the start, every minute while playing, on pause, and on stopping
//! (as a pause, so scrob doesn't count a half-watched film as watched once its running time has passed). Past
//! 92% it's sent as finished. When Android stops the app, the pause goes straight from Android's call, since the
//! screen may not draw again until the app returns.

use crate::app::*;
use crate::model::*;
use crate::scrob;
use crate::theme::{self, Theme};
use crate::tv;
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding, Vec2};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The sign-in window while it's showing: the code, where to enter it, and the waiting that can be cancelled.
pub struct ScrobSignIn {
    pub id: u64,
    pub code: Option<scrob::DeviceCode>,
    pub qr: Option<(usize, Vec<bool>)>,
    pub cancel: Arc<AtomicBool>,
    pub error: String,
    /// False on the frame it opens, so the OK that opened it doesn't also close it.
    pub shown: bool,
}

/// What's playing, as scrob has been told.
pub struct ScrobPlay {
    pub key: String,
    pub title: scrob::Title,
    pub seconds: i64,
    pub sent: Option<scrob::PlayState>,
    pub sent_at: f64,
}

/// How often recommendations are read.
const ROWS_EVERY: i64 = 1800;

/// How often scrob's Continue watching is read: often while VOD shows, now and then otherwise.
const PULL_ON_VOD: i64 = 300;
const PULL_ELSEWHERE: i64 = 1800;

/// Under a minute in doesn't count as started, as for Continue watching.
const STARTED_SECONDS: i64 = 60;
/// How often progress is sent while playing.
const PROGRESS_EVERY: f64 = 60.0;
/// The most events kept waiting, so a server away for weeks can't fill the store.
const OUTBOX_LIMIT: usize = 500;

static STOP_EVENT: std::sync::Mutex<Option<scrob::Queued>> = std::sync::Mutex::new(None);

impl App {
    fn scrob_configured(&self) -> bool {
        self.store.scrob.is_some() || !self.opt("scrob_key").trim().is_empty()
    }

    /// Once a second: starts the sender, gives it the current sign-in, and notices playback that stopped.
    pub fn scrob_tick(&mut self) {
        if self.scrob_tx.is_none() {
            let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
            let sender = scrob::spawn_sender(move |report| {
                let _ = tx.send(JobResult::Scrob(report));
                ctx.request_repaint();
            });
            for queued in &self.store.scrob_outbox {
                let _ = sender.send(scrob::Msg::Send(queued.clone()));
            }
            let stop_sender = sender.clone();
            tv::on_stop(move || {
                if let Some(event) = STOP_EVENT.lock().ok().and_then(|mut e| e.take()) {
                    let _ = stop_sender.send(scrob::Msg::Send(event));
                }
            });
            self.scrob_tx = Some(sender);
        }
        let auth = self.scrob_auth();
        let signature = auth.as_ref().map(|a| format!("{}|{}|{}", a.base, a.api_key, a.session.as_ref().map(|s| s.access.as_str()).unwrap_or(""))).unwrap_or_default();
        if signature != self.scrob_auth_sent {
            self.scrob_auth_sent = signature;
            if let Some(tx) = &self.scrob_tx {
                let _ = tx.send(scrob::Msg::Auth(auth));
            }
        }
        if self.scrob_play.is_some() && self.od_now().is_none() {
            self.scrob_stopped();
        }
        self.scrob_list_changes();
        let want_rows = self.scrob_configured() && self.flag("scrob_recs");
        if !want_rows {
            // Turned back on, they're read again at once.
            self.scrob_rows.clear();
            self.scrob_rows_at = 0;
        }
        if want_rows && util::now_ts() - self.scrob_rows_at >= ROWS_EVERY {
            self.scrob_suggest();
        }
        let every = if self.screen == Screen::OnDemand { PULL_ON_VOD } else { PULL_ELSEWHERE };
        if self.scrob_configured() && !self.scrob_pulling && util::now_ts() - self.scrob_pulled_at >= every {
            self.scrob_pull();
        }
    }

    /// Reads the recommendation rows.
    pub fn scrob_suggest(&mut self) {
        let Some(mut auth) = self.scrob_auth() else { return };
        self.scrob_rows_at = util::now_ts();
        let mut cache = self.scrob_imdb.clone();
        self.spawn(move || {
            let (result, session) = match scrob::fetch_suggestions(&mut auth, &mut cache) {
                Ok((rows, session)) => (Ok(rows), session),
                Err(e) => (Err(e), None),
            };
            JobResult::ScrobRows { result, session, cache }
        });
    }

    pub fn scrob_rows_arrived(&mut self, result: Result<Vec<scrob::Suggested>, String>, session: Option<scrob::Session>, cache: std::collections::HashMap<String, String>) {
        if let Some(session) = session {
            self.store.scrob = Some(session);
            self.mark_dirty();
        }
        self.scrob_imdb = cache;
        let Ok(rows) = result else { return };
        if !self.flag("scrob_recs") {
            return;
        }
        let index = self.vod_index();
        let provider = |movie: bool, tmdb: u64| {
            let kind = if movie { VodKind::Movie } else { VodKind::Show };
            index.find(kind, Some(tmdb), "", None).into_iter().next()
        };
        self.scrob_rows = rows
            .into_iter()
            .map(|row| (row.heading, Arc::new(row.titles.iter().filter_map(|l| item_from_listed(l, &provider)).collect::<Vec<_>>())))
            .filter(|(_, items)| !items.is_empty())
            .collect();
    }

    /// Reads scrob's Continue watching, to merge into this TV's.
    pub fn scrob_pull(&mut self) {
        let Some(mut auth) = self.scrob_auth() else { return };
        self.scrob_pulling = true;
        self.scrob_pulled_at = util::now_ts();
        self.spawn(move || match scrob::fetch_continue(&mut auth) {
            Ok((list, session)) => {
                // The watchlist too; if it can't be read, My list is left as it is this time.
                let (listed, session) = match scrob::fetch_watchlist(&mut auth) {
                    Ok((listed, fresh)) => (Some(listed), fresh.or(session)),
                    Err(_) => (None, session.or(auth.session.clone())),
                };
                JobResult::ScrobContinue { result: Ok((list, listed)), session }
            }
            Err(e) => JobResult::ScrobContinue { result: Err(e), session: None },
        });
    }

    pub fn scrob_continue_arrived(&mut self, result: Result<(Vec<scrob::Remote>, Option<Vec<scrob::Listed>>), String>, session: Option<scrob::Session>) {
        self.scrob_pulling = false;
        if let Some(session) = session {
            self.store.scrob = Some(session);
            self.mark_dirty();
        }
        let (remotes, listed) = match result {
            Ok(both) => both,
            Err(e) => {
                self.scrob_status = format!("Couldn't read Continue watching: {e}");
                return;
            }
        };
        let index = self.vod_index();
        let pending: std::collections::HashSet<String> = self.store.scrob_outbox.iter().map(|q| q.event.title_item().to_string()).collect();
        let provider = |movie: bool, tmdb: u64| {
            let kind = if movie { VodKind::Movie } else { VodKind::Show };
            index.find(kind, Some(tmdb), "", None).into_iter().next()
        };
        if merge_continue(&mut self.store.continue_watching, &remotes, &provider, &pending) {
            self.store_dirty = true;
        }
        if let Some(listed) = listed {
            // Changes made here and not yet noticed go first, so the merge doesn't undo them.
            self.scrob_list_changes();
            let pending: std::collections::HashSet<String> = self.store.scrob_outbox.iter().filter(|q| matches!(q.event, scrob::Event::List { .. })).map(|q| q.event.title_item().to_string()).collect();
            let (changed, push) = merge_list(&mut self.store.my_list, &listed, &provider, &pending, &mut self.store.scrob_list_seen);
            for item in push {
                let title = Self::scrob_title(&item, "", 0);
                self.scrob_enqueue(scrob::Event::List { title, on: true });
            }
            self.scrob_list_copy = Some(self.store.my_list.clone());
            if changed {
                self.mark_dirty();
            }
            self.store_dirty = true;
        }
    }

    /// Sends titles added to or removed from My list here since the last look.
    pub fn scrob_list_changes(&mut self) {
        if !self.scrob_configured() {
            self.scrob_list_copy = None;
            return;
        }
        let Some(before) = self.scrob_list_copy.take() else {
            self.scrob_list_copy = Some(self.store.my_list.clone());
            return;
        };
        let now = self.store.my_list.clone();
        for item in now.iter().filter(|i| !before.iter().any(|b| b.id == i.id)) {
            let title = Self::scrob_title(item, "", 0);
            self.scrob_enqueue(scrob::Event::List { title, on: true });
        }
        for item in before.iter().filter(|b| !now.iter().any(|i| i.id == b.id)) {
            let title = Self::scrob_title(item, "", 0);
            self.scrob_enqueue(scrob::Event::List { title, on: false });
        }
        self.scrob_list_copy = Some(now);
    }

    /// A movie or episode as scrob is told about it.
    pub fn scrob_title(item: &VodItem, video: &str, duration_ms: i64) -> scrob::Title {
        let movie = item.kind == VodKind::Movie;
        let (name, year) = crate::vodmatch::clean_title(&item.title);
        let (mut season, mut episode) = (0, 0);
        if !movie {
            // An episode's id ends in ":season:episode" ("tt0903747:1:2", "prov:1:2").
            let parts: Vec<&str> = video.rsplit(':').take(2).collect();
            if let (Some(e), Some(s)) = (parts.first().and_then(|p| p.parse().ok()), parts.get(1).and_then(|p| p.parse().ok())) {
                (season, episode) = (s, e);
            }
        }
        scrob::Title {
            item: item.id.clone(),
            movie,
            tmdb: item.tmdb_id,
            imdb: if item.id.starts_with("tt") { item.id.clone() } else { String::new() },
            name: if name.is_empty() { item.title.clone() } else { name },
            year: year.or_else(|| crate::vodmatch::year_of(&item.year)),
            season,
            episode,
            runtime: (duration_ms / 60_000).max(0) as u32,
        }
    }

    fn scrob_enqueue(&mut self, event: scrob::Event) {
        if !self.scrob_configured() {
            return;
        }
        let id = util::now_ts() as u64 * 1000 + self.next_token() % 1000;
        let queued = scrob::Queued { id, at: util::now_ts(), event };
        scrob::coalesce(&mut self.store.scrob_outbox, &queued);
        self.store.scrob_outbox.push(queued.clone());
        if self.store.scrob_outbox.len() > OUTBOX_LIMIT {
            let extra = self.store.scrob_outbox.len() - OUTBOX_LIMIT;
            self.store.scrob_outbox.drain(..extra);
        }
        if let Some(tx) = &self.scrob_tx {
            let _ = tx.send(scrob::Msg::Send(queued));
        }
        self.store_dirty = true;
    }

    /// Called with each player status while a VOD title plays.
    pub fn scrob_track(&mut self, playing: &crate::ui_vodplayer::OdPlaying, status: &tv::VideoStatus, now: f64) {
        if !self.scrob_configured() || status.duration_ms <= 0 {
            return;
        }
        let title = Self::scrob_title(&playing.item, &playing.video, status.duration_ms);
        let key = title.key();
        if self.scrob_play.as_ref().is_some_and(|p| p.key != key) {
            self.scrob_stopped();
        }
        let play = self.scrob_play.get_or_insert_with(|| ScrobPlay { key, title: title.clone(), seconds: 0, sent: None, sent_at: 0.0 });
        if play.sent == Some(scrob::PlayState::Finished) {
            return;
        }
        let ended = status.state == tv::VideoState::Ended && status.position_ms >= status.duration_ms - 15_000;
        let position = if ended { status.duration_ms } else { status.position_ms };
        play.seconds = position / 1000;
        play.title.runtime = title.runtime;
        let state = if crate::ui_continue::is_finished(position, status.duration_ms) {
            scrob::PlayState::Finished
        } else if status.paused {
            scrob::PlayState::Paused
        } else {
            scrob::PlayState::Playing
        };
        if play.seconds < STARTED_SECONDS && state != scrob::PlayState::Finished {
            return;
        }
        let due = play.sent != Some(state) || (state == scrob::PlayState::Playing && now - play.sent_at >= PROGRESS_EVERY);
        if !due {
            return;
        }
        play.sent = Some(state);
        play.sent_at = now;
        let event = scrob::Event::Play { title: play.title.clone(), seconds: play.seconds, state };
        // What to send if Android stops the app before the next status.
        let stop = (state != scrob::PlayState::Finished).then(|| scrob::Queued {
            id: util::now_ts() as u64 * 1000 + 999,
            at: util::now_ts(),
            event: scrob::Event::Play { title: play.title.clone(), seconds: play.seconds, state: scrob::PlayState::Paused },
        });
        if let Ok(mut slot) = STOP_EVENT.lock() {
            *slot = stop;
        }
        self.scrob_enqueue(event);
    }

    /// Playback ended part way (left the player, another title, the app closing): scrob is told it's paused there.
    pub fn scrob_stopped(&mut self) {
        if let Ok(mut slot) = STOP_EVENT.lock() {
            *slot = None;
        }
        let Some(play) = self.scrob_play.take() else { return };
        if play.sent.is_some() && play.sent != Some(scrob::PlayState::Finished) && play.sent != Some(scrob::PlayState::Paused) {
            self.scrob_enqueue(scrob::Event::Play { title: play.title, seconds: play.seconds, state: scrob::PlayState::Paused });
        }
    }

    /// A movie or episode marked watched or unwatched by hand.
    pub fn scrob_watched(&mut self, item: &VodItem, video: &str, on: bool) {
        let title = Self::scrob_title(item, video, 0);
        self.scrob_enqueue(scrob::Event::Watched { title, on });
    }

    pub fn scrob_report(&mut self, report: scrob::Report) {
        match report {
            scrob::Report::Done(id) => {
                // A My list change scrob has taken counts as seen there, so a removal made there before the next
                // check is honoured here, and isn't taken for a title only this TV has.
                if let Some(scrob::Event::List { title, on }) = self.store.scrob_outbox.iter().find(|q| q.id == id).map(|q| q.event.clone()) {
                    let imdb = if title.imdb.is_empty() { title.item.clone() } else { title.imdb.clone() };
                    for mark in list_marks(title.movie, title.tmdb, &imdb) {
                        if on {
                            self.store.scrob_list_seen.insert(mark);
                        } else {
                            self.store.scrob_list_seen.remove(&mark);
                        }
                    }
                }
                let before = self.store.scrob_outbox.len();
                self.store.scrob_outbox.retain(|q| q.id != id);
                if self.store.scrob_outbox.len() != before {
                    self.store_dirty = true;
                }
            }
            scrob::Report::Session(session) => {
                self.store.scrob = Some(session);
                self.mark_dirty();
            }
            scrob::Report::Status(text) => self.scrob_status = text,
        }
    }

    /// The server and sign-in Settings has, for the network calls.
    pub fn scrob_auth(&self) -> Option<scrob::Auth> {
        let base = scrob::server_url(&self.opt("scrob_url")).ok()?;
        let auth = scrob::Auth { base, session: self.store.scrob.clone(), api_key: self.opt("scrob_key") };
        (auth.session.is_some() || !auth.api_key.trim().is_empty()).then_some(auth)
    }

    /// Asks the server for a code and shows it; a background thread then waits for the person to approve it.
    pub fn scrob_sign_in(&mut self) {
        let base = match scrob::server_url(&self.opt("scrob_url")) {
            Ok(base) => base,
            Err(e) => {
                self.scrob_status = capitalize(&e);
                return;
            }
        };
        if self.offline {
            return;
        }
        if let Some(old) = self.scrob_signin.take() {
            old.cancel.store(true, Ordering::Relaxed);
        }
        let id = self.next_token();
        let cancel = Arc::new(AtomicBool::new(false));
        self.scrob_signin = Some(ScrobSignIn { id, code: None, qr: None, cancel: cancel.clone(), error: String::new(), shown: false });
        self.scrob_status.clear();
        let name = self.join_name_or_device();
        let tx = self.tx.clone();
        let ctx = self.ctx.clone();
        std::thread::spawn(move || {
            let send = |result: JobResult| {
                let _ = tx.send(result);
                ctx.request_repaint();
            };
            let code = match scrob::start_sign_in(&base, &name) {
                Ok(code) => code,
                Err(e) => return send(JobResult::ScrobSignedIn { id, result: Err(e) }),
            };
            send(JobResult::ScrobCode { id, code: code.clone() });
            let mut interval = code.interval;
            let deadline = crate::util::now_ts() + code.expires_in as i64;
            loop {
                for _ in 0..interval * 4 {
                    if cancel.load(Ordering::Relaxed) {
                        return;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(250));
                }
                if crate::util::now_ts() > deadline {
                    return send(JobResult::ScrobSignedIn { id, result: Err("the code ran out before it was approved; try again".into()) });
                }
                match scrob::poll_sign_in(&base, &code.device_code) {
                    Ok(scrob::Poll::Waiting) => {}
                    Ok(scrob::Poll::SlowDown) => interval += 5,
                    Ok(scrob::Poll::Approved(session)) => return send(JobResult::ScrobSignedIn { id, result: Ok(session) }),
                    Ok(scrob::Poll::Denied) => return send(JobResult::ScrobSignedIn { id, result: Err("the sign-in was turned down on the server".into()) }),
                    Ok(scrob::Poll::Expired) => return send(JobResult::ScrobSignedIn { id, result: Err("the code ran out before it was approved; try again".into()) }),
                    // A dropped connection is tried again at the next interval.
                    Err(_) => {}
                }
            }
        });
    }

    fn join_name_or_device(&self) -> String {
        let name = self.join_name.trim();
        if name.is_empty() { tv::device_name() } else { name.to_string() }
    }

    pub fn scrob_code_arrived(&mut self, id: u64, code: scrob::DeviceCode) {
        if let Some(s) = self.scrob_signin.as_mut().filter(|s| s.id == id) {
            s.qr = crate::phone::qr_modules(&code.link_with_code);
            s.code = Some(code);
        }
    }

    pub fn scrob_signed_in(&mut self, id: u64, result: Result<scrob::Session, String>) {
        if !self.scrob_signin.as_ref().is_some_and(|s| s.id == id) {
            return;
        }
        match result {
            Ok(session) => {
                self.scrob_signin = None;
                self.store.scrob = Some(session);
                self.scrob_status = "Signed in".into();
                self.mark_dirty();
                self.toast("Signed in to the scrob server");
                self.scrob_test();
            }
            Err(e) => {
                if let Some(s) = self.scrob_signin.as_mut() {
                    s.error = capitalize(&e);
                }
            }
        }
    }

    pub fn scrob_test(&mut self) {
        let Some(mut auth) = self.scrob_auth() else {
            self.scrob_status = "Not signed in".into();
            return;
        };
        if self.offline {
            return;
        }
        self.scrob_status = "Checking…".into();
        self.spawn(move || match scrob::test(&mut auth) {
            Ok((total, session)) => JobResult::ScrobTested { result: Ok(total), session },
            Err(e) => JobResult::ScrobTested { result: Err(e), session: None },
        });
    }

    pub fn scrob_tested(&mut self, result: Result<u64, String>, session: Option<scrob::Session>) {
        if let Some(session) = session {
            self.store.scrob = Some(session);
            self.mark_dirty();
        }
        self.scrob_status = match result {
            Ok(total) => format!("Connected: {} watched", thousands(total)),
            Err(e) => {
                if e == scrob::SIGNED_OUT {
                    self.store.scrob = None;
                    self.mark_dirty();
                }
                capitalize(&e)
            }
        };
    }

    fn scrob_cancel(&mut self) {
        if let Some(s) = self.scrob_signin.take() {
            s.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// The code, a QR of the page to enter it on, and Cancel.
    pub fn scrob_window(&mut self, ctx: &egui::Context, t: &Theme) {
        let Some(signin) = self.scrob_signin.as_mut() else { return };
        let first = !std::mem::replace(&mut signin.shown, true);
        let signin = &*signin;
        let pressed = |key| ctx.input(|i| i.key_pressed(key));
        if !first && (pressed(egui::Key::Escape) || pressed(egui::Key::Backspace) || pressed(egui::Key::ArrowLeft) || pressed(egui::Key::Enter)) {
            self.scrob_cancel();
            return;
        }
        let screen = ctx.screen_rect();
        let panel = Rect::from_center_size(screen.center(), Vec2::new(820.0, 420.0));
        let mut cancel = false;
        egui::Area::new(egui::Id::new("scrob_signin")).order(egui::Order::Tooltip).fixed_pos(screen.min).show(ctx, |ui| {
            ui.set_min_size(screen.size());
            let painter = ui.painter().clone();
            painter.rect_filled(screen, 0.0, Color32::from_black_alpha(170));
            painter.rect_filled(panel, Rounding::same(10.0), t.bg);
            let mut x = panel.left() + 30.0;
            if let Some((width, modules)) = &signin.qr {
                // The code keeps a white border, or phones can't read it.
                let quiet = 4;
                let cell = (320.0 / (*width + quiet * 2) as f32).floor().max(1.0);
                let side = cell * (*width + quiet * 2) as f32;
                let code = Rect::from_min_size(panel.left_center() + Vec2::new(30.0, -side / 2.0), Vec2::splat(side));
                painter.rect_filled(code, 0.0, Color32::WHITE);
                for (i, dark) in modules.iter().enumerate() {
                    if *dark {
                        let (cx, cy) = ((i % width + quiet) as f32 * cell, (i / width + quiet) as f32 * cell);
                        painter.rect_filled(Rect::from_min_size(code.min + Vec2::new(cx, cy), Vec2::splat(cell)), 0.0, Color32::BLACK);
                    }
                }
                x = code.right() + 30.0;
            }
            let room = panel.right() - x - 26.0;
            let mut y = panel.top() + 28.0;
            let mut put = |text: String, font: FontId, color: Color32, gap: f32| {
                let galley = painter.layout(text, font, color, room);
                let height = galley.size().y;
                painter.galley(Pos2::new(x, y), galley, color);
                y += height + gap;
            };
            put("Sign in to scrob".into(), theme::bold(24.0), Color32::WHITE, 14.0);
            match &signin.code {
                None if signin.error.is_empty() => put("Asking the server for a code…".into(), FontId::proportional(18.9), theme::TEXT_DIM, 10.0),
                None => {}
                Some(code) => {
                    put("Scan the code with your phone, or open this page and enter the code. Approve it there, and this TV signs in by itself.".into(), FontId::proportional(18.9), Color32::WHITE, 12.0);
                    put(code.link.clone(), FontId::proportional(18.9), t.accent_light, 14.0);
                    put(code.user_code.clone(), theme::bold(44.0), Color32::WHITE, 10.0);
                }
            }
            if !signin.error.is_empty() {
                put(signin.error.clone(), FontId::proportional(17.0), theme::LIVE_RED, 10.0);
            }
            let area = Rect::from_min_size(Pos2::new(x - 8.0, panel.bottom() - 80.0), Vec2::new(room + 8.0, 56.0));
            if ui.interact(area, ui.id().with("scrob_cancel"), tv::sense_click()).clicked() {
                cancel = true;
            }
            painter.rect_filled(area, Rounding::same(8.0), t.selection);
            painter.text(area.left_center() + Vec2::new(16.0, 0.0), Align2::LEFT_CENTER, if signin.error.is_empty() { "Cancel" } else { "Close" }, FontId::proportional(18.9), t.selection_text);
        });
        if cancel {
            self.scrob_cancel();
        }
    }
}

/// The movie or show a Continue watching entry is for: whether it's a movie, its TMDB id, its IMDb id.
fn ident(item: &VodItem) -> (bool, Option<u64>, &str) {
    (item.kind == VodKind::Movie, item.tmdb_id, if item.id.starts_with("tt") { item.id.as_str() } else { "" })
}

fn same_title(item: &VodItem, remote: &scrob::Remote) -> bool {
    let (movie, tmdb, imdb) = ident(item);
    movie == remote.movie && ((tmdb.is_some() && tmdb == remote.tmdb) || (!imdb.is_empty() && imdb == remote.imdb))
}

/// The id of an episode's video for an item: an add-on title's "tt…:1:2", a provider's "prov:1:2".
fn episode_video(item: &VodItem, season: u32, episode: u32) -> String {
    if item.addon_base.is_empty() { format!("prov:{season}:{episode}") } else { format!("{}:{season}:{episode}", item.id) }
}

/// Merges scrob's Continue watching into this TV's: per title, the newer place wins; titles only scrob has
/// are added (as the add-on's title by IMDb id, else the provider's copy by TMDB id); and a title scrob had
/// confirmed before but no longer lists (finished or dismissed elsewhere) leaves, unless this TV still has
/// something about it waiting to be sent. True when anything changed.
pub fn merge_continue(local: &mut Vec<WatchState>, remotes: &[scrob::Remote], provider: &impl Fn(bool, u64) -> Option<VodItem>, pending: &std::collections::HashSet<String>) -> bool {
    let mut changed = false;
    let mut seen = vec![false; local.len()];
    let mut taken: Vec<(bool, Option<u64>, String)> = Vec::new();
    // Newest first, and only the newest episode of a show.
    let mut remotes: Vec<&scrob::Remote> = remotes.iter().collect();
    remotes.sort_by(|a, b| b.updated.cmp(&a.updated));
    for remote in remotes {
        let id = (remote.movie, remote.tmdb, remote.imdb.clone());
        if taken.iter().any(|t| t.0 == id.0 && ((t.1.is_some() && t.1 == id.1) || (!t.2.is_empty() && t.2 == id.2))) {
            continue;
        }
        taken.push(id);
        let label = |s: u32, e: u32, name: &str| if name.is_empty() { format!("S{s} E{e}") } else { format!("S{s} E{e}  •  {name}") };
        let duration = |w: &WatchState| if remote.runtime > 0 { remote.runtime as i64 * 60_000 } else { w.duration_ms.max(remote.seconds * 1000 + 1) };
        if let Some(i) = local.iter().position(|w| same_title(&w.item, remote)) {
            seen[i] = true;
            let w = &mut local[i];
            if !w.synced {
                w.synced = true;
                changed = true;
            }
            if remote.updated > w.updated + 5 {
                if !remote.movie {
                    let video = episode_video(&w.item, remote.season, remote.episode);
                    if video != w.video {
                        // A provider's episode can't be played without its address, which scrob doesn't have.
                        if w.item.addon_base.is_empty() {
                            continue;
                        }
                        w.video = video;
                        w.label = label(remote.season, remote.episode, &remote.episode_title);
                        w.stream = None;
                        w.url.clear();
                    }
                }
                w.position_ms = remote.seconds * 1000;
                w.duration_ms = duration(w);
                w.updated = remote.updated;
                w.up_next = false;
                changed = true;
            }
            continue;
        }
        let item = if !remote.imdb.is_empty() {
            VodItem {
                id: remote.imdb.clone(),
                title: remote.title.clone(),
                kind: if remote.movie { VodKind::Movie } else { VodKind::Show },
                poster: remote.poster.clone(),
                background: remote.background.clone(),
                year: remote.year.clone(),
                addon_base: crate::vodmatch::CINEMETA.to_string(),
                tmdb_id: remote.tmdb,
                ..Default::default()
            }
        } else {
            match remote.tmdb.and_then(|t| provider(remote.movie, t)) {
                Some(item) if remote.movie => item,
                _ => continue,
            }
        };
        let (video, label, url) = if remote.movie {
            (item.id.clone(), String::new(), item.url.clone())
        } else {
            (episode_video(&item, remote.season, remote.episode), label(remote.season, remote.episode, &remote.episode_title), String::new())
        };
        let mut w = WatchState { item, video, label, url, position_ms: remote.seconds * 1000, updated: remote.updated, synced: true, ..Default::default() };
        w.duration_ms = duration(&w);
        local.push(w);
        seen.push(true);
        changed = true;
    }
    // Gone from scrob after it had them: finished or dismissed elsewhere.
    let before = local.len();
    let mut i = 0;
    local.retain(|w| {
        let keep = seen[i] || !w.synced || w.up_next || pending.contains(&w.item.id);
        i += 1;
        keep
    });
    changed |= local.len() != before;
    if changed {
        local.sort_by(|a, b| b.updated.cmp(&a.updated));
        local.truncate(20);
    }
    changed
}

/// A title scrob lists as this app's: Cinemeta's by IMDb id, so the add-ons (and the provider's copy) can be
/// offered for it, else the provider's copy by TMDB id, else nothing.
pub fn item_from_listed(l: &scrob::Listed, provider: &impl Fn(bool, u64) -> Option<VodItem>) -> Option<VodItem> {
    if !l.imdb.is_empty() {
        return Some(VodItem {
            id: l.imdb.clone(),
            title: l.title.clone(),
            kind: if l.movie { VodKind::Movie } else { VodKind::Show },
            poster: l.poster.clone(),
            background: l.background.clone(),
            year: l.year.clone(),
            addon_base: crate::vodmatch::CINEMETA.to_string(),
            tmdb_id: l.tmdb,
            ..Default::default()
        });
    }
    l.tmdb.and_then(|t| provider(l.movie, t))
}

/// What the watchlist's check remembers a title by: its TMDB id and its IMDb id, whichever it has.
fn list_marks(movie: bool, tmdb: Option<u64>, imdb: &str) -> Vec<String> {
    let kind = if movie { "movie" } else { "tv" };
    let mut marks = Vec::new();
    if let Some(t) = tmdb {
        marks.push(format!("tmdb:{kind}:{t}"));
    }
    if imdb.starts_with("tt") {
        marks.push(format!("imdb:{imdb}"));
    }
    marks
}

/// Merges scrob's watchlist into My list. A title only on the watchlist is added (Cinemeta's title by IMDb id,
/// else the provider's copy by TMDB id); one the watchlist had at the last check but no longer has is removed;
/// one only here, which the watchlist never had, is returned to be sent up. Titles with a My list change still
/// waiting to be sent are left alone. Answers whether My list changed, and what to send.
pub fn merge_list(
    my_list: &mut Vec<VodItem>,
    listed: &[scrob::Listed],
    provider: &impl Fn(bool, u64) -> Option<VodItem>,
    pending: &std::collections::HashSet<String>,
    seen: &mut std::collections::BTreeSet<String>,
) -> (bool, Vec<VodItem>) {
    let same = |item: &VodItem, l: &scrob::Listed| {
        let (movie, tmdb, imdb) = ident(item);
        movie == l.movie && ((tmdb.is_some() && tmdb == l.tmdb) || (!imdb.is_empty() && imdb == l.imdb))
    };
    let mut changed = false;
    for l in listed {
        if my_list.iter().any(|i| same(i, l)) {
            continue;
        }
        let Some(item) = item_from_listed(l, provider) else { continue };
        if pending.contains(&item.id) {
            continue;
        }
        my_list.push(item);
        changed = true;
    }
    // As a last check, a title of the same kind and name on the watchlist means it's there, ids aside: removing
    // a title by mistake is worse than keeping one.
    let named = |item: &VodItem, l: &scrob::Listed| {
        (item.kind == VodKind::Movie) == l.movie && crate::vodmatch::title_key(&crate::vodmatch::clean_title(&item.title).0) == crate::vodmatch::title_key(&l.title)
    };
    let mut push = Vec::new();
    my_list.retain(|item| {
        if listed.iter().any(|l| same(item, l)) || pending.contains(&item.id) {
            return true;
        }
        if listed.iter().any(|l| named(item, l)) {
            return true;
        }
        let (movie, tmdb, imdb) = ident(item);
        let was_there = list_marks(movie, tmdb, imdb).iter().any(|m| seen.contains(m));
        if was_there {
            changed = true;
            false
        } else {
            push.push(item.clone());
            true
        }
    });
    *seen = listed.iter().flat_map(|l| list_marks(l.movie, l.tmdb, &l.imdb)).collect();
    (changed, push)
}

/// 3048 as "3,048".
fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote(imdb: &str, tmdb: u64, seconds: i64, updated: i64) -> scrob::Remote {
        scrob::Remote { movie: true, tmdb: Some(tmdb), imdb: imdb.into(), title: "Film".into(), seconds, runtime: 100, updated, ..Default::default() }
    }

    fn local(id: &str, tmdb: Option<u64>, position_ms: i64, updated: i64, synced: bool) -> WatchState {
        let item = VodItem { id: id.into(), kind: VodKind::Movie, tmdb_id: tmdb, addon_base: "x".into(), ..Default::default() };
        WatchState { item, video: id.into(), position_ms, duration_ms: 6_000_000, updated, synced, ..Default::default() }
    }

    #[test]
    fn the_newer_place_wins() {
        let none = |_: bool, _: u64| None;
        let pending = Default::default();
        // scrob's is newer: it moves the place.
        let mut list = vec![local("tt1", Some(1), 60_000, 1000, false)];
        assert!(merge_continue(&mut list, &[remote("tt1", 1, 1800, 2000)], &none, &pending));
        assert_eq!((list[0].position_ms, list[0].updated, list[0].synced), (1_800_000, 2000, true));
        // This TV's is newer: the place stays.
        let mut list = vec![local("tt1", Some(1), 60_000, 3000, false)];
        merge_continue(&mut list, &[remote("tt1", 1, 1800, 2000)], &none, &pending);
        assert_eq!(list[0].position_ms, 60_000);
        // Matched by IMDb id when this TV hasn't the TMDB id.
        let mut list = vec![local("tt1", None, 60_000, 1000, false)];
        merge_continue(&mut list, &[remote("tt1", 1, 1800, 2000)], &none, &pending);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].position_ms, 1_800_000);
    }

    #[test]
    fn titles_only_scrob_has_are_added() {
        let mut list = Vec::new();
        let provider = |_: bool, _: u64| None;
        assert!(merge_continue(&mut list, &[remote("tt2", 2, 600, 2000)], &provider, &Default::default()));
        assert_eq!(list[0].item.id, "tt2");
        assert_eq!(list[0].item.addon_base, crate::vodmatch::CINEMETA);
        assert!(list[0].stream.is_none());
        // With no IMDb id, the provider's copy by TMDB id, or nothing.
        let mut list = Vec::new();
        let copy = VodItem { id: "p:m9".into(), url: "http://p/9.mkv".into(), ..Default::default() };
        merge_continue(&mut list, &[remote("", 9, 600, 2000)], &|_, t| (t == 9).then(|| copy.clone()), &Default::default());
        assert_eq!((list[0].item.id.as_str(), list[0].url.as_str()), ("p:m9", "http://p/9.mkv"));
        let mut list = Vec::new();
        assert!(!merge_continue(&mut list, &[remote("", 8, 600, 2000)], &|_, _| None, &Default::default()));
    }

    #[test]
    fn a_title_leaves_only_once_scrob_had_it() {
        let none = |_: bool, _: u64| None;
        // Confirmed before, gone now: finished elsewhere.
        let mut list = vec![local("tt1", Some(1), 60_000, 1000, true), local("tt3", Some(3), 60_000, 1000, false)];
        merge_continue(&mut list, &[], &none, &Default::default());
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].item.id, "tt3");
        // Still waiting to be sent: kept.
        let mut list = vec![local("tt1", Some(1), 60_000, 1000, true)];
        let pending = std::collections::HashSet::from(["tt1".to_string()]);
        merge_continue(&mut list, &[], &none, &pending);
        assert_eq!(list.len(), 1);
    }

    fn listed(imdb: &str, tmdb: u64) -> scrob::Listed {
        scrob::Listed { movie: true, tmdb: Some(tmdb), imdb: imdb.into(), title: format!("Film {imdb}"), ..Default::default() }
    }

    fn mine(id: &str, tmdb: Option<u64>) -> VodItem {
        VodItem { id: id.into(), title: format!("Film {id}"), kind: VodKind::Movie, tmdb_id: tmdb, ..Default::default() }
    }

    #[test]
    fn my_list_and_the_watchlist_meet() {
        let none = |_: bool, _: u64| None;
        let pending = Default::default();
        let mut seen = Default::default();
        // First time: the watchlist's titles come down, and this TV's go up.
        let mut list = vec![mine("tt1", Some(1))];
        let (changed, push) = merge_list(&mut list, &[listed("tt2", 2)], &none, &pending, &mut seen);
        assert!(changed);
        assert_eq!(list.iter().map(|i| i.id.as_str()).collect::<Vec<_>>(), vec!["tt1", "tt2"]);
        assert_eq!(push.len(), 1);
        assert_eq!(push[0].id, "tt1");
        // Next time both are listed; then tt2 is removed on another device and leaves here.
        merge_list(&mut list, &[listed("tt1", 1), listed("tt2", 2)], &none, &pending, &mut seen);
        let (changed, push) = merge_list(&mut list, &[listed("tt1", 1)], &none, &pending, &mut seen);
        assert!(changed && push.is_empty());
        assert_eq!(list.len(), 1);
        // Seen before by an id scrob no longer gives, but listed under the same name: kept, not removed.
        let mut list = vec![VodItem { id: "tt9".into(), title: "Terminator 2: Judgment Day".into(), kind: VodKind::Movie, ..Default::default() }];
        let mut seen = std::collections::BTreeSet::from(["imdb:tt9".to_string()]);
        let named = scrob::Listed { movie: true, tmdb: Some(280), title: "Terminator 2: Judgment Day".into(), ..Default::default() };
        let (changed, push) = merge_list(&mut list, &[named], &none, &Default::default(), &mut seen);
        assert!(!changed && push.is_empty() && list.len() == 1);
        // A title removed here but not yet sent isn't brought back.
        let pending = std::collections::HashSet::from(["tt3".to_string()]);
        let mut list = Vec::new();
        let (changed, _) = merge_list(&mut list, &[listed("tt3", 3)], &none, &pending, &mut Default::default());
        assert!(!changed && list.is_empty());
    }

    #[test]
    fn recommended_titles_open_as_add_on_titles_or_the_provider_copy() {
        let with_imdb = listed("tt7", 7);
        let item = item_from_listed(&with_imdb, &|_, _| None).unwrap();
        assert_eq!((item.id.as_str(), item.addon_base.as_str(), item.tmdb_id), ("tt7", crate::vodmatch::CINEMETA, Some(7)));
        let bare = scrob::Listed { movie: true, tmdb: Some(8), ..Default::default() };
        let copy = VodItem { id: "p:m8".into(), ..Default::default() };
        assert_eq!(item_from_listed(&bare, &|_, t| (t == 8).then(|| copy.clone())).unwrap().id, "p:m8");
        assert!(item_from_listed(&bare, &|_, _| None).is_none());
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(super::thousands(3048), "3,048");
        assert_eq!(super::thousands(999), "999");
        assert_eq!(super::thousands(1234567), "1,234,567");
    }
}
