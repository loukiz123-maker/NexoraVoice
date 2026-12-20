use crate::app::NexoraShotApp;
use crate::theme::{
    self, color32_to_rgba8, rgba8_to_color32, ACCENT, ACCENT_TEAL, BG_PANEL, BG_SURFACE,
    BG_SURFACE_HOVER, BORDER_SUBTLE, DANGER, TEXT_MUTED, TEXT_PRIMARY, TEXT_SECONDARY, WARNING,
};
use crate::ui_types::{CropTarget, Tool};
use eframe::egui::color_picker::{color_edit_button_srgba, Alpha};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontFamily, FontId, Layout, Margin, Pos2, Rect, RichText,
    ScrollArea, Sense, Stroke, StrokeKind, Vec2,
};
use nexorashot_core::{
    format_bytes_ru, CanvasBackground, LayerContent, Rgba8, ShapeKind, TextAlign,
};

pub fn draw_top_bar(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let dirty = app.history.is_dirty();

    egui::Panel::top("top_toolbar")
        .exact_size(46.0)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::symmetric(10, 6)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                // Логотип и название проекта
                if let Some(tex) = &app.logo_texture {
                    ui.image(
                        egui::Image::from_texture(egui::load::SizedTexture::from_handle(tex))
                            .fit_to_exact_size(Vec2::splat(26.0)),
                    );
                }
                ui.label(
                    RichText::new("NexoraShot")
                        .font(FontId::new(14.5, FontFamily::Name("bold".into())))
                        .color(TEXT_PRIMARY),
                );
                ui.separator();

                let mut title = app.project.name.clone();
                if dirty {
                    title.push_str(" •");
                }
                ui.label(
                    RichText::new(title)
                        .size(13.0)
                        .color(if dirty { WARNING } else { TEXT_SECONDARY }),
                )
                .on_hover_text(if dirty {
                    "Есть несохранённые изменения"
                } else {
                    "Все изменения сохранены"
                });

                ui.add_space(6.0);
                ui.separator();

                if ui
                    .button("Главная")
                    .on_hover_text("Вернуться на стартовый экран")
                    .clicked()
                {
                    app.request_go_to_start();
                }
                if ui
                    .button("Новый")
                    .on_hover_text("Создать новый проект (Ctrl+N)")
                    .clicked()
                {
                    app.request_open_new_dialog();
                }
                if ui
                    .button("Открыть")
                    .on_hover_text("Открыть изображение или проект (Ctrl+O)")
                    .clicked()
                {
                    app.request_open_image_dialog();
                }
                if ui
                    .button("Сохранить")
                    .on_hover_text("Сохранить проект .nxshot (Ctrl+S)")
                    .clicked()
                {
                    app.save_current_project(false);
                }
                if ui
                    .button("Как…")
                    .on_hover_text("Сохранить проект под новым именем (Ctrl+Shift+S)")
                    .clicked()
                {
                    app.save_current_project(true);
                }
                if ui
                    .button("+ Фото")
                    .on_hover_text("Добавить изображение новым слоем (PNG, JPEG, WebP)")
                    .clicked()
                {
                    app.pick_and_add_image_layer_dialog();
                }

                ui.separator();

                let undo_tip = app
                    .history
                    .undo_label()
                    .map(|l| format!("Отменить: {l} (Ctrl+Z)"))
                    .unwrap_or_else(|| "Нечего отменять (Ctrl+Z)".to_string());
                if ui
                    .add_enabled(app.history.can_undo(), egui::Button::new("↶"))
                    .on_hover_text(undo_tip)
                    .clicked()
                {
                    app.perform_undo();
                }
                let redo_tip = app
                    .history
                    .redo_label()
                    .map(|l| format!("Повторить: {l} (Ctrl+Y)"))
                    .unwrap_or_else(|| "Нечего повторять (Ctrl+Y)".to_string());
                if ui
                    .add_enabled(app.history.can_redo(), egui::Button::new("↷"))
                    .on_hover_text(redo_tip)
                    .clicked()
                {
                    app.perform_redo();
                }

                // Правая часть верхней панели: масштаб и экспорт
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("Экспорт")
                                    .font(FontId::new(13.0, FontFamily::Name("bold".into())))
                                    .color(Color32::WHITE),
                            )
                            .fill(ACCENT)
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::new(88.0, 28.0)),
                        )
                        .on_hover_text("Экспортировать изображение в PNG, JPEG или WebP (Ctrl+E)")
                        .clicked()
                    {
                        app.open_export_dialog();
                    }

                    ui.separator();

                    if ui
                        .add(
                            egui::Button::new("?")
                                .min_size(Vec2::new(28.0, 28.0)),
                        )
                        .on_hover_text("Горячие клавиши и справка (F1)")
                        .clicked()
                    {
                        app.show_shortcuts_modal = true;
                    }

                    ui.separator();

                    if ui
                        .button("Вписать")
                        .on_hover_text("Подогнать холст под размер окна (Ctrl+0)")
                        .clicked()
                    {
                        app.fit_pending = true;
                    }
                    if ui
                        .button("+")
                        .on_hover_text("Увеличить масштаб (Ctrl++)")
                        .clicked()
                    {
                        app.zoom = (app.zoom * 1.25).clamp(0.05, 16.0);
                    }
                    let zoom_pct = format!("{}%", (app.zoom * 100.0).round() as i32);
                    if ui
                        .button(zoom_pct)
                        .on_hover_text("Сбросить масштаб на 100% (Ctrl+1)")
                        .clicked()
                    {
                        app.zoom = 1.0;
                        app.pan_offset = Vec2::ZERO;
                    }
                    if ui
                        .button("−")
                        .on_hover_text("Уменьшить масштаб (Ctrl+-)")
                        .clicked()
                    {
                        app.zoom = (app.zoom / 1.25).clamp(0.05, 16.0);
                    }
                });
            });
        });
}

pub fn draw_left_toolbar(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let tools = [
        Tool::Select,
        Tool::Pan,
        Tool::Crop,
        Tool::Text,
        Tool::Rect,
        Tool::RoundedRect,
        Tool::Ellipse,
        Tool::Line,
        Tool::Arrow,
    ];

    egui::Panel::left("left_tools")
        .exact_size(84.0)
        .resizable(false)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::symmetric(6, 10)),
        )
        .show(ui, |ui| {
            ScrollArea::vertical().show(ui, |ui| {
                ui.vertical_centered(|ui| {
                    for tool in tools {
                        let active = app.tool == tool;
                        if draw_tool_button(ui, tool, active).clicked() {
                            app.set_tool(tool);
                        }
                        ui.add_space(4.0);
                    }

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    if ui
                        .add(
                            egui::Button::new(RichText::new("Размер\nхолста").size(10.5))
                                .min_size(Vec2::new(70.0, 38.0)),
                        )
                        .on_hover_text("Изменить ширину и высоту холста")
                        .clicked()
                    {
                        app.open_resize_canvas_dialog();
                    }
                    ui.add_space(4.0);
                    if ui
                        .add(
                            egui::Button::new(RichText::new("Поворот\n+90°").size(10.5))
                                .min_size(Vec2::new(70.0, 38.0)),
                        )
                        .on_hover_text("Повернуть весь холст на 90° по часовой стрелке")
                        .clicked()
                    {
                        app.rotate_entire_canvas(true);
                    }
                });
            });
        });
}

