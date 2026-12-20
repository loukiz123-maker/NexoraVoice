use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Margin, Stroke, Style,
    Theme, ThemePreference, Visuals,
};
use nexorashot_core::fonts::{EMBEDDED_DEJAVU_BOLD, EMBEDDED_DEJAVU_REGULAR};
use nexorashot_core::Rgba8;
use std::sync::Arc;

// Палитра современного тёмного интерфейса NexoraShot.
pub const BG_APP: Color32 = Color32::from_rgb(17, 20, 27);
pub const BG_PANEL: Color32 = Color32::from_rgb(24, 28, 37);
pub const BG_SURFACE: Color32 = Color32::from_rgb(33, 39, 51);
pub const BG_SURFACE_HOVER: Color32 = Color32::from_rgb(43, 50, 66);
pub const BG_CANVAS_VIEWPORT: Color32 = Color32::from_rgb(14, 17, 23);

pub const BORDER_SUBTLE: Color32 = Color32::from_rgb(48, 56, 73);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(72, 83, 108);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(236, 240, 247);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 165, 184);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(112, 123, 144);

pub const ACCENT: Color32 = Color32::from_rgb(108, 140, 255);
pub const ACCENT_HOVER: Color32 = Color32::from_rgb(130, 158, 255);
pub const ACCENT_TEAL: Color32 = Color32::from_rgb(56, 198, 190);
pub const WARNING: Color32 = Color32::from_rgb(238, 171, 68);
pub const DANGER: Color32 = Color32::from_rgb(230, 88, 98);
pub const SUCCESS: Color32 = Color32::from_rgb(72, 199, 142);

pub fn install_theme_and_fonts(ctx: &egui::Context) {
    // Подключаем встроенный DejaVu Sans (полная поддержка русского и казахского алфавитов)
    // как основной шрифт интерфейса, чтобы текст всегда читался без пропусков глифов.
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "dejavu_sans".to_owned(),
        Arc::new(FontData::from_static(EMBEDDED_DEJAVU_REGULAR)),
    );
    fonts.font_data.insert(
        "dejavu_sans_bold".to_owned(),
        Arc::new(FontData::from_static(EMBEDDED_DEJAVU_BOLD)),
    );

    fonts
        .families
        .entry(FontFamily::Proportional)
        .or_default()
        .insert(0, "dejavu_sans".to_owned());
    fonts
        .families
        .entry(FontFamily::Monospace)
        .or_default()
        .insert(0, "dejavu_sans".to_owned());
    fonts.families.insert(
        FontFamily::Name("bold".into()),
        vec!["dejavu_sans_bold".to_owned(), "dejavu_sans".to_owned()],
    );

    ctx.set_fonts(fonts);
    ctx.set_theme(ThemePreference::Dark);

    let mut visuals = Visuals::dark();
    visuals.dark_mode = true;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_PANEL;
    visuals.extreme_bg_color = BG_APP;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.selection.bg_fill = Color32::from_rgba_unmultiplied(108, 140, 255, 85);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.window_corner_radius = CornerRadius::same(12);
    visuals.window_stroke = Stroke::new(1.0, BORDER_STRONG);
    visuals.popup_shadow.color = Color32::from_black_alpha(150);

    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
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

    visuals.widgets.active.bg_fill = Color32::from_rgb(56, 72, 108);
    visuals.widgets.active.weak_bg_fill = Color32::from_rgb(56, 72, 108);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_HOVER);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);

    ctx.set_visuals_of(Theme::Dark, visuals);
    ctx.all_styles_mut(|style: &mut Style| {
        style.spacing.item_spacing = egui::vec2(7.0, 6.0);
        style.spacing.button_padding = egui::vec2(10.0, 6.0);
        style.spacing.window_margin = Margin::same(14);
        style.spacing.interact_size.y = 26.0;
    });
}

pub fn rgba8_to_color32(c: Rgba8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r, c.g, c.b, c.a)
}

pub fn color32_to_rgba8(c: Color32) -> Rgba8 {
    let [r, g, b, a] = c.to_srgba_unmultiplied();
    Rgba8::rgba(r, g, b, a)
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(BG_SURFACE)
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(14))
}

pub fn section_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(Color32::from_rgb(28, 33, 44))
        .stroke(Stroke::new(1.0, BORDER_SUBTLE))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Margin::same(10))
}
