//! Layer blend modes: how a layer's colours mix with what is under it.
//!
//! Most modes are *separable*: each of red, green and blue mixes on its own
//! through [`BlendMode::mix`]. The colour components, Darker Color and
//! Lighter Color look at the whole colour, in [`BlendMode::mix_rgb`], which
//! is the one to call for any mode. Either way the result is composited the
//! way the W3C's Compositing and Blending Level 1 spec — and Krita, and
//! every paint program after Photoshop — does it:
//!
//! ```text
//! αo = αs + αb·(1 − αs)
//! co = (αs·(1 − αb)·cs + αb·(1 − αs)·cb + αs·αb·B(cb, cs)) / αo
//! ```
//!
//! `cs`, `cb` are the layer's and the backdrop's colours, unmultiplied, and
//! `B` is the mode's mix. Where nothing is under a layer it shows as itself;
//! where it is transparent the backdrop is left alone. Normal is `B = cs`,
//! which is plain "over".
//!
//! Where programs differ, the mode is the one Krita gives the same name:
//! Soft Light and Hard Mix are the Photoshop kinds, and brightness is
//! weighed 0.299 / 0.587 / 0.114.
//!
//! The same formulas run on the CPU (export, merged groups, Krita) through
//! [`blend_px`] and on the GPU (the canvas) in `ui/canvas_blend.wgsl`, which
//! keeps a copy of both mixes in step with these.
//!
//! To add a mode: a variant at the END of [`BlendMode`] (the file stores its
//! index), a place in [`BlendMode::GROUPS`] and [`BlendMode::ALL`], a row in
//! each `match` below, a case in the shader, and the tests' expected values.

/// How a layer mixes with what is under it. Groups are always Normal.
///
/// The `.anim` file stores the variant's index, so new modes go at the end,
/// never in between, and none is ever removed. The menu's order is
/// [`BlendMode::GROUPS`]'s.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    /// Linear Dodge in the menu: the two added up.
    Add,
    Overlay,
    Darken,
    ColorBurn,
    LinearBurn,
    DarkerColor,
    Lighten,
    ColorDodge,
    LighterColor,
    SoftLight,
    HardLight,
    VividLight,
    LinearLight,
    PinLight,
    HardMix,
    Difference,
    Exclusion,
    Subtract,
    Divide,
    Hue,
    Saturation,
    Color,
    Luminosity,
}

impl BlendMode {
    /// The modes as the menu shows them: each group's heading and its modes.
    pub const GROUPS: [(&'static str, &'static [BlendMode]); 6] = [
        ("Normal", &[BlendMode::Normal]),
        (
            "Darken",
            &[
                BlendMode::Darken,
                BlendMode::Multiply,
                BlendMode::ColorBurn,
                BlendMode::LinearBurn,
                BlendMode::DarkerColor,
            ],
        ),
        (
            "Lighten",
            &[
                BlendMode::Lighten,
                BlendMode::Screen,
                BlendMode::ColorDodge,
                BlendMode::Add,
                BlendMode::LighterColor,
            ],
        ),
        (
            "Contrast",
            &[
                BlendMode::Overlay,
                BlendMode::SoftLight,
                BlendMode::HardLight,
                BlendMode::VividLight,
                BlendMode::LinearLight,
                BlendMode::PinLight,
                BlendMode::HardMix,
            ],
        ),
        (
            "Difference",
            &[
                BlendMode::Difference,
                BlendMode::Exclusion,
                BlendMode::Subtract,
                BlendMode::Divide,
            ],
        ),
        (
            "Color components",
            &[
                BlendMode::Hue,
                BlendMode::Saturation,
                BlendMode::Color,
                BlendMode::Luminosity,
            ],
        ),
    ];

