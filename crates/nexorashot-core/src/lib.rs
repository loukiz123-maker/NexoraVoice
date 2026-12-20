pub mod assets;
pub mod config;
pub mod error;
pub mod fonts;
pub mod history;
pub mod io;
pub mod model;
pub mod project_io;
pub mod render;

pub use assets::{AssetStore, LayerCacheKey, MemoryPolicy, RenderCache};
pub use config::{format_bytes_ru, format_unix_timestamp, AppConfig, RecentEntry};
pub use error::{CoreError, CoreResult};
pub use fonts::{FontFamilyInfo, FontRegistry, DEFAULT_FONT_FAMILY};
pub use history::History;
pub use io::{
    decode_path_arg, export_project_image, inspect_image_file, open_image_bytes, open_image_file,
    ExportFormat, ExportSummary, ImageInspectInfo,
};
pub use model::{
    CanvasBackground, CanvasPreset, CropRect, ImageAdjustments, ImageLayer, Layer, LayerContent,
    Project, Rgba8, ShapeKind, ShapeLayer, TextAlign, TextLayer, MAX_CANVAS_DIM, MIN_CANVAS_DIM,
    PROJECT_SCHEMA_VERSION,
};
pub use project_io::{
    list_recovery_snapshots, load_project, read_project_preview, remove_recovery_snapshot,
    save_project, save_recovery_snapshot, LoadedProject, RecoveryEntry, SaveProjectResult,
    PROJECT_EXTENSION,
};
pub use render::{
    apply_adjustments_in_place, compose_project, flatten_onto_solid, measure_text_height,
    render_thumbnail,
};
