//! Channelboard: a TV guide and player for your own playlists. Runs on Android TV, and on a computer
//! for testing.

mod admin;
mod app;
mod debrid;
mod dispatcharr;
mod epg;
mod model;
mod options;
mod phone;
mod player;
mod playlist;
mod sports;
mod stremio;
mod theme;
mod tv;
mod ui_guide;
mod ui_search;
mod ui_reminder;
mod ui_menu;
mod ui_menu_draw;
mod ui_menu_more;
mod ui_ondemand;
mod ui_vodplayer;
mod ui_subs;
mod emoji;
mod schema;
mod scrob;
mod selfupdate;
mod ui_scrob;
mod sync;
mod ui_continue;
mod ui_watched;
mod ui_osd;
mod ui_pin;
mod ui_player;
mod ui_settings;
mod ui_sports;
mod ui_vod;
mod ui_welcome;
mod util;
mod vodmatch;

/// Starts the app on a computer.
pub fn run_desktop() -> eframe::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let value_of = |flag: &str| {
        args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned()
    };
    let screenshot = value_of("--screenshot");
    let screen = value_of("--screen");
    // Only used by screenshot runs, to test keyboard paths: --keys ArrowDown,Enter,ArrowLeft
    let keys: Vec<egui::Key> = value_of("--keys")
        .map(|list| list.split(',').filter_map(egui::Key::from_name).collect())
        .unwrap_or_default();

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(util::APP_NAME)
            .with_inner_size([1280.0, 720.0])
            .with_min_inner_size([960.0, 600.0]),
        ..Default::default()
    };
    eframe::run_native(
        util::STORE_NAME,
        options,
        Box::new(move |cc| {
            let mut app = app::App::new(cc, screenshot, screen);
            app.scripted_keys = keys;
            Ok(Box::new(app))
        }),
    )
}

/// Android starts the app here.
#[cfg(target_os = "android")]
#[no_mangle]
fn android_main(android: winit::platform::android::activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Warn).with_tag("channelboard"));
    std::panic::set_hook(Box::new(|info| {
        // Only where it happened: a panic's own message could quote an address with a password in it.
        let place = info.location().map(|l| format!("{}:{}", l.file(), l.line())).unwrap_or_default();
        log::error!("the app stopped unexpectedly at {place}");
    }));
    util::set_android_folders(android.internal_data_path(), android.external_data_path());
    let options = eframe::NativeOptions {
        event_loop_builder: Some(Box::new(move |builder| {
            use winit::platform::android::EventLoopBuilderExtAndroid;
            builder.with_android_app(android);
        })),
        // The video sits beneath the app, and shows through wherever nothing is drawn.
        viewport: egui::ViewportBuilder::default().with_transparent(true),
        ..Default::default()
    };
    let result = eframe::run_native(
        util::STORE_NAME,
        options,
        Box::new(|cc| {
            tv::set_ctx(cc.egui_ctx.clone());
            Ok(Box::new(app::App::new(cc, None, None)))
        }),
    );
    if let Err(e) = result {
        log::error!("the app couldn't start its display: {e}");
    }
}