    /// Every mode, in the order the menu lists them.
    pub const ALL: [BlendMode; 26] = [
        BlendMode::Normal,
        BlendMode::Darken,
        BlendMode::Multiply,
        BlendMode::ColorBurn,
        BlendMode::LinearBurn,
        BlendMode::DarkerColor,
        BlendMode::Lighten,
        BlendMode::Screen,
        BlendMode::ColorDodge,
        BlendMode::Add,
        BlendMode::LighterColor,
        BlendMode::Overlay,
        BlendMode::SoftLight,
        BlendMode::HardLight,
        BlendMode::VividLight,
        BlendMode::LinearLight,
        BlendMode::PinLight,
        BlendMode::HardMix,
        BlendMode::Difference,
        BlendMode::Exclusion,
        BlendMode::Subtract,
        BlendMode::Divide,
        BlendMode::Hue,
        BlendMode::Saturation,
        BlendMode::Color,
        BlendMode::Luminosity,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BlendMode::Normal => "Normal",
            BlendMode::Darken => "Darken",
            BlendMode::Multiply => "Multiply",
            BlendMode::ColorBurn => "Color Burn",
            BlendMode::LinearBurn => "Linear Burn",
            BlendMode::DarkerColor => "Darker Color",
            BlendMode::Lighten => "Lighten",
            BlendMode::Screen => "Screen",
            BlendMode::ColorDodge => "Color Dodge",
            BlendMode::Add => "Linear Dodge",
            BlendMode::LighterColor => "Lighter Color",
            BlendMode::Overlay => "Overlay",
            BlendMode::SoftLight => "Soft Light",
            BlendMode::HardLight => "Hard Light",
            BlendMode::VividLight => "Vivid Light",
            BlendMode::LinearLight => "Linear Light",
            BlendMode::PinLight => "Pin Light",
            BlendMode::HardMix => "Hard Mix",
            BlendMode::Difference => "Difference",
            BlendMode::Exclusion => "Exclusion",
            BlendMode::Subtract => "Subtract",
            BlendMode::Divide => "Divide",
            BlendMode::Hue => "Hue",
            BlendMode::Saturation => "Saturation",
            BlendMode::Color => "Color",
            BlendMode::Luminosity => "Luminosity",
        }
    }

    /// What the mode is for, in a sentence: the menu's hover text.
    pub fn hint(self) -> &'static str {
        match self {
            BlendMode::Normal => "Covers what is under it.",
            BlendMode::Darken => "Keeps the darker of the two in each of red, green and blue; white vanishes.",
            BlendMode::Multiply => "Darkens: white vanishes, colours deepen what is under them. For shadows.",
            BlendMode::ColorBurn => "Darkens with more contrast and richer colour than Multiply; white vanishes.",
            BlendMode::LinearBurn => "Darkens more strongly than Multiply, burning towards black; white vanishes.",
            BlendMode::DarkerColor => "Shows whichever whole colour is darker, the layer's or the one under it, unmixed.",
            BlendMode::Lighten => "Keeps the lighter of the two in each of red, green and blue; black vanishes.",
            BlendMode::Screen => "Lightens: black vanishes, colours brighten what is under them. For light.",
            BlendMode::ColorDodge => "Lightens with more contrast and richer colour than Screen; black vanishes. For hot highlights.",
            BlendMode::Add => "Adds the two, also called Add: lightens more strongly, burning towards white. For glows and light effects.",
            BlendMode::LighterColor => "Shows whichever whole colour is lighter, the layer's or the one under it, unmixed.",
            BlendMode::Overlay => "Darkens the darks and lightens the lights under it; mid grey vanishes. For tone.",
            BlendMode::SoftLight => "A gentler Overlay: the layer's darks darken and its lights lighten; mid grey vanishes.",
            BlendMode::HardLight => "Like a harsh lamp: the layer's darks multiply and its lights screen; mid grey vanishes.",
            BlendMode::VividLight => "Burns with the layer's darks and dodges with its lights: strong contrast; mid grey vanishes.",
            BlendMode::LinearLight => "Darkens or brightens by how far the layer is from mid grey, which vanishes.",
            BlendMode::PinLight => "Replaces only what is lighter than the layer's darks or darker than its lights; mid grey vanishes.",
            BlendMode::HardMix => "Posterizes: every red, green and blue ends up fully on or fully off.",
            BlendMode::Difference => "How far apart the two are: black vanishes, white inverts. For lining drawings up.",
            BlendMode::Exclusion => "A softer Difference: black vanishes, white inverts, mid grey turns everything grey.",
            BlendMode::Subtract => "Takes the layer's colours away from what is under it; black vanishes.",
            BlendMode::Divide => "Brightens by dividing by the layer's colours: white vanishes, the same colour turns white.",
            BlendMode::Hue => "The layer's hue, with the strength and brightness of what is under it.",
            BlendMode::Saturation => "The layer's colour strength, with the hue and brightness of what is under it.",
            BlendMode::Color => "The layer's hue and strength, with the brightness of what is under it. For colouring a grey drawing.",
            BlendMode::Luminosity => "The layer's brightness, with the hue and strength of what is under it.",
        }
    }

    /// Krita's name for the mode, its `compositeop` in a `.kra`.
    pub fn krita_id(self) -> &'static str {
        match self {
            BlendMode::Normal => "normal",
            BlendMode::Darken => "darken",
            BlendMode::Multiply => "multiply",
            BlendMode::ColorBurn => "burn",
            BlendMode::LinearBurn => "linear_burn",
            BlendMode::DarkerColor => "darker color",
            BlendMode::Lighten => "lighten",
            BlendMode::Screen => "screen",
            BlendMode::ColorDodge => "dodge",
            BlendMode::Add => "linear_dodge",
            BlendMode::LighterColor => "lighter color",
            BlendMode::Overlay => "overlay",
            BlendMode::SoftLight => "soft_light",
            BlendMode::HardLight => "hard_light",
            BlendMode::VividLight => "vivid_light",
            BlendMode::LinearLight => "linear light",
            BlendMode::PinLight => "pin_light",
            BlendMode::HardMix => "hard_mix_photoshop",
            BlendMode::Difference => "diff",
            BlendMode::Exclusion => "exclusion",
            BlendMode::Subtract => "subtract",
            BlendMode::Divide => "divide",
            BlendMode::Hue => "hue",
            BlendMode::Saturation => "saturation",
            BlendMode::Color => "color",
            BlendMode::Luminosity => "luminize",
        }
    }

    /// The mode Krita's `compositeop` names, or `None` for one this app
    /// doesn't have. Krita's Addition is the same sum as its Linear Dodge.
    pub fn from_krita(id: &str) -> Option<BlendMode> {
        match id {
            "add" => Some(BlendMode::Add),
            _ => Self::ALL.into_iter().find(|m| m.krita_id() == id),
        }
    }

    /// The number the canvas shader knows the mode by: the file's.
    pub fn shader_index(self) -> u32 {
        self as u32
    }

    /// Whether builds from when there were only five modes know this one.
    /// They read a file using any other as damaged, so it is written as a
    /// version they refuse by name (see `io::project_file`).
    pub fn in_first_five(self) -> bool {
        self.shader_index() <= BlendMode::Overlay.shader_index()
    }

    /// `B(cb, cs)` for a separable mode: one channel of the layer, `cs`,
    /// mixed with the same channel under it, `cb`, both unmultiplied in
    /// 0..=1. A mode that needs the whole colour gives the layer's own
    /// channel back; [`mix_rgb`](Self::mix_rgb) handles every mode.
    pub fn mix(self, cb: f32, cs: f32) -> f32 {
        match self {
            BlendMode::Darken => cb.min(cs),
            BlendMode::Multiply => cb * cs,
            BlendMode::ColorBurn => burn(cb, cs),
            BlendMode::LinearBurn => (cb + cs - 1.0).max(0.0),
            BlendMode::Lighten => cb.max(cs),
            BlendMode::Screen => screen(cb, cs),
            BlendMode::ColorDodge => dodge(cb, cs),
            BlendMode::Add => (cb + cs).min(1.0),
            // Hard light with the layers swapped: the backdrop decides.
            BlendMode::Overlay => hard_light(cs, cb),
            BlendMode::SoftLight => {
                if cs <= 0.5 {
                    cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb)
                } else {
                    cb + (2.0 * cs - 1.0) * (cb.sqrt() - cb)
                }
            }
            BlendMode::HardLight => hard_light(cb, cs),
            BlendMode::VividLight => {
                if cs <= 0.5 {
                    burn(cb, 2.0 * cs)
                } else {
                    dodge(cb, 2.0 * cs - 1.0)
                }
            }
            BlendMode::LinearLight => (cb + 2.0 * cs - 1.0).clamp(0.0, 1.0),
            BlendMode::PinLight => cb.min(2.0 * cs).max(2.0 * cs - 1.0),
            BlendMode::HardMix => {
                if cb + cs > HARD_MIX_AT {
                    1.0
                } else {
                    0.0
                }
            }
            BlendMode::Difference => (cb - cs).abs(),
            BlendMode::Exclusion => cb + cs - 2.0 * cb * cs,
            BlendMode::Subtract => (cb - cs).max(0.0),
            BlendMode::Divide => {
                if cb <= 0.0 {
                    0.0
                } else if cb >= cs {
                    1.0
                } else {
                    cb / cs
                }
            }
            BlendMode::Normal
            | BlendMode::DarkerColor
            | BlendMode::LighterColor
            | BlendMode::Hue
            | BlendMode::Saturation
            | BlendMode::Color
            | BlendMode::Luminosity => cs,
        }
    }

    /// `B(cb, cs)` for any mode: the layer's colour `cs` mixed with the one
    /// under it, `cb`, both unmultiplied in 0..=1.
    pub fn mix_rgb(self, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3] {
        match self {
            BlendMode::DarkerColor => {
                if luma(cs) < luma(cb) {
                    cs
                } else {
                    cb
                }
            }
            BlendMode::LighterColor => {
                if luma(cs) > luma(cb) {
                    cs
                } else {
                    cb
                }
            }
            BlendMode::Hue => with_luma(with_spread(cs, spread(cb)), luma(cb)),
            BlendMode::Saturation => with_luma(with_spread(cb, spread(cs)), luma(cb)),
            BlendMode::Color => with_luma(cs, luma(cb)),
            BlendMode::Luminosity => with_luma(cb, luma(cs)),
            _ => [0, 1, 2].map(|c| self.mix(cb[c], cs[c])),
        }
    }
}

