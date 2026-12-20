use image::{ImageFormat, Rgba, RgbaImage};
use nexorashot_core::{
    apply_adjustments_in_place, compose_project, decode_path_arg, export_project_image,
    inspect_image_file, load_project, measure_text_height, open_image_file, save_project,
    AppConfig, AssetStore, CanvasBackground, CoreError, CropRect, ExportFormat, FontRegistry,
    History, ImageAdjustments, ImageLayer, Layer, LayerCacheKey, LayerContent, MemoryPolicy,
    Project, RenderCache, Rgba8, ShapeKind, ShapeLayer, TextAlign, TextLayer,
};
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let path = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
        fs::create_dir_all(&path).expect("не удалось создать временную папку теста");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_gradient_rgba(w: u32, h: u32) -> RgbaImage {
    let mut img = RgbaImage::new(w, h);
    for y in 0..h {
        for x in 0..w {
            let r = ((x * 255) / w.max(1)) as u8;
            let g = ((y * 255) / h.max(1)) as u8;
            let b = 180;
            let a = if x < 10 && y < 10 { 0 } else { 255 };
            img.put_pixel(x, y, Rgba([r, g, b, a]));
        }
    }
    img
}

fn build_sample_project() -> (Project, AssetStore) {
    let mut assets = AssetStore::new();
    let img = make_gradient_rgba(160, 100);
    let asset_id = assets.insert_new(img);

    let mut project = Project::new("Тест обложки", 320, 180, CanvasBackground::Transparent);

    let mut image_layer = ImageLayer::new(asset_id, 160, 100);
    image_layer.crop = CropRect {
        x: 10,
        y: 5,
        width: 140,
        height: 90,
    };
    image_layer.adjustments = ImageAdjustments {
        brightness: 10.0,
        contrast: 15.0,
        saturation: 20.0,
    };
    project.add_layer(Layer::new(
        "Фон",
        20.0,
        20.0,
        200.0,
        120.0,
        LayerContent::Image(image_layer),
    ));

    let rect_shape = ShapeLayer::rounded_rect(
        14.0,
        Some(Rgba8::rgba(25, 35, 60, 220)),
        Some(Rgba8::ACCENT_TEAL),
        3.0,
    );
    project.add_layer(Layer::new(
        "Плашка",
        16.0,
        100.0,
        240.0,
        64.0,
        LayerContent::Shape(rect_shape),
    ));

    let arrow = ShapeLayer::arrow(Rgba8::ACCENT_CORAL, 5.0, 90.0, -50.0);
    project.add_layer(Layer::new(
        "Стрелка",
        200.0,
        40.0,
        110.0,
        80.0,
        LayerContent::Shape(arrow),
    ));

    let text = TextLayer {
        text: "Қазақ тілі и русский!\nӘә Ғғ Ққ Ңң Өө Ұұ Үү Һһ Іі".to_string(),
        font_family: "DejaVu Sans".to_string(),
        font_size: 20.0,
        bold: true,
        color: Rgba8::WHITE,
        align: TextAlign::Left,
        line_height: 1.25,
        outline_color: Rgba8::BLACK,
        outline_width: 2.0,
        shadow_enabled: true,
        shadow_color: Rgba8::rgba(0, 0, 0, 160),
        shadow_offset: [2.0, 2.0],
        background_color: None,
        background_padding: 8.0,
    };
    project.add_layer(Layer::new(
        "Заголовок",
        24.0,
        108.0,
        230.0,
        60.0,
        LayerContent::Text(text),
    ));

    (project, assets)
}

