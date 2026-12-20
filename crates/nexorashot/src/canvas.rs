use crate::app::NexoraShotApp;
use crate::theme::{ACCENT, ACCENT_TEAL, BG_CANVAS_VIEWPORT, BORDER_STRONG, TEXT_PRIMARY};
use crate::ui_types::{
    ActiveCreateDrag, ActiveCropDrag, ActiveLayerDrag, CropTarget, DragHandle, Tool,
};
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, FontId, PointerButton, Pos2, Rect, Sense, Stroke,
    StrokeKind, Vec2,
};
use nexorashot_core::{Layer, LayerContent, Rgba8, ShapeLayer, TextLayer};

const HANDLE_RADIUS: f32 = 5.5;
const HANDLE_HIT: f32 = 12.0;

pub fn draw_canvas_viewport(app: &mut NexoraShotApp, ui: &mut egui::Ui) {
    let rect = ui.available_rect_before_wrap();
    let response = ui.allocate_rect(rect, Sense::click_and_drag());
    let painter = ui.painter_at(rect);

    painter.rect_filled(rect, CornerRadius::ZERO, BG_CANVAS_VIEWPORT);

    // Запоминаем размер рабочей области для команды «По размеру окна».
    app.last_viewport_size = rect.size();
    if app.fit_pending {
        app.fit_canvas_to_viewport(rect.size());
        app.fit_pending = false;
    }

    let cw = app.project.canvas_width.max(1) as f32;
    let ch = app.project.canvas_height.max(1) as f32;
    let zoom = app.zoom.clamp(0.05, 16.0);
    let center = rect.center() + app.pan_offset;
    let canvas_size_screen = Vec2::new(cw * zoom, ch * zoom);
    let canvas_rect = Rect::from_center_size(center, canvas_size_screen);

    let to_screen = |cx: f32, cy: f32| -> Pos2 {
        Pos2::new(canvas_rect.min.x + cx * zoom, canvas_rect.min.y + cy * zoom)
    };
    let to_canvas = |sp: Pos2| -> Pos2 {
        Pos2::new(
            (sp.x - canvas_rect.min.x) / zoom,
            (sp.y - canvas_rect.min.y) / zoom,
        )
    };

    // Обновляем координаты курсора для строки состояния.
    app.hover_canvas_pos = ui.input(|i| {
        i.pointer
            .hover_pos()
            .filter(|p| rect.contains(*p))
            .map(to_canvas)
    });

    // Масштабирование и панорамирование колесом мыши и клавиатурой.
    let space_down =
        ui.input(|i| i.key_down(egui::Key::Space)) && !ui.ctx().egui_wants_keyboard_input();
    if response.hovered() {
        let (scroll_delta, zoom_delta, pointer_pos) = ui.input(|i| {
            (
                i.smooth_scroll_delta,
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        if (zoom_delta - 1.0).abs() > 0.001 {
            let anchor = pointer_pos.unwrap_or(rect.center());
            let old_canvas_pt = to_canvas(anchor);
            let new_zoom = (app.zoom * zoom_delta).clamp(0.05, 16.0);
            app.zoom = new_zoom;
            let new_center = Pos2::new(
                anchor.x - (old_canvas_pt.x - cw * 0.5) * new_zoom,
                anchor.y - (old_canvas_pt.y - ch * 0.5) * new_zoom,
            );
            app.pan_offset = new_center - rect.center();
        } else if scroll_delta.length_sq() > 0.01 {
            app.pan_offset += scroll_delta;
        }
    }

    // Тень под холстом
    let shadow_rect = canvas_rect.translate(Vec2::new(0.0, 6.0)).expand(2.0);
    painter.rect_filled(
        shadow_rect,
        CornerRadius::same(2),
        Color32::from_black_alpha(120),
    );

    // Шахматная подложка прозрачности (отображается только в редакторе, не попадает в экспорт)
    draw_checkerboard(&painter, canvas_rect);

    // Отрендеренный образ проекта (из того же ядра, что и экспорт!)
    if let Some(tex) = &app.canvas_texture {
        painter.image(
            tex.id(),
            canvas_rect,
            Rect::from_min_max(Pos2::new(0.0, 0.0), Pos2::new(1.0, 1.0)),
            Color32::WHITE,
        );
    }

    // Тонкая рамка границы холста
    painter.rect_stroke(
        canvas_rect,
        CornerRadius::ZERO,
        Stroke::new(1.0, BORDER_STRONG),
        StrokeKind::Outside,
    );

    // Панорамирование средней кнопкой мыши, инструментом «Рука» или Пробел+ЛКМ.
    let middle_down = ui.input(|i| i.pointer.button_down(PointerButton::Middle));
    let is_panning_mode = app.tool == Tool::Pan || space_down || middle_down;

    if is_panning_mode && (response.dragged_by(PointerButton::Primary) || response.dragged_by(PointerButton::Middle)) {
        app.pan_offset += response.drag_delta();
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
        draw_selected_overlay(&painter, app, to_screen, zoom);
        return;
    } else if is_panning_mode && response.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }

    // Инструмент обрезки
    if app.tool == Tool::Crop {
        app.ensure_crop_rect_initialized();
        handle_crop_interaction(app, ui, &response, &painter, to_screen, to_canvas, zoom);
        return;
    }

    // Инструменты создания фигур, линий, стрелок и текста
    if app.tool.is_shape_creator() || app.tool == Tool::Text {
        if response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
        }
        handle_creation_interaction(app, ui, &response, &painter, to_screen, to_canvas, zoom);
        draw_selected_overlay(&painter, app, to_screen, zoom);
        return;
    }

    // Инструмент выбора и прямого редактирования
    handle_select_interaction(app, ui, &response, to_screen, to_canvas, zoom);
    draw_selected_overlay(&painter, app, to_screen, zoom);

    // Оверлей перетаскивания файла из Dolphin поверх холста
    if app.is_file_hovered {
        painter.rect_filled(rect, CornerRadius::ZERO, Color32::from_black_alpha(150));
        painter.rect_stroke(
            rect.shrink(18.0),
            CornerRadius::same(14),
            Stroke::new(2.5, ACCENT_TEAL),
            StrokeKind::Inside,
        );
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "Отпустите файл (PNG, JPEG, WebP или .nxshot), чтобы добавить его",
            FontId::proportional(20.0),
            TEXT_PRIMARY,
        );
    }
}