/// Hard Mix turns a channel on past a sum of 1. Half a level above it, so
/// two 8-bit colours that add up to exactly white land on the same side
/// however the sum rounds, here and on the GPU.
const HARD_MIX_AT: f32 = 1.0 + 0.5 / 255.0;

fn screen(cb: f32, cs: f32) -> f32 {
    cb + cs - cb * cs
}

fn hard_light(cb: f32, cs: f32) -> f32 {
    if cs <= 0.5 {
        2.0 * cb * cs
    } else {
        screen(cb, 2.0 * cs - 1.0)
    }
}

/// Color Burn: the backdrop's distance from white, divided by the layer.
fn burn(cb: f32, cs: f32) -> f32 {
    if cb >= 1.0 {
        1.0
    } else if 1.0 - cb >= cs {
        0.0
    } else {
        1.0 - (1.0 - cb) / cs
    }
}

/// Color Dodge: the backdrop divided by the layer's distance from white.
fn dodge(cb: f32, cs: f32) -> f32 {
    if cb <= 0.0 {
        0.0
    } else if cb >= 1.0 - cs {
        1.0
    } else {
        cb / (1.0 - cs)
    }
}

/// How bright a colour looks, 0..=1.
fn luma(c: [f32; 3]) -> f32 {
    0.299 * c[0] + 0.587 * c[1] + 0.114 * c[2]
}