#[test]
fn project_save_load_roundtrip_and_overwrite_backup() {
    let dir = TempDir::new("nxshot-roundtrip");
    let proj_path = dir.path.join("demo.nxshot");
    let (project, assets) = build_sample_project();
    let policy = MemoryPolicy::default();

    // Первое сохранение
    let saved = save_project(&project, &assets, &proj_path, false)
        .expect("первое сохранение проекта должно пройти успешно");
    assert!(proj_path.exists());
    assert!(saved.backup_path.is_none());
    assert!(saved.bytes_written > 0);

    // Повторное сохранение без подтверждения перезаписи должно вернуть FileExists
    let err = save_project(&project, &assets, &proj_path, false)
        .expect_err("перезапись без подтверждения должна быть запрещена");
    assert!(matches!(err, CoreError::FileExists { .. }));

    // Сохранение с подтверждением создаёт резервную копию .bak
    let mut modified = project.clone();
    modified.name = "Обновлённое название".to_string();
    let saved2 = save_project(&modified, &assets, &proj_path, true)
        .expect("сохранение с подтверждением должно пройти успешно");
    let bak = saved2
        .backup_path
        .expect("при перезаписи должна создаваться резервная копия .bak");
    assert!(bak.exists());

    // Загружаем сохранённый проект
    let loaded = load_project(&proj_path, &policy).expect("загрузка проекта должна удаться");
    assert_eq!(loaded.project.name, "Обновлённое название");
    assert_eq!(loaded.project.canvas_width, 320);
    assert_eq!(loaded.project.canvas_height, 180);
    assert_eq!(loaded.project.layers.len(), 4);
    assert_eq!(loaded.assets.len(), 1);
    assert_eq!(loaded.project.layers[3].name, "Заголовок");

    // Резервная копия содержит старое название
    let loaded_bak = load_project(&bak, &policy).expect("резервная копия должна открываться");
    assert_eq!(loaded_bak.project.name, "Тест обложки");
}

#[test]
fn project_load_rejects_corrupt_and_future_version() {
    let dir = TempDir::new("nxshot-corrupt");
    let bad = dir.path.join("broken.nxshot");
    fs::write(&bad, b"not a zip archive").unwrap();
    let err = load_project(&bad, &MemoryPolicy::default()).unwrap_err();
    assert!(matches!(err, CoreError::InvalidProject { .. }));
    assert!(err.to_string().contains("повреждён"));

    // Создаём корректный ZIP, но с будущей версией схемы
    let future = dir.path.join("future.nxshot");
    {
        let f = fs::File::create(&future).unwrap();
        let mut zw = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zw.start_file("manifest.json", opts).unwrap();
        let mut p = Project::new("Будущий", 100, 100, CanvasBackground::Transparent);
        p.schema_version = 99;
        let json = serde_json::to_vec(&p).unwrap();
        std::io::Write::write_all(&mut zw, &json).unwrap();
        zw.finish().unwrap();
    }
    let err_ver = load_project(&future, &MemoryPolicy::default()).unwrap_err();
    assert!(matches!(
        err_ver,
        CoreError::UnsupportedProjectVersion { found: 99, .. }
    ));
}

#[test]
fn history_undo_redo_dirty_and_gesture_coalesce() {
    let (mut project, _) = build_sample_project();
    let mut history = History::new(5);
    assert!(!history.is_dirty());
    assert!(!history.can_undo());
    assert!(!history.can_redo());

    let text_id = project.layers[3].id.clone();

    // Дискретное действие
    history.push_before_change("Переименование", &project, Some(text_id.clone()));
    assert!(project.rename_layer(&text_id, "Новый заголовок"));
    assert!(history.is_dirty());
    assert_eq!(history.undo_len(), 1);

    // Непрерывный жест (много шагов перетаскивания -> одна запись в истории)
    history.begin_gesture("Перемещение", &project, Some(text_id.clone()));
    for step in 1..=10 {
        project.layer_mut(&text_id).unwrap().x += step as f32;
    }
    assert!(history.commit_gesture(&project));
    assert_eq!(history.undo_len(), 2);

    // Отмена жеста
    let sel = history.undo(&mut project, Some(text_id.clone())).unwrap();
    assert_eq!(sel, Some(text_id.clone()));
    assert_eq!(project.layer(&text_id).unwrap().name, "Новый заголовок");
    assert!(history.can_redo());

    // Отмена переименования -> снова чистое состояние
    history.undo(&mut project, Some(text_id.clone())).unwrap();
    assert_eq!(project.layer(&text_id).unwrap().name, "Заголовок");
    assert!(!history.is_dirty());

    // Повтор
    history.redo(&mut project, Some(text_id.clone())).unwrap();
    assert_eq!(project.layer(&text_id).unwrap().name, "Новый заголовок");
    assert!(history.is_dirty());

    // Помечаем сохранённым и переполняем стек
    history.mark_saved();
    assert!(!history.is_dirty());
    for i in 0..8 {
        history.push_before_change("Шаг", &project, None);
        project.name = format!("Шаг {i}");
    }
    assert_eq!(history.undo_len(), 5);
    assert!(history.is_dirty());
}

