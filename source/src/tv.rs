//! Everything specific to running on an Android TV: the built-in video player, the remote's keys and
//! the on-screen keyboard. The player itself lives on the Android side (see `android/`), and this module
//! talks to it. On a computer these calls do nothing, so the rest of the app has one way to do things.

use egui::{Color32, FontId, Rect, Response, Sense, Stroke, Vec2, WidgetText};
use std::sync::Arc;

/// True when video plays inside the app, and text is typed with the TV's on-screen keyboard.
pub const INSIDE: bool = cfg!(target_os = "android");

/// How the guide's hints name the action that opens a channel's menu.
pub const MENU_GESTURE: &str = if INSIDE { "Hold OK on" } else { "Right-click" };

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum VideoState {
    #[default]
    Idle,
    Loading,
    Playing,
    Ended,
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct VideoStatus {
    pub state: VideoState,
    pub paused: bool,
    pub position_ms: i64,
    /// Below zero for a live stream.
    pub duration_ms: i64,
    pub width: i64,
    pub height: i64,
    pub fps: i64,
    pub error: String,
}

impl VideoStatus {
    /// What to show while loading: "Loading…", or the player's note while it reconnects a lost live stream.
    pub fn loading_text(&self) -> &str {
        if self.state == VideoState::Loading && !self.error.is_empty() { &self.error } else { "Loading…" }
    }
}

/// Reads the player's short status line. Its error text never contains an address.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn parse_status(line: &str) -> VideoStatus {
    let mut parts = line.splitn(8, ';');
    let state = match parts.next().unwrap_or("") {
        "loading" => VideoState::Loading,
        "playing" => VideoState::Playing,
        "ended" => VideoState::Ended,
        "failed" => VideoState::Failed,
        _ => VideoState::Idle,
    };
    let paused = parts.next() == Some("1");
    let position_ms = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let duration_ms = parts.next().and_then(|v| v.parse().ok()).unwrap_or(-1);
    let width = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let height = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let fps = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let error = parts.next().unwrap_or("").to_string();
    VideoStatus { state, paused, position_ms, duration_ms, width, height, fps, error }
}

/// Maps an Android key number to a key the app's screens already understand.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn key_for(code: i32) -> Option<egui::Key> {
    use egui::Key::*;
    Some(match code {
        19 => ArrowUp,
        20 => ArrowDown,
        21 => ArrowLeft,
        22 => ArrowRight,
        23 | 66 | 96 | 160 => Enter,
        4 | 97 | 111 => Escape,
        // Holding Back: made up by the Android side.
        999 => F12,
        67 => Backspace,
        61 => Tab,
        // Menu, Info or a gamepad's Y open the channel menu, as holding OK does.
        82 | 100 | 165 => M,
        // Play, pause and play/pause.
        85 | 126 | 127 => Space,
        // Channel up and down, then page up and down.
        92 | 166 => PageUp,
        93 | 167 => PageDown,
        // Rewind and fast forward.
        89 => F8,
        90 => F9,
        7..=16 => [Num0, Num1, Num2, Num3, Num4, Num5, Num6, Num7, Num8, Num9][(code - 7) as usize],
        29..=54 => return egui::Key::from_name(&((b'A' + (code - 29) as u8) as char).to_string()),
        _ => return None,
    })
}

