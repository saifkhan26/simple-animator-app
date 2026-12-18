//! Import a PNG sequence from a folder into the project as a new layer.
//! Follows the same pattern as `png_seq` export but in reverse.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::doc::canvas::Canvas;
use crate::doc::project::Project;

/// Ask for the folder to import. `None` when the picker is cancelled.
pub fn pick_folder() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Choose folder with PNG sequence")
        .pick_folder()
}

/// Every PNG in `dir`, in file-name order, sized to `project_w`×`project_h`.
/// Touches no project, so a folder that can't be read changes nothing.
pub fn read_folder(dir: &Path, project_w: u32, project_h: u32) -> Result<Vec<Canvas>> {
    let mut entries: Vec<_> = std::fs::read_dir(dir)
        .with_context(|| format!("reading {dir:?}"))?
        .filter_map(|e| e.ok())
        .filter(|e| {
            e.path()
                .extension()
                .and_then(|ext| ext.to_str())
                .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        })
        .collect();
    entries.sort_by_key(|e| e.file_name());

    if entries.is_empty() {
        anyhow::bail!("No PNG files found in {:?}", dir);
    }

    let mut imported_cells: Vec<Canvas> = Vec::with_capacity(entries.len());

    for entry in &entries {
        let path = entry.path();
        let img = image::ImageReader::open(&path)
            .with_context(|| format!("opening {path:?}"))?
            .decode()
            .with_context(|| format!("decoding {path:?}"))?
            .to_rgba8();

        let (w, h) = img.dimensions();
        let pixels = if w != project_w || h != project_h {
            log::warn!("Image {path:?} is {w}x{h}, resizing to {project_w}x{project_h}");
            let resized = image::imageops::resize(
                &img,
                project_w,
                project_h,
                image::imageops::FilterType::Lanczos3,
            );
            resized.into_raw()
        } else {
            img.into_raw()
        };

        imported_cells.push(Canvas::from_pixels(project_w, project_h, pixels));
    }
    Ok(imported_cells)
}

/// Lay `cells`, one a frame from frame 0, on a new layer at the top named
/// after `dir`, growing the timeline to fit them.
pub fn add_as_layer(project: &mut Project, dir: &Path, cells: Vec<Canvas>) {
    let needed_frames = cells.len();
    project.ensure_frame_count(needed_frames);

    // Create a new layer at the top, already sized to the full frame count.
    let layer_idx = project.layers.len();
    project.add_layer();
    {
        let layer = &mut project.layers[layer_idx];
        layer.name = format!(
            "Imported ({})",
            dir.file_name().unwrap_or_default().to_string_lossy()
        );
    }

    // Key each imported cell into the new layer.
    for (i, canvas) in cells.into_iter().enumerate() {
        let cell_id = project.cells.len();
        project.cells.push(canvas.into());
        project.layers[layer_idx].set_key(i, cell_id);
    }

    // Move the edit cursor to the start of the imported layer.
    project.current_layer = layer_idx;
    project.current_frame = 0;

    log::info!(
        "Imported {needed_frames} PNG frames from {} → layer '{}'",
        dir.display(),
        project.layers[layer_idx].name,
    );
}
