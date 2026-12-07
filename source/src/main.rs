#![cfg_attr(not(test), windows_subsystem = "windows")]

fn main() -> eframe::Result<()> {
    channelboard_tv::run_desktop()
}
