//! Colour jitter: Krita's Hue, Saturation and Value options
//! (`KisHSVOption.cpp`) and the `hsv_adjustment` colour transformation they
//! drive (`kis_hsv_adjustment.cpp`).
//!
//! Every dab, the brush's colour source picks the plain paint colour afresh,
//! each option that is on sets its parameter from its sensors, and the
//! transformation recolours that one colour. Nothing carries over from dab
//! to dab, so the colour wanders about the paint colour rather than away
//! from it. The transformation runs in single precision on the 8-bit
//! channels, as Krita's RGBA8 instance of it does.

use super::sensors::{CurveOption, PaintInfo};

/// The transformation's `h`, `s` and `v` parameters, each -1..=1. An option
/// that is off never sets its own, which stays at the constructor's 0.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Adjust {
    pub h: f64,
    pub s: f64,
    pub v: f64,
}

/// `KisHSVOption::apply` for the Saturation and Value options: the
/// size-like value, with the strength applied a second time to centre it,
/// mapped to -1..=1. Krita does exactly this, so a strength below 1 both
/// scales the sensor and narrows the swing about the middle.
pub fn size_param(option: &CurveOption, info: &PaintInfo) -> f64 {
    let strength = option.strength;
    let mut v = option.size_like(info, true);
    let half = strength * 0.5;
    v = (v * strength) + (0.5 - half);
    (v * 2.0) - 1.0
}

/// `KisHSVOption::apply` for the Hue option: rotation-like, about no turn.
pub fn hue_param(option: &CurveOption, info: &PaintInfo) -> f64 {
    option.rotation_like(info, 0.0, false, 1.0, info.hovering)
}

/// `KoColorSpaceMaths<quint8, float>::scaleToA`: `KoLuts::Uint8ToFloat`.
fn to_float(v: u8) -> f32 {
    v as f32 / 255.0
}

/// `KoColorSpaceMaths<float, quint8>::scaleToA`: clamped, then
/// `float2int`, which adds a half and truncates.
fn from_float(v: f32) -> u8 {
    let v = (v * 255.0).clamp(0.0, 255.0);
    (v + 0.5) as i32 as u8
}

/// `normalizeAngleDegrees`, in single precision.
fn normalize_degrees(a: f32) -> f32 {
    let a = if a < 0.0 { 360.0 + a % 360.0 } else { a };
    if a >= 360.0 {
        a % 360.0
    } else {
        a
    }
}

/// `writeRGBSimple`. A sextant out of range writes nothing.
fn write_rgb(rgb: &mut [f32; 3], sextant: i32, x: f32, m: f32, big_m: f32) {
    *rgb = match sextant {
        0 => [big_m, x + m, m],
        1 => [x + m, big_m, m],
        2 => [m, big_m, x + m],
        3 => [m, x + m, big_m],
        4 => [x + m, m, big_m],
        5 => [big_m, m, x + m],
        _ => *rgb,
    };
}

/// `HSVTransform<HSVPolicy>`.
fn hsv_transform(rgb: &mut [f32; 3], dh: f32, ds: f32, dv: f32) {
    const EPSILON: f32 = 1e-9;
    let [r, g, b] = *rgb;
    let big_m = if r < g.max(b) { g.max(b) } else { r };
    let m = if r < g.min(b) { r } else { g.min(b) };
    let mut chroma = big_m - m;
    // HSVPolicy::valueFromRGB.
    let mut v = big_m;
    let mut h;
    // HSVPolicy::hasChroma, negated.
    if v <= EPSILON {
        chroma = 0.0;
        h = 0.0;
        if dv < 0.0 {
            v *= dv + 1.0;
        } else {
            v += dv * (1.0 - v);
        }
    } else {
        if chroma > EPSILON {
            h = if r == big_m {
                (g - b) / chroma
            } else if g == big_m {
                2.0 + (b - r) / chroma
            } else {
                4.0 + (r - g) / chroma
            };
            h *= 60.0;
            h += dh * 180.0;
            h = normalize_degrees(h);
            if ds > 0.0 {
                // An approximation of a nonlinear slider: ds 0.5 doubles the
                // chroma, ds 1 quadruples it.
                let grown = chroma * (1.0 + ds + 2.0 * (ds * ds));
                chroma = if grown < 1.0 { grown } else { 1.0 };
            } else {
                chroma *= ds + 1.0;
            }
        } else {
            h = 0.0;
        }
        let dst_v = if dv > 0.0 { 1.0 } else { 0.0 };
        let v_coeff = dst_v - v;
        let chroma_coeff = 0.0 - chroma;
        let movement = dv.abs();
        v += movement * v_coeff;
        chroma += movement * chroma_coeff;
        v = v.clamp(0.0, 1.0);
        // HSVPolicy::fixupChroma.
        chroma = if v < chroma { v } else { chroma };
    }
    if v <= EPSILON {
        *rgb = [0.0; 3];
    } else {
        h /= 60.0;
        let sextant = h as i32;
        let fract = h - sextant as f32;
        let x = if sextant & 1 != 0 { chroma - chroma * fract } else { chroma * fract };
        // HSVPolicy::writeRGB.
        write_rgb(rgb, sextant, x, v - chroma, v);
    }
}

