use crate::app::NexoraShotApp;
use crate::theme::{
    self, ACCENT, ACCENT_TEAL, BG_SURFACE, BG_SURFACE_HOVER, BORDER_STRONG, BORDER_SUBTLE, DANGER,
    TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, RichText, ScrollArea,
    Sense, Stroke, StrokeKind, Vec2,
};
use nexorashot_core::{format_unix_timestamp, RecentEntry};
use std::path::PathBuf;

pub fn draw_start_screen(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let available = ui.available_size();
    let max_content_w = available.x.min(1040.0).max(360.0);

    ScrollArea::vertical()
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add_space(28.0);
            ui.horizontal(|ui| {
                let side_pad = ((ui.available_width() - max_content_w) * 0.5).max(16.0);
                ui.add_space(side_pad);
                ui.vertical(|ui| {
                    ui.set_width(max_content_w);

                    // Шапка с логотипом
                    ui.horizontal(|ui| {
                        if let Some(tex) = &app.logo_texture {
                            ui.image(
                                egui::Image::from_texture(egui::load::SizedTexture::from_handle(
                                    tex,
                                ))
                                .fit_to_exact_size(Vec2::splat(60.0)),
                            );
                            ui.add_space(12.0);
                        }
                        ui.vertical(|ui| {
                            ui.label(
                                RichText::new("NexoraShot")
                                    .font(FontId::new(30.0, FontFamily::Name("bold".into())))
                                    .color(TEXT_PRIMARY),
                            );
                            ui.label(
                                RichText::new(
                                    "Самостоятельный редактор изображений и превью для видео",
                                )
                                .size(13.5)
                                .color(TEXT_SECONDARY),
                            );
                        });
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            egui::Frame::new()
                                .fill(Color32::from_rgb(30, 38, 54))
                                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(14))
                                .inner_margin(Margin::symmetric(10, 4))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new("Версия 0.1.0 • Автономный режим")
                                            .size(11.5)
                                            .color(ACCENT_TEAL),
                                    );
                                });
                        });
                    });

                    ui.add_space(22.0);

                    // Баннер восстановления несохранённых снимков (если найдены)
                    if !app.recovery_entries.is_empty() {
                        draw_recovery_banner(app, ui);
                        ui.add_space(16.0);
                    }

                    // Основные действия
                    let card_gap = 14.0;
                    let card_w = ((max_content_w - card_gap * 2.0) / 3.0).max(200.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(card_gap, card_gap);

                        if action_card(
                            ui,
                            Vec2::new(card_w, 128.0),
                            "Новый проект",
                            "Выберите размер: 16:9 обложка,\nквадрат, вертикальный или свой",
                            "Создать",
                            ACCENT,
                        )
                        .clicked()
                        {
                            app.open_new_project_dialog();
                        }

                        if action_card(
                            ui,
                            Vec2::new(card_w, 128.0),
                            "Открыть изображение",
                            "Поддерживаются PNG, JPEG и WebP.\nИсходный файл не изменяется",
                            "Выбрать файл",
                            ACCENT_TEAL,
                        )
                        .clicked()
                        {
                            app.pick_and_open_image_dialog();
                        }

                        if action_card(
                            ui,
                            Vec2::new(card_w, 128.0),
                            "Открыть проект",
                            "Продолжить редактирование\nсохранённого файла .nxshot",
                            "Открыть .nxshot",
                            Color32::from_rgb(166, 130, 255),
                        )
                        .clicked()
                        {
                            app.pick_and_open_project_dialog();
                        }
                    });

                    ui.add_space(10.0);
                    ui.label(
                        RichText::new(
                            "Подсказка: перетащите файл PNG, JPEG, WebP или .nxshot из Dolphin прямо в окно программы.",
                        )
                        .size(12.0)
                        .color(TEXT_MUTED),
                    );

                    ui.add_space(26.0);

                    // Недавние проекты
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Недавние проекты и файлы")
                                .font(FontId::new(17.0, FontFamily::Name("bold".into())))
                                .color(TEXT_PRIMARY),
                        );
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("({})", app.config.recent.len()))
                                .size(13.0)
                                .color(TEXT_MUTED),
                        );
                    });

                    ui.add_space(10.0);

                    if app.config.recent.is_empty() {
                        theme::card_frame().show(ui, |ui| {
                            ui.set_min_width(max_content_w - 30.0);
                            ui.vertical_centered(|ui| {
                                ui.add_space(18.0);
                                ui.label(
                                    RichText::new("Список недавних проектов пока пуст")
                                        .size(14.5)
                                        .color(TEXT_SECONDARY),
                                );
                                ui.add_space(4.0);
                                ui.label(
                                    RichText::new(
                                        "Создайте новый проект или откройте изображение, чтобы оно появилось здесь.",
                                    )
                                    .size(12.0)
                                    .color(TEXT_MUTED),
                                );
                                ui.add_space(18.0);
                            });
                        });
                    } else {
                        let recent_snapshot: Vec<RecentEntry> = app.config.recent.clone();
                        let mut to_open: Option<PathBuf> = None;
                        let mut to_remove: Option<PathBuf> = None;

                        for entry in recent_snapshot {
                            let exists = entry.path.exists();
                            if entry.is_project && exists {
                                app.ensure_thumbnail_requested(&entry.path);
                            }
                            let thumb = app.recent_thumbnails.get(&entry.path);

                            let frame_fill = if exists {
                                BG_SURFACE
                            } else {
                                Color32::from_rgb(31, 31, 38)
                            };
                            let resp = egui::Frame::new()
                                .fill(frame_fill)
                                .stroke(Stroke::new(1.0, BORDER_SUBTLE))
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(Margin::same(10))
                                .show(ui, |ui| {
                                    ui.set_min_width(max_content_w - 22.0);
                                    ui.horizontal(|ui| {
                                        // Миниатюра
                                        let (rect, _) = ui.allocate_exact_size(
                                            Vec2::new(88.0, 52.0),
                                            Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            rect,
                                            CornerRadius::same(6),
                                            Color32::from_rgb(20, 24, 33),
                                        );
                                        if let Some(tex) = thumb {
                                            let [tw, th] = tex.size();
                                            let aspect =
                                                (tw as f32 / th.max(1) as f32).max(0.1);
                                            let fit_w = rect.width().min(rect.height() * aspect);
                                            let fit_h = fit_w / aspect;
                                            let img_rect = egui::Rect::from_center_size(
                                                rect.center(),
                                                Vec2::new(fit_w, fit_h),
                                            );
                                            ui.painter().image(
                                                tex.id(),
                                                img_rect,
                                                egui::Rect::from_min_max(
                                                    egui::pos2(0.0, 0.0),
                                                    egui::pos2(1.0, 1.0),
                                                ),
                                                Color32::WHITE,
                                            );
                                        } else {
                                            let badge = if entry.is_project {
                                                "NXSHOT"
                                            } else {
                                                "ФОТО"
                                            };
                                            ui.painter().text(
                                                rect.center(),
                                                egui::Align2::CENTER_CENTER,
                                                badge,
                                                FontId::proportional(11.0),
                                                TEXT_MUTED,
                                            );
                                        }
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(6),
                                            Stroke::new(1.0, BORDER_SUBTLE),
                                            StrokeKind::Inside,
                                        );

                                        ui.add_space(10.0);
                                        ui.vertical(|ui| {
                                            ui.horizontal(|ui| {
                                                ui.label(
                                                    RichText::new(&entry.name)
                                                        .font(FontId::new(
                                                            14.5,
                                                            FontFamily::Name("bold".into()),
                                                        ))
                                                        .color(if exists {
                                                            TEXT_PRIMARY
                                                        } else {
                                                            TEXT_MUTED
                                                        }),
                                                );
                                                let kind = if entry.is_project {
                                                    "Проект"
                                                } else {
                                                    "Изображение"
                                                };
                                                ui.label(
                                                    RichText::new(format!("• {kind}"))
                                                        .size(11.5)
                                                        .color(TEXT_SECONDARY),
                                                );
                                                if !exists {
                                                    ui.label(
                                                        RichText::new("• Файл не найден")
                                                            .size(11.5)
                                                            .color(DANGER),
                                                    );
                                                }
                                            });
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}×{} пкс  •  {}  •  {}",
                                                    entry.width,
                                                    entry.height,
                                                    format_unix_timestamp(entry.last_opened_unix),
                                                    entry.path.display()
                                                ))
                                                .size(11.5)
                                                .color(TEXT_MUTED),
                                            );
                                        });

                                        ui.with_layout(
                                            Layout::right_to_left(Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(
                                                        egui::Button::new(
                                                            RichText::new("Убрать")
                                                                .size(12.0)
                                                                .color(TEXT_SECONDARY),
                                                        )
                                                        .min_size(Vec2::new(66.0, 28.0)),
                                                    )
                                                    .clicked()
                                                {
                                                    to_remove = Some(entry.path.clone());
                                                }
                                                let open_btn = ui.add_enabled(
                                                    exists,
                                                    egui::Button::new(
                                                        RichText::new("Открыть").size(12.5),
                                                    )
                                                    .fill(if exists {
                                                        Color32::from_rgb(47, 62, 97)
                                                    } else {
                                                        BG_SURFACE
                                                    })
                                                    .min_size(Vec2::new(78.0, 28.0)),
                                                );
                                                if open_btn.clicked() {
                                                    to_open = Some(entry.path.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                            let _ = resp;
                            ui.add_space(6.0);
                        }

                        if let Some(p) = to_remove {
                            app.remove_recent_entry(&p);
                        }
                        if let Some(p) = to_open {
                            app.open_path_auto(p);
                        }
                    }

                    ui.add_space(28.0);
                });
            });
        });
}

