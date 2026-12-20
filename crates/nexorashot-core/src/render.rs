use crate::assets::{AssetStore, LayerCacheKey, RenderCache};
use crate::error::{CoreError, CoreResult};
use crate::fonts::FontRegistry;
use crate::model::{
    CanvasBackground, ImageAdjustments, ImageLayer, Layer, LayerContent, Project, Rgba8,
    ShapeKind, ShapeLayer, TextAlign, TextLayer,
};
use ab_glyph::{point, Font, FontArc, GlyphId, ScaleFont};
use image::{imageops, Rgba, RgbaImage};
use std::sync::Arc;
use tiny_skia::{
    BlendMode, Color, FillRule, FilterQuality, LineCap, LineJoin, Paint, Path, PathBuilder,
    Pixmap, PixmapPaint, Rect, Stroke, Transform,
};

/// Единый программный композитор NexoraShot.
/// Используется одинаково для предпросмотра на холсте и для экспорта в PNG/JPEG/WebP,
/// что гарантирует совпадение результата на холсте и в экспортируемом файле.
pub fn compose_project(
    project: &Project,
    assets: &AssetStore,
    fonts: &mut FontRegistry,
    cache: &mut RenderCache,
    scale: f32,
) -> CoreResult<RgbaImage> {
    let safe_scale = scale.clamp(0.05, 1.0);
    let out_w = ((project.canvas_width as f32 * safe_scale).round() as u32).max(1);
    let out_h = ((project.canvas_height as f32 * safe_scale).round() as u32).max(1);

    let mut canvas = Pixmap::new(out_w, out_h).ok_or_else(|| CoreError::RenderError {
        detail: format!("не удалось выделить буфер холста {out_w}×{out_h} пкс"),
    })?;

    match project.background {
        CanvasBackground::Transparent => {
            // Pixmap::new заполнен нулями (полная прозрачность).
        }
        CanvasBackground::Solid(c) => {
            canvas.fill(Color::from_rgba8(c.r, c.g, c.b, c.a));
        }
    }

    for layer in &project.layers {
        if !layer.visible || layer.opacity <= 0.001 {
            continue;
        }
        let opacity = layer.opacity.clamp(0.0, 1.0);
        match &layer.content {
            LayerContent::Image(img) => {
                if let Some(layer_pm) =
                    prepare_image_pixmap(layer, img, assets, cache, safe_scale)
                {
                    let paint = PixmapPaint {
                        opacity,
                        blend_mode: BlendMode::SourceOver,
                        quality: FilterQuality::Bilinear,
                    };
                    let lx = (layer.x * safe_scale).round() as i32;
                    let ly = (layer.y * safe_scale).round() as i32;
                    canvas.draw_pixmap(
                        lx,
                        ly,
                        layer_pm.as_ref(),
                        &paint,
                        Transform::identity(),
                        None,
                    );
                }
            }
            LayerContent::Shape(shape) => {
                render_shape_onto_canvas(&mut canvas, layer, shape, opacity, safe_scale);
            }
            LayerContent::Text(text) => {
                render_text_onto_canvas(&mut canvas, layer, text, fonts, opacity, safe_scale);
            }
        }
    }

    Ok(pixmap_to_straight_rgba(&canvas))
}

/// Уменьшенный предпросмотр проекта для карточек недавних проектов.
pub fn render_thumbnail(
    project: &Project,
    assets: &AssetStore,
    fonts: &mut FontRegistry,
    max_side: u32,
) -> CoreResult<RgbaImage> {
    let max_dim = project.canvas_width.max(project.canvas_height).max(1) as f32;
    let scale = (max_side.max(32) as f32 / max_dim).min(1.0);
    let mut temp_cache = RenderCache::new(32 * 1024 * 1024);
    compose_project(project, assets, fonts, &mut temp_cache, scale)
}