#[test]
fn layer_order_visibility_rename_crop_resize_rotate() {
    let (mut project, _) = build_sample_project();
    let id_bottom = project.layers[0].id.clone();
    let id_top = project.layers[3].id.clone();

    assert!(project.move_layer_up(&id_bottom));
    assert_eq!(project.layer_index(&id_bottom), Some(1));
    assert!(project.move_layer_down(&id_bottom));
    assert_eq!(project.layer_index(&id_bottom), Some(0));

    assert_eq!(project.toggle_layer_visibility(&id_top), Some(false));
    assert!(project.pick_layer_at(40.0, 120.0) != Some(id_top.clone()));
    assert_eq!(project.toggle_layer_visibility(&id_top), Some(true));

    // Пустое имя не принимается
    assert!(!project.rename_layer(&id_top, "   "));
    assert!(project.rename_layer(&id_top, "Жаңа атау"));
    assert_eq!(project.layer(&id_top).unwrap().name, "Жаңа атау");

    // Изменение размера холста с масштабированием слоёв
    let old_x = project.layer(&id_bottom).unwrap().x;
    project.resize_canvas(640, 360, true);
    assert_eq!(project.canvas_width, 640);
    assert_eq!(project.canvas_height, 360);
    assert!((project.layer(&id_bottom).unwrap().x - old_x * 2.0).abs() < 0.01);

    // Обрезка холста
    project.crop_canvas(40, 20, 400, 200);
    assert_eq!(project.canvas_width, 400);
    assert_eq!(project.canvas_height, 200);
    assert!((project.layer(&id_bottom).unwrap().x - 0.0).abs() < 0.01);

    // Поворот холста меняет ширину и высоту местами
    project.rotate_canvas_90(true);
    assert_eq!(project.canvas_width, 200);
    assert_eq!(project.canvas_height, 400);
}

