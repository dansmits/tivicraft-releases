//! Opens streams in the person's media player, and records streams to disk.

use crate::util;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Debug)]
enum PlayerKind {
    Mpv,
    Vlc,
    Other,
}

fn kind_of(path: &Path) -> PlayerKind {
    let name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
    if name.contains("mpv") {
        PlayerKind::Mpv
    } else if name.contains("vlc") {
        PlayerKind::Vlc
    } else {
        PlayerKind::Other
    }
}

pub fn find_player(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        return path.is_file().then_some(path);
    }
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            for exe in ["mpv.exe", "vlc.exe", "mpv", "vlc"] {
                candidates.push(dir.join(exe));
            }
        }
    }
    for root in ["C:\\Program Files", "C:\\Program Files (x86)"] {
        candidates.push(Path::new(root).join("mpv").join("mpv.exe"));
        candidates.push(Path::new(root).join("VideoLAN").join("VLC").join("vlc.exe"));
    }
    candidates.into_iter().find(|p| p.is_file())
}

/// Seconds of video to hold before playing, for each buffer size in Settings.
pub fn buffer_seconds(size: &str) -> u32 {
    match size {
        "None" => 0,
        "Small" => 4,
        "Large" => 20,
        "Very large" => 40,
        _ => 10,
    }
}

pub struct PlayRequest<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub user_agent: &'a str,
    pub buffer: u32,
    pub extra_args: &'a str,
    /// Position on screen for side-by-side viewing, in mpv's format.
    pub geometry: Option<String>,
}

/// Arguments for a player. The address always comes after an end-of-options
/// marker where the player has one, and it's already been checked as a media address.
fn build_args(kind: PlayerKind, r: &PlayRequest) -> Vec<String> {
    let mut args: Vec<String> = Vec::new();
    match kind {
        PlayerKind::Mpv => {
            args.push("--force-window=yes".into());
            args.push("--save-position-on-quit".into());
            args.push(format!("--cache-secs={}", r.buffer));
            args.push(format!("--force-media-title={}", r.title));
            if !r.user_agent.is_empty() {
                args.push(format!("--user-agent={}", r.user_agent));
            }
            if let Some(g) = &r.geometry {
                args.push(format!("--geometry={g}"));
            }
        }
        PlayerKind::Vlc => {
            args.push(format!("--network-caching={}", r.buffer * 1000));
            args.push(format!("--meta-title={}", r.title));
            if !r.user_agent.is_empty() {
                args.push(format!("--http-user-agent={}", r.user_agent));
            }
        }
        PlayerKind::Other => {}
    }
    args.extend(r.extra_args.split_whitespace().map(str::to_string));
    if kind == PlayerKind::Mpv {
        args.push("--".into());
    }
    args.push(r.url.to_string());
    args
}

pub fn play(configured: &str, request: &PlayRequest) -> Result<(), String> {
    if !util::is_safe_stream_url(request.url) {
        return Err("that stream's address can't be played".into());
    }
    let Some(player) = find_player(configured) else {
        return Err("no media player found: install VLC or mpv, or choose one in Settings".into());
    };
    Command::new(&player)
        .args(build_args(kind_of(&player), request))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|_| "the media player couldn't be started".to_string())
}

/// Where each window of a multiview sits, for 2 to 4 streams.
pub fn multiview_geometry(index: usize, total: usize) -> String {
    let (x, y) = match (total, index) {
        (2, 0) => (0, 0),
        (2, _) => (100, 0),
        (_, 0) => (0, 0),
        (_, 1) => (100, 0),
        (_, 2) => (0, 100),
        _ => (100, 100),
    };
    format!("50%+{x}%+{y}%")
}

pub fn open_in_browser(url: &str) -> Result<(), String> {
    if !util::is_web_url(url) {
        return Err("that link can't be opened".into());
    }
    if crate::tv::INSIDE {
        return if crate::tv::open_url(url) {
            Ok(())
        } else {
            Err("this TV has no app that can open that link".into())
        };
    }
    #[cfg(windows)]
    {
        // rundll32 opens the address itself, with no command shell that could read it as a command.
        Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .spawn()
            .map(|_| ())
            .map_err(|_| "the browser couldn't be opened".to_string())
    }
    #[cfg(not(windows))]
    {
        Command::new("xdg-open")
            .arg(url)
            .spawn()
            .map(|_| ())
            .map_err(|_| "the browser couldn't be opened".to_string())
    }
}

pub fn default_recordings_folder() -> PathBuf {
    if let Some(folder) = util::media_folder() {
        return folder.join("Recordings");
    }
    dirs::video_dir()
        .unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")))
        .join(util::STORE_NAME)
}

pub fn recording_path(folder: &str, channel: &str, title: &str, start: i64) -> PathBuf {
    let dir = if folder.trim().is_empty() { default_recordings_folder() } else { PathBuf::from(folder.trim()) };
    let stamp = chrono::DateTime::from_timestamp(start, 0)
        .map(|t| t.format("%Y-%m-%d %H-%M").to_string())
        .unwrap_or_default();
    dir.join(format!("{} - {} - {}.ts", util::sanitize_filename(channel), util::sanitize_filename(title), stamp))
}

/// Copies the stream to a file until the stop time. Keeps what was saved if the stream drops.
pub fn record_stream(url: &str, ua: &str, path: &Path, stop_at: i64, cancel: &Arc<AtomicBool>) -> Result<(), String> {
    if !util::is_web_url(url) {
        return Err("this channel's stream type can't be recorded".into());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|_| "the recordings folder couldn't be created".to_string())?;
    }
    let mut stream = util::open_stream(url, ua)?;
    let mut file = std::fs::File::create(path).map_err(|_| "the recording file couldn't be created".to_string())?;
    let mut buffer = vec![0u8; 256 * 1024];
    let mut written = 0u64;
    while util::now_ts() < stop_at && !cancel.load(Ordering::SeqCst) {
        match stream.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => {
                file.write_all(&buffer[..n]).map_err(|_| "the disk couldn't save the recording".to_string())?;
                written += n as u64;
            }
            Err(_) if written > 0 => break,
            Err(_) => return Err("the stream stopped before anything was saved".into()),
        }
    }
    if written == 0 && !cancel.load(Ordering::SeqCst) {
        return Err("the stream sent no video".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(url: &'a str) -> PlayRequest<'a> {
        PlayRequest { url, title: "T", user_agent: "", buffer: 10, extra_args: "", geometry: None }
    }

    #[test]
    fn address_comes_last_after_the_marker() {
        let args = build_args(PlayerKind::Mpv, &request("https://e.com/a"));
        assert_eq!(args[args.len() - 2], "--");
        assert_eq!(args[args.len() - 1], "https://e.com/a");
    }

    #[test]
    fn unsafe_addresses_never_reach_a_player() {
        let result = play("", &request("--script=evil.lua"));
        assert_eq!(result.unwrap_err(), "that stream's address can't be played");
    }

    #[test]
    fn recording_names_stay_inside_the_folder() {
        let path = recording_path("C:\\Rec", "..\\..\\evil", "a/b", 0);
        assert_eq!(path.parent().unwrap(), Path::new("C:\\Rec"));
    }

    #[test]
    fn multiview_uses_four_corners() {
        assert_eq!(multiview_geometry(3, 4), "50%+100%+100%");
    }
}