/// Накладывает прозрачное изображение поверх сплошного цвета (например, белого для экспорта в JPEG).
pub fn flatten_onto_solid(img: &RgbaImage, bg: Rgba8) -> Vec<u8> {
    let w = img.width() as usize;
    let h = img.height() as usize;
    let mut rgb = Vec::with_capacity(w.saturating_mul(h).saturating_mul(3));
    let br = bg.r as f32;
    let bg_g = bg.g as f32;
    let bb = bg.b as f32;

    for pixel in img.pixels() {
        let a = pixel[3] as f32 / 255.0;
        let inv = 1.0 - a;
        let r = (pixel[0] as f32 * a + br * inv).round().clamp(0.0, 255.0) as u8;
        let g = (pixel[1] as f32 * a + bg_g * inv).round().clamp(0.0, 255.0) as u8;
        let b = (pixel[2] as f32 * a + bb * inv).round().clamp(0.0, 255.0) as u8;
        rgb.push(r);
        rgb.push(g);
        rgb.push(b);
    }
    rgb
}

fn prepare_image_pixmap(
    layer: &Layer,
    img_meta: &ImageLayer,
    assets: &AssetStore,
    cache: &mut RenderCache,
    scale: f32,
) -> Option<Pixmap> {
    let target_w = ((layer.width * scale).round() as u32).clamp(1, 8192);
    let target_h = ((layer.height * scale).round() as u32).clamp(1, 8192);
    let crop = img_meta
        .crop
        .clamped_to(img_meta.natural_width, img_meta.natural_height);

    let key = LayerCacheKey::new(
        img_meta.asset_id.clone(),
        crop,
        img_meta.rotation_quarters,
        img_meta.flip_h,
        img_meta.flip_v,
        img_meta.adjustments,
        target_w,
        target_h,
    );

    let processed: Arc<RgbaImage> = if let Some(hit) = cache.get(&key) {
        hit
    } else {
        let source = assets.get(&img_meta.asset_id)?;
        let built = process_image_layer(
            &source,
            crop,
            img_meta.rotation_quarters,
            img_meta.flip_h,
            img_meta.flip_v,
            img_meta.adjustments,
            target_w,
            target_h,
            scale >= 0.99,
        );
        let arc = Arc::new(built);
        cache.insert(key, Arc::clone(&arc));
        arc
    };

    straight_rgba_to_pixmap(&processed)
}

#[allow(clippy::too_many_arguments)]
fn process_image_layer(
    source: &RgbaImage,
    crop: crate::model::CropRect,
    rotation_quarters: u8,
    flip_h: bool,
    flip_v: bool,
    adjustments: ImageAdjustments,
    target_w: u32,
    target_h: u32,
    high_quality: bool,
) -> RgbaImage {
    let safe_crop = crop.clamped_to(source.width(), source.height());

    let cropped: RgbaImage = if safe_crop.is_full(source.width(), source.height()) {
        source.clone()
    } else {
        imageops::crop_imm(
            source,
            safe_crop.x,
            safe_crop.y,
            safe_crop.width,
            safe_crop.height,
        )
        .to_image()
    };

    let mut oriented = match rotation_quarters % 4 {
        1 => imageops::rotate90(&cropped),
        2 => imageops::rotate180(&cropped),
        3 => imageops::rotate270(&cropped),
        _ => cropped,
    };

    if flip_h {
        imageops::flip_horizontal_in_place(&mut oriented);
    }
    if flip_v {
        imageops::flip_vertical_in_place(&mut oriented);
    }

    let mut resized = if oriented.width() == target_w && oriented.height() == target_h {
        oriented
    } else {
        let filter = if high_quality {
            imageops::FilterType::CatmullRom
        } else {
            imageops::FilterType::Triangle
        };
        imageops::resize(&oriented, target_w, target_h, filter)
    };

    let adj = adjustments.clamped();
    if !adj.is_neutral() {
        apply_adjustments_in_place(&mut resized, adj);
    }

    resized
}