fn draw_tool_button(ui: &mut egui::Ui, tool: Tool, active: bool) -> egui::Response {
    let size = Vec2::new(70.0, 50.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let bg = if active {
        Color32::from_rgb(47, 65, 112)
    } else if hovered {
        BG_SURFACE_HOVER
    } else {
        BG_SURFACE
    };
    let border = if active {
        ACCENT
    } else if hovered {
        ACCENT_TEAL
    } else {
        BORDER_SUBTLE
    };
    let fg = if active { Color32::WHITE } else { TEXT_PRIMARY };

    let p = ui.painter();
    p.rect_filled(rect, CornerRadius::same(8), bg);
    p.rect_stroke(
        rect,
        CornerRadius::same(8),
        Stroke::new(if active { 1.5 } else { 1.0 }, border),
        StrokeKind::Inside,
    );

    let icon_center = Pos2::new(rect.center().x, rect.min.y + 18.0);
    draw_tool_icon(p, icon_center, tool, fg);

    p.text(
        Pos2::new(rect.center().x, rect.max.y - 10.0),
        egui::Align2::CENTER_CENTER,
        tool.label_ru(),
        FontId::proportional(10.0),
        if active { Color32::WHITE } else { TEXT_SECONDARY },
    );

    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    resp.on_hover_text(format!("{} ({})", tool.label_ru(), tool.shortcut_hint()))
}

/// Векторные иконки инструментов (не зависят от эмодзи-шрифтов).
fn draw_tool_icon(p: &egui::Painter, c: Pos2, tool: Tool, color: Color32) {
    let stroke = Stroke::new(1.8, color);
    match tool {
        Tool::Select => {
            let head = vec![
                c + egui::vec2(-5.5, -8.5),
                c + egui::vec2(-5.5, 6.5),
                c + egui::vec2(5.5, 1.5),
            ];
            p.add(egui::Shape::convex_polygon(head, color, Stroke::NONE));
            p.line_segment(
                [c + egui::vec2(-0.5, 2.5), c + egui::vec2(3.5, 8.5)],
                Stroke::new(2.2, color),
            );
        }
        Tool::Pan => {
            p.circle_stroke(c + egui::vec2(0.0, 1.5), 5.0, stroke);
            for dx in [-4.0, -1.3, 1.3, 4.0] {
                p.line_segment(
                    [c + egui::vec2(dx, -2.0), c + egui::vec2(dx, -7.0)],
                    stroke,
                );
            }
        }
        Tool::Crop => {
            p.line_segment([c + egui::vec2(-6.0, -8.0), c + egui::vec2(-6.0, 5.0)], stroke);
            p.line_segment([c + egui::vec2(-8.0, 5.0), c + egui::vec2(7.0, 5.0)], stroke);
            p.line_segment([c + egui::vec2(-8.0, -5.0), c + egui::vec2(5.0, -5.0)], stroke);
            p.line_segment([c + egui::vec2(5.0, -5.0), c + egui::vec2(5.0, 8.0)], stroke);
        }
        Tool::Text => {
            p.text(
                c,
                egui::Align2::CENTER_CENTER,
                "T",
                FontId::new(19.0, FontFamily::Name("bold".into())),
                color,
            );
        }
        Tool::Rect => {
            let r = Rect::from_center_size(c, Vec2::new(16.0, 12.0));
            p.rect_stroke(r, CornerRadius::ZERO, stroke, StrokeKind::Inside);
        }
        Tool::RoundedRect => {
            let r = Rect::from_center_size(c, Vec2::new(16.0, 12.0));
            p.rect_stroke(r, CornerRadius::same(4), stroke, StrokeKind::Inside);
        }
        Tool::Ellipse => {
            p.circle_stroke(c, 7.5, stroke);
        }
        Tool::Line => {
            p.line_segment([c + egui::vec2(-7.0, 6.0), c + egui::vec2(7.0, -6.0)], stroke);
        }
        Tool::Arrow => {
            let tip = c + egui::vec2(7.5, -6.0);
            p.line_segment([c + egui::vec2(-7.5, 6.5), tip], stroke);
            p.line_segment([tip, tip + egui::vec2(-6.5, 0.5)], stroke);
            p.line_segment([tip, tip + egui::vec2(-0.5, 6.5)], stroke);
        }
    }
}

pub fn draw_right_panel(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    egui::Panel::right("right_inspector")
        .default_size(310.0)
        .min_size(260.0)
        .max_size(430.0)
        .resizable(true)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::symmetric(10, 10)),
        )
        .show(ui, |ui| {
            ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Блок управления инструментом обрезки (если активен)
                    if app.tool == Tool::Crop {
                        draw_crop_panel(app, ui);
                        ui.add_space(10.0);
                    }

                    // 1. Настройки выбранного объекта или холста
                    draw_properties_section(app, ui);

                    ui.add_space(12.0);
                    ui.separator();
                    ui.add_space(8.0);

                    // 2. Слои
                    draw_layers_section(app, ui);
                });
        });
}

fn draw_crop_panel(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let selected_is_image = app
        .selected_layer_id
        .as_deref()
        .and_then(|id| app.project.layer(id))
        .map(|l| matches!(l.content, LayerContent::Image(_)))
        .unwrap_or(false);

    theme::section_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Обрезка")
                .font(FontId::new(14.0, FontFamily::Name("bold".into())))
                .color(ACCENT_TEAL),
        );
        ui.horizontal(|ui| {
            if ui
                .selectable_label(app.crop_target == CropTarget::Canvas, "Весь холст")
                .clicked()
            {
                app.crop_target = CropTarget::Canvas;
                app.crop_rect_initialized = false;
            }
            if ui
                .add_enabled(
                    selected_is_image,
                    egui::Button::selectable(
                        app.crop_target == CropTarget::SelectedImage,
                        "Выбранное фото",
                    ),
                )
                .clicked()
            {
                app.crop_target = CropTarget::SelectedImage;
                app.crop_rect_initialized = false;
            }
        });
        let [x, y, w, h] = app.crop_rect;
        ui.label(
            RichText::new(format!(
                "X: {}  Y: {}  Размер: {}×{} пкс",
                x.round() as i32,
                y.round() as i32,
                w.round() as u32,
                h.round() as u32
            ))
            .size(11.5)
            .color(TEXT_SECONDARY),
        );
        ui.horizontal(|ui| {
            if ui
                .add(egui::Button::new("Применить").fill(Color32::from_rgb(38, 128, 118)))
                .clicked()
            {
                app.apply_crop();
            }
            if ui.button("Отмена").clicked() {
                app.cancel_crop();
            }
        });
    });
}