#[test]
fn export_png_jpeg_webp_matches_canvas_and_transparency() {
    let dir = TempDir::new("nxshot-export");
    let (project, assets) = build_sample_project();
    let mut fonts = FontRegistry::embedded_only();
    let mut cache = RenderCache::new(64 * 1024 * 1024);

    let canvas_img = compose_project(&project, &assets, &mut fonts, &mut cache, 1.0)
        .expect("рендеринг холста должен пройти успешно");
    assert_eq!(canvas_img.dimensions(), (320, 180));
    // Угол (0, 0) вне слоёв должен оставаться прозрачным
    assert_eq!(canvas_img.get_pixel(0, 0)[3], 0);
    // В области текста и плашки должны быть непрозрачные пиксели
    assert!(canvas_img.get_pixel(50, 120)[3] > 200);

    // PNG экспорт: попиксельное совпадение с холстом и сохранение прозрачности
    let png_path = dir.path.join("out.png");
    let png_sum = export_project_image(
        &project,
        &assets,
        &mut fonts,
        &mut cache,
        &png_path,
        ExportFormat::Png,
        90,
        false,
    )
    .expect("экспорт PNG должен удаться");
    assert_eq!((png_sum.width, png_sum.height), (320, 180));
    assert!(png_sum.bytes_written > 0);
    let (decoded_png, fmt_png) =
        open_image_file(&png_path, &MemoryPolicy::default()).expect("PNG должен открываться");
    assert_eq!(fmt_png, ImageFormat::Png);
    assert_eq!(decoded_png.as_raw(), canvas_img.as_raw());

    // WebP lossless экспорт: попиксельное совпадение с холстом и сохранение прозрачности
    let webp_path = dir.path.join("out.webp");
    export_project_image(
        &project,
        &assets,
        &mut fonts,
        &mut cache,
        &webp_path,
        ExportFormat::WebpLossless,
        90,
        false,
    )
    .expect("экспорт WebP должен удаться");
    let (decoded_webp, fmt_webp) =
        open_image_file(&webp_path, &MemoryPolicy::default()).expect("WebP должен открываться");
    assert_eq!(fmt_webp, ImageFormat::WebP);
    assert_eq!(decoded_webp.as_raw(), canvas_img.as_raw());

    // JPEG экспорт: разное качество влияет на размер, прозрачность заменяется белым фоном
    let jpg_low = dir.path.join("low.jpg");
    let jpg_high = dir.path.join("high.jpg");
    let sum_low = export_project_image(
        &project,
        &assets,
        &mut fonts,
        &mut cache,
        &jpg_low,
        ExportFormat::Jpeg,
        25,
        false,
    )
    .expect("экспорт JPEG низкого качества должен удаться");
    let sum_high = export_project_image(
        &project,
        &assets,
        &mut fonts,
        &mut cache,
        &jpg_high,
        ExportFormat::Jpeg,
        95,
        false,
    )
    .expect("экспорт JPEG высокого качества должен удаться");
    assert!(sum_high.bytes_written > sum_low.bytes_written);
    let (decoded_jpg, fmt_jpg) =
        open_image_file(&jpg_high, &MemoryPolicy::default()).expect("JPEG должен открываться");
    assert_eq!(fmt_jpg, ImageFormat::Jpeg);
    // Угол (0,0) был прозрачным -> при экспорте в JPEG стал белым (≈255)
    let corner = decoded_jpg.get_pixel(0, 0);
    assert!(corner[0] > 245 && corner[1] > 245 && corner[2] > 245);

    // Запрет перезаписи существующего файла без подтверждения
    let err = export_project_image(
        &project,
        &assets,
        &mut fonts,
        &mut cache,
        &png_path,
        ExportFormat::Png,
        90,
        false,
    )
    .unwrap_err();
    assert!(matches!(err, CoreError::FileExists { .. }));
}

#[test]
fn layer_order_affects_rendered_pixels() {
    let mut project = Project::new("Порядок слоёв", 100, 100, CanvasBackground::Transparent);
    let red = Layer::new(
        "Красный",
        10.0,
        10.0,
        80.0,
        80.0,
        LayerContent::Shape(ShapeLayer::rect(Some(Rgba8::rgb(255, 0, 0)), None, 0.0)),
    );
    let blue = Layer::new(
        "Синий",
        10.0,
        10.0,
        80.0,
        80.0,
        LayerContent::Shape(ShapeLayer::rect(Some(Rgba8::rgb(0, 0, 255)), None, 0.0)),
    );
    let red_id = project.add_layer(red);
    project.add_layer(blue);

    let assets = AssetStore::new();
    let mut fonts = FontRegistry::embedded_only();
    let mut cache = RenderCache::new(16 * 1024 * 1024);

    let img1 = compose_project(&project, &assets, &mut fonts, &mut cache, 1.0).unwrap();
    let p1 = img1.get_pixel(50, 50);
    assert!(p1[2] > 240 && p1[0] < 15, "синий слой должен быть сверху");

    project.move_layer_up(&red_id);
    let img2 = compose_project(&project, &assets, &mut fonts, &mut cache, 1.0).unwrap();
    let p2 = img2.get_pixel(50, 50);
    assert!(p2[0] > 240 && p2[2] < 15, "красный слой должен быть сверху");

    // Скрытый красный слой пропускает синий
    project.toggle_layer_visibility(&red_id);
    let img3 = compose_project(&project, &assets, &mut fonts, &mut cache, 1.0).unwrap();
    assert!(img3.get_pixel(50, 50)[2] > 240);

    // Также проверяем примитив прямоугольника
    assert!(matches!(
        project.layer(&red_id).unwrap().content,
        LayerContent::Shape(ShapeLayer {
            kind: ShapeKind::Rectangle,
            ..
        })
    ));
}