/// Применяет яркость, контраст и насыщенность (-100..=100), сохраняя альфа-канал.
pub fn apply_adjustments_in_place(img: &mut RgbaImage, adj: ImageAdjustments) {
    let brightness = adj.brightness.clamp(-100.0, 100.0) / 100.0; // -1..1
    let contrast_raw = adj.contrast.clamp(-100.0, 100.0); // -100..100
    // Мягкая формула контраста (стандартная кривая относительно 0.5)
    let contrast_factor = if contrast_raw >= 0.0 {
        1.0 + (contrast_raw / 100.0) * 2.0
    } else {
        (1.0 + contrast_raw / 100.0).max(0.05)
    };
    let sat_factor = (1.0 + adj.saturation.clamp(-100.0, 100.0) / 100.0).max(0.0);

    for px in img.pixels_mut() {
        let mut r = px[0] as f32 / 255.0;
        let mut g = px[1] as f32 / 255.0;
        let mut b = px[2] as f32 / 255.0;

        // 1. Яркость (аддитивный сдвиг)
        r += brightness * 0.65;
        g += brightness * 0.65;
        b += brightness * 0.65;

        // 2. Контраст относительно середины диапазона 0.5
        r = (r - 0.5) * contrast_factor + 0.5;
        g = (g - 0.5) * contrast_factor + 0.5;
        b = (b - 0.5) * contrast_factor + 0.5;

        // 3. Насыщенность относительно яркости Rec.709
        let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        r = luma + (r - luma) * sat_factor;
        g = luma + (g - luma) * sat_factor;
        b = luma + (b - luma) * sat_factor;

        px[0] = (r.clamp(0.0, 1.0) * 255.0).round() as u8;
        px[1] = (g.clamp(0.0, 1.0) * 255.0).round() as u8;
        px[2] = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}

fn render_shape_onto_canvas(
    canvas: &mut Pixmap,
    layer: &Layer,
    shape: &ShapeLayer,
    opacity: f32,
    scale: f32,
) {
    let cw = canvas.width() as f32;
    let ch = canvas.height() as f32;

    // Для точного наложения заливки + обводки с opacity < 1.0 рисуем во временный буфер слоя.
    let pad = (shape.stroke_width * 1.5 + shape.arrow_head_size + 4.0) * scale;
    let min_x = (layer.x * scale - pad).floor().max(0.0);
    let min_y = (layer.y * scale - pad).floor().max(0.0);
    let max_x = ((layer.x + layer.width) * scale + pad).ceil().min(cw);
    let max_y = ((layer.y + layer.height) * scale + pad).ceil().min(ch);

    if max_x <= min_x || max_y <= min_y {
        return;
    }

    let lw = (max_x - min_x) as u32;
    let lh = (max_y - min_y) as u32;
    let Some(mut pm) = Pixmap::new(lw, lh) else {
        return;
    };

    let ox = layer.x * scale - min_x;
    let oy = layer.y * scale - min_y;
    let w = (layer.width * scale).max(1.0);
    let h = (layer.height * scale).max(1.0);
    let sw = (shape.stroke_width * scale).max(0.5);

    match shape.kind {
        ShapeKind::Rectangle => {
            if let Some(rect) = Rect::from_xywh(ox, oy, w, h) {
                let path = PathBuilder::from_rect(rect);
                draw_closed_shape(&mut pm, &path, shape.fill_color, shape.stroke_color, sw);
            }
        }
        ShapeKind::RoundedRectangle { radius } => {
            let r = (radius * scale).clamp(0.0, w.min(h) * 0.5);
            if let Some(path) = build_rounded_rect_path(ox, oy, w, h, r) {
                draw_closed_shape(&mut pm, &path, shape.fill_color, shape.stroke_color, sw);
            }
        }
        ShapeKind::Ellipse => {
            if let Some(rect) = Rect::from_xywh(ox, oy, w, h) {
                if let Some(path) = PathBuilder::from_oval(rect) {
                    draw_closed_shape(&mut pm, &path, shape.fill_color, shape.stroke_color, sw);
                }
            }
        }
        ShapeKind::Line => {
            let ax = ox + shape.start[0] * scale;
            let ay = oy + shape.start[1] * scale;
            let bx = ox + shape.end[0] * scale;
            let by = oy + shape.end[1] * scale;
            let mut pb = PathBuilder::new();
            pb.move_to(ax, ay);
            pb.line_to(bx, by);
            if let Some(path) = pb.finish() {
                if let Some(sc) = shape.stroke_color.or(shape.fill_color) {
                    let mut paint = Paint::default();
                    paint.set_color_rgba8(sc.r, sc.g, sc.b, sc.a);
                    paint.anti_alias = true;
                    let stroke = Stroke {
                        width: sw,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    pm.stroke_path(&path, &paint, &stroke, Transform::identity(), None);
                }
            }
        }
        ShapeKind::Arrow => {
            let ax = ox + shape.start[0] * scale;
            let ay = oy + shape.start[1] * scale;
            let bx = ox + shape.end[0] * scale;
            let by = oy + shape.end[1] * scale;
            let dx = bx - ax;
            let dy = by - ay;
            let len = (dx * dx + dy * dy).sqrt();
            if len > 0.5 {
                let ux = dx / len;
                let uy = dy / len;
                let px = -uy;
                let py = ux;

                let head_len = (shape.arrow_head_size * scale).clamp(8.0, len * 0.72);
                let head_half_w = head_len * 0.56;
                let shaft_end_x = bx - ux * head_len * 0.78;
                let shaft_end_y = by - uy * head_len * 0.78;

                let col = shape.stroke_color.or(shape.fill_color).unwrap_or(Rgba8::ACCENT_CORAL);
                let mut paint = Paint::default();
                paint.set_color_rgba8(col.r, col.g, col.b, col.a);
                paint.anti_alias = true;

                // Ствол стрелки
                let mut shaft = PathBuilder::new();
                shaft.move_to(ax, ay);
                shaft.line_to(shaft_end_x, shaft_end_y);
                if let Some(shaft_path) = shaft.finish() {
                    let stroke = Stroke {
                        width: sw,
                        line_cap: LineCap::Round,
                        line_join: LineJoin::Round,
                        ..Stroke::default()
                    };
                    pm.stroke_path(&shaft_path, &paint, &stroke, Transform::identity(), None);
                }

                // Наконечник стрелки (чёткий треугольник)
                let base_x = bx - ux * head_len;
                let base_y = by - uy * head_len;
                let mut head = PathBuilder::new();
                head.move_to(bx, by);
                head.line_to(base_x + px * head_half_w, base_y + py * head_half_w);
                head.line_to(base_x - px * head_half_w, base_y - py * head_half_w);
                head.close();
                if let Some(head_path) = head.finish() {
                    pm.fill_path(
                        &head_path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
            }
        }
    }

    let pp = PixmapPaint {
        opacity,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    canvas.draw_pixmap(
        min_x as i32,
        min_y as i32,
        pm.as_ref(),
        &pp,
        Transform::identity(),
        None,
    );
}

fn draw_closed_shape(
    pm: &mut Pixmap,
    path: &Path,
    fill: Option<Rgba8>,
    stroke_color: Option<Rgba8>,
    stroke_width: f32,
) {
    if let Some(fc) = fill {
        let mut paint = Paint::default();
        paint.set_color_rgba8(fc.r, fc.g, fc.b, fc.a);
        paint.anti_alias = true;
        pm.fill_path(path, &paint, FillRule::Winding, Transform::identity(), None);
    }
    if let Some(sc) = stroke_color {
        if stroke_width > 0.05 {
            let mut paint = Paint::default();
            paint.set_color_rgba8(sc.r, sc.g, sc.b, sc.a);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: stroke_width,
                line_cap: LineCap::Round,
                line_join: LineJoin::Round,
                ..Stroke::default()
            };
            pm.stroke_path(path, &paint, &stroke, Transform::identity(), None);
        }
    }
}

fn build_rounded_rect_path(x: f32, y: f32, w: f32, h: f32, radius: f32) -> Option<Path> {
    let r = radius.clamp(0.0, w.min(h) * 0.5);
    if r <= 0.1 {
        return Rect::from_xywh(x, y, w, h).map(PathBuilder::from_rect);
    }
    let k = 0.552_284_8 * r;
    let mut pb = PathBuilder::new();
    pb.move_to(x + r, y);
    pb.line_to(x + w - r, y);
    pb.cubic_to(x + w - r + k, y, x + w, y + r - k, x + w, y + r);
    pb.line_to(x + w, y + h - r);
    pb.cubic_to(
        x + w,
        y + h - r + k,
        x + w - r + k,
        y + h,
        x + w - r,
        y + h,
    );
    pb.line_to(x + r, y + h);
    pb.cubic_to(x + r - k, y + h, x, y + h - r + k, x, y + h - r);
    pb.line_to(x, y + r);
    pb.cubic_to(x, y + r - k, x + r - k, y, x + r, y);
    pb.close();
    pb.finish()
}

struct PositionedGlyph {
    font: FontArc,
    glyph_id: GlyphId,
    x: f32,
    y: f32,
}

/// Вычисляет строки и примерный ограничивающий размер текстового слоя (в координатах холста).
pub fn measure_text_height(
    text: &TextLayer,
    max_box_width: f32,
    fonts: &mut FontRegistry,
) -> f32 {
    let (primary, _) = fonts.resolve(&text.font_family, text.bold);
    let fallback = fonts.fallback_font(text.bold);
    let font_size = text.font_size.clamp(6.0, 600.0);
    let scaled_primary = primary.as_scaled(font_size);
    let line_step = (scaled_primary.ascent() - scaled_primary.descent() + scaled_primary.line_gap())
        .max(font_size * 0.9)
        * text.line_height.clamp(0.8, 3.0);
    let pad = if text.background_color.is_some() {
        text.background_padding.max(0.0)
    } else {
        0.0
    };
    let inner_w = (max_box_width - pad * 2.0).max(font_size);
    let lines = wrap_text_lines(&text.text, inner_w, &primary, &fallback, font_size);
    let count = lines.len().max(1) as f32;
    count * line_step + pad * 2.0 + text.outline_width * 2.0 + 8.0
}

fn render_text_onto_canvas(
    canvas: &mut Pixmap,
    layer: &Layer,
    text: &TextLayer,
    fonts: &mut FontRegistry,
    opacity: f32,
    scale: f32,
) {
    if text.text.is_empty() && text.background_color.is_none() {
        return;
    }

    let (primary, used_real_bold) = fonts.resolve(&text.font_family, text.bold);
    let fallback = fonts.fallback_font(text.bold);
    let faux_bold = text.bold && !used_real_bold;

    let font_size = (text.font_size * scale).clamp(4.0, 800.0);
    let scaled_primary = primary.as_scaled(font_size);
    let ascent = scaled_primary.ascent();
    let descent = scaled_primary.descent();
    let base_line_h = (ascent - descent + scaled_primary.line_gap()).max(font_size * 0.9);
    let line_step = base_line_h * text.line_height.clamp(0.8, 3.0);

    let box_x = layer.x * scale;
    let box_y = layer.y * scale;
    let box_w = (layer.width * scale).max(8.0);
    let box_h = (layer.height * scale).max(8.0);

    let pad = if text.background_color.is_some() {
        text.background_padding.max(0.0) * scale
    } else {
        0.0
    };
    let outline_r = (text.outline_width * scale).clamp(0.0, 12.0);
    let shadow_dx = if text.shadow_enabled {
        text.shadow_offset[0] * scale
    } else {
        0.0
    };
    let shadow_dy = if text.shadow_enabled {
        text.shadow_offset[1] * scale
    } else {
        0.0
    };

    let inner_w = (box_w - pad * 2.0).max(font_size * 0.8);
    let lines = wrap_text_lines(&text.text, inner_w, &primary, &fallback, font_size);

    let mut glyphs: Vec<PositionedGlyph> = Vec::new();
    for (line_idx, (line_str, line_w)) in lines.iter().enumerate() {
        let align_x = match text.align {
            TextAlign::Left => pad,
            TextAlign::Center => pad + (inner_w - *line_w).max(0.0) * 0.5,
            TextAlign::Right => pad + (inner_w - *line_w).max(0.0),
        };
        let baseline_y = pad + outline_r + ascent + line_idx as f32 * line_step;
        let mut pen_x = align_x;
        let mut prev: Option<(bool, GlyphId)> = None;
        for ch in line_str.chars() {
            let (use_primary, gid) = pick_glyph(&primary, &fallback, ch);
            let font_ref = if use_primary { &primary } else { &fallback };
            let sf = font_ref.as_scaled(font_size);
            if let Some((prev_primary, prev_id)) = prev {
                if prev_primary == use_primary {
                    pen_x += sf.kern(prev_id, gid);
                }
            }
            glyphs.push(PositionedGlyph {
                font: font_ref.clone(),
                glyph_id: gid,
                x: pen_x,
                y: baseline_y,
            });
            pen_x += sf.h_advance(gid);
            prev = Some((use_primary, gid));
        }
    }

    // Расширяем буфер слоя, чтобы обводка и тень не обрезались по краю рамки.
    let margin_left = outline_r + (-shadow_dx).max(0.0) + 4.0;
    let margin_top = outline_r + (-shadow_dy).max(0.0) + 4.0;
    let margin_right = outline_r + shadow_dx.max(0.0) + 4.0 + if faux_bold { 2.0 } else { 0.0 };
    let margin_bottom = outline_r + shadow_dy.max(0.0) + 4.0;

    let total_text_h = pad * 2.0
        + outline_r * 2.0
        + (lines.len().max(1) as f32 - 1.0) * line_step
        + (ascent - descent);
    let draw_h = box_h.max(total_text_h);

    let buf_x = (box_x - margin_left).floor();
    let buf_y = (box_y - margin_top).floor();
    let buf_max_x = (box_x + box_w + margin_right).ceil();
    let buf_max_y = (box_y + draw_h + margin_bottom).ceil();

    // Клиппинг по границам холста для экономии памяти
    let cw = canvas.width() as i32;
    let ch = canvas.height() as i32;
    let clip_x0 = (buf_x as i32).max(0);
    let clip_y0 = (buf_y as i32).max(0);
    let clip_x1 = (buf_max_x as i32).min(cw);
    let clip_y1 = (buf_max_y as i32).min(ch);
    if clip_x1 <= clip_x0 || clip_y1 <= clip_y0 {
        return;
    }

    let lw = (clip_x1 - clip_x0) as u32;
    let lh = (clip_y1 - clip_y0) as u32;
    let Some(mut layer_pm) = Pixmap::new(lw, lh) else {
        return;
    };

    let local_ox = box_x - clip_x0 as f32;
    let local_oy = box_y - clip_y0 as f32;

    // 1. Фон-плашка под текстом (если включён)
    if let Some(bg) = text.background_color {
        let badge_r = (14.0 * scale).min(box_w.min(draw_h) * 0.25);
        if let Some(path) = build_rounded_rect_path(local_ox, local_oy, box_w, draw_h, badge_r) {
            let mut paint = Paint::default();
            paint.set_color_rgba8(bg.r, bg.g, bg.b, bg.a);
            paint.anti_alias = true;
            layer_pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
        }
    }

    // 2. Тень
    if text.shadow_enabled && text.shadow_color.a > 0 {
        draw_glyphs_pass(
            &mut layer_pm,
            &glyphs,
            font_size,
            local_ox + shadow_dx,
            local_oy + shadow_dy,
            text.shadow_color,
            faux_bold,
        );
    }

    // 3. Обводка по круговому контуру (отлично подходит для превью)
    if outline_r >= 0.4 && text.outline_color.a > 0 {
        let offsets = build_outline_offsets(outline_r);
        for (odx, ody) in offsets {
            draw_glyphs_pass(
                &mut layer_pm,
                &glyphs,
                font_size,
                local_ox + odx,
                local_oy + ody,
                text.outline_color,
                faux_bold,
            );
        }
    }

    // 4. Основная заливка символов
    draw_glyphs_pass(
        &mut layer_pm,
        &glyphs,
        font_size,
        local_ox,
        local_oy,
        text.color,
        faux_bold,
    );

    let pp = PixmapPaint {
        opacity,
        blend_mode: BlendMode::SourceOver,
        quality: FilterQuality::Nearest,
    };
    canvas.draw_pixmap(
        clip_x0,
        clip_y0,
        layer_pm.as_ref(),
        &pp,
        Transform::identity(),
        None,
    );
}

fn draw_glyphs_pass(
    pm: &mut Pixmap,
    glyphs: &[PositionedGlyph],
    font_size: f32,
    offset_x: f32,
    offset_y: f32,
    color: Rgba8,
    faux_bold: bool,
) {
    let w = pm.width() as i32;
    let h = pm.height() as i32;
    let data = pm.data_mut();

    let extra_offsets: &[(f32, f32)] = if faux_bold {
        &[(0.0, 0.0), (1.0, 0.0)]
    } else {
        &[(0.0, 0.0)]
    };

    for pg in glyphs {
        let sf = pg.font.as_scaled(font_size);
        for &(fx, fy) in extra_offsets {
            let g = pg.glyph_id.with_scale_and_position(
                sf.scale(),
                point(pg.x + offset_x + fx, pg.y + offset_y + fy),
            );
            if let Some(outlined) = pg.font.outline_glyph(g) {
                let bounds = outlined.px_bounds();
                let min_x = bounds.min.x as i32;
                let min_y = bounds.min.y as i32;
                outlined.draw(|gx, gy, cov| {
                    let px = min_x + gx as i32;
                    let py = min_y + gy as i32;
                    if px >= 0 && px < w && py >= 0 && py < h {
                        let alpha = (cov.clamp(0.0, 1.0) * (color.a as f32 / 255.0)).clamp(0.0, 1.0);
                        if alpha > 0.002 {
                            let idx = ((py as usize) * (w as usize) + (px as usize)) * 4;
                            blend_premultiplied_pixel(
                                &mut data[idx..idx + 4],
                                color.r,
                                color.g,
                                color.b,
                                alpha,
                            );
                        }
                    }
                });
            }
        }
    }
}

fn build_outline_offsets(radius: f32) -> Vec<(f32, f32)> {
    let mut offsets = Vec::new();
    let r = radius.clamp(0.5, 12.0);
    let rings = if r <= 2.0 {
        1
    } else if r <= 5.0 {
        2
    } else {
        3
    };
    for ring in 1..=rings {
        let rr = r * (ring as f32 / rings as f32);
        let steps = ((rr * 6.0).ceil() as usize).clamp(8, 24);
        for i in 0..steps {
            let angle = std::f32::consts::TAU * (i as f32 / steps as f32);
            offsets.push((angle.cos() * rr, angle.sin() * rr));
        }
    }
    offsets
}

/// Альфа-смешивание SourceOver в буфер с предумноженной альфой (формат tiny-skia).
#[inline]
fn blend_premultiplied_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32) {
    let inv = 1.0 - sa;
    let src_r = (sr as f32 / 255.0) * sa;
    let src_g = (sg as f32 / 255.0) * sa;
    let src_b = (sb as f32 / 255.0) * sa;

    let dr = dst[0] as f32 / 255.0;
    let dg = dst[1] as f32 / 255.0;
    let db = dst[2] as f32 / 255.0;
    let da = dst[3] as f32 / 255.0;

    let out_r = (src_r + dr * inv).clamp(0.0, 1.0);
    let out_g = (src_g + dg * inv).clamp(0.0, 1.0);
    let out_b = (src_b + db * inv).clamp(0.0, 1.0);
    let out_a = (sa + da * inv).clamp(0.0, 1.0);

    dst[0] = (out_r * 255.0).round() as u8;
    dst[1] = (out_g * 255.0).round() as u8;
    dst[2] = (out_b * 255.0).round() as u8;
    dst[3] = (out_a * 255.0).round() as u8;
}

fn pick_glyph(primary: &FontArc, fallback: &FontArc, ch: char) -> (bool, GlyphId) {
    let id = primary.glyph_id(ch);
    if id.0 != 0 {
        (true, id)
    } else {
        (false, fallback.glyph_id(ch))
    }
}

fn measure_str_width(s: &str, primary: &FontArc, fallback: &FontArc, font_size: f32) -> f32 {
    let mut w = 0.0;
    let mut prev: Option<(bool, GlyphId)> = None;
    for ch in s.chars() {
        let (use_p, gid) = pick_glyph(primary, fallback, ch);
        let sf = if use_p {
            primary.as_scaled(font_size)
        } else {
            fallback.as_scaled(font_size)
        };
        if let Some((pp, pid)) = prev {
            if pp == use_p {
                w += sf.kern(pid, gid);
            }
        }
        w += sf.h_advance(gid);
        prev = Some((use_p, gid));
    }
    w
}

/// Безопасный перенос строк с поддержкой кириллицы и казахского UTF-8.
fn wrap_text_lines(
    text: &str,
    max_width: f32,
    primary: &FontArc,
    fallback: &FontArc,
    font_size: f32,
) -> Vec<(String, f32)> {
    let mut out = Vec::new();
    for para in text.split('\n') {
        if para.is_empty() {
            out.push((String::new(), 0.0));
            continue;
        }
        let mut current = String::new();
        let words: Vec<&str> = para.split(' ').collect();
        for (wi, word) in words.iter().enumerate() {
            let candidate = if current.is_empty() {
                (*word).to_string()
            } else {
                format!("{current} {word}")
            };
            let cand_w = measure_str_width(&candidate, primary, fallback, font_size);
            if cand_w <= max_width || current.is_empty() {
                // Проверяем сверхдлинное одиночное слово, не помещающееся в ширину.
                if current.is_empty() && cand_w > max_width && word.chars().count() > 1 {
                    let mut chunk = String::new();
                    for ch in word.chars() {
                        let mut next = chunk.clone();
                        next.push(ch);
                        if !chunk.is_empty()
                            && measure_str_width(&next, primary, fallback, font_size) > max_width
                        {
                            let cw = measure_str_width(&chunk, primary, fallback, font_size);
                            out.push((chunk, cw));
                            chunk = ch.to_string();
                        } else {
                            chunk = next;
                        }
                    }
                    current = chunk;
                } else {
                    current = candidate;
                }
            } else {
                let cur_w = measure_str_width(&current, primary, fallback, font_size);
                out.push((current, cur_w));
                current = (*word).to_string();
                if wi == words.len() - 1 {
                    let word_w = measure_str_width(&current, primary, fallback, font_size);
                    if word_w > max_width && current.chars().count() > 1 {
                        let mut chunk = String::new();
                        for ch in current.chars() {
                            let mut next = chunk.clone();
                            next.push(ch);
                            if !chunk.is_empty()
                                && measure_str_width(&next, primary, fallback, font_size) > max_width
                            {
                                let cw = measure_str_width(&chunk, primary, fallback, font_size);
                                out.push((chunk, cw));
                                chunk = ch.to_string();
                            } else {
                                chunk = next;
                            }
                        }
                        current = chunk;
                    }
                }
            }
        }
        let final_w = measure_str_width(&current, primary, fallback, font_size);
        out.push((current, final_w));
    }
    if out.is_empty() {
        out.push((String::new(), 0.0));
    }
    out
}

/// Конвертирует изображение с обычной (unpremultiplied) альфой в tiny-skia Pixmap (premultiplied).
pub fn straight_rgba_to_pixmap(img: &RgbaImage) -> Option<Pixmap> {
    let mut pm = Pixmap::new(img.width(), img.height())?;
    let src = img.as_raw();
    let dst = pm.data_mut();
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(dst.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 255 {
            d[0] = s[0];
            d[1] = s[1];
            d[2] = s[2];
            d[3] = 255;
        } else if a == 0 {
            d[0] = 0;
            d[1] = 0;
            d[2] = 0;
            d[3] = 0;
        } else {
            let af = a as f32 / 255.0;
            d[0] = (s[0] as f32 * af).round().clamp(0.0, a as f32) as u8;
            d[1] = (s[1] as f32 * af).round().clamp(0.0, a as f32) as u8;
            d[2] = (s[2] as f32 * af).round().clamp(0.0, a as f32) as u8;
            d[3] = a;
        }
    }
    Some(pm)
}

/// Конвертирует tiny-skia Pixmap (premultiplied) обратно в обычное RGBA8 изображение.
pub fn pixmap_to_straight_rgba(pm: &Pixmap) -> RgbaImage {
    let w = pm.width();
    let h = pm.height();
    let mut out = RgbaImage::new(w, h);
    let src = pm.data();
    for (idx, chunk) in src.as_chunks::<4>().0.iter().enumerate() {
        let a = chunk[3];
        let x = (idx as u32) % w;
        let y = (idx as u32) / w;
        let px = if a == 255 {
            Rgba([chunk[0], chunk[1], chunk[2], 255])
        } else if a == 0 {
            Rgba([0, 0, 0, 0])
        } else {
            let inv = 255.0 / a as f32;
            Rgba([
                (chunk[0] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                (chunk[1] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                (chunk[2] as f32 * inv).round().clamp(0.0, 255.0) as u8,
                a,
            ])
        };
        out.put_pixel(x, y, px);
    }
    out
}