#[cfg(target_os = "android")]
mod imp {
    use super::*;
    use jni::objects::{GlobalRef, JIntArray, JObject, JObjectArray, JString, JValue};
    use jni::{JNIEnv, JavaVM};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Mutex, OnceLock};

    static VM: OnceLock<JavaVM> = OnceLock::new();
    static CTX: OnceLock<egui::Context> = OnceLock::new();
    static ACTIVITY: Mutex<Option<GlobalRef>> = Mutex::new(None);
    static INPUT_WAITING: AtomicBool = AtomicBool::new(false);
    static TEXT_CANCELLED: AtomicBool = AtomicBool::new(false);
    static TEXT: Mutex<Option<(u64, String)>> = Mutex::new(None);
    static RECTS: Mutex<[Option<[i32; 4]>; 4]> = Mutex::new([None; 4]);

    fn vm() -> &'static JavaVM {
        VM.get_or_init(|| unsafe {
            JavaVM::from_raw(ndk_context::android_context().vm().cast()).expect("the Android runtime is there")
        })
    }

    /// Runs some work against the activity, and clears any Java error so it can't stop the app.
    fn with_activity<R>(work: impl FnOnce(&mut JNIEnv, &JObject) -> jni::errors::Result<R>) -> Option<R> {
        let activity = ACTIVITY.lock().ok()?.clone()?;
        let mut env = vm().attach_current_thread_permanently().ok()?;
        let result = work(&mut env, activity.as_obj());
        if env.exception_check().unwrap_or(false) {
            let _ = env.exception_describe();
            let _ = env.exception_clear();
        }
        result.ok()
    }

    pub fn set_ctx(ctx: egui::Context) {
        let _ = CTX.set(ctx);
    }

    /// The Android side calls this as it starts, so the app knows who to talk to.
    #[no_mangle]
    pub extern "system" fn Java_app_channelboard_tv_MainActivity_nativeAttach(env: JNIEnv, _class: JObject, activity: JObject) {
        if let (Ok(activity), Ok(mut slot)) = (env.new_global_ref(activity), ACTIVITY.lock()) {
            *slot = Some(activity);
        }
    }

    static ON_STOP: std::sync::OnceLock<Box<dyn Fn() + Send + Sync>> = std::sync::OnceLock::new();

    /// Work to do as Android stops the app (Home, or another app opening). The screen may not draw again
    /// until the app returns, so this runs straight from Android's call, on its thread: keep it short.
    pub fn on_stop(work: impl Fn() + Send + Sync + 'static) {
        let _ = ON_STOP.set(Box::new(work));
    }

    #[no_mangle]
    pub extern "system" fn Java_app_channelboard_tv_MainActivity_nativeStopped(_env: JNIEnv, _class: JObject) {
        if let Some(work) = ON_STOP.get() {
            work();
        }
    }

    /// The Android side calls this when a key was pressed or typed text is ready.
    #[no_mangle]
    pub extern "system" fn Java_app_channelboard_tv_MainActivity_nativeWake(_env: JNIEnv, _class: JObject) {
        INPUT_WAITING.store(true, Ordering::SeqCst);
        if let Some(ctx) = CTX.get() {
            ctx.request_repaint();
        }
    }

    pub fn poll_input(raw: &mut egui::RawInput) {
        if !INPUT_WAITING.swap(false, Ordering::SeqCst) {
            return;
        }
        let keys: Vec<i32> = with_activity(|env, activity| {
            let value = env.call_method(activity, "pollKeys", "()[I", &[])?.l()?;
            let array = JIntArray::from(value);
            let length = env.get_array_length(&array)? as usize;
            let mut codes = vec![0i32; length];
            env.get_int_array_region(&array, 0, &mut codes)?;
            Ok(codes)
        })
        .unwrap_or_default();
        // Each key arrives as three numbers: its code, down or up, and how often it has repeated.
        for chunk in keys.chunks_exact(3) {
            if let Some(key) = key_for(chunk[0]) {
                raw.events.push(egui::Event::Key {
                    key,
                    physical_key: None,
                    pressed: chunk[1] == 1,
                    repeat: chunk[2] > 0,
                    modifiers: egui::Modifiers::NONE,
                });
            }
        }
        let text = with_activity(|env, activity| {
            let value = env.call_method(activity, "pollText", "()[Ljava/lang/String;", &[])?.l()?;
            if value.is_null() {
                return Ok(None);
            }
            let array = JObjectArray::from(value);
            let id = JString::from(env.get_object_array_element(&array, 0)?);
            let id: String = env.get_string(&id)?.into();
            let text = JString::from(env.get_object_array_element(&array, 1)?);
            let text: String = env.get_string(&text)?.into();
            Ok(Some((id, text)))
        })
        .flatten();
        if let Some((id, text)) = text {
            if id == "cancel" {
                TEXT_CANCELLED.store(true, Ordering::SeqCst);
            } else if let (Ok(id), Ok(mut slot)) = (id.parse::<u64>(), TEXT.lock()) {
                *slot = Some((id, text));
            }
        }
    }

    pub fn text_dialog_cancelled() -> bool {
        TEXT_CANCELLED.swap(false, Ordering::SeqCst)
    }

    fn call_text(method: &str, value: &str) {
        with_activity(|env, activity| {
            let value = env.new_string(value)?;
            env.call_method(activity, method, "(Ljava/lang/String;)V", &[JValue::Object(&value)])?;
            Ok(())
        });
    }

    pub fn set_host_options(boot: bool, wake: bool, pip: bool) {
        with_activity(|env, activity| {
            env.call_method(activity, "setHostOptions", "(ZZZ)V", &[JValue::Bool(boot as u8), JValue::Bool(wake as u8), JValue::Bool(pip as u8)])?;
            Ok(())
        });
    }

    pub fn video_options(text: &str) {
        call_text("videoOptions", text);
    }

    pub fn set_display_mode(mode: &str) {
        call_text("videoDisplayMode", mode);
    }

    pub fn open_external(url: &str, title: &str) -> bool {
        with_activity(|env, activity| {
            let url = env.new_string(url)?;
            let title = env.new_string(title)?;
            env.call_method(activity, "openExternal", "(Ljava/lang/String;Ljava/lang/String;)Z", &[JValue::Object(&url), JValue::Object(&title)])?.z()
        })
        .unwrap_or(false)
    }

    pub fn enter_pip() {
        with_activity(|env, activity| {
            env.call_method(activity, "startPip", "()V", &[])?;
            Ok(())
        });
    }

    pub fn in_pip() -> bool {
        with_activity(|env, activity| env.call_method(activity, "inPip", "()Z", &[])?.z()).unwrap_or(false)
    }

    pub fn forget_rects() {
        if let Ok(mut rects) = RECTS.lock() {
            *rects = [None; 4];
        }
    }

    pub fn exit_app() {
        with_activity(|env, activity| {
            env.call_method(activity, "exitApp", "()V", &[])?;
            Ok(())
        });
    }

    pub fn clipboard() -> String {
        with_activity(|env, activity| {
            let value = env.call_method(activity, "clipboardText", "()Ljava/lang/String;", &[])?.l()?;
            let value = JString::from(value);
            let text: String = env.get_string(&value)?.into();
            Ok(text)
        })
        .unwrap_or_default()
    }

    pub fn pick_file(id: u64) -> bool {
        with_activity(|env, activity| {
            let id = env.new_string(id.to_string())?;
            env.call_method(activity, "pickFile", "(Ljava/lang/String;)Z", &[JValue::Object(&id)])?.z()
        })
        .unwrap_or(false)
    }

    /// One emoji drawn by Android: (width, height, has colour, ARGB pixels). None when the system font has no glyph.
    pub fn emoji_pixels(cluster: &str, text_px: u32) -> Option<(u32, u32, bool, Vec<u32>)> {
        with_activity(|env, activity| {
            let cluster = env.new_string(cluster)?;
            let value = env.call_method(activity, "emojiPixels", "(Ljava/lang/String;I)[I", &[JValue::Object(&cluster), JValue::Int(text_px as i32)])?.l()?;
            let array = jni::objects::JIntArray::from(value);
            let len = env.get_array_length(&array)? as usize;
            if len < 4 {
                return Ok(None);
            }
            let mut data = vec![0i32; len];
            env.get_int_array_region(&array, 0, &mut data)?;
            let pixels = data[3..].iter().map(|v| *v as u32).collect();
            Ok(Some((data[0] as u32, data[1] as u32, data[2] != 0, pixels)))
        })
        .flatten()
    }

    pub fn tracks(kind: &str) -> Vec<(String, String)> {
        with_activity(|env, activity| {
            let kind = env.new_string(kind)?;
            let value = env.call_method(activity, "videoTracks", "(Ljava/lang/String;)Ljava/lang/String;", &[JValue::Object(&kind)])?.l()?;
            let value = JString::from(value);
            let text: String = env.get_string(&value)?.into();
            Ok(text)
        })
        .unwrap_or_default()
        .lines()
        .filter_map(|line| line.split_once('|').map(|(id, label)| (label.to_string(), id.to_string())))
        .collect()
    }

    /// Shows a subtitle file from the web over what's playing, without reloading the video.
    pub fn external_subtitle(url: &str) {
        with_activity(|env, activity| {
            let url = env.new_string(url)?;
            env.call_method(activity, "videoExternalSubtitle", "(Ljava/lang/String;)V", &[JValue::Object(&url)])?;
            Ok(())
        });
    }

    /// Where and how subtitle text is drawn: "size=100;bold=0;color=#FFFFFF;opacity=100;outline=1;outline_color=#000000;bottom=0.08;show=1".
    pub fn subtitle_style(style: &str) {
        with_activity(|env, activity| {
            let style = env.new_string(style)?;
            env.call_method(activity, "videoSubtitleStyle", "(Ljava/lang/String;)V", &[JValue::Object(&style)])?;
            Ok(())
        });
    }

    /// Shifts subtitles later (positive) or earlier (negative), in milliseconds.
    pub fn subtitle_delay(ms: i64) {
        with_activity(|env, activity| {
            env.call_method(activity, "videoSubtitleDelay", "(J)V", &[JValue::Long(ms)])?;
            Ok(())
        });
    }

    pub fn select_track(kind: &str, id: &str) {
        with_activity(|env, activity| {
            let kind = env.new_string(kind)?;
            let id = env.new_string(id)?;
            env.call_method(activity, "videoSelectTrack", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&kind), JValue::Object(&id)])?;
            Ok(())
        });
    }

    pub fn take_text(id: u64) -> Option<String> {
        let mut slot = TEXT.lock().ok()?;
        if slot.as_ref().is_some_and(|(waiting, _)| *waiting == id) {
            return slot.take().map(|(_, text)| text);
        }
        None
    }

    pub fn ask_text(id: u64, title: &str, current: &str, password: bool, multiline: bool) {
        with_activity(|env, activity| {
            let id = env.new_string(id.to_string())?;
            let title = env.new_string(title)?;
            let current = env.new_string(current)?;
            env.call_method(
                activity,
                "textDialog",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;ZZ)V",
                &[
                    JValue::Object(&id),
                    JValue::Object(&title),
                    JValue::Object(&current),
                    JValue::Bool(password as u8),
                    JValue::Bool(multiline as u8),
                ],
            )?;
            Ok(())
        });
    }

    pub fn play(slot: usize, url: &str, user_agent: &str, buffer_seconds: u32, live: bool, audio: bool) {
        with_activity(|env, activity| {
            let url = env.new_string(url)?;
            let user_agent = env.new_string(user_agent)?;
            env.call_method(
                activity,
                "videoPlay",
                "(ILjava/lang/String;Ljava/lang/String;IZZ)V",
                &[
                    JValue::Int(slot as i32),
                    JValue::Object(&url),
                    JValue::Object(&user_agent),
                    JValue::Int(buffer_seconds as i32),
                    JValue::Bool(live as u8),
                    JValue::Bool(audio as u8),
                ],
            )?;
            Ok(())
        });
    }

    pub fn stop_all() {
        if let Ok(mut rects) = RECTS.lock() {
            *rects = [None; 4];
        }
        with_activity(|env, activity| {
            env.call_method(activity, "videoStopAll", "()V", &[])?;
            Ok(())
        });
    }

    pub fn set_rect(slot: usize, rect: [i32; 4]) {
        if let Ok(mut rects) = RECTS.lock() {
            if rects[slot] == Some(rect) {
                return;
            }
            rects[slot] = Some(rect);
        }
        with_activity(|env, activity| {
            env.call_method(
                activity,
                "videoLayout",
                "(IIIII)V",
                &[
                    JValue::Int(slot as i32),
                    JValue::Int(rect[0]),
                    JValue::Int(rect[1]),
                    JValue::Int(rect[2]),
                    JValue::Int(rect[3]),
                ],
            )?;
            Ok(())
        });
    }

    pub fn toggle_pause() {
        with_activity(|env, activity| {
            env.call_method(activity, "videoTogglePause", "()V", &[])?;
            Ok(())
        });
    }

    pub fn seek_by(ms: i64) {
        with_activity(|env, activity| {
            env.call_method(activity, "videoSeekBy", "(J)V", &[JValue::Long(ms)])?;
            Ok(())
        });
    }

    pub fn set_audio(slot: usize) {
        with_activity(|env, activity| {
            env.call_method(activity, "videoSetAudio", "(I)V", &[JValue::Int(slot as i32)])?;
            Ok(())
        });
    }

    pub fn status(slot: usize) -> VideoStatus {
        let line = with_activity(|env, activity| {
            let value = env.call_method(activity, "videoStatus", "(I)Ljava/lang/String;", &[JValue::Int(slot as i32)])?.l()?;
            let value = JString::from(value);
            let line: String = env.get_string(&value)?.into();
            Ok(line)
        });
        line.map(|l| parse_status(&l)).unwrap_or_default()
    }

    /// Plays a YouTube trailer full screen over the interface, with YouTube's embedded player.
    pub fn play_trailer(youtube_id: &str, title: &str) -> bool {
        with_activity(|env, activity| {
            let id = env.new_string(youtube_id)?;
            let title = env.new_string(title)?;
            env.call_method(activity, "playTrailer", "(Ljava/lang/String;Ljava/lang/String;)V", &[JValue::Object(&id), JValue::Object(&title)])?;
            Ok(())
        })
        .is_some()
    }

    pub fn open_url(url: &str) -> bool {
        with_activity(|env, activity| {
            let url = env.new_string(url)?;
            env.call_method(activity, "openUrl", "(Ljava/lang/String;)Z", &[JValue::Object(&url)])?.z()
        })
        .unwrap_or(false)
    }

    pub fn device_name() -> String {
        with_activity(|env, activity| {
            let value = env.call_method(activity, "deviceName", "()Ljava/lang/String;", &[])?.l()?;
            let value = JString::from(value);
            let name: String = env.get_string(&value)?.into();
            Ok(name)
        })
        .unwrap_or_else(|| "Android TV".to_string())
    }

    /// The installed app's version code and name.
    pub fn app_version() -> (i64, String) {
        let text = with_activity(|env, activity| {
            let value = env.call_method(activity, "appVersion", "()Ljava/lang/String;", &[])?.l()?;
            let value = JString::from(value);
            let text: String = env.get_string(&value)?.into();
            Ok(text)
        })
        .unwrap_or_default();
        let (code, name) = text.split_once('|').unwrap_or(("0", ""));
        (code.parse().unwrap_or(0), name.to_string())
    }

    /// Opens Android's voice input. What was said arrives as typed text for `id`. False when the TV has none.
    pub fn ask_voice(id: u64) -> bool {
        with_activity(|env, activity| {
            let id = env.new_string(id.to_string())?;
            env.call_method(activity, "voiceSearch", "(Ljava/lang/String;)Z", &[JValue::Object(&id)])?.z()
        })
        .unwrap_or(false)
    }

    /// While the microphone is listening: the words heard so far (empty at first). None when it isn't.
    pub fn voice_state() -> Option<String> {
        let state: String = with_activity(|env, activity| {
            let value = env.call_method(activity, "voiceState", "()Ljava/lang/String;", &[])?.l()?;
            let value = JString::from(value);
            let text: String = env.get_string(&value)?.into();
            Ok(text)
        })
        .unwrap_or_default();
        state.strip_prefix("listening").map(|rest| rest.trim_start_matches('|').to_string())
    }

    /// Stops listening without searching.
    pub fn cancel_voice() {
        let _ = with_activity(|env, activity| env.call_method(activity, "cancelVoice", "()V", &[]).map(|_| ()));
    }

    /// Whether the TV has voice input at all, for Search's microphone button.
    pub fn has_voice() -> bool {
        with_activity(|env, activity| env.call_method(activity, "hasVoiceSearch", "()Z", &[])?.z()).unwrap_or(false)
    }

    /// Asks Android to wake the TV at these times (seconds since 1970), for reminders. An empty list cancels.
    pub fn schedule_wake(times: &[i64]) {
        let millis: Vec<i64> = times.iter().map(|t| t * 1000).collect();
        let _ = with_activity(|env, activity| {
            let array = env.new_long_array(millis.len() as i32)?;
            env.set_long_array_region(&array, 0, &millis)?;
            env.call_method(activity, "scheduleWake", "([J)V", &[JValue::Object(&array)])?;
            Ok(())
        });
    }

    /// Hands a downloaded update to Android's installer, which asks the person to confirm.
    pub fn install_update(path: &str) -> bool {
        with_activity(|env, activity| {
            let path = env.new_string(path)?;
            env.call_method(activity, "installUpdate", "(Ljava/lang/String;)Z", &[JValue::Object(&path)])?.z()
        })
        .unwrap_or(false)
    }

    /// What last went wrong with an update, or "".
    pub fn update_problem() -> String {
        with_activity(|env, activity| {
            let value = env.call_method(activity, "updateProblem", "()Ljava/lang/String;", &[])?.l()?;
            let value = JString::from(value);
            let text: String = env.get_string(&value)?.into();
            Ok(text)
        })
        .unwrap_or_default()
    }

    /// Forgets the last update problem.
    /// Hands Android's side an automatic update to install when the app goes to the background ("" forgets it).
    pub fn set_pending_update(path: &str) {
        let _ = with_activity(|env, activity| {
            let path = env.new_string(path)?;
            env.call_method(activity, "setPendingUpdate", "(Ljava/lang/String;)V", &[JValue::Object(&path)])?;
            Ok(())
        });
    }

    /// Notes why an update can't be taken, as the installer's own problems are, for About and the server.
    pub fn note_update_problem(text: &str) {
        let _ = with_activity(|env, activity| {
            let text = env.new_string(text)?;
            env.call_method(activity, "noteUpdateProblem", "(Ljava/lang/String;)V", &[JValue::Object(&text)])?;
            Ok(())
        });
    }

    pub fn clear_update_problem() {
        let _ = with_activity(|env, activity| {
            env.call_method(activity, "clearUpdateProblem", "()V", &[])?;
            Ok(())
        });
    }

    /// Whether Android lets this app install its own updates ("Install unknown apps").
    pub fn can_install_updates() -> bool {
        with_activity(|env, activity| env.call_method(activity, "canInstallUpdates", "()Z", &[])?.z()).unwrap_or(false)
    }

    /// Opens the TV's setting that lets this app install updates, and notes the problem for the server.
    pub fn ask_install_permission() {
        let _ = with_activity(|env, activity| {
            env.call_method(activity, "askInstallPermission", "()V", &[])?;
            Ok(())
        });
    }
}

