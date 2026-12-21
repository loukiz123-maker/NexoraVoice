use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Stroke};
use std::sync::Arc;

pub const BG_WINDOW: Color32 = Color32::from_rgb(13, 18, 24);
pub const BG_PANEL: Color32 = Color32::from_rgb(19, 26, 34);
pub const BG_SURFACE: Color32 = Color32::from_rgb(25, 34, 45);
pub const BG_SURFACE_HOVER: Color32 = Color32::from_rgb(33, 46, 61);
pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(44, 59, 76);

pub const ACCENT: Color32 = Color32::from_rgb(34, 211, 238);
pub const ACCENT_EMERALD: Color32 = Color32::from_rgb(52, 211, 153);
pub const ACCENT_BG: Color32 = Color32::from_rgb(20, 62, 74);
pub const WARNING: Color32 = Color32::from_rgb(245, 184, 78);
pub const DANGER: Color32 = Color32::from_rgb(244, 96, 108);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(232, 241, 247);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(159, 179, 196);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 132, 148);

const DEJAVU_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans.ttf");
const DEJAVU_BOLD: &[u8] = include_bytes!("../../../assets/fonts/DejaVuSans-Bold.ttf");

pub fn apply_theme(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu_regular".to_owned(),
        Arc::new(FontData::from_static(DEJAVU_REGULAR)),
    );
    fonts.font_data.insert(
        "dejavu_bold".to_owned(),
        Arc::new(FontData::from_static(DEJAVU_BOLD)),
    );
    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "dejavu_regular".to_owned());
    fonts
        .families
        .entry(FontFamily::Name("bold".into()))
        .or_default()
        .push("dejavu_bold".to_owned());
    fonts
        .families
        .entry(FontFamily::Name("bold".into()))
        .or_default()
        .push("dejavu_regular".to_owned());
    ctx.set_fonts(fonts);

    let mut style = (*ctx.style_of(egui::Theme::Dark)).clone();
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_PANEL;
    visuals.panel_fill = BG_WINDOW;
    visuals.extreme_bg_color = Color32::from_rgb(10, 14, 19);
    visuals.faint_bg_color = BG_SURFACE;
    visuals.window_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.window_corner_radius = CornerRadius::same(10);
    visuals.selection.bg_fill = ACCENT_BG;
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.override_text_color = Some(TEXT_PRIMARY);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(7);

    visuals.widgets.inactive.bg_fill = BG_SURFACE;
    visuals.widgets.inactive.weak_bg_fill = BG_SURFACE;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);

    visuals.widgets.hovered.bg_fill = BG_SURFACE_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BG_SURFACE_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);

    visuals.widgets.active.bg_fill = ACCENT_BG;
    visuals.widgets.active.weak_bg_fill = ACCENT_BG;
    visuals.widgets.active.bg_stroke = Stroke::new(1.2, ACCENT);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    ctx.set_style_of(egui::Theme::Dark, style);
    ctx.set_theme(egui::Theme::Dark);
}
