//! Exporting the stack in passes: each top-level row — a group, or a layer
//! in no group — written out on its own, so a compositor can lay them back
//! together (a background and a foreground animated apart, say).
//!
//! A pass is the project with every other top-level row at opacity 0, run
//! through the same exporters as the flat export. Opacity, not the eye:
//! hiding a clip base hides what is clipped to it, but its opacity never
//! counts for the clip ([`crate::doc::clip::shown`]), so a layer clipped to
//! a row of another pass still comes out cut by that row, which itself isn't
//! drawn. Every pass keeps the camera, the size and the frame numbering, so
//! the files line up frame for frame.
//!
//! What can't survive the split is a blend mode on a row that mixes with
//! rows under it: on its own it has nothing to mix with
//! ([`mixes_outside`] names those, for the dialog to say so). A blend inside
//! a group mixes with the group's layers only, so a group pass is whole.

use std::path::{Path, PathBuf};

use crate::doc::blend::BlendMode;
use crate::doc::project::Project;

/// The rows an export can split into, top first: every group and every
/// layer in no group that the export would draw — shown, and no reference.
pub fn rows(p: &Project) -> Vec<usize> {
    (0..p.layers.len())
        .rev()
        .filter(|&li| top_level(p, li) && p.shows(li) && !p.layers[li].reference)
        .collect()
}

/// A row of its own in the stack rather than one of a group's layers — the
/// same test the flat export draws by.
fn top_level(p: &Project, li: usize) -> bool {
    p.group_of(li).is_none()
}

/// `p` with only top-level row `row` drawn: every other one at opacity 0.
pub fn only(p: &Project, row: usize) -> Project {
    let mut q = p.clone();
    for li in 0..q.layers.len() {
        if li != row && top_level(p, li) {
            q.layers[li].opacity = 0.0;
        }
    }
    q
}

/// A name for each of `rows` that can be a file or folder name: the row's
/// name with what Windows won't take swapped for `_`, and a number added to
/// any that would land on another (case aside, as Windows has it).
pub fn file_names(p: &Project, rows: &[usize]) -> Vec<String> {
    let mut taken: Vec<String> = Vec::new();
    rows.iter()
        .map(|&li| {
            let base = file_safe(&p.layers[li].name);
            let mut name = base.clone();
            let mut n = 2;
            while taken.contains(&name.to_lowercase()) {
                name = format!("{base} {n}");
                n += 1;
            }
            taken.push(name.to_lowercase());
            name
        })
        .collect()
}

/// Longest name a pass takes from its row, in characters, so a long layer
/// name can't push a frame's path past what Windows opens.
const NAME_MAX: usize = 64;

fn file_safe(name: &str) -> String {
    const BAD: &str = "<>:\"/\\|?*";
    let s: String = name
        .chars()
        .map(|c| if c.is_control() || BAD.contains(c) { '_' } else { c })
        .take(NAME_MAX)
        .collect();
    // Windows drops trailing dots and spaces, so "BG." and "BG" would collide.
    let s = s.trim().trim_end_matches(['.', ' ']).to_string();
    if s.is_empty() {
        return "Layer".to_string();
    }
    let stem = s.split('.').next().unwrap_or("").to_ascii_uppercase();
    let device = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && matches!(stem.as_bytes()[3], b'1'..=b'9'));
    if device {
        format!("{s}_")
    } else {
        s
    }
}

/// Where the pass `name` of an export to `picked` goes: a folder of that
/// name inside a PNG sequence's folder, else `<stem>_<name>.<ext>` beside
/// the picked file.
pub fn target(picked: &Path, folder: bool, name: &str) -> PathBuf {
    if folder {
        return picked.join(name);
    }
    let stem = picked
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    let file = match picked.extension() {
        Some(ext) => format!("{stem}_{name}.{}", ext.to_string_lossy()),
        None => format!("{stem}_{name}"),
    };
    picked.with_file_name(file)
}