fn draw_checkerboard(painter: &egui::Painter, rect: Rect) {
    let dark = Color32::from_rgb(36, 40, 49);
    let light = Color32::from_rgb(52, 57, 69);
    painter.rect_filled(rect, CornerRadius::ZERO, dark);

    // Выбираем размер клетки так, чтобы сетка не перегружала отрисовку при отдалении.
    let mut cell = 14.0;
    let cols_est = (rect.width() / cell).ceil();
    let rows_est = (rect.height() / cell).ceil();
    if cols_est * rows_est > 10_000.0 {
        cell = ((rect.width() * rect.height()) / 10_000.0).sqrt().ceil().max(14.0);
    }

    let clipped = painter.with_clip_rect(rect);
    let cols = (rect.width() / cell).ceil() as i32;
    let rows = (rect.height() / cell).ceil() as i32;
    for r in 0..rows {
        for c in 0..cols {
            if (r + c) % 2 == 0 {
                let min = Pos2::new(rect.min.x + c as f32 * cell, rect.min.y + r as f32 * cell);
                let cell_rect = Rect::from_min_size(min, Vec2::splat(cell));
                clipped.rect_filled(cell_rect, CornerRadius::ZERO, light);
            }
        }
    }
}

fn draw_selected_overlay(
    painter: &egui::Painter,
    app: &NexoraShotApp,
    to_screen: impl Fn(f32, f32) -> Pos2,
    zoom: f32,
) {
    let Some(sel_id) = &app.selected_layer_id else {
        return;
    };
    let Some(layer) = app.project.layer(sel_id) else {
        return;
    };
    if !layer.visible {
        return;
    }

    if let Some((a, b)) = layer.linear_endpoints_canvas() {
        let sa = to_screen(a[0], a[1]);
        let sb = to_screen(b[0], b[1]);
        painter.line_segment(
            [sa, sb],
            Stroke::new(1.2, Color32::from_rgba_unmultiplied(108, 140, 255, 190)),
        );
        for p in [sa, sb] {
            painter.circle_filled(p, HANDLE_RADIUS + 1.0, Color32::WHITE);
            painter.circle_stroke(p, HANDLE_RADIUS + 1.0, Stroke::new(1.6, ACCENT));
        }
        return;
    }

    let min = to_screen(layer.x, layer.y);
    let max = to_screen(layer.x + layer.width, layer.y + layer.height);
    let b = Rect::from_min_max(min, max);
    painter.rect_stroke(
        b,
        CornerRadius::ZERO,
        Stroke::new(1.5, ACCENT),
        StrokeKind::Outside,
    );

    // 8 маркеров изменения размера
    let handles = rect_handles(b);
    for (_, pos) in handles {
        let hr = Rect::from_center_size(pos, Vec2::splat(HANDLE_RADIUS * 2.0));
        painter.rect_filled(hr, CornerRadius::same(2), Color32::WHITE);
        painter.rect_stroke(
            hr,
            CornerRadius::same(2),
            Stroke::new(1.5, ACCENT),
            StrokeKind::Inside,
        );
    }

    // Небольшая подпись размеров у выделенного объекта
    if zoom >= 0.15 {
        let label = format!("{}×{}", layer.width.round() as i32, layer.height.round() as i32);
        let pill_pos = Pos2::new(b.min.x, (b.min.y - 20.0).max(b.min.y + 4.0));
        let text_galley = painter.layout_no_wrap(label, FontId::proportional(11.0), Color32::WHITE);
        let bg_rect = Rect::from_min_size(
            pill_pos - Vec2::new(0.0, 2.0),
            text_galley.size() + Vec2::new(10.0, 4.0),
        );
        painter.rect_filled(
            bg_rect,
            CornerRadius::same(4),
            Color32::from_rgba_unmultiplied(24, 30, 46, 225),
        );
        painter.galley(pill_pos + Vec2::new(5.0, 0.0), text_galley, Color32::WHITE);
    }
}

