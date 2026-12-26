//! Continue watching: the first row of On-Demand. A movie or episode stopped part way shows how much is
//! left and resumes where it stopped; a finished episode is replaced by the next one, ready to start.
//!
//! While an On-Demand title plays, its place is saved every 10 seconds, and again when the player is left.
//! Under 10 seconds in doesn't count as started; past 92% (or the end) counts as finished. Only the latest 20 titles are kept, newest first.

use crate::app::*;
use crate::model::*;
use crate::theme::{self, Theme};
use crate::tv::{self, VideoState};
use crate::ui_guide::{placeholder_tile, truncate};
use crate::ui_ondemand::{rounded_picture, vfade};
use crate::ui_vodplayer::{NextEpisode, OdPlaying};
use crate::util;
use egui::{Align2, Color32, FontId, Pos2, Rect, Rounding};

const STARTED_MS: i64 = 10_000;
const FINISHED: f64 = 0.92;
const SAVE_EVERY: f64 = 10.0;
const KEEP: usize = 20;

/// Whether a place in a title counts as finished.
pub fn is_finished(position_ms: i64, duration_ms: i64) -> bool {
    duration_ms > 0 && position_ms as f64 >= duration_ms as f64 * FINISHED
}

impl App {
    /// Saves where an On-Demand title is up to, and resumes one that was chosen from Continue watching.
    pub fn od_track(&mut self, status: &tv::VideoStatus, now: f64) {
        let Some(playing) = self.od_now() else { return };
        self.scrob_track(&playing, status, now);
        if let Some(target) = self.pending_seek {
            if status.state == VideoState::Playing && status.duration_ms > 0 {
                self.pending_seek = None;
                if target > 5_000 && target < status.duration_ms - 5_000 {
                    tv::seek_by(target - status.position_ms);
                }
            }
            return;
        }
        let ended = status.state == VideoState::Ended;
        if status.duration_ms <= 0 || (!ended && now - self.od_track_at < SAVE_EVERY) {
            return;
        }
        self.od_track_at = now;
        let near_end = self.od_save(&playing, status);
        // Settings > Other > VOD > Autoplay next episode: an episode that played to its end moves on to the next.
        if ended && near_end && playing.item.kind == VodKind::Show && self.flag("vod_autoplay_next") && self.od_autoplayed != playing.video {
            self.od_autoplayed = playing.video.clone();
            self.vp_play_next();
        }
    }

    /// Saves the place of what On-Demand is playing as the player is left, so Back never loses it.
    pub fn od_save_on_leave(&mut self) {
        let Some(playing) = self.od_now() else { return };
        // A resumed title that never got to its place yet keeps the place it had.
        if self.pending_seek.is_some() {
            return;
        }
        let status = tv::status(self.audio_slot);
        if status.duration_ms > 0 {
            self.od_save(&playing, &status);
        }
    }

    /// Records the place in Continue watching, or marks the title watched. True when it ended near its end.
    fn od_save(&mut self, playing: &OdPlaying, status: &tv::VideoStatus) -> bool {
        let ended = status.state == VideoState::Ended;
        // A stream that drops part way also "ends", so only the place it got to counts, not the end.
        let near_end = status.position_ms >= status.duration_ms - 15_000;
        let position = if ended && near_end { status.duration_ms } else { status.position_ms };
        if position < STARTED_MS {
            return false;
        }
        let stamp = util::now_ts();
        if is_finished(position, status.duration_ms) {
            self.store.watched.insert(crate::ui_watched::watch_key_for(&playing.item, &playing.video));
        }
        self.store.continue_watching.retain(|w| w.item.id != playing.item.id);
        if !is_finished(position, status.duration_ms) {
            self.store.continue_watching.push(WatchState {
                item: playing.item.clone(),
                video: playing.video.clone(),
                label: playing.episode.clone(),
                position_ms: position,
                duration_ms: status.duration_ms,
                stream: playing.stream.clone(),
                url: playing.url.clone(),
                up_next: false,
                updated: stamp,
                // Waits for scrob to list it again before it can leave with scrob's list.
                synced: false,
            });
        } else if playing.item.kind == VodKind::Show {
            // A finished episode makes way for the next one.
            let next = match self.vp_next() {
                Some(NextEpisode::Addon(v)) => Some((v.id.clone(), format!("S{} E{}  •  {}", v.season, v.episode_no(), v.label()), String::new())),
                Some(NextEpisode::Provider(e)) => Some((format!("prov:{}:{}", e.season, e.number), format!("S{} E{}  •  {}", e.season, e.number, e.title), e.url.clone())),
                None => None,
            };
            if let Some((video, label, url)) = next {
                self.store.continue_watching.push(WatchState { item: playing.item.clone(), video, label, url, up_next: true, updated: stamp, ..Default::default() });
            }
        }
        self.store.continue_watching.sort_by(|a, b| b.updated.cmp(&a.updated));
        self.store.continue_watching.truncate(KEEP);
        self.store_dirty = true;
        ended && near_end
    }