fn action_card(
    ui: &mut egui::Ui,
    size: Vec2,
    title: &str,
    description: &str,
    cta: &str,
    accent: Color32,
) -> egui::Response {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let hovered = response.hovered();
    let fill = if hovered {
        BG_SURFACE_HOVER
    } else {
        BG_SURFACE
    };
    let border = if hovered { accent } else { BORDER_STRONG };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(12), fill);
    p.rect_stroke(
        rect,
        CornerRadius::same(12),
        Stroke::new(if hovered { 1.5 } else { 1.0 }, border),
        StrokeKind::Inside,
    );

    // Верхняя цветовая полоска-акцент
    let bar = egui::Rect::from_min_size(
        rect.min + egui::vec2(14.0, 14.0),
        Vec2::new(34.0, 4.0),
    );
    p.rect_filled(bar, CornerRadius::same(2), accent);

    p.text(
        rect.min + egui::vec2(14.0, 30.0),
        egui::Align2::LEFT_TOP,
        title,
        FontId::new(16.5, FontFamily::Name("bold".into())),
        TEXT_PRIMARY,
    );
    p.text(
        rect.min + egui::vec2(14.0, 56.0),
        egui::Align2::LEFT_TOP,
        description,
        FontId::proportional(12.0),
        TEXT_SECONDARY,
    );
    p.text(
        rect.min + egui::vec2(14.0, rect.height() - 16.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{cta} →"),
        FontId::new(12.5, FontFamily::Name("bold".into())),
        accent,
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    response
}

fn draw_recovery_banner(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let entries = app.recovery_entries.clone();
    let mut recover_path: Option<PathBuf> = None;
    let mut dismiss_all = false;

    egui::Frame::new()
        .fill(Color32::from_rgb(48, 39, 24))
        .stroke(Stroke::new(1.0, WARNING))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(Margin::same(12))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(
                        RichText::new("Найдены резервные копии для восстановления")
                            .font(FontId::new(14.0, FontFamily::Name("bold".into())))
                            .color(WARNING),
                    );
                    if let Some(first) = entries.first() {
                        ui.label(
                            RichText::new(format!(
                                "«{}» ({}×{} пкс, {})",
                                first.project_name,
                                first.canvas_width,
                                first.canvas_height,
                                format_unix_timestamp(first.updated_at_unix)
                            ))
                            .size(12.0)
                            .color(TEXT_PRIMARY),
                        );
                    }
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Скрыть").clicked() {
                        dismiss_all = true;
                    }
                    if let Some(first) = entries.first() {
                        if ui
                            .add(egui::Button::new("Восстановить").fill(Color32::from_rgb(92, 70, 32)))
                            .clicked()
                        {
                            recover_path = Some(first.path.clone());
                        }
                    }
                });
            });
        });

    if let Some(p) = recover_path {
        app.recover_from_snapshot(p);
    } else if dismiss_all {
        app.dismiss_recovery_entries();
    }
}