#[cfg(not(target_os = "android"))]
mod imp {
    use super::*;

    pub fn set_ctx(_ctx: egui::Context) {}
    pub fn poll_input(_raw: &mut egui::RawInput) {}
    pub fn take_text(_id: u64) -> Option<String> {
        None
    }
    pub fn ask_text(_id: u64, _title: &str, _current: &str, _password: bool, _multiline: bool) {}
    pub fn play(_slot: usize, _url: &str, _user_agent: &str, _buffer_seconds: u32, _live: bool, _audio: bool) {}
    pub fn stop_all() {}
    pub fn set_rect(_slot: usize, _rect: [i32; 4]) {}
    pub fn toggle_pause() {}
    pub fn seek_by(_ms: i64) {}
    pub fn set_audio(_slot: usize) {}
    pub fn status(_slot: usize) -> VideoStatus {
        VideoStatus::default()
    }
    pub fn open_url(_url: &str) -> bool {
        false
    }
    pub fn play_trailer(_youtube_id: &str, _title: &str) -> bool {
        false
    }
    pub fn device_name() -> String {
        "Android TV".to_string()
    }
    pub fn on_stop(_work: impl Fn() + Send + Sync + 'static) {}
    pub fn app_version() -> (i64, String) {
        (0, String::new())
    }
    pub fn ask_voice(_id: u64) -> bool {
        false
    }
    pub fn has_voice() -> bool {
        false
    }
    pub fn voice_state() -> Option<String> {
        None
    }
    pub fn cancel_voice() {}
    pub fn schedule_wake(_times: &[i64]) {}
    pub fn install_update(_path: &str) -> bool {
        false
    }
    pub fn update_problem() -> String {
        String::new()
    }
    pub fn clear_update_problem() {}
    pub fn note_update_problem(_text: &str) {}
    pub fn set_pending_update(_path: &str) {}
    pub fn can_install_updates() -> bool {
        false
    }
    pub fn ask_install_permission() {}
    pub fn text_dialog_cancelled() -> bool {
        false
    }
    pub fn set_host_options(_boot: bool, _wake: bool, _pip: bool) {}
    pub fn video_options(_text: &str) {}
    pub fn set_display_mode(_mode: &str) {}
    pub fn emoji_pixels(_cluster: &str, _text_px: u32) -> Option<(u32, u32, bool, Vec<u32>)> {
        None
    }
    pub fn external_subtitle(_url: &str) {}
    pub fn subtitle_style(_style: &str) {}
    pub fn subtitle_delay(_ms: i64) {}
    pub fn open_external(_url: &str, _title: &str) -> bool {
        false
    }
    pub fn enter_pip() {}
    pub fn in_pip() -> bool {
        false
    }
    pub fn forget_rects() {}
    pub fn exit_app() {}
    pub fn clipboard() -> String {
        String::new()
    }
    pub fn pick_file(_id: u64) -> bool {
        false
    }
    pub fn tracks(_kind: &str) -> Vec<(String, String)> {
        Vec::new()
    }
    pub fn select_track(_kind: &str, _id: &str) {}
}

pub use imp::*;

/// Turns a rectangle on screen into the whole pixels the video player is placed by.
pub fn rect_in_pixels(ctx: &egui::Context, rect: Rect) -> [i32; 4] {
    let scale = ctx.pixels_per_point();
    [
        (rect.left() * scale).round() as i32,
        (rect.top() * scale).round() as i32,
        (rect.width() * scale).round() as i32,
        (rect.height() * scale).round() as i32,
    ]
}

/// The app is drawn on a clear layer above the video. This cuts a window in that layer, so the video
/// shows through at this spot while everything else stays drawn over it.
pub fn punch_hole(painter: &egui::Painter, rect: Rect) {
    use eframe::glow::{self, HasContext};
    let callback = eframe::egui_glow::CallbackFn::new(|info, painter| {
        let clip = info.clip_rect_in_pixels();
        let gl = painter.gl();
        unsafe {
            gl.enable(glow::SCISSOR_TEST);
            gl.scissor(clip.left_px, clip.from_bottom_px, clip.width_px, clip.height_px);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
        }
    });
    // The cut stays inside this rectangle, however wide the painter's own area is.
    painter.with_clip_rect(rect.intersect(painter.clip_rect())).add(egui::PaintCallback { rect, callback: Arc::new(callback) });
}

/// For clickable things the remote reaches through a screen's own cursor. On a TV, the remote's general
/// movement between controls skips them, so it stays among the controls of the page in front.
pub fn sense_click() -> Sense {
    if INSIDE {
        Sense { click: true, drag: false, focusable: false }
    } else {
        Sense::click()
    }
}

/// A scrolling list. On a TV it has no touch dragging, which would otherwise count as a control that
/// the remote could land on without anything showing on screen.
pub fn scroll_area() -> egui::ScrollArea {
    egui::ScrollArea::vertical().drag_to_scroll(!INSIDE)
}

/// An invisible starting point at the top of a page. The remote moves on from it to the page's first
/// control straight away, so it never lands on a control hidden behind the page.
pub fn focus_anchor(ui: &mut egui::Ui, wanted: bool) {
    if !INSIDE {
        return;
    }
    let (_, response) = ui.allocate_exact_size(Vec2::new(1.0, 1.0), Sense::click());
    ui.ctx().data_mut(|d| d.insert_temp(egui::Id::new("tv_anchor"), response.id));
    if wanted {
        response.request_focus();
    }
}

/// A text box. On a computer it's a normal one. On a TV it's a control you select with the remote:
/// pressing OK opens the on-screen keyboard, so the arrow keys never get trapped inside it.
pub struct TextField<'a> {
    value: &'a mut String,
    hint: Option<WidgetText>,
    password: bool,
    multiline: bool,
    frame: bool,
    width: f32,
    font: Option<FontId>,
    text_color: Option<Color32>,
    open_now: bool,
}

