//! Persistence: project save, PNG sequence export, GIF / WebP export, ORA read.
//!
//! Phase A: only `png_save` (single canvas → PNG file via rfd dialog).

pub mod autosave;
pub mod composite;
pub mod export_run;
pub mod frame_order;
pub mod gif_export;
pub mod gif_import;
pub mod mp4_export;
pub mod image_import;
pub mod kra;
pub mod legacy;
pub mod passes;
pub mod png_import;
pub mod png_save;
pub mod png_seq;
pub mod project_file;
pub mod sprite_sheet;
pub mod video_import;
pub mod webp_export;
pub mod webp_import;