fn rect_handles(r: Rect) -> [(DragHandle, Pos2); 8] {
    [
        (DragHandle::TopLeft, r.left_top()),
        (DragHandle::Top, r.center_top()),
        (DragHandle::TopRight, r.right_top()),
        (DragHandle::Right, r.right_center()),
        (DragHandle::BottomRight, r.right_bottom()),
        (DragHandle::Bottom, r.center_bottom()),
        (DragHandle::BottomLeft, r.left_bottom()),
        (DragHandle::Left, r.left_center()),
    ]
}

fn handle_cursor(handle: DragHandle) -> CursorIcon {
    match handle {
        DragHandle::Move => CursorIcon::Move,
        DragHandle::TopLeft | DragHandle::BottomRight => CursorIcon::ResizeNwSe,
        DragHandle::TopRight | DragHandle::BottomLeft => CursorIcon::ResizeNeSw,
        DragHandle::Top | DragHandle::Bottom => CursorIcon::ResizeVertical,
        DragHandle::Left | DragHandle::Right => CursorIcon::ResizeHorizontal,
        DragHandle::LineStart | DragHandle::LineEnd => CursorIcon::Crosshair,
    }
}

fn hit_test_handles(
    layer: &Layer,
    pointer: Pos2,
    to_screen: &impl Fn(f32, f32) -> Pos2,
) -> Option<DragHandle> {
    if let Some((a, b)) = layer.linear_endpoints_canvas() {
        let sa = to_screen(a[0], a[1]);
        let sb = to_screen(b[0], b[1]);
        if sa.distance(pointer) <= HANDLE_HIT {
            return Some(DragHandle::LineStart);
        }
        if sb.distance(pointer) <= HANDLE_HIT {
            return Some(DragHandle::LineEnd);
        }
        return None;
    }
    let min = to_screen(layer.x, layer.y);
    let max = to_screen(layer.x + layer.width, layer.y + layer.height);
    let r = Rect::from_min_max(min, max);
    for (handle, pos) in rect_handles(r) {
        if pos.distance(pointer) <= HANDLE_HIT {
            return Some(handle);
        }
    }
    None
}