/// Run an export of `project` to `picked` as passes: the flat export there
/// first when `flat`, then each of `passes` — a row and its
/// [`file_names`] name — at its [`target`]. `run` is the format's exporter;
/// `folder` says whether `picked` is a PNG sequence's folder. Stops at the
/// first pass that fails, naming it.
pub fn write(
    project: &Project,
    picked: &Path,
    folder: bool,
    flat: bool,
    passes: &[(usize, String)],
    mut run: impl FnMut(&Project, &Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use anyhow::Context;
    if flat {
        run(project, picked)?;
    }
    for (row, name) in passes {
        run(&only(project, *row), &target(picked, folder, name))
            .with_context(|| format!("exporting the pass {name}"))?;
    }
    Ok(())
}

/// Those of `picked` whose blend mode mixes with a row under them, which a
/// pass of their own leaves them without — so they won't come out as they
/// look. `shown` is [`rows`].
pub fn mixes_outside(p: &Project, shown: &[usize], picked: &[usize]) -> Vec<usize> {
    picked
        .iter()
        .copied()
        .filter(|&li| p.layers[li].blend != BlendMode::Normal && shown.iter().any(|&r| r < li))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::canvas::Canvas;
    use crate::io::composite::{composite_over, flatten_frame};

    fn paint(p: &mut Project, li: usize, x0: u32, x1: u32, rgba: [u8; 4]) {
        let mut c = Canvas::new(8, 4);
        for y in 0..4u32 {
            for x in x0..x1 {
                let i = ((y * 8 + x) * 4) as usize;
                c.pixels_mut()[i..i + 4].copy_from_slice(&rgba);
            }
        }
        let id = p.cells.len();
        p.cells.push(c.into());
        p.layers[li].set_key(0, id);
    }

    /// Sky and Hills in a Background group, Char and Shade in no group,
    /// Shade clipped to Char: rows Shade, Char, Background, top first.
    fn scene() -> (Project, usize) {
        let mut p = Project::new(8, 4, 12.0);
        for _ in 0..3 {
            p.add_layer();
        }
        paint(&mut p, 0, 0, 8, [0, 0, 255, 255]);
        paint(&mut p, 1, 0, 4, [0, 200, 0, 180]);
        paint(&mut p, 2, 2, 6, [255, 0, 0, 255]);
        paint(&mut p, 3, 4, 8, [0, 0, 0, 128]);
        p.layers[3].clip = true;
        let g = p.group_layers(&[0, 1]).unwrap();
        p.layers[g].name = "Background".into();
        (p, g)
    }

    #[test]
    fn the_rows_are_groups_and_loose_layers_that_export() {
        let (mut p, g) = scene();
        assert_eq!(rows(&p), [4, 3, g]);
        p.layers[4].reference = true;
        p.layers[3].visible = false;
        assert_eq!(rows(&p), [g], "no reference, nothing hidden");
        p.layers[g].visible = false;
        assert!(rows(&p).is_empty());
    }

    /// The passes laid back over one another, bottom up, are the flat export.
    #[test]
    fn the_passes_add_up_to_the_flat_export() {
        let (p, _) = scene();
        let mut sum = Canvas::new(8, 4);
        for &row in rows(&p).iter().rev() {
            composite_over(&mut sum, &flatten_frame(&only(&p, row), 0), 1.0);
        }
        let flat = flatten_frame(&p, 0);
        for (a, b) in sum.pixels().iter().zip(flat.pixels().iter()) {
            assert!((*a as i32 - *b as i32).abs() <= 1, "{a} vs {b}");
        }
    }

    /// A pass leaves the other rows out, and a layer clipped to a row of
    /// another pass is still cut by it.
    #[test]
    fn a_pass_draws_its_row_alone_and_keeps_its_clip() {
        let (p, g) = scene();
        let bg = flatten_frame(&only(&p, g), 0);
        let mut alone = p.clone();
        alone.layers[3].visible = false;
        alone.layers[4].visible = false;
        assert!(bg.pixels() == flatten_frame(&alone, 0).pixels(), "the group as it looks alone");
        assert_eq!(bg.px(3, 1)[0], 0, "no red from Char");
        let shade = flatten_frame(&only(&p, 4), 0);
        assert_eq!(shade.px(5, 1), [0, 0, 0, 128], "cut by Char, where Char has paint");
        assert_eq!(shade.px(7, 1)[3], 0, "past Char, nothing");
        assert_eq!(shade.px(3, 1)[3], 0, "Char itself isn't drawn");
    }

    #[test]
    fn names_are_safe_and_apart() {
        let mut p = Project::new(4, 4, 12.0);
        for _ in 0..6 {
            p.add_layer();
        }
        let names = ["BG", "bg", "a/b:c?", "  ", "con", "Fg. "];
        for (li, n) in names.iter().enumerate() {
            p.layers[li].name = n.to_string();
        }
        let rows: Vec<usize> = (0..6).collect();
        assert_eq!(file_names(&p, &rows), ["BG", "bg 2", "a_b_c_", "Layer", "con_", "Fg"]);
        p.layers[0].name = "x".repeat(200);
        assert_eq!(file_names(&p, &[0])[0].len(), NAME_MAX);
    }

    #[test]
    fn a_pass_goes_in_a_folder_or_beside_the_file() {
        let dir = Path::new("out");
        assert_eq!(target(dir, true, "BG"), dir.join("BG"));
        let file = Path::new("out").join("anim.gif");
        assert_eq!(target(&file, false, "BG"), Path::new("out").join("anim_BG.gif"));
    }

    /// A PNG sequence in passes: the flat frames in the picked folder, each
    /// pass's in a folder of its own, all numbered alike.
    #[test]
    fn a_png_sequence_writes_a_folder_a_pass() {
        let (p, g) = scene();
        let dir = std::env::temp_dir().join(format!("animator-passes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let passes = [(g, "Background".to_string()), (4, "Shade".to_string())];
        write(&p, &dir, true, true, &passes, |q, path| {
            std::fs::create_dir_all(path)?;
            crate::io::png_seq::export_to(q, path, &[0], None, &Default::default())
        })
        .unwrap();
        for sub in ["", "Background", "Shade"] {
            assert!(dir.join(sub).join("frame_0000.png").is_file(), "{sub:?}");
        }
        let shade = image::open(dir.join("Shade").join("frame_0000.png")).unwrap().to_rgba8();
        assert_eq!(shade.get_pixel(5, 1).0, [0, 0, 0, 128]);
        assert_eq!(shade.get_pixel(1, 1).0[3], 0, "no background in the Shade pass");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Only a blend mode over another row is lost; the bottom row's has
    /// nothing under it either way.
    #[test]
    fn a_blend_over_another_row_is_named() {
        let (mut p, g) = scene();
        p.layers[4].blend = BlendMode::Multiply;
        let shown = rows(&p);
        assert_eq!(mixes_outside(&p, &shown, &shown), [4]);
        assert!(mixes_outside(&p, &shown, &[3, g]).is_empty(), "only the ticked ones");
    }
}