impl<'a> TextField<'a> {
    pub fn new(value: &'a mut String) -> Self {
        TextField { value, hint: None, password: false, multiline: false, frame: true, width: f32::INFINITY, font: None, text_color: None, open_now: false }
    }

    pub fn hint(mut self, hint: impl Into<WidgetText>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    pub fn multiline(mut self) -> Self {
        self.multiline = true;
        self
    }

    pub fn frameless(mut self) -> Self {
        self.frame = false;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn font(mut self, font: FontId) -> Self {
        self.font = Some(font);
        self
    }

    pub fn text_color(mut self, color: Color32) -> Self {
        self.text_color = Some(color);
        self
    }

    /// Asks for the box to be ready for typing right now.
    pub fn open_now(mut self, open: bool) -> Self {
        self.open_now = open;
        self
    }

    pub fn show(self, ui: &mut egui::Ui) -> Response {
        if INSIDE {
            self.show_for_remote(ui)
        } else {
            self.show_for_keyboard(ui)
        }
    }

    fn show_for_keyboard(self, ui: &mut egui::Ui) -> Response {
        let mut edit = if self.multiline {
            egui::TextEdit::multiline(self.value).desired_rows(2)
        } else {
            egui::TextEdit::singleline(self.value)
        };
        edit = edit.password(self.password).desired_width(self.width).frame(self.frame);
        if let Some(hint) = self.hint {
            edit = edit.hint_text(hint);
        }
        if let Some(font) = self.font {
            edit = edit.font(font);
        }
        if let Some(color) = self.text_color {
            edit = edit.text_color(color);
        }
        let response = ui.add(edit);
        if self.open_now {
            response.request_focus();
        }
        response
    }

    fn show_for_remote(self, ui: &mut egui::Ui) -> Response {
        let font = self.font.unwrap_or_else(|| egui::TextStyle::Body.resolve(ui.style()));
        let rows = if self.multiline { 2.0 } else { 1.0 };
        let height = ui.fonts(|f| f.row_height(&font)) * rows + if self.frame { 10.0 } else { 0.0 };
        let width = if self.width.is_finite() { self.width.min(ui.available_width()) } else { ui.available_width() };
        let (rect, mut response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        let id = response.id.value();
        if let Some(text) = take_text(id) {
            *self.value = text;
            response.mark_changed();
        }
        let hint = self.hint.as_ref().map(|h| h.text().to_string()).unwrap_or_default();
        if response.clicked() || self.open_now {
            ask_text(id, &hint, self.value, self.password, self.multiline);
        }
        let visuals = ui.visuals().clone();
        if self.frame {
            ui.painter().rect_filled(rect, 3.0, visuals.extreme_bg_color);
        }
        if response.has_focus() {
            ui.painter().rect_stroke(rect.expand(2.0), 4.0, Stroke::new(2.0_f32, visuals.selection.bg_fill));
        }
        let (text, color) = if self.value.is_empty() {
            (hint, Color32::from_gray(120))
        } else if self.password {
            ("•".repeat(self.value.chars().count()), self.text_color.unwrap_or(crate::theme::TEXT))
        } else {
            (self.value.clone(), self.text_color.unwrap_or(crate::theme::TEXT))
        };
        let inset = if self.frame { 6.0 } else { 0.0 };
        ui.painter_at(rect).text(
            rect.left_center() + Vec2::new(inset, 0.0),
            egui::Align2::LEFT_CENTER,
            text,
            font,
            color,
        );
        response
    }
}

/// Whether finished text was just confirmed in a text box.
pub fn submitted(ui: &egui::Ui, response: &Response) -> bool {
    if INSIDE {
        response.changed()
    } else {
        response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
    }
}

/// Brings the control the remote just moved to into view.
pub fn follow_focus(ui: &mut egui::Ui) {
    if !INSIDE {
        return;
    }
    let focused = ui.memory(|m| m.focused());
    let id = egui::Id::new("tv_followed_focus");
    let last: Option<egui::Id> = ui.ctx().data(|d| d.get_temp(id));
    if focused != last {
        ui.ctx().data_mut(|d| d.insert_temp(id, focused));
        if let Some(response) = focused.and_then(|f| ui.ctx().read_response(f)) {
            ui.scroll_to_rect(response.rect.expand(10.0), None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_remote_s_keys_reach_the_screens() {
        assert_eq!(key_for(19), Some(egui::Key::ArrowUp));
        assert_eq!(key_for(23), Some(egui::Key::Enter));
        assert_eq!(key_for(4), Some(egui::Key::Escape));
        assert_eq!(key_for(82), Some(egui::Key::M));
        assert_eq!(key_for(166), Some(egui::Key::PageUp));
        assert_eq!(key_for(8), Some(egui::Key::Num1));
        assert_eq!(key_for(41), Some(egui::Key::M));
        assert_eq!(key_for(24), None); // Volume stays with the TV itself.
    }

    #[test]
    fn the_player_s_status_is_read() {
        let status = parse_status("playing;0;6000;-1;1920;1080;60;");
        assert_eq!(status.state, VideoState::Playing);
        assert!(!status.paused);
        assert_eq!(status.position_ms, 6000);
        assert_eq!(status.duration_ms, -1);
        assert_eq!((status.width, status.height, status.fps), (1920, 1080, 60));
        let failed = parse_status("failed;1;0;0;0;0;0;the stream didn't respond; try again");
        assert_eq!(failed.state, VideoState::Failed);
        assert!(failed.paused);
        assert_eq!(failed.error, "the stream didn't respond; try again");
        assert_eq!(parse_status("").state, VideoState::Idle);
        let retrying = parse_status("loading;0;0;-1;0;0;0;Reconnecting… (try 2 of 5)");
        assert_eq!(retrying.loading_text(), "Reconnecting… (try 2 of 5)");
        assert_eq!(parse_status("loading;0;0;-1;0;0;0;").loading_text(), "Loading…");
    }
}