    /// Opens a Continue watching card: resumes at its place, or finds the sources of the next episode.
    pub fn od_continue(&mut self, index: usize) {
        let Some(watch) = self.store.continue_watching.get(index).cloned() else { return };
        self.od_open(watch.item.clone());
        self.od_subtitle = watch.label.replace("  •  ", "  ·  ");
        let episode_name = watch.label.split("  •  ").nth(1).unwrap_or("").to_string();
        let title = watch.item.title.clone();
        let provider_episode = watch.video.starts_with("prov:");
        if provider_episode && !watch.url.is_empty() {
            self.od_mark_playing(watch.video.clone(), String::new(), String::new(), watch.label.clone());
            if let Some(p) = self.od_playing.as_mut() {
                p.url = watch.url.clone();
            }
            if !watch.up_next {
                self.pending_seek = Some(watch.position_ms);
            }
            self.actions.push(Action::PlayUrl { url: watch.url.clone(), title: format!("{title} - {episode_name}") });
            return;
        }
        if watch.up_next {
            self.load_streams(watch.video.clone());
            self.od_show_sources();
            return;
        }
        match watch.stream {
            Some(stream) => {
                self.od_mark_playing(watch.video.clone(), stream.addon.clone(), Self::via_text(&stream), watch.label.clone());
                if let Some(p) = self.od_playing.as_mut() {
                    p.stream = Some(stream.clone());
                }
                self.pending_seek = Some(watch.position_ms);
                self.actions.push(Action::PlayStream { stream, title });
            }
            None if !watch.url.is_empty() => {
                self.od_mark_playing(watch.video.clone(), String::new(), String::new(), String::new());
                if let Some(p) = self.od_playing.as_mut() {
                    p.url = watch.url.clone();
                }
                self.pending_seek = Some(watch.position_ms);
                self.actions.push(Action::PlayVod(watch.item.clone()));
            }
            // A backup keeps no source, nor does a place from scrob, so one is picked again, and play starts there.
            None => {
                self.od_resume = Some((watch.video.clone(), watch.position_ms));
                self.load_streams(watch.video.clone());
                self.od_show_sources();
            }
        }
    }

    /// A wide card: the title's picture, its name, the episode and the time left, and a bar of how far along.
    pub fn od_continue_card(&mut self, painter: &egui::Painter, t: &Theme, index: usize, area: Rect) {
        let Some(watch) = self.store.continue_watching.get(index).cloned() else { return };
        let picture = [watch.item.background.clone(), watch.item.poster.clone()].into_iter().find(|u| !u.is_empty()).unwrap_or_default();
        match self.image_sized(&picture, 400, 225) {
            Some(texture) => rounded_picture(painter, &texture, area, 8.0),
            None => placeholder_tile(painter, area, &watch.item.title, t),
        }
        vfade(painter, Rect::from_min_max(Pos2::new(area.left(), area.bottom() - 74.0), area.max), Color32::TRANSPARENT, Color32::from_black_alpha(225));
        let inner = painter.with_clip_rect(area.shrink(4.0));
        inner.text(Pos2::new(area.left() + 12.0, area.bottom() - 38.0), Align2::LEFT_CENTER, truncate(&watch.item.title, 26), theme::bold(15.0), Color32::WHITE);
        let episode = watch.label.split("  •  ").next().unwrap_or("").to_string();
        let left_min = ((watch.duration_ms - watch.position_ms).max(0) + 59_999) / 60_000;
        let note = match (watch.up_next, episode.is_empty()) {
            (true, false) => format!("Up next  ·  {episode}"),
            (true, true) => "Up next".to_string(),
            (false, false) => format!("{episode}  ·  {left_min} min left"),
            (false, true) => format!("{left_min} min left"),
        };
        inner.text(Pos2::new(area.left() + 12.0, area.bottom() - 19.0), Align2::LEFT_CENTER, note, FontId::proportional(12.5), Color32::from_gray(215));
        if !watch.up_next && watch.duration_ms > 0 {
            let bar = Rect::from_min_max(Pos2::new(area.left() + 8.0, area.bottom() - 7.0), Pos2::new(area.right() - 8.0, area.bottom() - 4.0));
            painter.rect_filled(bar, Rounding::same(1.5), Color32::from_white_alpha(70));
            let done = (watch.position_ms as f32 / watch.duration_ms as f32).clamp(0.0, 1.0);
            painter.rect_filled(Rect::from_min_max(bar.min, Pos2::new(bar.left() + bar.width() * done, bar.bottom())), Rounding::same(1.5), Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_finished;

    #[test]
    fn past_ninety_two_percent_counts_as_finished() {
        assert!(!is_finished(50 * 60_000, 60 * 60_000));
        assert!(is_finished(56 * 60_000, 60 * 60_000));
        assert!(!is_finished(10, 0));
    }
}
