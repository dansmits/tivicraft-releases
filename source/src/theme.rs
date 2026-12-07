//! The colour themes. Each has an accent and a light accent, and a background with a darker and a lighter
//! shade, all worked out from the theme's hue; the neutral ones borrow the blue accent.

use egui::Color32;

#[derive(Clone, Copy)]
pub struct Theme {
    pub name: &'static str,
    pub accent_light: Color32,
    pub accent: Color32,
    pub bg: Color32,
    pub bg_dark: Color32,
    pub bg_light: Color32,
    /// The chosen row's fill and text, from the Selection color setting.
    pub selection: Color32,
    pub selection_text: Color32,
}

const fn c(rgb: u32) -> Color32 {
    Color32::from_rgb((rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8)
}

const fn theme(name: &'static str, light: u32, accent: u32, bg: u32, dark: u32, lighter: u32) -> Theme {
    Theme {
        name,
        accent_light: c(light),
        accent: c(accent),
        bg: c(bg),
        bg_dark: c(dark),
        bg_light: c(lighter),
        selection: c(0xe2e5e9),
        selection_text: Color32::from_rgb(24, 24, 24),
    }
}

pub const THEMES: [Theme; 18] = [
    theme("Amber", 0xf6d78d, 0xf9b515, 0x3c3118, 0x261f10, 0x514321),
    theme("Black", 0x84b9f6, 0x3086e8, 0x101010, 0x050505, 0x1c1c1c),
    theme("Blue", 0x95c2ef, 0x2587e9, 0x172a3d, 0x0e1b27, 0x1f3954),
    theme("Blue grey", 0xb6c4ce, 0x6d8ca2, 0x232b31, 0x161b1f, 0x303b43),
    theme("Brown", 0xd1bdb2, 0xa97c66, 0x342720, 0x211914, 0x47352c),
    theme("Cyan", 0x93e4f1, 0x21d2ed, 0x18383d, 0x0f2327, 0x204c53),
    theme("Dark", 0x84b9f6, 0x3086e8, 0x1f232a, 0x14171c, 0x2c313a),
    theme("Dark grey", 0x84b9f6, 0x3086e8, 0x282828, 0x1a1a1a, 0x353535),
    theme("Green", 0xa6ddae, 0x4bc35b, 0x183d1c, 0x0f2712, 0x205327),
    theme("Grey", 0xe5e5e5, 0xa3a3a3, 0x3a3a3a, 0x2a2a2a, 0x4a4a4a),
    theme("Indigo", 0xa4ace0, 0x4557c9, 0x171c3d, 0x0e1227, 0x1f2654),
    theme("Lime", 0xdee89b, 0xc5db33, 0x383d17, 0x24270f, 0x4c5320),
    theme("Orange", 0xf6c28d, 0xf98715, 0x3e2a16, 0x281b0e, 0x55391e),
    theme("Pink", 0xee96b9, 0xe72774, 0x3e1626, 0x280e18, 0x551e34),
    theme("Purple", 0xd4a4e0, 0xaf45c9, 0x36173d, 0x220e27, 0x491f54),
    theme("Red", 0xef9b95, 0xe93225, 0x3f1815, 0x280f0d, 0x56211d),
    theme("Teal", 0x96eee2, 0x27e7cd, 0x173d38, 0x0e2724, 0x1f544d),
    theme("Yellow", 0xf4ea8f, 0xf5df19, 0x3d3a17, 0x27250e, 0x544e1f),
];

pub const TEXT: Color32 = c(0xeeeeee);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xa8, 0xa8, 0xa8);
pub const LIVE_RED: Color32 = c(0xf04848);

/// Text in the guide's heavier weight.
pub fn bold(size: f32) -> egui::FontId {
    egui::FontId::new(size, egui::FontFamily::Name("bold".into()))
}

/// Roboto 2.138 (Apache 2.0, see NOTICE.md), for a TV whose own Roboto can't be used.
const ROBOTO_REGULAR: &[u8] = include_bytes!("../assets/fonts/Roboto-Regular.ttf");
const ROBOTO_MEDIUM: &[u8] = include_bytes!("../assets/fonts/Roboto-Medium.ttf");

/// Whether a font file is a variable font (it has an `fvar` table). egui draws those with stray stems and
/// notches where a letter's parts overlap, as on Android 14's Roboto, so they're never used.
fn is_variable(data: &[u8]) -> bool {
    let count = data.get(4..6).map_or(0, |b| u16::from_be_bytes([b[0], b[1]]) as usize);
    (0..count).any(|i| data.get(12 + 16 * i..16 + 16 * i) == Some(b"fvar".as_slice()))
}