/// How strong a colour is: its largest channel less its smallest.
fn spread(c: [f32; 3]) -> f32 {
    c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2])
}

/// `c` stretched or squeezed to a [`spread`] of `s`, its smallest channel at
/// nothing: its hue at that strength. A grey has no hue and goes to black.
fn with_spread(c: [f32; 3], s: f32) -> [f32; 3] {
    let lo = c[0].min(c[1]).min(c[2]);
    let was = spread(c);
    if was <= 0.0 {
        return [0.0; 3];
    }
    c.map(|v| (v - lo) * s / was)
}

/// `c` made as bright as `l` ([`luma`]) by moving every channel alike, then
/// pulled towards that grey as far as it takes to fit in 0..=1.
fn with_luma(c: [f32; 3], l: f32) -> [f32; 3] {
    let d = l - luma(c);
    let c = c.map(|v| v + d);
    let lo = c[0].min(c[1]).min(c[2]);
    let hi = c[0].max(c[1]).max(c[2]);
    let mut k = 1.0f32;
    if lo < 0.0 {
        k = k.min(l / (l - lo));
    }
    if hi > 1.0 {
        k = k.min((1.0 - l) / (hi - l));
    }
    c.map(|v| (l + (v - l) * k).clamp(0.0, 1.0))
}