fn draw_properties_section(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let selected_id = app.selected_layer_id.clone();

    if let Some(layer_id) = selected_id {
        if app.project.layer(&layer_id).is_some() {
            draw_selected_layer_inspector(app, ui, &layer_id);
            return;
        }
    }

    // Если ничего не выбрано — показываем параметры холста.
    theme::section_frame().show(ui, |ui| {
        ui.label(
            RichText::new("Параметры холста")
                .font(FontId::new(14.5, FontFamily::Name("bold".into())))
                .color(TEXT_PRIMARY),
        );
        ui.add_space(4.0);

        ui.label(RichText::new("Название проекта").size(12.0).color(TEXT_SECONDARY));
        let mut name = app.project.name.clone();
        let resp = ui.text_edit_singleline(&mut name);
        if resp.gained_focus() {
            app.history
                .begin_gesture("Переименование проекта", &app.project, None);
        }
        if resp.changed() {
            app.project.name = name;
            app.project.touch();
        }
        if resp.lost_focus() {
            app.history.commit_gesture(&app.project);
        }

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(format!(
                    "Размер: {}×{} пкс",
                    app.project.canvas_width, app.project.canvas_height
                ))
                .size(12.5)
                .color(TEXT_PRIMARY),
            );
            if ui.button("Изменить…").clicked() {
                app.open_resize_canvas_dialog();
            }
        });

        ui.add_space(4.0);
        ui.label(RichText::new("Фон холста").size(12.0).color(TEXT_SECONDARY));
        let mut is_transparent = matches!(app.project.background, CanvasBackground::Transparent);
        ui.horizontal(|ui| {
            if ui.radio_value(&mut is_transparent, true, "Прозрачный").clicked() {
                app.history
                    .push_before_change("Фон холста", &app.project, None);
                app.project.background = CanvasBackground::Transparent;
                app.project.touch();
                app.mark_canvas_dirty();
            }
            if ui.radio_value(&mut is_transparent, false, "Цвет").clicked() {
                app.history
                    .push_before_change("Фон холста", &app.project, None);
                app.project.background = CanvasBackground::Solid(Rgba8::rgb(20, 24, 34));
                app.project.touch();
                app.mark_canvas_dirty();
            }
        });
        if let CanvasBackground::Solid(c) = app.project.background {
            let mut c32 = rgba8_to_color32(c);
            ui.horizontal(|ui| {
                ui.label(RichText::new("Цвет фона:").size(12.0).color(TEXT_SECONDARY));
                let r = color_edit_button_srgba(ui, &mut c32, Alpha::Opaque);
                if r.changed() {
                    app.history
                        .begin_gesture("Цвет фона", &app.project, None);
                    app.project.background = CanvasBackground::Solid(color32_to_rgba8(c32));
                    app.project.touch();
                    app.mark_canvas_dirty();
                } else if app.history.has_pending_gesture() && !r.has_focus() {
                    app.history.commit_gesture(&app.project);
                }
            });
        }

        ui.add_space(6.0);
        ui.label(
            RichText::new("Выберите слой справа или нажмите на объект на холсте.")
                .size(11.5)
                .color(TEXT_MUTED),
        );
    });
}