/// The first of these files that exists and isn't a variable font.
fn first_static(folder: &str, names: &[&str]) -> Option<Vec<u8>> {
    names.iter().filter_map(|name| std::fs::read(format!("{folder}{name}")).ok()).find(|data| !is_variable(data))
}

/// Uses the device's own sans-serif when it has a usable one, otherwise the Roboto built into the app.
pub fn load_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    // Android TVs have Roboto: Android 13 and later make Roboto-Regular a variable font and add
    // RobotoStatic-Regular, and some drop Roboto-Medium. Computers have Segoe UI.
    let (folder, regular, heavy): (&str, &[&str], &[&str]) = if crate::tv::INSIDE {
        ("/system/fonts/", &["Roboto-Regular.ttf", "RobotoStatic-Regular.ttf"], &["Roboto-Medium.ttf", "RobotoStatic-Medium.ttf"])
    } else {
        ("C:\\Windows\\Fonts\\", &["segoeui.ttf"], &["seguisb.ttf"])
    };
    let regular = first_static(folder, regular).unwrap_or_else(|| ROBOTO_REGULAR.to_vec());
    let heavy = first_static(folder, heavy).unwrap_or_else(|| ROBOTO_MEDIUM.to_vec());
    let regular_list = fonts.families.get(&egui::FontFamily::Proportional).cloned().unwrap_or_default();
    let mut bold_list = regular_list.clone();
    fonts.font_data.insert("system".into(), egui::FontData::from_owned(regular));
    if let Some(list) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
        list.insert(0, "system".into());
    }
    bold_list.insert(0, "system".into());
    fonts.font_data.insert("system-bold".into(), egui::FontData::from_owned(heavy));
    bold_list.insert(0, "system-bold".into());
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_list);
    ctx.set_fonts(fonts);
}

pub fn by_name(name: &str) -> Theme {
    THEMES.iter().find(|t| t.name == name).copied().unwrap_or(THEMES[6])
}

/// Background, accent and selection colors are chosen separately in Appearance.
pub fn compose(background: &str, accent: &str, selection: &str) -> Theme {
    let mut out = by_name(background);
    let source = by_name(accent);
    if accent == "Black" {
        out.accent = c(0x4a4a4a);
        out.accent_light = c(0xc4c4c4);
    } else {
        out.accent = source.accent;
        out.accent_light = source.accent_light;
    }
    if selection == "Accent color" {
        out.selection = out.accent;
        out.selection_text = Color32::WHITE;
    }
    out
}

pub fn apply(ctx: &egui::Context, t: &Theme, font_scale: f32) {
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = t.bg;
    visuals.window_fill = t.bg;
    visuals.extreme_bg_color = t.bg_dark;
    visuals.faint_bg_color = t.bg_light;
    visuals.override_text_color = Some(TEXT);
    visuals.selection.bg_fill = t.accent;
    visuals.selection.stroke.color = Color32::WHITE;
    visuals.hyperlink_color = t.accent_light;
    visuals.widgets.inactive.weak_bg_fill = t.bg_light;
    visuals.widgets.inactive.bg_fill = t.bg_light;
    visuals.widgets.hovered.weak_bg_fill = t.accent;
    visuals.widgets.hovered.bg_fill = t.accent;
    visuals.widgets.active.weak_bg_fill = t.accent;
    visuals.widgets.active.bg_fill = t.accent;
    if crate::tv::INSIDE {
        // Without a mouse, this outline is how you can tell which control the remote is on.
        visuals.widgets.active.bg_stroke = egui::Stroke::new(2.0_f32, Color32::WHITE);
    }
    ctx.set_visuals(visuals);
    if !crate::tv::INSIDE {
        ctx.set_zoom_factor(font_scale.clamp(0.7, 1.6));
    }
}

#[cfg(test)]
mod font_tests {
    use super::*;

    #[test]
    fn the_built_in_roboto_is_static_and_a_variable_font_is_spotted() {
        assert!(!is_variable(ROBOTO_REGULAR));
        assert!(!is_variable(ROBOTO_MEDIUM));
        // A font header with two tables, the second of them `fvar`.
        let mut data = vec![0, 1, 0, 0, 0, 2, 0, 0, 0, 0, 0, 0];
        data.extend_from_slice(b"cmap\0\0\0\0\0\0\0\0\0\0\0\0fvar\0\0\0\0\0\0\0\0\0\0\0\0");
        assert!(is_variable(&data));
        assert!(!is_variable(&data[..20]));
    }
}
