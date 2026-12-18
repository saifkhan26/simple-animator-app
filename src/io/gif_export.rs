//! Export the project as an animated GIF.
//!
//! Each frame is flattened, NeuQuant-quantised to a 256-colour palette, and
//! written with a per-frame delay matching `project.fps`. Transparent pixels
//! (alpha = 0) are remapped to a chosen transparent index.

use std::collections::HashMap;
use std::fs::File;
use std::path::Path;

use anyhow::{Context, Result};
use color_quant::NeuQuant;
use gif::{Encoder, Frame, Repeat};

use crate::doc::camera::Camera;
use crate::doc::project::Project;
use crate::io::export_run::Progress;
use crate::io::{composite, frame_order};

const NQ_SAMPLE_FACTOR: i32 = 10; // 1..=30; 10 = quality/speed sweet spot.

/// Write the timeline frames in `order` (see [`crate::io::frame_order`]) as
/// one GIF that repeats forever. `cams`, when the camera's move is stretched
/// over loops, is the camera each of them is seen through.
pub fn export_to(
    project: &Project,
    path: &Path,
    order: &[usize],
    cams: Option<&[Camera]>,
    progress: &Progress,
) -> Result<()> {
    let file = File::create(path).with_context(|| format!("creating {path:?}"))?;
    let (w, h) = project.output_size();
    let (w, h) = (w as u16, h as u16);
    let mut encoder = Encoder::new(file, w, h, &[]).context("gif Encoder init")?;
    encoder.set_repeat(Repeat::Infinite)?;

    let delay = (100.0 / project.fps.max(1.0)).round().max(1.0) as u16; // centiseconds

    // Ping-pong comes back through the same frames: quantise each once and
    // keep it until its last use.
    let mut left = frame_order::uses(order);
    let mut kept: HashMap<usize, Frame<'static>> = HashMap::new();
    for (i, &f) in order.iter().enumerate() {
        let remaining = left.get_mut(&f).map_or(0, |n| {
            *n -= 1;
            *n
        });
        // Under a camera of its own a frame is its own picture: none is kept
        // for the next time its drawings show.
        let reuse = cams.is_none();
        let frame = match kept.remove(&f).filter(|_| reuse) {
            Some(frame) => frame,
            None => {
                let flat = composite::flatten_through(project, f, cams.map(|c| c[i]));
                encode_frame(&flat.pixels(), w, h, delay)
            }
        };
        encoder.write_frame(&frame).context("write_frame")?;
        if remaining > 0 && reuse {
            kept.insert(f, frame);
        }
        progress.step()?;
    }
    // Closed here rather than as it is dropped, where a full disk would go
    // unnoticed.
    encoder.into_inner().context("closing the GIF")?;
    Ok(())
}

fn encode_frame(rgba: &[u8], w: u16, h: u16, delay_cs: u16) -> Frame<'static> {
    // Quantise to 256 colours via NeuQuant on the RGBA buffer.
    let nq = NeuQuant::new(NQ_SAMPLE_FACTOR, 256, rgba);
    let palette: Vec<u8> = nq.color_map_rgb(); // [r,g,b]*256
    let mut indices = Vec::with_capacity((w as usize) * (h as usize));
    let mut transparent_index: Option<u8> = None;
    for px in rgba.chunks_exact(4) {
        if px[3] < 8 {
            // Almost-transparent → mark as transparent index 0 (we'll reserve
            // index 0 below by remapping the first opaque colour out of the way).
            indices.push(0u8);
            transparent_index = Some(0);
        } else {
            let i = nq.index_of(px) as u8;
            // Avoid clashing with reserved transparent index.
            let i = if i == 0 { 1 } else { i };
            indices.push(i);
        }
    }
    let mut frame = Frame::default();
    frame.width = w;
    frame.height = h;
    frame.delay = delay_cs;
    frame.palette = Some(palette);
    frame.buffer = std::borrow::Cow::Owned(indices);
    if let Some(ti) = transparent_index {
        frame.transparent = Some(ti);
        frame.dispose = gif::DisposalMethod::Background;
    }
    frame
}

#[cfg(test)]
mod camera_size_tests {
    use super::*;

    /// The logical screen size a GIF's header declares.
    fn size(path: &Path) -> (u16, u16) {
        let b = std::fs::read(path).unwrap();
        (u16::from_le_bytes([b[6], b[7]]), u16::from_le_bytes([b[8], b[9]]))
    }

    #[test]
    fn a_gif_is_the_camera_s_size() {
        let mut p = Project::new(8, 6, 12.0);
        let path = std::env::temp_dir().join(format!("animator-gif-cam-{}.gif", std::process::id()));
        export_to(&p, &path, &[0], None, &Progress::default()).unwrap();
        assert_eq!(size(&path), (8, 6), "the canvas's, with none of its own");
        p.camera_opts.size = Some((4, 2));
        export_to(&p, &path, &[0], None, &Progress::default()).unwrap();
        assert_eq!(size(&path), (4, 2));
        let _ = std::fs::remove_file(&path);
    }
}