fn handle_select_interaction(
    app: &mut NexoraShotApp,
    ui: &mut egui::Ui,
    response: &egui::Response,
    to_screen: impl Fn(f32, f32) -> Pos2,
    to_canvas: impl Fn(Pos2) -> Pos2,
    _zoom: f32,
) {
    let pointer = ui.input(|i| i.pointer.hover_pos());
    let shift_down = ui.input(|i| i.modifiers.shift);

    // Курсор при наведении на маркеры
    if app.layer_drag.is_none() {
        if let Some(p) = pointer {
            if let Some(sel_id) = &app.selected_layer_id {
                if let Some(layer) = app.project.layer(sel_id) {
                    if layer.visible {
                        if let Some(h) = hit_test_handles(layer, p, &to_screen) {
                            ui.ctx().set_cursor_icon(handle_cursor(h));
                        }
                    }
                }
            }
        }
    }

    if response.drag_started_by(PointerButton::Primary) {
        if let Some(start_screen) = ui.input(|i| i.pointer.press_origin()) {
            let start_canvas = to_canvas(start_screen);
            let mut chosen: Option<(String, DragHandle)> = None;

            // 1. Сначала проверяем маркеры уже выделенного слоя
            if let Some(sel_id) = &app.selected_layer_id {
                if let Some(layer) = app.project.layer(sel_id) {
                    if layer.visible {
                        if let Some(h) = hit_test_handles(layer, start_screen, &to_screen) {
                            chosen = Some((sel_id.clone(), h));
                        }
                    }
                }
            }

            // 2. Иначе ищем самый верхний видимый слой под курсором
            if chosen.is_none() {
                if let Some(hit_id) = app.project.pick_layer_at(start_canvas.x, start_canvas.y) {
                    app.selected_layer_id = Some(hit_id.clone());
                    chosen = Some((hit_id, DragHandle::Move));
                } else {
                    app.selected_layer_id = None;
                }
            }

            if let Some((lid, handle)) = chosen {
                if let Some(layer) = app.project.layer(&lid) {
                    let is_image = matches!(layer.content, LayerContent::Image(_));
                    let endpoints = layer.linear_endpoints_canvas();
                    let label = if handle == DragHandle::Move {
                        "Перемещение слоя"
                    } else {
                        "Изменение размера слоя"
                    };
                    app.history
                        .begin_gesture(label, &app.project, app.selected_layer_id.clone());
                    app.layer_drag = Some(ActiveLayerDrag {
                        layer_id: lid,
                        handle,
                        start_canvas,
                        start_x: layer.x,
                        start_y: layer.y,
                        start_w: layer.width,
                        start_h: layer.height,
                        start_line_a: endpoints.map(|e| e.0),
                        start_line_b: endpoints.map(|e| e.1),
                        keep_aspect: shift_down || (is_image && matches!(handle, DragHandle::TopLeft | DragHandle::TopRight | DragHandle::BottomLeft | DragHandle::BottomRight)),
                    });
                }
            }
        }
    }

    if response.dragged_by(PointerButton::Primary) {
        if let (Some(drag), Some(cur_screen)) = (app.layer_drag.clone(), pointer) {
            let cur = to_canvas(cur_screen);
            let dx = cur.x - drag.start_canvas.x;
            let dy = cur.y - drag.start_canvas.y;
            ui.ctx().set_cursor_icon(handle_cursor(drag.handle));

            if let Some(layer) = app.project.layer_mut(&drag.layer_id) {
                match drag.handle {
                    DragHandle::Move => {
                        layer.x = (drag.start_x + dx).round();
                        layer.y = (drag.start_y + dy).round();
                    }
                    DragHandle::LineStart => {
                        if let Some(b) = drag.start_line_b {
                            layer.set_linear_endpoints_canvas([cur.x, cur.y], b);
                        }
                    }
                    DragHandle::LineEnd => {
                        if let Some(a) = drag.start_line_a {
                            layer.set_linear_endpoints_canvas(a, [cur.x, cur.y]);
                        }
                    }
                    handle => {
                        let (nx, ny, nw, nh) = apply_box_resize(
                            drag.start_x,
                            drag.start_y,
                            drag.start_w,
                            drag.start_h,
                            dx,
                            dy,
                            handle,
                            drag.keep_aspect,
                        );
                        layer.x = nx.round();
                        layer.y = ny.round();
                        layer.width = nw.round().max(12.0);
                        layer.height = nh.round().max(12.0);
                    }
                }
                app.project.touch();
                app.mark_canvas_dirty();
            }
        }
    }

    if response.drag_stopped() && app.layer_drag.take().is_some() {
        app.history.commit_gesture(&app.project);
        app.mark_canvas_dirty();
        app.schedule_recovery_snapshot();
    }

    if response.clicked() {
        if let Some(pos) = response.interact_pointer_pos() {
            let cp = to_canvas(pos);
            app.selected_layer_id = app.project.pick_layer_at(cp.x, cp.y);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn apply_box_resize(
    sx: f32,
    sy: f32,
    sw: f32,
    sh: f32,
    dx: f32,
    dy: f32,
    handle: DragHandle,
    keep_aspect: bool,
) -> (f32, f32, f32, f32) {
    let min_size = 16.0;
    let mut left = sx;
    let mut top = sy;
    let mut right = sx + sw;
    let mut bottom = sy + sh;

    match handle {
        DragHandle::TopLeft => {
            left = (sx + dx).min(right - min_size);
            top = (sy + dy).min(bottom - min_size);
        }
        DragHandle::Top => {
            top = (sy + dy).min(bottom - min_size);
        }
        DragHandle::TopRight => {
            right = (sx + sw + dx).max(left + min_size);
            top = (sy + dy).min(bottom - min_size);
        }
        DragHandle::Right => {
            right = (sx + sw + dx).max(left + min_size);
        }
        DragHandle::BottomRight => {
            right = (sx + sw + dx).max(left + min_size);
            bottom = (sy + sh + dy).max(top + min_size);
        }
        DragHandle::Bottom => {
            bottom = (sy + sh + dy).max(top + min_size);
        }
        DragHandle::BottomLeft => {
            left = (sx + dx).min(right - min_size);
            bottom = (sy + sh + dy).max(top + min_size);
        }
        DragHandle::Left => {
            left = (sx + dx).min(right - min_size);
        }
        _ => {}
    }

    let mut w = (right - left).max(min_size);
    let mut h = (bottom - top).max(min_size);

    if keep_aspect && sw > 1.0 && sh > 1.0 {
        let aspect = sw / sh;
        match handle {
            DragHandle::TopLeft | DragHandle::TopRight | DragHandle::BottomLeft | DragHandle::BottomRight => {
                if (w / sw - 1.0).abs() >= (h / sh - 1.0).abs() {
                    h = (w / aspect).max(min_size);
                } else {
                    w = (h * aspect).max(min_size);
                }
                if matches!(handle, DragHandle::TopLeft | DragHandle::BottomLeft) {
                    left = right - w;
                }
                if matches!(handle, DragHandle::TopLeft | DragHandle::TopRight) {
                    top = bottom - h;
                }
            }
            _ => {}
        }
    }

    (left, top, w, h)
}

fn handle_crop_interaction(
    app: &mut NexoraShotApp,
    ui: &mut egui::Ui,
    response: &egui::Response,
    painter: &egui::Painter,
    to_screen: impl Fn(f32, f32) -> Pos2,
    to_canvas: impl Fn(Pos2) -> Pos2,
    _zoom: f32,
) {
    let bounds = app.crop_bounds_canvas();
    let [cx, cy, cw, ch] = app.crop_rect;
    let sr = Rect::from_min_max(to_screen(cx, cy), to_screen(cx + cw, cy + ch));

    // Затемнение за пределами области обрезки
    let full = Rect::from_min_max(
        to_screen(bounds[0], bounds[1]),
        to_screen(bounds[0] + bounds[2], bounds[1] + bounds[3]),
    );
    let scrim = Color32::from_black_alpha(135);
    painter.rect_filled(
        Rect::from_min_max(full.min, Pos2::new(full.max.x, sr.min.y.max(full.min.y))),
        CornerRadius::ZERO,
        scrim,
    );
    painter.rect_filled(
        Rect::from_min_max(Pos2::new(full.min.x, sr.max.y.min(full.max.y)), full.max),
        CornerRadius::ZERO,
        scrim,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(full.min.x, sr.min.y.max(full.min.y)),
            Pos2::new(sr.min.x.max(full.min.x), sr.max.y.min(full.max.y)),
        ),
        CornerRadius::ZERO,
        scrim,
    );
    painter.rect_filled(
        Rect::from_min_max(
            Pos2::new(sr.max.x.min(full.max.x), sr.min.y.max(full.min.y)),
            Pos2::new(full.max.x, sr.max.y.min(full.max.y)),
        ),
        CornerRadius::ZERO,
        scrim,
    );

    // Сетка третей
    let grid_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(255, 255, 255, 90));
    for i in [1.0 / 3.0, 2.0 / 3.0] {
        let gx = sr.min.x + sr.width() * i;
        let gy = sr.min.y + sr.height() * i;
        painter.line_segment([Pos2::new(gx, sr.min.y), Pos2::new(gx, sr.max.y)], grid_stroke);
        painter.line_segment([Pos2::new(sr.min.x, gy), Pos2::new(sr.max.x, gy)], grid_stroke);
    }

    painter.rect_stroke(
        sr,
        CornerRadius::ZERO,
        Stroke::new(2.0, ACCENT_TEAL),
        StrokeKind::Inside,
    );
    for (_, hp) in rect_handles(sr) {
        let hr = Rect::from_center_size(hp, Vec2::splat(HANDLE_RADIUS * 2.0));
        painter.rect_filled(hr, CornerRadius::same(2), ACCENT_TEAL);
        painter.rect_stroke(
            hr,
            CornerRadius::same(2),
            Stroke::new(1.2, Color32::WHITE),
            StrokeKind::Inside,
        );
    }

    // Взаимодействие с рамкой обрезки
    let pointer = ui.input(|i| i.pointer.hover_pos());
    if response.drag_started_by(PointerButton::Primary) {
        if let Some(start_screen) = ui.input(|i| i.pointer.press_origin()) {
            let mut handle = DragHandle::Move;
            let mut matched = false;
            for (h, hp) in rect_handles(sr) {
                if hp.distance(start_screen) <= HANDLE_HIT {
                    handle = h;
                    matched = true;
                    break;
                }
            }
            if matched || sr.contains(start_screen) {
                app.crop_drag = Some(ActiveCropDrag {
                    handle,
                    start_canvas: to_canvas(start_screen),
                    start_rect: app.crop_rect,
                });
            }
        }
    }

    if response.dragged_by(PointerButton::Primary) {
        if let (Some(drag), Some(cur_screen)) = (app.crop_drag.clone(), pointer) {
            let cur = to_canvas(cur_screen);
            let dx = cur.x - drag.start_canvas.x;
            let dy = cur.y - drag.start_canvas.y;
            let [sx, sy, sw, sh] = drag.start_rect;
            ui.ctx().set_cursor_icon(handle_cursor(drag.handle));

            let (mut nx, mut ny, mut nw, mut nh) = if drag.handle == DragHandle::Move {
                (sx + dx, sy + dy, sw, sh)
            } else {
                apply_box_resize(sx, sy, sw, sh, dx, dy, drag.handle, false)
            };

            let bx0 = bounds[0];
            let by0 = bounds[1];
            let bx1 = bounds[0] + bounds[2];
            let by1 = bounds[1] + bounds[3];
            nw = nw.clamp(16.0, bounds[2].max(16.0));
            nh = nh.clamp(16.0, bounds[3].max(16.0));
            nx = nx.clamp(bx0, (bx1 - nw).max(bx0));
            ny = ny.clamp(by0, (by1 - nh).max(by0));
            app.crop_rect = [nx.round(), ny.round(), nw.round(), nh.round()];
        }
    }

    if response.drag_stopped() {
        app.crop_drag = None;
    }

    // Подсказка размеров обрезки
    let info_label = match app.crop_target {
        CropTarget::Canvas => format!("Обрезка холста: {}×{} пкс", cw.round() as u32, ch.round() as u32),
        CropTarget::SelectedImage => format!("Обрезка слоя: {}×{} пкс", cw.round() as u32, ch.round() as u32),
    };
    painter.text(
        Pos2::new(sr.center().x, (sr.min.y - 16.0).max(16.0)),
        egui::Align2::CENTER_CENTER,
        info_label,
        FontId::proportional(12.5),
        ACCENT_TEAL,
    );
}

fn handle_creation_interaction(
    app: &mut NexoraShotApp,
    ui: &mut egui::Ui,
    response: &egui::Response,
    painter: &egui::Painter,
    to_screen: impl Fn(f32, f32) -> Pos2,
    to_canvas: impl Fn(Pos2) -> Pos2,
    _zoom: f32,
) {
    let pointer = ui.input(|i| i.pointer.hover_pos());

    if response.drag_started_by(PointerButton::Primary) {
        if let Some(start_s) = ui.input(|i| i.pointer.press_origin()) {
            let sc = to_canvas(start_s);
            app.create_drag = Some(ActiveCreateDrag {
                tool: app.tool,
                start_canvas: sc,
                current_canvas: sc,
            });
        }
    }

    if response.dragged_by(PointerButton::Primary) {
        if let (Some(drag), Some(cur_s)) = (&mut app.create_drag, pointer) {
            drag.current_canvas = to_canvas(cur_s);
        }
    }

    // Рисуем предпросмотр создаваемого объекта
    if let Some(drag) = &app.create_drag {
        let sa = to_screen(drag.start_canvas.x, drag.start_canvas.y);
        let sb = to_screen(drag.current_canvas.x, drag.current_canvas.y);
        match drag.tool {
            Tool::Line | Tool::Arrow => {
                painter.line_segment([sa, sb], Stroke::new(2.5, ACCENT_TEAL));
            }
            _ => {
                let pr = Rect::from_two_pos(sa, sb);
                painter.rect_stroke(
                    pr,
                    CornerRadius::same(4),
                    Stroke::new(1.8, ACCENT_TEAL),
                    StrokeKind::Inside,
                );
            }
        }
    }

    if response.drag_stopped() {
        if let Some(drag) = app.create_drag.take() {
            create_layer_from_drag(app, drag.tool, drag.start_canvas, drag.current_canvas);
        }
    } else if response.clicked() {
        if let Some(pos_s) = response.interact_pointer_pos() {
            let p = to_canvas(pos_s);
            create_layer_from_drag(app, app.tool, p, p);
        }
    }
}

fn create_layer_from_drag(app: &mut NexoraShotApp, tool: Tool, a: Pos2, b: Pos2) {
    let dist = a.distance(b);
    let min_x = a.x.min(b.x);
    let min_y = a.y.min(b.y);
    let w = (a.x - b.x).abs();
    let h = (a.y - b.y).abs();

    app.history
        .push_before_change("Добавление объекта", &app.project, app.selected_layer_id.clone());

    let layer = match tool {
        Tool::Text => {
            let box_w = if dist > 20.0 { w.max(120.0) } else { 420.0 };
            let box_h = if dist > 20.0 { h.max(60.0) } else { 110.0 };
            let text = TextLayer {
                font_family: nexorashot_core::DEFAULT_FONT_FAMILY.to_string(),
                font_size: (app.project.canvas_height as f32 * 0.085)
                    .clamp(24.0, 96.0)
                    .round(),
                ..Default::default()
            };
            let count = app.project.layers.len() + 1;
            Layer::new(
                format!("Текст {count}"),
                min_x.round(),
                min_y.round(),
                box_w.round(),
                box_h.round(),
                LayerContent::Text(text),
            )
        }
        Tool::Rect => {
            let (rw, rh) = if dist > 12.0 { (w.max(24.0), h.max(24.0)) } else { (260.0, 150.0) };
            Layer::new(
                "Прямоугольник",
                min_x.round(),
                min_y.round(),
                rw.round(),
                rh.round(),
                LayerContent::Shape(ShapeLayer::rect(
                    Some(Rgba8::rgba(108, 140, 255, 220)),
                    Some(Rgba8::WHITE),
                    3.0,
                )),
            )
        }
        Tool::RoundedRect => {
            let (rw, rh) = if dist > 12.0 { (w.max(24.0), h.max(24.0)) } else { (280.0, 140.0) };
            Layer::new(
                "Скруглённый прямоугольник",
                min_x.round(),
                min_y.round(),
                rw.round(),
                rh.round(),
                LayerContent::Shape(ShapeLayer::rounded_rect(
                    24.0,
                    Some(Rgba8::rgba(24, 32, 50, 225)),
                    Some(Rgba8::ACCENT_TEAL),
                    4.0,
                )),
            )
        }
        Tool::Ellipse => {
            let (rw, rh) = if dist > 12.0 { (w.max(24.0), h.max(24.0)) } else { (200.0, 200.0) };
            Layer::new(
                "Эллипс",
                min_x.round(),
                min_y.round(),
                rw.round(),
                rh.round(),
                LayerContent::Shape(ShapeLayer::ellipse(
                    Some(Rgba8::rgba(62, 201, 193, 190)),
                    Some(Rgba8::WHITE),
                    3.0,
                )),
            )
        }
        Tool::Line => {
            let end = if dist > 12.0 {
                [b.x, b.y]
            } else {
                [a.x + 220.0, a.y]
            };
            let mut layer = Layer::new(
                "Линия",
                a.x,
                a.y,
                100.0,
                40.0,
                LayerContent::Shape(ShapeLayer::line(Rgba8::WHITE, 6.0, 220.0, 0.0)),
            );
            layer.set_linear_endpoints_canvas([a.x, a.y], end);
            layer
        }
        Tool::Arrow => {
            let end = if dist > 12.0 {
                [b.x, b.y]
            } else {
                [a.x + 240.0, a.y - 60.0]
            };
            let mut layer = Layer::new(
                "Стрелка",
                a.x,
                a.y,
                100.0,
                60.0,
                LayerContent::Shape(ShapeLayer::arrow(Rgba8::ACCENT_CORAL, 10.0, 240.0, -60.0)),
            );
            layer.set_linear_endpoints_canvas([a.x, a.y], end);
            layer
        }
        _ => return,
    };

    let new_id = app.project.add_layer(layer);
    app.selected_layer_id = Some(new_id);
    app.tool = Tool::Select;
    app.mark_canvas_dirty();
    app.schedule_recovery_snapshot();
}