/// Lay one pixel `s` over one pixel `d` in `mode`, with `s`'s coverage taken
/// as `sa` (its alpha times the layer's opacity, 0..=1). Both unmultiplied
/// RGBA8, as canvases hold them; `d` is written. Rounds as the plain "over"
/// in `io::composite` does.
pub fn blend_px(mode: BlendMode, d: &mut [u8], s: &[u8], sa: f32) {
    if sa <= 0.0 {
        return;
    }
    let da = d[3] as f32 / 255.0;
    let out_a = sa + da * (1.0 - sa);
    if out_a <= 0.0 {
        d[..4].copy_from_slice(&[0, 0, 0, 0]);
        return;
    }
    let cs = [0, 1, 2].map(|c| s[c] as f32 / 255.0);
    let cb = [0, 1, 2].map(|c| d[c] as f32 / 255.0);
    let mixed = mode.mix_rgb(cb, cs);
    for c in 0..3 {
        let co = (sa * (1.0 - da) * cs[c] + da * (1.0 - sa) * cb[c] + sa * da * mixed[c]) / out_a;
        d[c] = (co * 255.0).round().clamp(0.0, 255.0) as u8;
    }
    d[3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn over(mode: BlendMode, d: [u8; 4], s: [u8; 4], op: f32) -> [u8; 4] {
        let mut d = d;
        blend_px(mode, &mut d, &s, s[3] as f32 / 255.0 * op);
        d
    }

    #[test]
    fn the_file_s_numbers_never_move() {
        // The .anim stores these. Append new modes; never reorder.
        let order = [
            BlendMode::Normal,
            BlendMode::Multiply,
            BlendMode::Screen,
            BlendMode::Add,
            BlendMode::Overlay,
            BlendMode::Darken,
            BlendMode::ColorBurn,
            BlendMode::LinearBurn,
            BlendMode::DarkerColor,
            BlendMode::Lighten,
            BlendMode::ColorDodge,
            BlendMode::LighterColor,
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::VividLight,
            BlendMode::LinearLight,
            BlendMode::PinLight,
            BlendMode::HardMix,
            BlendMode::Difference,
            BlendMode::Exclusion,
            BlendMode::Subtract,
            BlendMode::Divide,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
        ];
        assert_eq!(BlendMode::ALL.len(), order.len(), "a new mode needs a line here");
        for (i, m) in order.into_iter().enumerate() {
            assert_eq!(postcard::to_stdvec(&m).unwrap(), [i as u8], "{m:?}");
            assert_eq!(m.shader_index(), i as u32, "{m:?}");
            assert_eq!(m.in_first_five(), i < 5, "{m:?}");
        }
    }

    #[test]
    fn the_menu_s_groups_hold_every_mode_once_in_order() {
        let listed: Vec<BlendMode> = BlendMode::GROUPS.iter().flat_map(|(_, ms)| ms.iter().copied()).collect();
        assert_eq!(listed, BlendMode::ALL);
        for (i, m) in listed.iter().enumerate() {
            assert!(!listed[..i].contains(m), "{m:?} twice");
            assert!(listed[..i].iter().all(|o| o.label() != m.label() && o.krita_id() != m.krita_id()), "{m:?}");
        }
    }

    #[test]
    fn each_mode_mixes_as_its_formula_says() {
        let grey = 0.25;
        assert_eq!(BlendMode::Normal.mix(grey, 0.8), 0.8);
        assert_eq!(BlendMode::Multiply.mix(1.0, 0.8), 0.8, "white vanishes under multiply");
        assert_eq!(BlendMode::Multiply.mix(0.5, 0.5), 0.25);
        assert_eq!(BlendMode::Screen.mix(0.0, 0.3), 0.3, "black vanishes under screen");
        assert_eq!(BlendMode::Screen.mix(0.5, 0.5), 0.75);
        assert_eq!(BlendMode::Add.mix(0.7, 0.6), 1.0, "add burns to white");
        assert_eq!(BlendMode::Add.mix(0.2, 0.3), 0.5);
        assert_eq!(BlendMode::Overlay.mix(0.25, 0.5), 0.25, "mid grey vanishes under overlay");
        assert_eq!(BlendMode::Overlay.mix(0.75, 0.5), 0.75);
        assert_eq!(BlendMode::Overlay.mix(0.25, 1.0), 0.5);
        assert!((BlendMode::Overlay.mix(0.75, 0.0) - 0.5).abs() < 1e-6);
    }

    /// `mix` at a few (backdrop, layer) pairs, to a millionth.
    fn mixes(mode: BlendMode, cases: &[(f32, f32, f32)]) {
        for &(cb, cs, want) in cases {
            let got = mode.mix(cb, cs);
            assert!((got - want).abs() < 1e-6, "{mode:?} of {cs} over {cb}: {got}, not {want}");
        }
    }

    #[test]
    fn the_darkening_and_lightening_modes_mix_as_their_formulas_say() {
        mixes(BlendMode::Darken, &[(0.25, 0.75, 0.25), (0.75, 0.25, 0.25)]);
        mixes(BlendMode::Lighten, &[(0.25, 0.75, 0.75), (0.75, 0.25, 0.75)]);
        // 1 - (1 - cb) / cs; white stays white and black burns all else out.
        mixes(BlendMode::ColorBurn, &[(0.75, 0.5, 0.5), (0.25, 0.5, 0.0), (1.0, 0.0, 1.0), (0.9, 0.0, 0.0)]);
        mixes(BlendMode::LinearBurn, &[(0.75, 0.5, 0.25), (0.25, 0.5, 0.0)]);
        // cb / (1 - cs); black stays black and white burns all else out.
        mixes(BlendMode::ColorDodge, &[(0.25, 0.5, 0.5), (0.75, 0.5, 1.0), (0.0, 1.0, 0.0), (0.1, 1.0, 1.0)]);
    }

    #[test]
    fn the_contrast_modes_mix_as_their_formulas_say() {
        mixes(BlendMode::HardLight, &[(0.5, 0.25, 0.25), (0.5, 0.75, 0.75)]);
        // 0.25 - 0.5 * 0.25 * 0.75, and 0.25 + 0.5 * (0.5 - 0.25).
        mixes(BlendMode::SoftLight, &[(0.25, 0.25, 0.15625), (0.25, 0.75, 0.375)]);
        mixes(BlendMode::VividLight, &[(0.75, 0.25, 0.5), (0.25, 0.75, 0.5), (1.0, 0.0, 1.0), (0.0, 1.0, 0.0)]);
        mixes(BlendMode::LinearLight, &[(0.5, 0.25, 0.0), (0.5, 0.625, 0.75), (0.9, 0.9, 1.0)]);
        mixes(BlendMode::PinLight, &[(0.75, 0.25, 0.5), (0.25, 0.25, 0.25), (0.25, 0.75, 0.5), (0.75, 0.75, 0.75)]);
        mixes(BlendMode::HardMix, &[(0.6, 0.5, 1.0), (0.4, 0.5, 0.0)]);
        // Two bytes that add up to 255 are off, every pair of them.
        for v in 0..=255u8 {
            let (cb, cs) = (v as f32 / 255.0, (255 - v) as f32 / 255.0);
            assert_eq!(BlendMode::HardMix.mix(cb, cs), 0.0, "{v}");
            if v > 0 {
                assert_eq!(BlendMode::HardMix.mix(cb, cs + 1.0 / 255.0), 1.0, "{v}");
            }
        }
        // Mid grey vanishes under all but Hard Mix.
        for m in [
            BlendMode::Overlay,
            BlendMode::SoftLight,
            BlendMode::HardLight,
            BlendMode::VividLight,
            BlendMode::LinearLight,
            BlendMode::PinLight,
        ] {
            mixes(m, &[(0.0, 0.5, 0.0), (0.3, 0.5, 0.3), (0.8, 0.5, 0.8), (1.0, 0.5, 1.0)]);
        }
    }

    #[test]
    fn the_difference_modes_mix_as_their_formulas_say() {
        mixes(BlendMode::Difference, &[(0.25, 0.75, 0.5), (0.75, 0.25, 0.5), (0.3, 0.0, 0.3), (0.3, 1.0, 0.7)]);
        mixes(BlendMode::Exclusion, &[(0.25, 0.5, 0.5), (0.3, 0.0, 0.3), (0.3, 1.0, 0.7)]);
        mixes(BlendMode::Subtract, &[(0.75, 0.25, 0.5), (0.25, 0.75, 0.0)]);
        mixes(BlendMode::Divide, &[(0.25, 0.5, 0.5), (0.5, 0.5, 1.0), (0.3, 0.0, 1.0), (0.0, 0.0, 0.0), (0.3, 1.0, 0.3)]);
    }

    #[test]
    fn the_whole_colour_modes_keep_what_they_say_they_keep() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-5;
        let colours: Vec<[f32; 3]> =
            (0..125).map(|i| [i % 5, i / 5 % 5, i / 25].map(|v| v as f32 / 4.0)).collect();
        for &cb in &colours {
            for &cs in &colours {
                for m in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity] {
                    let out = m.mix_rgb(cb, cs);
                    assert!(out.iter().all(|v| (0.0..=1.0).contains(v)), "{m:?} {cs:?} over {cb:?}: {out:?}");
                    // Brightness: the backdrop's, or under Luminosity the layer's.
                    let want = if m == BlendMode::Luminosity { luma(cs) } else { luma(cb) };
                    assert!(near(luma(out), want), "{m:?} {cs:?} over {cb:?}: {out:?}");
                }
                let dark = BlendMode::DarkerColor.mix_rgb(cb, cs);
                let light = BlendMode::LighterColor.mix_rgb(cb, cs);
                assert!((dark == cb || dark == cs) && near(luma(dark), luma(cb).min(luma(cs))));
                assert!((light == cb || light == cs) && near(luma(light), luma(cb).max(luma(cs))));
            }
        }
        // A colour over itself is itself, under every one of them.
        for &c in &colours {
            for m in [BlendMode::Hue, BlendMode::Saturation, BlendMode::Color, BlendMode::Luminosity] {
                let out = m.mix_rgb(c, c);
                assert!((0..3).all(|i| near(out[i], c[i])), "{m:?} of {c:?}: {out:?}");
            }
        }
        // Red as Color over a mid grey: red, as bright as the grey was.
        let out = BlendMode::Color.mix_rgb([0.4; 3], [1.0, 0.0, 0.0]);
        assert!(out[0] > 0.9 && near(out[1], out[2]) && out[1] < 0.2, "{out:?}");
        // A grey layer takes the colour out, under Saturation and Color.
        for m in [BlendMode::Saturation, BlendMode::Color] {
            let out = m.mix_rgb([0.9, 0.2, 0.1], [0.5; 3]);
            assert!(near(out[0], out[1]) && near(out[1], out[2]), "{m:?}: {out:?}");
        }
    }

    #[test]
    fn over_nothing_a_layer_shows_as_itself_and_transparent_leaves_the_backdrop() {
        for m in BlendMode::ALL {
            assert_eq!(over(m, [0, 0, 0, 0], [200, 40, 90, 255], 1.0), [200, 40, 90, 255], "{m:?} over bare");
            assert_eq!(over(m, [10, 20, 30, 255], [200, 40, 90, 0], 1.0), [10, 20, 30, 255], "{m:?} transparent");
        }
    }

    #[test]
    fn opaque_over_opaque_is_the_mix() {
        let d = [255, 128, 64, 255];
        let s = [128, 128, 128, 255];
        assert_eq!(over(BlendMode::Multiply, d, s, 1.0), [128, 64, 32, 255]);
        assert_eq!(over(BlendMode::Screen, d, s, 1.0), [255, 192, 160, 255]);
        assert_eq!(over(BlendMode::Add, d, s, 1.0), [255, 255, 192, 255]);
        // Normal through the formula is plain over.
        assert_eq!(over(BlendMode::Normal, d, s, 1.0), s);
    }

    #[test]
    fn opacity_fades_toward_the_backdrop() {
        let d = [200, 200, 200, 255];
        let s = [0, 0, 0, 255];
        // Half a black multiply over light grey: half way to black.
        assert_eq!(over(BlendMode::Multiply, d, s, 0.5), [100, 100, 100, 255]);
        assert_eq!(over(BlendMode::Multiply, d, s, 0.0), d);
    }

    #[test]
    fn krita_names_round_trip() {
        for m in BlendMode::ALL {
            assert_eq!(BlendMode::from_krita(m.krita_id()), Some(m));
        }
        assert_eq!(BlendMode::from_krita("add"), Some(BlendMode::Add), "the same sum");
        assert_eq!(BlendMode::from_krita("grain_merge"), None);
    }
}