fn draw_selected_layer_inspector(app: &mut NexoraShotApp, ui: &mut egui::Ui, layer_id: &str) {
    let mut layer_copy = match app.project.layer(layer_id) {
        Some(l) => l.clone(),
        None => return,
    };

    let mut discrete_change: Option<&'static str> = None;
    let mut gesture_label: Option<&'static str> = None;
    let mut gesture_ended = false;
    let mut start_image_crop = false;
    let mut reset_image_crop = false;
    let mut reset_image_size = false;
    let mut reset_adjustments = false;
    let mut rotate_90: Option<bool> = None;
    let mut flip_line = false;
    let mut align_center_h = false;
    let mut align_center_v = false;
    let mut fit_to_canvas = false;
    let mut auto_fit_text_height = false;

    let families = {
        let fg = app.fonts.lock().unwrap_or_else(|e| e.into_inner());
        fg.families()
    };

    theme::section_frame().show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                RichText::new(layer_copy.content.type_label_ru())
                    .font(FontId::new(14.5, FontFamily::Name("bold".into())))
                    .color(TEXT_PRIMARY),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let mut vis = layer_copy.visible;
                if ui.checkbox(&mut vis, "Видимый").changed() {
                    layer_copy.visible = vis;
                    discrete_change = Some("Видимость слоя");
                }
            });
        });

        ui.add_space(4.0);
        ui.label(RichText::new("Имя слоя").size(11.5).color(TEXT_SECONDARY));
        let name_resp = ui.text_edit_singleline(&mut layer_copy.name);
        if name_resp.changed() {
            gesture_label = Some("Переименование слоя");
        }
        if name_resp.lost_focus() {
            gesture_ended = true;
        }

        ui.add_space(4.0);
        // Положение и размеры
        ui.horizontal(|ui| {
            ui.label(RichText::new("X:").size(11.5).color(TEXT_SECONDARY));
            let rx = ui.add(egui::DragValue::new(&mut layer_copy.x).speed(1.0).suffix(" пкс"));
            ui.label(RichText::new("Y:").size(11.5).color(TEXT_SECONDARY));
            let ry = ui.add(egui::DragValue::new(&mut layer_copy.y).speed(1.0).suffix(" пкс"));
            if rx.changed() || ry.changed() {
                gesture_label = Some("Позиция слоя");
            }
            if rx.drag_stopped() || ry.drag_stopped() || rx.lost_focus() || ry.lost_focus() {
                gesture_ended = true;
            }
        });

        let is_linear = matches!(
            layer_copy.content,
            LayerContent::Shape(ref s) if s.kind.is_linear()
        );
        if !is_linear {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Ш:").size(11.5).color(TEXT_SECONDARY));
                let rw = ui.add(
                    egui::DragValue::new(&mut layer_copy.width)
                        .range(12.0..=8192.0)
                        .speed(1.0)
                        .suffix(" пкс"),
                );
                ui.label(RichText::new("В:").size(11.5).color(TEXT_SECONDARY));
                let rh = ui.add(
                    egui::DragValue::new(&mut layer_copy.height)
                        .range(12.0..=8192.0)
                        .speed(1.0)
                        .suffix(" пкс"),
                );
                if rw.changed() || rh.changed() {
                    gesture_label = Some("Размер слоя");
                }
                if rw.drag_stopped() || rh.drag_stopped() || rw.lost_focus() || rh.lost_focus() {
                    gesture_ended = true;
                }
            });
        }

        // Прозрачность
        let mut opacity_pct = layer_copy.opacity * 100.0;
        let op_resp = ui.add(
            egui::Slider::new(&mut opacity_pct, 0.0..=100.0)
                .text("Непрозрачность")
                .suffix("%"),
        );
        if op_resp.changed() {
            layer_copy.opacity = (opacity_pct / 100.0).clamp(0.0, 1.0);
            gesture_label = Some("Прозрачность слоя");
        }
        if op_resp.drag_stopped() {
            gesture_ended = true;
        }

        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .small_button("Центр Г")
                .on_hover_text("Выровнять по центру холста по горизонтали")
                .clicked()
            {
                align_center_h = true;
            }
            if ui
                .small_button("Центр В")
                .on_hover_text("Выровнять по центру холста по вертикали")
                .clicked()
            {
                align_center_v = true;
            }
            if !is_linear
                && ui
                    .small_button("Вписать в холст")
                    .on_hover_text("Подогнать размер слоя под холст с сохранением пропорций")
                    .clicked()
            {
                fit_to_canvas = true;
            }
        });

        ui.add_space(6.0);
        ui.separator();
        ui.add_space(4.0);

        match &mut layer_copy.content {
            LayerContent::Image(img) => {
                ui.label(
                    RichText::new(format!(
                        "Исходник: {}×{} пкс",
                        img.natural_width, img.natural_height
                    ))
                    .size(11.5)
                    .color(TEXT_MUTED),
                );
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    if ui.button("Повернуть −90°").clicked() {
                        rotate_90 = Some(false);
                    }
                    if ui.button("Повернуть +90°").clicked() {
                        rotate_90 = Some(true);
                    }
                    if ui.button("Отразить Г").clicked() {
                        img.flip_h = !img.flip_h;
                        discrete_change = Some("Отражение по горизонтали");
                    }
                    if ui.button("Отразить В").clicked() {
                        img.flip_v = !img.flip_v;
                        discrete_change = Some("Отражение по вертикали");
                    }
                    if ui.button("Обрезать").clicked() {
                        start_image_crop = true;
                    }
                    if !img.crop.is_full(img.natural_width, img.natural_height)
                        && ui.button("Сбросить обрезку").clicked()
                    {
                        reset_image_crop = true;
                    }
                    if ui.button("1:1 размер").clicked() {
                        reset_image_size = true;
                    }
                });

                ui.add_space(6.0);
                ui.label(
                    RichText::new("Цветокоррекция")
                        .font(FontId::new(12.5, FontFamily::Name("bold".into())))
                        .color(TEXT_PRIMARY),
                );

                let rb = ui.add(
                    egui::Slider::new(&mut img.adjustments.brightness, -100.0..=100.0)
                        .text("Яркость"),
                );
                let rc = ui.add(
                    egui::Slider::new(&mut img.adjustments.contrast, -100.0..=100.0)
                        .text("Контраст"),
                );
                let rs = ui.add(
                    egui::Slider::new(&mut img.adjustments.saturation, -100.0..=100.0)
                        .text("Насыщенность"),
                );
                if rb.changed() || rc.changed() || rs.changed() {
                    gesture_label = Some("Цветокоррекция");
                }
                if rb.drag_stopped() || rc.drag_stopped() || rs.drag_stopped() {
                    gesture_ended = true;
                }
                if !img.adjustments.is_neutral() && ui.button("Сбросить коррекцию").clicked() {
                    reset_adjustments = true;
                }
            }
            LayerContent::Text(txt) => {
                ui.label(RichText::new("Текст (поддержка RU и KZ)").size(11.5).color(TEXT_SECONDARY));
                let tr = ui.add(
                    egui::TextEdit::multiline(&mut txt.text)
                        .desired_rows(3)
                        .desired_width(f32::INFINITY),
                );
                if tr.changed() {
                    gesture_label = Some("Редактирование текста");
                }
                if tr.lost_focus() {
                    gesture_ended = true;
                }

                ui.add_space(4.0);
                ui.label(RichText::new("Шрифт").size(11.5).color(TEXT_SECONDARY));
                egui::ComboBox::from_id_salt("font_family_combo")
                    .selected_text(&txt.font_family)
                    .width(ui.available_width())
                    .show_ui(ui, |ui| {
                        for info in &families {
                            let label = if info.supports_kazakh {
                                format!("{}  [RU/KZ]", info.family)
                            } else {
                                format!("{}  [RU]", info.family)
                            };
                            if ui
                                .selectable_label(txt.font_family == info.family, label)
                                .clicked()
                            {
                                txt.font_family = info.family.clone();
                                discrete_change = Some("Выбор шрифта");
                            }
                        }
                    });

                let supports_kz = families
                    .iter()
                    .find(|f| f.family == txt.font_family)
                    .map(|f| f.supports_kazakh)
                    .unwrap_or(true);
                if !supports_kz {
                    ui.label(
                        RichText::new(
                            "Примечание: недостающие казахские буквы автоматически подставляются из DejaVu Sans.",
                        )
                        .size(10.5)
                        .color(WARNING),
                    );
                }

                let rfs = ui.add(
                    egui::Slider::new(&mut txt.font_size, 10.0..=260.0)
                        .text("Размер")
                        .suffix(" пкс"),
                );
                if rfs.changed() {
                    gesture_label = Some("Размер шрифта");
                }
                if rfs.drag_stopped() {
                    gesture_ended = true;
                }

                ui.horizontal(|ui| {
                    let mut bold = txt.bold;
                    if ui.checkbox(&mut bold, "Жирный").changed() {
                        txt.bold = bold;
                        discrete_change = Some("Начертание текста");
                    }
                    ui.separator();
                    let mut c32 = rgba8_to_color32(txt.color);
                    ui.label(RichText::new("Цвет:").size(11.5).color(TEXT_SECONDARY));
                    let cr = color_edit_button_srgba(ui, &mut c32, Alpha::OnlyBlend);
                    if cr.changed() {
                        txt.color = color32_to_rgba8(c32);
                        gesture_label = Some("Цвет текста");
                    }
                });

                ui.horizontal(|ui| {
                    ui.label(RichText::new("Выравн.:").size(11.5).color(TEXT_SECONDARY));
                    for al in [TextAlign::Left, TextAlign::Center, TextAlign::Right] {
                        if ui
                            .selectable_label(txt.align == al, al.label_ru())
                            .clicked()
                        {
                            txt.align = al;
                            discrete_change = Some("Выравнивание текста");
                        }
                    }
                });

                let rlh = ui.add(
                    egui::Slider::new(&mut txt.line_height, 0.9..=2.2).text("Межстрочн."),
                );
                if rlh.changed() {
                    gesture_label = Some("Межстрочный интервал");
                }
                if rlh.drag_stopped() {
                    gesture_ended = true;
                }

                ui.horizontal(|ui| {
                    let mut oc = rgba8_to_color32(txt.outline_color);
                    ui.label(RichText::new("Обводка:").size(11.5).color(TEXT_SECONDARY));
                    if color_edit_button_srgba(ui, &mut oc, Alpha::OnlyBlend).changed() {
                        txt.outline_color = color32_to_rgba8(oc);
                        gesture_label = Some("Цвет обводки");
                    }
                    let row = ui.add(
                        egui::DragValue::new(&mut txt.outline_width)
                            .range(0.0..=16.0)
                            .speed(0.3)
                            .suffix(" пкс"),
                    );
                    if row.changed() {
                        gesture_label = Some("Толщина обводки");
                    }
                    if row.drag_stopped() {
                        gesture_ended = true;
                    }
                });

                ui.horizontal(|ui| {
                    let mut sh = txt.shadow_enabled;
                    if ui.checkbox(&mut sh, "Тень").changed() {
                        txt.shadow_enabled = sh;
                        discrete_change = Some("Тень текста");
                    }
                    if txt.shadow_enabled {
                        let mut sc = rgba8_to_color32(txt.shadow_color);
                        if color_edit_button_srgba(ui, &mut sc, Alpha::OnlyBlend).changed() {
                            txt.shadow_color = color32_to_rgba8(sc);
                            gesture_label = Some("Цвет тени");
                        }
                    }
                });

                let mut has_bg = txt.background_color.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut has_bg, "Плашка под текстом").changed() {
                        txt.background_color = if has_bg {
                            Some(Rgba8::rgba(16, 20, 30, 215))
                        } else {
                            None
                        };
                        discrete_change = Some("Фон текста");
                    }
                    if let Some(bgc) = &mut txt.background_color {
                        let mut bc = rgba8_to_color32(*bgc);
                        if color_edit_button_srgba(ui, &mut bc, Alpha::OnlyBlend).changed() {
                            *bgc = color32_to_rgba8(bc);
                            gesture_label = Some("Цвет плашки");
                        }
                    }
                });

                if ui
                    .small_button("Подогнать высоту по тексту")
                    .on_hover_text("Автоматически выставить высоту рамки под текущий текст")
                    .clicked()
                {
                    auto_fit_text_height = true;
                }
            }
            LayerContent::Shape(shape) => {
                if let ShapeKind::RoundedRectangle { radius } = &mut shape.kind {
                    let rr = ui.add(
                        egui::Slider::new(radius, 0.0..=120.0)
                            .text("Скругление")
                            .suffix(" пкс"),
                    );
                    if rr.changed() {
                        gesture_label = Some("Скругление углов");
                    }
                    if rr.drag_stopped() {
                        gesture_ended = true;
                    }
                }

                if !shape.kind.is_linear() {
                    let mut has_fill = shape.fill_color.is_some();
                    ui.horizontal(|ui| {
                        if ui.checkbox(&mut has_fill, "Заливка").changed() {
                            shape.fill_color = if has_fill {
                                Some(Rgba8::rgba(108, 140, 255, 220))
                            } else {
                                None
                            };
                            discrete_change = Some("Заливка фигуры");
                        }
                        if let Some(fc) = &mut shape.fill_color {
                            let mut c32 = rgba8_to_color32(*fc);
                            if color_edit_button_srgba(ui, &mut c32, Alpha::OnlyBlend).changed() {
                                *fc = color32_to_rgba8(c32);
                                gesture_label = Some("Цвет заливки");
                            }
                        }
                    });
                }

                let mut has_stroke = shape.stroke_color.is_some();
                ui.horizontal(|ui| {
                    if ui.checkbox(&mut has_stroke, "Обводка").changed() {
                        shape.stroke_color = if has_stroke {
                            Some(Rgba8::WHITE)
                        } else {
                            None
                        };
                        discrete_change = Some("Обводка фигуры");
                    }
                    if let Some(sc) = &mut shape.stroke_color {
                        let mut c32 = rgba8_to_color32(*sc);
                        if color_edit_button_srgba(ui, &mut c32, Alpha::OnlyBlend).changed() {
                            *sc = color32_to_rgba8(c32);
                            gesture_label = Some("Цвет обводки");
                        }
                    }
                });

                let rsw = ui.add(
                    egui::Slider::new(&mut shape.stroke_width, 1.0..=60.0)
                        .text("Толщина")
                        .suffix(" пкс"),
                );
                if rsw.changed() {
                    gesture_label = Some("Толщина линии");
                }
                if rsw.drag_stopped() {
                    gesture_ended = true;
                }

                if matches!(shape.kind, ShapeKind::Arrow) {
                    let rah = ui.add(
                        egui::Slider::new(&mut shape.arrow_head_size, 12.0..=110.0)
                            .text("Наконечник")
                            .suffix(" пкс"),
                    );
                    if rah.changed() {
                        gesture_label = Some("Размер стрелки");
                    }
                    if rah.drag_stopped() {
                        gesture_ended = true;
                    }
                }
                if shape.kind.is_linear() && ui.button("Развернуть направление").clicked() {
                    flip_line = true;
                }
            }
        }
    });

    // Применяем изменения после завершения borrow ui
    if let Some(label) = discrete_change {
        app.history
            .push_before_change(label, &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            *target = layer_copy;
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    } else if let Some(label) = gesture_label {
        app.history
            .begin_gesture(label, &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            *target = layer_copy;
        }
        app.project.touch();
        app.mark_canvas_dirty();
    } else if gesture_ended {
        app.history.commit_gesture(&app.project);
        app.schedule_recovery_snapshot();
    }

    if let Some(cw) = rotate_90 {
        app.history
            .push_before_change("Поворот слоя", &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            target.rotate_image_90(cw);
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if start_image_crop {
        app.crop_target = CropTarget::SelectedImage;
        app.set_tool(Tool::Crop);
    }
    if reset_image_crop {
        app.history
            .push_before_change("Сброс обрезки", &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            if let LayerContent::Image(img) = &mut target.content {
                img.crop = nexorashot_core::CropRect::full(img.natural_width, img.natural_height);
                let (ow, oh) = img.oriented_crop_dimensions();
                target.width = ow as f32;
                target.height = oh as f32;
            }
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if reset_image_size {
        app.history
            .push_before_change("Исходный размер", &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            if let LayerContent::Image(img) = &target.content {
                let (ow, oh) = img.oriented_crop_dimensions();
                target.width = ow as f32;
                target.height = oh as f32;
            }
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if reset_adjustments {
        app.history
            .push_before_change("Сброс коррекции", &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            if let LayerContent::Image(img) = &mut target.content {
                img.adjustments = nexorashot_core::ImageAdjustments::default();
            }
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if flip_line {
        app.history
            .push_before_change("Разворот линии", &app.project, app.selected_layer_id.clone());
        if let Some(target) = app.project.layer_mut(layer_id) {
            if let LayerContent::Shape(s) = &mut target.content {
                std::mem::swap(&mut s.start, &mut s.end);
            }
        }
        app.project.touch();
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if align_center_h {
        app.history
            .push_before_change("Выравнивание по центру", &app.project, app.selected_layer_id.clone());
        app.project.center_layer_horizontally(layer_id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if align_center_v {
        app.history
            .push_before_change("Выравнивание по вертикали", &app.project, app.selected_layer_id.clone());
        app.project.center_layer_vertically(layer_id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if fit_to_canvas {
        app.history
            .push_before_change("Вписывание в холст", &app.project, app.selected_layer_id.clone());
        app.project.fit_layer_to_canvas(layer_id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if auto_fit_text_height {
        let new_h = if let Some(layer) = app.project.layer(layer_id) {
            if let LayerContent::Text(txt) = &layer.content {
                let mut fg = app.fonts.lock().unwrap_or_else(|e| e.into_inner());
                Some(nexorashot_core::measure_text_height(txt, layer.width, &mut fg).round().max(32.0))
            } else {
                None
            }
        } else {
            None
        };
        if let Some(nh) = new_h {
            app.history
                .push_before_change("Высота текста", &app.project, app.selected_layer_id.clone());
            if let Some(target) = app.project.layer_mut(layer_id) {
                target.height = nh;
            }
            app.project.touch();
            app.mark_canvas_dirty();
            app.schedule_recovery_snapshot();
        }
    }
}

fn draw_layers_section(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label(
            RichText::new("Слои")
                .font(FontId::new(14.5, FontFamily::Name("bold".into())))
                .color(TEXT_PRIMARY),
        );
        ui.label(
            RichText::new(format!("({})", app.project.layers.len()))
                .size(12.0)
                .color(TEXT_MUTED),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if ui
                .small_button("+ Фото")
                .on_hover_text("Добавить слой изображения")
                .clicked()
            {
                app.pick_and_add_image_layer_dialog();
            }
            if ui
                .small_button("+ Фигура")
                .on_hover_text("Добавить прямоугольник")
                .clicked()
            {
                app.quick_add_shape();
            }
            if ui
                .small_button("+ Текст")
                .on_hover_text("Добавить текстовый слой")
                .clicked()
            {
                app.quick_add_text();
            }
        });
    });

    ui.add_space(6.0);

    if app.project.layers.is_empty() {
        ui.label(
            RichText::new("Слоёв пока нет. Добавьте фото, текст или фигуру.")
                .size(12.0)
                .color(TEXT_MUTED),
        );
        return;
    }

    // Отображаем слои сверху вниз (верхний слой в стопке отображается первым в списке).
    let layer_count = app.project.layers.len();
    let display_layers: Vec<(usize, String, String, bool, LayerKindBadge)> = app
        .project
        .layers
        .iter()
        .enumerate()
        .rev()
        .map(|(idx, l)| {
            let badge = match &l.content {
                LayerContent::Image(_) => LayerKindBadge::Image,
                LayerContent::Text(_) => LayerKindBadge::Text,
                LayerContent::Shape(s) if s.kind.is_linear() => LayerKindBadge::Arrow,
                LayerContent::Shape(_) => LayerKindBadge::Shape,
            };
            (idx, l.id.clone(), l.name.clone(), l.visible, badge)
        })
        .collect();

    let mut select_id: Option<String> = None;
    let mut toggle_vis_id: Option<String> = None;
    let mut move_up_id: Option<String> = None;
    let mut move_down_id: Option<String> = None;
    let mut duplicate_id: Option<String> = None;
    let mut delete_confirm_id: Option<String> = None;
    let mut start_rename: Option<(String, String)> = None;
    let mut commit_rename: Option<(String, String)> = None;
    let mut drop_move: Option<(String, usize)> = None;

    let pointer_pos = ui.input(|i| i.pointer.hover_pos());
    let pointer_released = ui.input(|i| i.pointer.primary_released());
    let active_drag_id = app.dragging_layer_id.clone();

    for (idx, id, name, visible, badge) in display_layers {
        let is_selected = app.selected_layer_id.as_deref() == Some(id.as_str());
        let is_renaming = app.renaming_layer_id.as_deref() == Some(id.as_str());
        let is_being_dragged = active_drag_id.as_deref() == Some(id.as_str());

        let row_fill = if is_being_dragged {
            Color32::from_rgb(56, 74, 114)
        } else if is_selected {
            Color32::from_rgb(44, 57, 88)
        } else {
            BG_SURFACE
        };
        let row_stroke = if is_being_dragged {
            ACCENT_TEAL
        } else if is_selected {
            ACCENT
        } else {
            BORDER_SUBTLE
        };

        let frame_resp = egui::Frame::new()
            .fill(row_fill)
            .stroke(Stroke::new(1.0, row_stroke))
            .corner_radius(CornerRadius::same(7))
            .inner_margin(Margin::symmetric(6, 5))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Ручка перетаскивания порядка слоёв
                    let (grip_rect, grip_resp) =
                        ui.allocate_exact_size(Vec2::new(12.0, 20.0), Sense::click_and_drag());
                    draw_drag_grip(ui.painter(), grip_rect.center(), TEXT_MUTED);
                    if grip_resp.hovered() || is_being_dragged {
                        ui.ctx().set_cursor_icon(if is_being_dragged {
                            egui::CursorIcon::Grabbing
                        } else {
                            egui::CursorIcon::Grab
                        });
                    }
                    if grip_resp.drag_started() {
                        app.dragging_layer_id = Some(id.clone());
                        select_id = Some(id.clone());
                    }
                    grip_resp.on_hover_text("Потяните, чтобы изменить порядок слоя");

                    // Векторный значок видимости (глаз)
                    let (eye_rect, eye_resp) =
                        ui.allocate_exact_size(Vec2::new(20.0, 20.0), Sense::click());
                    draw_eye_icon(
                        ui.painter(),
                        eye_rect.center(),
                        visible,
                        if visible { TEXT_PRIMARY } else { TEXT_MUTED },
                    );
                    if eye_resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if eye_resp.clicked() {
                        toggle_vis_id = Some(id.clone());
                    }
                    eye_resp.on_hover_text(if visible {
                        "Скрыть слой"
                    } else {
                        "Показать слой"
                    });

                    // Мини-иконка типа слоя
                    let (type_rect, _) =
                        ui.allocate_exact_size(Vec2::new(16.0, 18.0), Sense::hover());
                    draw_layer_badge_icon(ui.painter(), type_rect.center(), badge);

                    // Имя слоя или поле переименования
                    if is_renaming {
                        let edit = ui.add(
                            egui::TextEdit::singleline(&mut app.rename_buffer)
                                .desired_width(110.0),
                        );
                        if edit.lost_focus() {
                            commit_rename = Some((id.clone(), app.rename_buffer.clone()));
                        }
                    } else {
                        let label_text = RichText::new(&name).size(12.2).color(if visible {
                            TEXT_PRIMARY
                        } else {
                            TEXT_MUTED
                        });
                        let btn = ui.add(
                            egui::Label::new(label_text)
                                .sense(Sense::click())
                                .truncate(),
                        );
                        if btn.clicked() {
                            select_id = Some(id.clone());
                        }
                        if btn.double_clicked() {
                            start_rename = Some((id.clone(), name.clone()));
                        }
                        btn.on_hover_text("Двойной клик для переименования");
                    }

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (del_rect, del_resp) =
                            ui.allocate_exact_size(Vec2::new(18.0, 20.0), Sense::click());
                        draw_trash_icon(
                            ui.painter(),
                            del_rect.center(),
                            if del_resp.hovered() {
                                Color32::from_rgb(255, 118, 128)
                            } else {
                                DANGER
                            },
                        );
                        if del_resp.clicked() {
                            delete_confirm_id = Some(id.clone());
                        }
                        del_resp.on_hover_text("Удалить слой (с подтверждением)");

                        let (dup_rect, dup_resp) =
                            ui.allocate_exact_size(Vec2::new(18.0, 20.0), Sense::click());
                        draw_duplicate_icon(
                            ui.painter(),
                            dup_rect.center(),
                            row_fill,
                            if dup_resp.hovered() {
                                TEXT_PRIMARY
                            } else {
                                TEXT_SECONDARY
                            },
                        );
                        if dup_resp.clicked() {
                            duplicate_id = Some(id.clone());
                        }
                        dup_resp.on_hover_text("Дублировать слой");

                        let can_down = idx > 0;
                        let (dn_rect, dn_resp) =
                            ui.allocate_exact_size(Vec2::new(16.0, 20.0), Sense::click());
                        draw_chevron_icon(
                            ui.painter(),
                            dn_rect.center(),
                            false,
                            if !can_down {
                                Color32::from_rgb(65, 72, 86)
                            } else if dn_resp.hovered() {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            },
                        );
                        if can_down && dn_resp.clicked() {
                            move_down_id = Some(id.clone());
                        }
                        dn_resp.on_hover_text("Переместить ниже");

                        let can_up = idx + 1 < layer_count;
                        let (up_rect, up_resp) =
                            ui.allocate_exact_size(Vec2::new(16.0, 20.0), Sense::click());
                        draw_chevron_icon(
                            ui.painter(),
                            up_rect.center(),
                            true,
                            if !can_up {
                                Color32::from_rgb(65, 72, 86)
                            } else if up_resp.hovered() {
                                Color32::WHITE
                            } else {
                                TEXT_SECONDARY
                            },
                        );
                        if can_up && up_resp.clicked() {
                            move_up_id = Some(id.clone());
                        }
                        up_resp.on_hover_text("Переместить выше");
                    });
                });
            });

        // Подсветка линии вставки при перетаскивании слоя мышью
        if let (Some(drag_id), Some(p)) = (&active_drag_id, pointer_pos) {
            if frame_resp.response.rect.contains(p) && *drag_id != id {
                let place_above = p.y < frame_resp.response.rect.center().y;
                let y = if place_above {
                    frame_resp.response.rect.top()
                } else {
                    frame_resp.response.rect.bottom()
                };
                ui.painter().line_segment(
                    [
                        Pos2::new(frame_resp.response.rect.left() + 4.0, y),
                        Pos2::new(frame_resp.response.rect.right() - 4.0, y),
                    ],
                    Stroke::new(2.2, ACCENT_TEAL),
                );
                if pointer_released {
                    if let Some(drag_idx) = app.project.layer_index(drag_id) {
                        let target_idx = match (place_above, drag_idx < idx) {
                            (true, true) => idx,
                            (true, false) => idx + 1,
                            (false, true) => idx.saturating_sub(1),
                            (false, false) => idx,
                        };
                        drop_move = Some((drag_id.clone(), target_idx));
                    }
                }
            }
        }
        ui.add_space(3.0);
    }

    if pointer_released {
        app.dragging_layer_id = None;
    }

    if let Some((drag_id, target_idx)) = drop_move {
        if app.project.layer_index(&drag_id) != Some(target_idx) {
            app.history
                .push_before_change("Порядок слоёв", &app.project, app.selected_layer_id.clone());
            app.project.move_layer_to(&drag_id, target_idx);
            app.selected_layer_id = Some(drag_id);
            app.mark_canvas_dirty();
            app.schedule_recovery_snapshot();
        }
    }

    if let Some(id) = select_id {
        app.selected_layer_id = Some(id);
    }
    if let Some((id, current_name)) = start_rename {
        app.renaming_layer_id = Some(id);
        app.rename_buffer = current_name;
    }
    if let Some((id, new_name)) = commit_rename {
        app.renaming_layer_id = None;
        if let Some(existing) = app.project.layer(&id) {
            if existing.name != new_name.trim() && !new_name.trim().is_empty() {
                app.history.push_before_change(
                    "Переименование слоя",
                    &app.project,
                    app.selected_layer_id.clone(),
                );
                app.project.rename_layer(&id, new_name);
                app.schedule_recovery_snapshot();
            }
        }
    }
    if let Some(id) = toggle_vis_id {
        app.history
            .push_before_change("Видимость слоя", &app.project, app.selected_layer_id.clone());
        app.project.toggle_layer_visibility(&id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if let Some(id) = move_up_id {
        app.history
            .push_before_change("Порядок слоёв", &app.project, app.selected_layer_id.clone());
        app.project.move_layer_up(&id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if let Some(id) = move_down_id {
        app.history
            .push_before_change("Порядок слоёв", &app.project, app.selected_layer_id.clone());
        app.project.move_layer_down(&id);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }
    if let Some(id) = duplicate_id {
        if let Some(copy) = app.project.layer(&id).map(|l| l.duplicate()) {
            app.history
                .push_before_change("Дублирование слоя", &app.project, app.selected_layer_id.clone());
            let new_id = app.project.add_layer(copy);
            app.selected_layer_id = Some(new_id);
            app.mark_canvas_dirty();
            app.schedule_recovery_snapshot();
        }
    }
    if let Some(id) = delete_confirm_id {
        app.pending_delete_layer_id = Some(id);
    }
}

pub fn draw_status_bar(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    egui::Panel::bottom("status_bar")
        .exact_size(28.0)
        .show_separator_line(true)
        .frame(
            egui::Frame::new()
                .fill(BG_PANEL)
                .inner_margin(Margin::symmetric(12, 4)),
        )
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Холст: {}×{} пкс",
                        app.project.canvas_width, app.project.canvas_height
                    ))
                    .size(11.5)
                    .color(TEXT_SECONDARY),
                );
                ui.separator();
                ui.label(
                    RichText::new(format!("Масштаб: {}%", (app.zoom * 100.0).round() as i32))
                        .size(11.5)
                        .color(TEXT_SECONDARY),
                );
                if let Some(pos) = app.hover_canvas_pos {
                    ui.separator();
                    ui.label(
                        RichText::new(format!("X: {}  Y: {}", pos.x.round() as i32, pos.y.round() as i32))
                            .size(11.5)
                            .color(TEXT_SECONDARY),
                    );
                }

                ui.separator();
                let file_info = match &app.current_project_path {
                    Some(p) => p.display().to_string(),
                    None => match &app.project.source_image_path {
                        Some(src) => format!("Исходник (не изменён): {}", src.display()),
                        None => "Новый проект (ещё не сохранён)".to_string(),
                    },
                };
                ui.label(RichText::new(file_info).size(11.0).color(TEXT_MUTED));

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cache_bytes = app
                        .render_cache
                        .lock()
                        .map(|c| c.current_bytes())
                        .unwrap_or(0);
                    let total_ram = app.assets.total_bytes().saturating_add(cache_bytes);
                    ui.label(
                        RichText::new(format!("Память: {}", format_bytes_ru(total_ram)))
                            .size(11.0)
                            .color(TEXT_MUTED),
                    );
                    if let Some(status) = &app.worker.status_label {
                        ui.separator();
                        ui.spinner();
                        ui.label(RichText::new(status).size(11.5).color(ACCENT_TEAL));
                    }
                });
            });
        });
}

#[derive(Clone, Copy, Debug)]
enum LayerKindBadge {
    Image,
    Text,
    Shape,
    Arrow,
}

fn draw_drag_grip(painter: &egui::Painter, c: Pos2, color: Color32) {
    for dy in [-4.0_f32, 0.0, 4.0] {
        for dx in [-2.2_f32, 2.2] {
            painter.circle_filled(Pos2::new(c.x + dx, c.y + dy), 1.15, color);
        }
    }
}

fn draw_eye_icon(painter: &egui::Painter, c: Pos2, visible: bool, color: Color32) {
    let st = Stroke::new(1.35, color);
    // Контур глаза из двух дуг
    let pts_top = [
        Pos2::new(c.x - 6.5, c.y),
        Pos2::new(c.x - 3.2, c.y - 3.6),
        Pos2::new(c.x, c.y - 4.4),
        Pos2::new(c.x + 3.2, c.y - 3.6),
        Pos2::new(c.x + 6.5, c.y),
    ];
    let pts_bot = [
        Pos2::new(c.x - 6.5, c.y),
        Pos2::new(c.x - 3.2, c.y + 3.6),
        Pos2::new(c.x, c.y + 4.4),
        Pos2::new(c.x + 3.2, c.y + 3.6),
        Pos2::new(c.x + 6.5, c.y),
    ];
    for w in pts_top.windows(2) {
        painter.line_segment([w[0], w[1]], st);
    }
    for w in pts_bot.windows(2) {
        painter.line_segment([w[0], w[1]], st);
    }
    if visible {
        painter.circle_filled(c, 2.0, color);
    } else {
        painter.line_segment(
            [Pos2::new(c.x - 6.0, c.y + 5.0), Pos2::new(c.x + 6.0, c.y - 5.0)],
            Stroke::new(1.5, color),
        );
    }
}

fn draw_layer_badge_icon(painter: &egui::Painter, c: Pos2, badge: LayerKindBadge) {
    match badge {
        LayerKindBadge::Image => {
            let r = Rect::from_center_size(c, Vec2::new(11.0, 9.0));
            painter.rect_stroke(
                r,
                CornerRadius::same(1),
                Stroke::new(1.1, Color32::from_rgb(122, 186, 255)),
                StrokeKind::Inside,
            );
            painter.line_segment(
                [
                    Pos2::new(r.left() + 1.5, r.bottom() - 2.0),
                    Pos2::new(r.left() + 4.5, r.center().y),
                ],
                Stroke::new(1.1, Color32::from_rgb(122, 186, 255)),
            );
            painter.line_segment(
                [
                    Pos2::new(r.left() + 4.5, r.center().y),
                    Pos2::new(r.right() - 1.5, r.bottom() - 2.0),
                ],
                Stroke::new(1.1, Color32::from_rgb(122, 186, 255)),
            );
        }
        LayerKindBadge::Text => {
            painter.text(
                c,
                egui::Align2::CENTER_CENTER,
                "T",
                FontId::new(11.0, FontFamily::Proportional),
                ACCENT_TEAL,
            );
        }
        LayerKindBadge::Shape => {
            let r = Rect::from_center_size(c, Vec2::new(10.0, 9.0));
            painter.rect_stroke(
                r,
                CornerRadius::same(2),
                Stroke::new(1.2, Color32::from_rgb(245, 194, 96)),
                StrokeKind::Inside,
            );
        }
        LayerKindBadge::Arrow => {
            let st = Stroke::new(1.3, Color32::from_rgb(255, 146, 130));
            let s = Pos2::new(c.x - 4.5, c.y + 4.0);
            let e = Pos2::new(c.x + 4.5, c.y - 4.0);
            painter.line_segment([s, e], st);
            painter.line_segment([e, Pos2::new(e.x - 4.0, e.y)], st);
            painter.line_segment([e, Pos2::new(e.x, e.y + 4.0)], st);
        }
    }
}

fn draw_chevron_icon(painter: &egui::Painter, c: Pos2, up: bool, color: Color32) {
    let dy = if up { 2.2 } else { -2.2 };
    let st = Stroke::new(1.4, color);
    let mid = Pos2::new(c.x, c.y - dy);
    painter.line_segment([Pos2::new(c.x - 4.0, c.y + dy), mid], st);
    painter.line_segment([mid, Pos2::new(c.x + 4.0, c.y + dy)], st);
}

fn draw_duplicate_icon(painter: &egui::Painter, c: Pos2, fill: Color32, color: Color32) {
    let st = Stroke::new(1.2, color);
    let back = Rect::from_center_size(Pos2::new(c.x - 1.8, c.y - 1.8), Vec2::splat(7.5));
    let front = Rect::from_center_size(Pos2::new(c.x + 1.8, c.y + 1.8), Vec2::splat(7.5));
    painter.rect_stroke(back, CornerRadius::same(1), st, StrokeKind::Inside);
    painter.rect_filled(front, CornerRadius::same(1), fill);
    painter.rect_stroke(front, CornerRadius::same(1), st, StrokeKind::Inside);
}

fn draw_trash_icon(painter: &egui::Painter, c: Pos2, color: Color32) {
    let st = Stroke::new(1.25, color);
    // Крышка
    painter.line_segment(
        [Pos2::new(c.x - 5.0, c.y - 3.6), Pos2::new(c.x + 5.0, c.y - 3.6)],
        st,
    );
    painter.line_segment(
        [Pos2::new(c.x - 2.0, c.y - 5.4), Pos2::new(c.x + 2.0, c.y - 5.4)],
        st,
    );
    // Корзина
    let body = Rect::from_min_max(
        Pos2::new(c.x - 3.8, c.y - 2.6),
        Pos2::new(c.x + 3.8, c.y + 5.0),
    );
    painter.rect_stroke(body, CornerRadius::same(1), st, StrokeKind::Inside);
    painter.line_segment(
        [Pos2::new(c.x - 1.4, c.y - 0.8), Pos2::new(c.x - 1.4, c.y + 3.4)],
        st,
    );
    painter.line_segment(
        [Pos2::new(c.x + 1.4, c.y - 0.8), Pos2::new(c.x + 1.4, c.y + 3.4)],
        st,
    );
}

