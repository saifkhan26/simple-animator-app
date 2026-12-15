//! Brush tips the user makes: a picture from disk or the pixels of a
//! selection, turned into the tip a Krita preset reads.
//!
//! A Krita mask tip is an opaque grey picture: black paints fully, white
//! not at all. Whatever comes in is brought to that, cropped to its ink so
//! the dab centres on what was drawn, and scaled down when large: a tip is
//! drawn at the brush's size anyway, and a huge one only costs time.

use image::{DynamicImage, GrayImage, Luma};

/// A tip's longest side, at most.
pub const MAX_TIP: u32 = 1024;

/// The ink of a picture, as coverage (255 paints fully).
///
/// A picture with any transparency is its alpha: the shape is what is
/// there, whatever its colour, so white ink on clear works as well as
/// black. An opaque picture is its darkness, turned over when most of it
/// is dark: a tip is a mark on a ground, and the ground is the larger part
/// (white-on-black tips, as some apps export them, come out right).
pub fn coverage_of_picture(img: &DynamicImage) -> GrayImage {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let clear = rgba.pixels().any(|p| p.0[3] != 255);
    let mut cov = GrayImage::new(w, h);
    for (x, y, p) in rgba.enumerate_pixels() {
        let [r, g, b, a] = p.0;
        let v = if clear {
            a
        } else {
            // Rec. 601 luma, rounded.
            let luma = (299 * r as u32 + 587 * g as u32 + 114 * b as u32 + 500) / 1000;
            255 - luma.min(255) as u8
        };
        cov.put_pixel(x, y, Luma([v]));
    }
    if !clear {
        let total: u64 = cov.pixels().map(|p| p.0[0] as u64).sum();
        if total * 2 > 255 * (w as u64 * h as u64) {
            for p in cov.pixels_mut() {
                p.0[0] = 255 - p.0[0];
            }
        }
    }
    cov
}

/// Coverage as a Krita tip: cropped to the ink with a pixel of margin,
/// scaled to fit [`MAX_TIP`], and stored the way Krita holds a mask tip
/// (255 − coverage, opaque grey). `None` when there is no ink at all.
pub fn tip_from_coverage(cov: &GrayImage) -> Option<GrayImage> {
    // Faint specks (scanner dust, a selection's feathered rim) don't
    // decide where the tip's edges are.
    const INK: u8 = 3;
    let (w, h) = cov.dimensions();
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in cov.enumerate_pixels() {
        if p.0[0] >= INK {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x + 1);
            y1 = y1.max(y + 1);
        }
    }
    if x0 == u32::MAX {
        return None;
    }
    let (x0, y0) = (x0.saturating_sub(1), y0.saturating_sub(1));
    let (x1, y1) = ((x1 + 1).min(w), (y1 + 1).min(h));
    let mut tip = image::imageops::crop_imm(cov, x0, y0, x1 - x0, y1 - y0).to_image();
    let (tw, th) = tip.dimensions();
    if tw.max(th) > MAX_TIP {
        let s = MAX_TIP as f64 / tw.max(th) as f64;
        let nw = ((tw as f64 * s).round() as u32).max(1);
        let nh = ((th as f64 * s).round() as u32).max(1);
        tip = image::imageops::resize(&tip, nw, nh, image::imageops::FilterType::Lanczos3);
    }
    for p in tip.pixels_mut() {
        p.0[0] = 255 - p.0[0];
    }
    Some(tip)
}

/// A tip as PNG bytes (8-bit grey, which a Krita preset can embed).
pub fn tip_png(tip: &GrayImage) -> anyhow::Result<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    tip.write_to(&mut out, image::ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// A file name for a tip called `hint`, not yet taken in `taken`.
pub fn tip_file_name(hint: &str, taken: impl Fn(&str) -> bool) -> String {
    let stem: String = hint
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    let stem = stem.trim_matches('_');
    let stem = if stem.is_empty() { "tip" } else { stem };
    let mut name = format!("{stem}.png");
    let mut n = 2;
    while taken(&name) {
        name = format!("{stem}-{n}.png");
        n += 1;
    }
    name
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};

    fn picture(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> DynamicImage {
        DynamicImage::ImageRgba8(RgbaImage::from_fn(w, h, |x, y| Rgba(f(x, y))))
    }

    #[test]
    fn black_ink_on_white_is_the_ink() {
        let img = picture(20, 10, |x, _| if x < 5 { [0, 0, 0, 255] } else { [255, 255, 255, 255] });
        let cov = coverage_of_picture(&img);
        assert_eq!(cov.get_pixel(1, 1).0[0], 255);
        assert_eq!(cov.get_pixel(10, 1).0[0], 0);
    }

    #[test]
    fn white_ink_on_black_is_turned_over() {
        let img = picture(20, 10, |x, _| if x < 5 { [255, 255, 255, 255] } else { [0, 0, 0, 255] });
        let cov = coverage_of_picture(&img);
        assert_eq!(cov.get_pixel(1, 1).0[0], 255, "the small white part is the ink");
        assert_eq!(cov.get_pixel(10, 1).0[0], 0);
    }

    #[test]
    fn a_clear_picture_is_its_alpha_whatever_the_colour() {
        let img = picture(8, 8, |x, _| if x < 4 { [255, 255, 255, 200] } else { [0, 0, 0, 0] });
        let cov = coverage_of_picture(&img);
        assert_eq!(cov.get_pixel(0, 0).0[0], 200);
        assert_eq!(cov.get_pixel(6, 0).0[0], 0);
    }

    #[test]
    fn the_tip_is_cropped_to_its_ink_and_stored_as_krita_does() {
        let mut cov = GrayImage::new(50, 40);
        for y in 10..20 {
            for x in 20..26 {
                cov.put_pixel(x, y, Luma([255]));
            }
        }
        let tip = tip_from_coverage(&cov).unwrap();
        // The ink plus a pixel all round.
        assert_eq!(tip.dimensions(), (8, 12));
        assert_eq!(tip.get_pixel(0, 0).0[0], 255, "margin is paper");
        assert_eq!(tip.get_pixel(3, 5).0[0], 0, "ink is black");
        assert!(tip_from_coverage(&GrayImage::new(5, 5)).is_none());
    }

    #[test]
    fn a_big_tip_is_scaled_to_fit() {
        let cov = GrayImage::from_pixel(3000, 1500, Luma([255]));
        let tip = tip_from_coverage(&cov).unwrap();
        assert_eq!(tip.dimensions(), (MAX_TIP, MAX_TIP / 2));
    }

    #[test]
    fn tip_names_are_tidy_and_unique() {
        assert_eq!(tip_file_name("My charcoal!", |_| false), "My_charcoal.png");
        assert_eq!(tip_file_name("a", |n| n == "a.png"), "a-2.png");
        assert_eq!(tip_file_name("", |_| false), "tip.png");
    }
}