#[test]
fn adjustments_preserve_alpha_and_modify_rgb() {
    let mut img = RgbaImage::from_pixel(4, 4, Rgba([120, 80, 40, 128]));
    apply_adjustments_in_place(
        &mut img,
        ImageAdjustments {
            brightness: 40.0,
            contrast: 0.0,
            saturation: 0.0,
        },
    );
    let px = img.get_pixel(1, 1);
    assert!(px[0] > 120 && px[1] > 80 && px[2] > 40);
    assert_eq!(px[3], 128);

    // Обесцвечивание: R == G == B
    apply_adjustments_in_place(
        &mut img,
        ImageAdjustments {
            brightness: 0.0,
            contrast: 0.0,
            saturation: -100.0,
        },
    );
    let gray = img.get_pixel(1, 1);
    assert!((gray[0] as i32 - gray[1] as i32).abs() <= 1);
    assert!((gray[1] as i32 - gray[2] as i32).abs() <= 1);
    assert_eq!(gray[3], 128);
}

#[test]
fn unsupported_corrupt_memory_limits_and_uri_decode() {
    let dir = TempDir::new("nxshot-errors");
    let txt = dir.path.join("notes.txt");
    fs::write(&txt, b"hello").unwrap();
    let err = inspect_image_file(&txt, &MemoryPolicy::default()).unwrap_err();
    assert!(matches!(err, CoreError::UnsupportedFormat { .. }));

    let fake_png = dir.path.join("fake.png");
    fs::write(&fake_png, b"\x89PNG\r\n\x1a\nbad").unwrap();
    let err2 = open_image_file(&fake_png, &MemoryPolicy::default()).unwrap_err();
    assert!(matches!(
        err2,
        CoreError::CorruptImage { .. } | CoreError::UnsupportedFormat { .. }
    ));

    let policy = MemoryPolicy::default();
    assert!(policy.validate_dimensions(20000, 20000).is_err());

    let decoded = decode_path_arg("file:///home/user/%D0%9F%D1%80%D0%BE%D0%B5%D0%BA%D1%82%201.png");
    assert_eq!(decoded, PathBuf::from("/home/user/Проект 1.png"));
}

#[test]
fn render_cache_lru_and_config_roundtrip() {
    let mut cache = RenderCache::new(16 * 1024 * 1024);
    let img_a = Arc::new(RgbaImage::new(1024, 1024)); // 4 МБ
    let mk_key = |id: &str| {
        LayerCacheKey::new(
            id.to_string(),
            CropRect::full(1024, 1024),
            0,
            false,
            false,
            ImageAdjustments::default(),
            1024,
            1024,
        )
    };
    for i in 0..6 {
        cache.insert(mk_key(&format!("a{i}")), Arc::clone(&img_a));
    }
    assert!(cache.current_bytes() <= 16 * 1024 * 1024);
    assert!(cache.get(&mk_key("a0")).is_none());
    assert!(cache.get(&mk_key("a5")).is_some());

    let dir = TempDir::new("nxshot-config");
    let cfg_path = dir.path.join("config.json");
    let mut cfg = AppConfig::default();
    cfg.record_recent(
        dir.path.join("thumb.nxshot"),
        "Превью".to_string(),
        1280,
        720,
        true,
    );
    cfg.save_to(&cfg_path).unwrap();
    let loaded = AppConfig::load_from(&cfg_path);
    assert_eq!(loaded.recent.len(), 1);
    assert_eq!(loaded.recent[0].name, "Превью");
}