/// `KisHSVAdjustment::transform` on one RGBA8 pixel's colour, as the HSV
/// options set it up: type HSV, not colorize, compatibility mode off.
pub fn transform(color: [u8; 3], adjust: &Adjust) -> [u8; 3] {
    let mut rgb = color.map(to_float);
    hsv_transform(&mut rgb, adjust.h as f32, adjust.s as f32, adjust.v as f32);
    // clamp<quint8>, then back to 8 bits.
    rgb.map(|c| from_float(c.clamp(0.0, 1.0)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_adjustment_keeps_the_colour() {
        for c in [[0, 0, 0], [255, 255, 255], [200, 40, 10], [12, 130, 250], [128, 128, 128], [1, 2, 3]] {
            assert_eq!(transform(c, &Adjust::default()), c, "{c:?}");
        }
    }

    #[test]
    fn a_half_turn_of_hue_takes_red_to_cyan() {
        let a = Adjust { h: 1.0, ..Adjust::default() };
        assert_eq!(transform([255, 0, 0], &a), [0, 255, 255]);
        let third = Adjust { h: 2.0 / 3.0, ..Adjust::default() };
        assert_eq!(transform([255, 0, 0], &third), [0, 255, 0]);
        let back = Adjust { h: -2.0 / 3.0, ..Adjust::default() };
        assert_eq!(transform([255, 0, 0], &back), [0, 0, 255]);
    }

    #[test]
    fn value_moves_towards_black_or_white_and_takes_chroma_with_it() {
        let darker = Adjust { v: -0.5, ..Adjust::default() };
        // v 1 → 0.5, chroma 1 → 0.5: half-bright red.
        assert_eq!(transform([255, 0, 0], &darker), [128, 0, 0]);
        let lighter = Adjust { v: 0.5, ..Adjust::default() };
        // v stays 1, chroma 1 → 0.5: pink.
        assert_eq!(transform([255, 0, 0], &lighter), [255, 128, 128]);
        // Black has no chroma: value scales it straight.
        assert_eq!(transform([0, 0, 0], &lighter), [128, 128, 128]);
    }

    #[test]
    fn saturation_grows_nonlinearly_and_is_capped() {
        let more = Adjust { s: 0.5, ..Adjust::default() };
        // chroma 0.2 doubles to 0.4 at v 0.6.
        let c = transform([153, 102, 102], &more);
        assert_eq!(c, [153, 51, 51]);
        let less = Adjust { s: -1.0, ..Adjust::default() };
        assert_eq!(transform([153, 102, 102], &less), [153, 153, 153]);
    }

    #[test]
    fn the_size_like_options_centre_on_zero() {
        let o = CurveOption {
            checked: true,
            use_curve: false,
            curve_mode: 0,
            strength: 1.0,
            min: 0.0,
            max: 1.0,
            sensors: Vec::new(),
            fan_corners: None,
        };
        let info = PaintInfo::default();
        // No sensor, full strength: the top of the range.
        assert_eq!(size_param(&o, &info), 1.0);
        let half = CurveOption { strength: 0.5, ..o };
        // 0.5 × 0.5 + 0.25 = 0.5 → 0.
        assert_eq!(size_param(&half, &info), 0.0);
    }
}