#[test]
fn oriented_crop_rotation_alignment_and_text_height() {
    // 1. Обрезка после поворота на 90° по часовой стрелке
    let mut img = ImageLayer::new("a1".to_string(), 200, 100);
    img.rotation_quarters = 1; // ориентированный размер 100x200
    assert_eq!(img.oriented_crop_dimensions(), (100, 200));
    img.apply_oriented_crop(10, 20, 40, 80);
    // Обратное преобразование для rotate90: sx=20, sy=100-(10+40)=50, sw=80, sh=40
    assert_eq!(
        img.crop,
        CropRect {
            x: 20,
            y: 50,
            width: 80,
            height: 40
        }
    );

    // 2. Поворот слоя на 90° сохраняет центр
    let mut layer = Layer::new(
        "Фото",
        100.0,
        50.0,
        200.0,
        100.0,
        LayerContent::Image(ImageLayer::new("a1".to_string(), 200, 100)),
    );
    let old_cx = layer.x + layer.width * 0.5;
    let old_cy = layer.y + layer.height * 0.5;
    layer.rotate_image_90(true);
    assert!((layer.x + layer.width * 0.5 - old_cx).abs() < 0.01);
    assert!((layer.y + layer.height * 0.5 - old_cy).abs() < 0.01);
    assert!((layer.width - 100.0).abs() < 0.01);
    assert!((layer.height - 200.0).abs() < 0.01);

    // 3. Выравнивание и вписывание в холст + попадание по стрелке
    let mut project = Project::new("Выравнивание", 1000, 500, CanvasBackground::Transparent);
    let lid = project.add_layer(layer);
    assert!(project.center_layer_horizontally(&lid));
    assert!(project.center_layer_vertically(&lid));
    assert!((project.layer(&lid).unwrap().x - 450.0).abs() < 0.01);
    assert!((project.layer(&lid).unwrap().y - 150.0).abs() < 0.01);
    assert!(project.fit_layer_to_canvas(&lid));
    assert!((project.layer(&lid).unwrap().height - 500.0).abs() < 0.01);

    let mut arrow = Layer::new(
        "Стрелка",
        0.0,
        0.0,
        100.0,
        100.0,
        LayerContent::Shape(ShapeLayer::arrow(Rgba8::ACCENT_CORAL, 8.0, 200.0, 0.0)),
    );
    arrow.set_linear_endpoints_canvas([100.0, 100.0], [300.0, 100.0]);
    assert!(arrow.hit_test(200.0, 100.0));
    assert!(!arrow.hit_test(200.0, 250.0));

    // 4. Измерение высоты многострочного казахского/русского текста
    let mut fonts = FontRegistry::embedded_only();
    let single = TextLayer {
        text: "Бір жол".to_string(),
        font_size: 32.0,
        ..TextLayer::default()
    };
    let multi = TextLayer {
        text: "Бірінші жол\nЕкінші жол\nТретья строка".to_string(),
        font_size: 32.0,
        ..TextLayer::default()
    };
    let h1 = measure_text_height(&single, 500.0, &mut fonts);
    let h3 = measure_text_height(&multi, 500.0, &mut fonts);
    assert!(h3 > h1 * 2.0);
}

#[test]
fn asset_store_snapshot_retain_and_memory_warning() {
    let mut assets = AssetStore::new();
    let id1 = assets.insert_new(RgbaImage::new(16, 16));
    let id2 = assets.insert_new(RgbaImage::new(16, 16));
    let snap = assets.snapshot_for_ids(std::slice::from_ref(&id1));
    assert_eq!(snap.len(), 1);
    assert!(snap.contains(&id1));
    assert!(!snap.contains(&id2));

    assets.retain_ids(std::slice::from_ref(&id2));
    assert_eq!(assets.len(), 1);
    assert!(assets.contains(&id2));
    assert!(assets.total_bytes() > 0);

    let policy = MemoryPolicy {
        warn_image_bytes: 1024,
        max_image_bytes: 1024 * 1024,
        max_dimension: 4096,
        render_cache_bytes: 16 * 1024 * 1024,
        detected_available_ram_bytes: None,
    };
    assert!(policy.should_warn_dimensions(64, 64)); // 16 КБ > 1 КБ
    assert!(!policy.should_warn_dimensions(8, 8)); // 256 Б <= 1 КБ
}
