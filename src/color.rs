//! HSL, the colour language of the UI, and the harmony sets the Color panel
//! builds around a base colour.
//!
//! Only the UI speaks HSL. Pixels, the pinned palette, tints and prefs stay
//! 8-bit sRGB: the GPU, PNG, GIF, MP4 and Krita all want those bytes, so
//! storing HSL would only add a lossy hop. HSL here is the CSS kind — computed
//! straight on the gamma-encoded sRGB values.
//!
//! How a colour is *written* is the user's choice ([`ColorFormat`]), and the
//! grid of the Color mix panel is here too ([`ColorMix`]).

use std::cell::Cell;

use egui::Color32;
use serde::{Deserialize, Serialize};

/// A colour as hue (degrees, `0..360`), saturation and lightness (`0..=1`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hsl {
    pub h: f32,
    pub s: f32,
    pub l: f32,
}

impl Hsl {
    pub fn new(h: f32, s: f32, l: f32) -> Self {
        Self { h: wrap_hue(h), s: s.clamp(0.0, 1.0), l: l.clamp(0.0, 1.0) }
    }

    pub fn from_rgb(rgb: [u8; 3]) -> Self {
        let [r, g, b] = rgb.map(|c| c as f32 / 255.0);
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let d = max - min;
        if d == 0.0 {
            return Self { h: 0.0, s: 0.0, l };
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        Self { h: wrap_hue(h), s: s.clamp(0.0, 1.0), l }
    }

    /// `rgb` as HSL, keeping what 8-bit RGB cannot say from `prev`: the hue of
    /// a grey, and the hue and saturation of black and white. Without this a
    /// picker jumps to red the moment it reaches the centre or an end of the
    /// lightness bar. If `prev` already rounds to `rgb` it comes back
    /// untouched, so a value read back from the bytes every frame never drifts.
    pub fn from_rgb_keeping(rgb: [u8; 3], prev: Hsl) -> Self {
        if prev.to_rgb() == rgb {
            return prev;
        }
        let mut c = Self::from_rgb(rgb);
        let max = rgb.iter().copied().max().unwrap_or(0);
        let min = rgb.iter().copied().min().unwrap_or(0);
        if max == min {
            c.h = prev.h;
            if max == 0 || min == 255 {
                c.s = prev.s;
            }
        }
        c
    }

    pub fn to_rgb(self) -> [u8; 3] {
        let h = wrap_hue(self.h) / 60.0;
        let s = self.s.clamp(0.0, 1.0);
        let l = self.l.clamp(0.0, 1.0);
        let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
        let x = c * (1.0 - (h.rem_euclid(2.0) - 1.0).abs());
        let (r, g, b) = match h as u32 {
            0 => (c, x, 0.0),
            1 => (x, c, 0.0),
            2 => (0.0, c, x),
            3 => (0.0, x, c),
            4 => (x, 0.0, c),
            _ => (c, 0.0, x),
        };
        let m = l - c / 2.0;
        [r, g, b].map(|v| ((v + m) * 255.0).round().clamp(0.0, 255.0) as u8)
    }

    pub fn to_color32(self) -> Color32 {
        let [r, g, b] = self.to_rgb();
        Color32::from_rgb(r, g, b)
    }

    /// `hsl(210, 50%, 40%)`, the form [`parse_color`] reads back.
    pub fn fmt(self) -> String {
        let h = self.h.round() as u32 % 360;
        let s = (self.s * 100.0).round() as u32;
        let l = (self.l * 100.0).round() as u32;
        format!("hsl({h}, {s}%, {l}%)")
    }

    /// The colour written in the format picked in Settings.
    pub fn shown(self) -> String {
        let [r, g, b] = self.to_rgb();
        match color_format() {
            ColorFormat::Hsl => self.fmt(),
            ColorFormat::Rgb => format!("rgb({r}, {g}, {b})"),
            ColorFormat::Hex => format!("#{r:02X}{g:02X}{b:02X}"),
        }
    }
}

/// How the app writes colours, as text and in the fields under a wheel:
/// Settings > Appearance. [`parse_color`] reads all of them back.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorFormat {
    #[default]
    Hsl,
    Rgb,
    Hex,
}

impl ColorFormat {
    pub const ALL: [ColorFormat; 3] = [ColorFormat::Hsl, ColorFormat::Rgb, ColorFormat::Hex];

    pub fn label(self) -> &'static str {
        match self {
            ColorFormat::Hsl => "HSL",
            ColorFormat::Rgb => "RGB",
            ColorFormat::Hex => "Hex",
        }
    }

    /// The name it is kept under in the prefs. A plain string, so a format
    /// this build doesn't know reads as HSL instead of failing the prefs and
    /// resetting every other one.
    pub fn key(self) -> &'static str {
        match self {
            ColorFormat::Hsl => "hsl",
            ColorFormat::Rgb => "rgb",
            ColorFormat::Hex => "hex",
        }
    }

    pub fn from_key(key: &str) -> ColorFormat {
        Self::ALL.into_iter().find(|f| f.key() == key).unwrap_or_default()
    }
}

thread_local! {
    // Like the theme's palette: egui draws on one thread, and each test gets
    // its own.
    static FORMAT: Cell<ColorFormat> = const { Cell::new(ColorFormat::Hsl) };
}

/// The format colours are written in now.
pub fn color_format() -> ColorFormat {
    FORMAT.with(Cell::get)
}

/// Write colours in `f` from here on. Set each frame from
/// `AppState::color_format`, which is what Settings changes.
pub fn set_color_format(f: ColorFormat) {
    FORMAT.with(|c| c.set(f));
}

/// `rgb` written in the format picked in Settings.
pub fn fmt_rgb(rgb: [u8; 3]) -> String {
    Hsl::from_rgb(rgb).shown()
}

/// A hue folded into `0..360`.
pub fn wrap_hue(h: f32) -> f32 {
    let w = h.rem_euclid(360.0);
    // `rem_euclid` of a tiny negative rounds up to exactly 360.
    if w >= 360.0 {
        0.0
    } else {
        w
    }
}

/// `d` folded into `-180..=180`: the short way round from one hue to another.
fn signed_hue(d: f32) -> f32 {
    let w = wrap_hue(d);
    if w > 180.0 {
        w - 360.0
    } else {
        w
    }
}

/// A colour typed or pasted as text: `hsl(h, s%, l%)`, `rgb(r, g, b)` or
/// hex (`#RGB`, `#RRGGBB`, `#` optional). All three whatever format the app
/// shows, so a paste from any other app lands.
/// Commas and spaces both separate, as in CSS; an alpha part is ignored.
pub fn parse_color(text: &str) -> Option<[u8; 3]> {
    let t = text.trim().to_ascii_lowercase();
    if let Some(inner) = func_args(&t, &["hsla(", "hsl("]) {
        let mut it = inner.iter();
        let h = it.next()?.trim_end_matches("deg").parse::<f32>().ok()?;
        let s = percent(it.next()?)?;
        let l = percent(it.next()?)?;
        if !h.is_finite() {
            return None;
        }
        return Some(Hsl::new(h, s, l).to_rgb());
    }
    if let Some(inner) = func_args(&t, &["rgba(", "rgb("]) {
        let mut it = inner.iter();
        let mut ch = || it.next()?.parse::<u8>().ok();
        return Some([ch()?, ch()?, ch()?]);
    }
    let hex = t.strip_prefix('#').unwrap_or(&t);
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let nib = |i: usize| u8::from_str_radix(&hex[i..i + 1], 16).ok();
    match hex.len() {
        3 => Some([nib(0)? * 17, nib(1)? * 17, nib(2)? * 17]),
        6 => {
            let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
            Some([byte(0)?, byte(2)?, byte(4)?])
        }
        _ => None,
    }
}

/// The arguments of `name(…)`, split on commas, spaces and the alpha `/`.
fn func_args<'a>(t: &'a str, names: &[&str]) -> Option<Vec<&'a str>> {
    let inner = names
        .iter()
        .find_map(|n| t.strip_prefix(n))?
        .strip_suffix(')')?;
    Some(
        inner
            .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
            .filter(|p| !p.is_empty())
            .collect(),
    )
}

/// `40%` (or a bare `40`) as `0.4`; out of `0..=100` is no colour.
fn percent(p: &str) -> Option<f32> {
    let v = p.trim_end_matches('%').parse::<f32>().ok()?;
    (0.0..=100.0).contains(&v).then_some(v / 100.0)
}

/// Which layout the harmony set starts from. Every scheme lays five points
/// round the base, numbered 1, 2, base, 4, 5 in the panel; after that each
/// point moves on its own.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Harmony {
    /// Neighbours either side of the base.
    Analogous,
    /// Five lightnesses of the base, darkest first, an even step apart.
    Monochromatic,
    /// Three hues a third of the wheel apart.
    Triad,
    /// The base and the hue opposite it.
    #[default]
    Complementary,
    /// The base and the two hues either side of its opposite.
    SplitComplementary,
    /// Two hues either side of the base, and their opposites.
    DoubleSplit,
    /// Four hues a quarter of the wheel apart.
    Square,
    /// A neighbour of the base, and two hues either side of its opposite.
    Compound,
}

/// How many points a harmony set has, and which one is the base.
pub const POINTS: usize = 5;
pub const BASE: usize = 2;

impl Harmony {
    /// In the order the scheme picker lists them.
    pub const ALL: [Harmony; 8] = [
        Harmony::Analogous,
        Harmony::Monochromatic,
        Harmony::Triad,
        Harmony::Complementary,
        Harmony::SplitComplementary,
        Harmony::DoubleSplit,
        Harmony::Square,
        Harmony::Compound,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Harmony::Analogous => "Analogous",
            Harmony::Monochromatic => "Monochromatic",
            Harmony::Triad => "Triad",
            Harmony::Complementary => "Complementary",
            Harmony::SplitComplementary => "Split complementary",
            Harmony::DoubleSplit => "Double split",
            Harmony::Square => "Square",
            Harmony::Compound => "Compound",
        }
    }

    /// The name prefs keep it under.
    pub fn key(self) -> &'static str {
        match self {
            Harmony::Analogous => "analogous",
            Harmony::Monochromatic => "monochromatic",
            Harmony::Triad => "triad",
            Harmony::Complementary => "complementary",
            Harmony::SplitComplementary => "split_complementary",
            Harmony::DoubleSplit => "double_split",
            Harmony::Square => "square",
            Harmony::Compound => "compound",
        }
    }

    /// The scheme kept as `key`; `None` for one this build doesn't know.
    pub fn from_key(key: &str) -> Option<Harmony> {
        Harmony::ALL.into_iter().find(|h| h.key() == key)
    }

    /// Where the four points other than the base start, from the base: hue
    /// in degrees, then saturation and lightness added to the base's. In
    /// the panel's order, 1, 2, 4, 5.
    fn layout(self) -> [(f32, f32, f32); 4] {
        match self {
            Harmony::Analogous => [(-50.0, 0.0, 0.0), (-25.0, 0.0, 0.0), (25.0, 0.0, 0.0), (50.0, 0.0, 0.0)],
            // Laid out by its step instead: see `HarmonySet::member`.
            Harmony::Monochromatic => [(0.0, 0.0, 0.0); 4],
            Harmony::Triad => [(120.0, 0.0, 0.0), (120.0, -0.3, 0.12), (240.0, 0.0, 0.0), (240.0, -0.3, 0.12)],
            Harmony::Complementary => {
                [(180.0, 0.0, 0.0), (180.0, -0.35, 0.12), (180.0, -0.15, -0.12), (0.0, -0.4, 0.15)]
            }
            Harmony::SplitComplementary => {
                [(150.0, 0.0, 0.0), (150.0, -0.3, 0.1), (210.0, 0.0, 0.0), (210.0, -0.3, 0.1)]
            }
            Harmony::DoubleSplit => [(-30.0, 0.0, 0.0), (30.0, 0.0, 0.0), (150.0, 0.0, 0.0), (210.0, 0.0, 0.0)],
            Harmony::Square => [(90.0, 0.0, 0.0), (180.0, 0.0, 0.0), (270.0, 0.0, 0.0), (0.0, -0.4, 0.15)],
            Harmony::Compound => [(30.0, 0.0, 0.0), (165.0, 0.0, 0.0), (195.0, 0.0, 0.0), (30.0, -0.35, 0.12)],
        }
    }

    /// The nearest of the five schemes builds before free points had, for
    /// the prefs field they read.
    pub fn legacy(self) -> LegacyHarmony {
        match self {
            Harmony::Analogous => LegacyHarmony::Analogous,
            Harmony::Monochromatic => LegacyHarmony::Monochromatic,
            Harmony::Triad => LegacyHarmony::Triadic,
            Harmony::Square | Harmony::DoubleSplit => LegacyHarmony::Tetradic,
            Harmony::Complementary | Harmony::SplitComplementary | Harmony::Compound => {
                LegacyHarmony::Complementary
            }
        }
    }

    pub fn from_legacy(old: LegacyHarmony) -> Harmony {
        match old {
            LegacyHarmony::Complementary => Harmony::Complementary,
            LegacyHarmony::Monochromatic => Harmony::Monochromatic,
            LegacyHarmony::Analogous => Harmony::Analogous,
            LegacyHarmony::Triadic => Harmony::Triad,
            LegacyHarmony::Tetradic => Harmony::Square,
        }
    }
}

/// The schemes builds before free points offered, as their prefs name them.
/// Still written, so those builds keep reading the prefs: a name they don't
/// know would reset every other preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LegacyHarmony {
    #[default]
    Complementary,
    Monochromatic,
    Analogous,
    Triadic,
    Tetradic,
}

/// How far from black and white a point other than the base goes, so the
/// ends of a set stay colours rather than all turning into the same black.
const POINT_L: std::ops::RangeInclusive<f32> = 0.03..=0.97;

/// How far apart a monochrome set's lightnesses may be, and where they
/// start. The lower end keeps the steps from collapsing onto the base.
pub const MONO_STEP: std::ops::RangeInclusive<f32> = 0.02..=0.3;
const MONO_STEP_START: f32 = 0.15;

/// One of the four points beside the base: where it sits from the base, so
/// it moves with the base and keeps its place in the set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HarmonyPoint {
    /// Hue from the base's, in degrees.
    pub dh: f32,
    /// Saturation and lightness added to the base's.
    pub ds: f32,
    pub dl: f32,
    /// Held where it is: moving the base, or another scheme, leaves it.
    pub locked: bool,
    /// The colour it is held at while locked.
    pub abs_h: f32,
    pub abs_s: f32,
    pub abs_l: f32,
}

/// A harmony laid around a base colour, and which point the brush is on.
///
/// The set is its own thing, not a view of the brush: picking a point sets
/// the brush but leaves the set where it is, so you can hop between its
/// colours while painting. Moving the base takes every point that isn't
/// locked with it, keeping where each sits from the base in hue,
/// saturation and lightness; moving any other point moves only that one.
/// The base moves to the brush colour when that changes from somewhere
/// else ([`HarmonySet::rebase`]).
///
/// Monochromatic is the exception: an even ladder of lightnesses of the
/// base, so its points share the base's hue and saturation, and a point's
/// lightness sets the step between them all. It has no locks.
#[derive(Clone, Debug, PartialEq)]
pub struct HarmonySet {
    pub scheme: Harmony,
    pub base: Hsl,
    /// The points by number; the base's slot, [`BASE`], is unused.
    pub points: [HarmonyPoint; POINTS],
    /// The point the brush is painting with.
    pub active: usize,
    /// Lightness between a monochrome set's neighbours.
    pub mono_step: f32,
}

impl HarmonySet {
    pub fn new(scheme: Harmony, rgb: [u8; 3]) -> Self {
        let mut set = Self {
            scheme,
            base: Hsl::from_rgb(rgb),
            points: [HarmonyPoint::default(); POINTS],
            active: BASE,
            mono_step: MONO_STEP_START,
        };
        set.lay_out();
        set
    }

    /// Put every point that isn't locked where the scheme starts it.
    fn lay_out(&mut self) {
        let layout = self.scheme.layout();
        for (i, (dh, ds, dl)) in [0, 1, 3, 4].into_iter().zip(layout) {
            if !self.points[i].locked {
                self.points[i] = HarmonyPoint { dh, ds, dl, ..HarmonyPoint::default() };
            }
        }
    }

    /// Switch scheme around the same base. Locked points stay; the brush
    /// goes back to the base.
    pub fn set_scheme(&mut self, scheme: Harmony) {
        self.scheme = scheme;
        self.lay_out();
        self.active = BASE;
    }

    /// Every point that isn't locked back where the scheme starts it; a
    /// monochrome set back to its first step.
    pub fn reset(&mut self) {
        self.lay_out();
        if self.mono() {
            self.mono_step = MONO_STEP_START;
        }
    }

    /// Whether moving the points has left the scheme's layout: what Reset
    /// would change.
    pub fn moved(&self) -> bool {
        if self.mono() {
            return (self.mono_step - MONO_STEP_START).abs() > 1e-4;
        }
        let mut fresh = self.clone();
        fresh.lay_out();
        fresh.points != self.points
    }

    /// A monochrome set: a ladder of the base's lightnesses.
    pub fn mono(&self) -> bool {
        self.scheme == Harmony::Monochromatic
    }

    pub fn is_locked(&self, i: usize) -> bool {
        i != BASE && !self.mono() && self.points.get(i).is_some_and(|p| p.locked)
    }

    /// A monochrome point's steps from the base, darkest first.
    fn steps(i: usize) -> f32 {
        i as f32 - BASE as f32
    }

    pub fn member(&self, i: usize) -> Hsl {
        let i = i.min(POINTS - 1);
        let (b, p) = (self.base, &self.points[i]);
        if i == BASE {
            return b;
        }
        if self.mono() {
            let l = (b.l + Self::steps(i) * self.mono_step).clamp(*POINT_L.start(), *POINT_L.end());
            return Hsl { l, ..b };
        }
        if p.locked {
            return Hsl { h: p.abs_h, s: p.abs_s, l: p.abs_l };
        }
        Hsl {
            h: wrap_hue(b.h + p.dh),
            s: (b.s + p.ds).clamp(0.0, 1.0),
            l: (b.l + p.dl).clamp(*POINT_L.start(), *POINT_L.end()),
        }
    }

    pub fn members(&self) -> Vec<Hsl> {
        (0..POINTS).map(|i| self.member(i)).collect()
    }

    pub fn active_rgb(&self) -> [u8; 3] {
        self.member(self.active).to_rgb()
    }

    /// Paint with point `i`. The set stays put.
    pub fn pick(&mut self, i: usize) {
        self.active = i.min(POINTS - 1);
    }

    /// Point `i` dragged to hue `h`, saturation `s` on the wheel (or typed
    /// into the H/S fields). The base takes every point that isn't locked
    /// with it; any other point moves alone. A monochrome set's points share
    /// one hue and saturation, so any of them moves them all.
    pub fn move_member(&mut self, i: usize, h: f32, s: f32) {
        let i = i.min(POINTS - 1);
        let (h, s, b) = (wrap_hue(h), s.clamp(0.0, 1.0), self.base);
        let mono = self.mono();
        let p = &mut self.points[i];
        if i == BASE || mono {
            (self.base.h, self.base.s) = (h, s);
        } else if p.locked {
            (p.abs_h, p.abs_s) = (h, s);
        } else {
            (p.dh, p.ds) = (signed_hue(h - b.h), s - b.s);
        }
        self.active = i;
    }

    /// Point `i` set to lightness `l`. The base's takes the others with it,
    /// as moving it on the wheel does. In a monochrome set any other point
    /// sets the step, so the ones further out move further.
    pub fn set_member_lightness(&mut self, i: usize, l: f32) {
        let i = i.min(POINTS - 1);
        let l = l.clamp(0.0, 1.0);
        let mono = self.mono();
        let p = &mut self.points[i];
        if i == BASE {
            self.base.l = l;
        } else if mono {
            let step = (l - self.base.l) / Self::steps(i);
            self.mono_step = step.clamp(*MONO_STEP.start(), *MONO_STEP.end());
        } else if p.locked {
            p.abs_l = l;
        } else {
            p.dl = l - self.base.l;
        }
        self.active = i;
    }

    /// Lock point `i` where it is, or let it move with the base again from
    /// where it is. The base has no lock: it is what the others follow.
    pub fn toggle_lock(&mut self, i: usize) {
        if i == BASE || i >= POINTS || self.mono() {
            return;
        }
        let (m, b) = (self.member(i), self.base);
        let p = &mut self.points[i];
        if p.locked {
            (p.dh, p.ds, p.dl) = (signed_hue(m.h - b.h), m.s - b.s, m.l - b.l);
            p.locked = false;
        } else {
            (p.abs_h, p.abs_s, p.abs_l) = (m.h, m.s, m.l);
            p.locked = true;
        }
    }

    /// The brush colour changed from outside the panel (eyedropper, a
    /// pinned swatch, Paste, a tool switch): the base moves onto it, as if
    /// dragged there, and the brush is on the base.
    pub fn rebase(&mut self, rgb: [u8; 3]) {
        self.base = Hsl::from_rgb_keeping(rgb, self.base);
        self.active = BASE;
    }

    /// The set as prefs keep it.
    pub fn repr(&self) -> HarmonyRepr {
        HarmonyRepr {
            scheme: self.scheme.key().to_owned(),
            base: [self.base.h, self.base.s, self.base.l],
            points: self
                .points
                .iter()
                .map(|p| PointRepr {
                    dh: p.dh,
                    ds: p.ds,
                    dl: p.dl,
                    locked: p.locked,
                    abs: [p.abs_h, p.abs_s, p.abs_l],
                })
                .collect(),
            mono_step: self.mono_step,
        }
    }

    /// The set prefs kept, or `None` for prefs from before free points
    /// (no scheme in it) or a scheme this build doesn't know.
    pub fn from_repr(r: &HarmonyRepr) -> Option<Self> {
        let scheme = Harmony::from_key(&r.scheme)?;
        let unit = |v: f32| if v.is_finite() { v.clamp(0.0, 1.0) } else { 0.5 };
        let off = |v: f32| if v.is_finite() { v.clamp(-1.0, 1.0) } else { 0.0 };
        let hue = |v: f32| if v.is_finite() { wrap_hue(v) } else { 0.0 };
        let base = Hsl { h: hue(r.base[0]), s: unit(r.base[1]), l: unit(r.base[2]) };
        let mono_step = if r.mono_step.is_finite() && r.mono_step > 0.0 {
            r.mono_step.clamp(*MONO_STEP.start(), *MONO_STEP.end())
        } else {
            MONO_STEP_START
        };
        let mut set = Self { scheme, base, points: [HarmonyPoint::default(); POINTS], active: BASE, mono_step };
        if r.points.len() == POINTS {
            for (p, q) in set.points.iter_mut().zip(&r.points) {
                *p = HarmonyPoint {
                    dh: if q.dh.is_finite() { signed_hue(q.dh) } else { 0.0 },
                    ds: off(q.ds),
                    dl: off(q.dl),
                    locked: q.locked,
                    abs_h: hue(q.abs[0]),
                    abs_s: unit(q.abs[1]),
                    abs_l: unit(q.abs[2]),
                };
            }
        } else {
            set.lay_out();
        }
        Some(set)
    }
}

/// [`HarmonySet`] in prefs: plain fields, which builds from before free
/// points skip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HarmonyRepr {
    /// [`Harmony::key`]; empty in prefs written before free points.
    pub scheme: String,
    /// Hue, saturation and lightness.
    pub base: [f32; 3],
    /// All five, by number; the base's slot is unused.
    pub points: Vec<PointRepr>,
    /// `HarmonySet::mono_step`; 0 where it was never written.
    pub mono_step: f32,
}

/// [`HarmonyPoint`] in prefs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PointRepr {
    pub dh: f32,
    pub ds: f32,
    pub dl: f32,
    pub locked: bool,
    /// Hue, saturation and lightness while locked.
    pub abs: [f32; 3],
}

/// How many columns, and how many rows, a [`ColorMix`] can have.
pub const MIX_CELLS: std::ops::RangeInclusive<usize> = 2..=40;

/// Four corner colours and a grid of the colours between them: the Color mix
/// panel. The corners go top left, top right, bottom left, bottom right.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ColorMix {
    pub corners: [[u8; 3]; 4],
    pub cols: usize,
    pub rows: usize,
    /// What each corner held before it last changed, to put back.
    #[serde(skip)]
    before: [Option<[u8; 3]>; 4],
    /// The cell last painted with, `(column, row)`.
    #[serde(skip)]
    picked: Option<(usize, usize)>,
}

impl Default for ColorMix {
    fn default() -> Self {
        Self {
            corners: [[255, 255, 255], [240, 150, 70], [60, 100, 220], [0, 0, 0]],
            cols: 12,
            rows: 10,
            before: [None; 4],
            picked: None,
        }
    }
}

impl ColorMix {
    /// With the grid held to [`MIX_CELLS`], for one read from the prefs.
    pub fn clamped(mut self) -> Self {
        self.cols = self.cols.clamp(*MIX_CELLS.start(), *MIX_CELLS.end());
        self.rows = self.rows.clamp(*MIX_CELLS.start(), *MIX_CELLS.end());
        self
    }

    /// The colour of a cell. Mixed on the sRGB bytes, as the canvas blends
    /// paint: half way between two corners is what one at 50% opacity over
    /// the other comes out as. The corner cells are the corners exactly.
    pub fn at(&self, col: usize, row: usize) -> [u8; 3] {
        let (u1, v1) = (self.cols.max(2) - 1, self.rows.max(2) - 1);
        let (u, v) = (col.min(u1), row.min(v1));
        let weights = [(u1 - u) * (v1 - v), u * (v1 - v), (u1 - u) * v, u * v];
        let all = u1 * v1;
        std::array::from_fn(|ch| {
            let sum: usize = weights.iter().zip(&self.corners).map(|(w, c)| w * c[ch] as usize).sum();
            ((sum + all / 2) / all) as u8
        })
    }

    /// Paint with a cell: remembers it as the one picked, and returns its
    /// colour.
    pub fn pick(&mut self, col: usize, row: usize) -> [u8; 3] {
        self.picked = Some((col, row));
        self.at(col, row)
    }

    /// The cell last picked, while `brush` is still its colour.
    pub fn lit(&self, brush: [u8; 3]) -> Option<(usize, usize)> {
        self.picked.filter(|&(c, r)| c < self.cols && r < self.rows && self.at(c, r) == brush)
    }

    /// Give corner `i` a colour, keeping the one it had for
    /// [`ColorMix::restore_corner`]. Its own colour again changes nothing.
    pub fn set_corner(&mut self, i: usize, rgb: [u8; 3]) {
        if self.corners[i] != rgb {
            self.before[i] = Some(std::mem::replace(&mut self.corners[i], rgb));
        }
    }

    /// Whether corner `i` has an earlier colour to go back to.
    pub fn can_restore(&self, i: usize) -> bool {
        self.before[i].is_some()
    }

    /// Put back what corner `i` held before. Again, and it swaps back.
    pub fn restore_corner(&mut self, i: usize) {
        if let Some(rgb) = self.before[i] {
            self.set_corner(i, rgb);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn every_8_bit_colour_survives_the_round_trip() {
        let vals: Vec<u8> = (0..=255u8).step_by(5).chain([1, 127, 128, 254]).collect();
        for &r in &vals {
            for &g in &vals {
                for &b in &vals {
                    let rgb = [r, g, b];
                    assert_eq!(Hsl::from_rgb(rgb).to_rgb(), rgb, "{rgb:?}");
                }
            }
        }
    }

    #[test]
    fn primaries_land_where_css_puts_them() {
        let red = Hsl::from_rgb([255, 0, 0]);
        assert!(close(red.h, 0.0) && close(red.s, 1.0) && close(red.l, 0.5));
        assert!(close(Hsl::from_rgb([0, 255, 0]).h, 120.0));
        assert!(close(Hsl::from_rgb([0, 0, 255]).h, 240.0));
        assert_eq!(Hsl::new(210.0, 0.5, 0.4).to_rgb(), [51, 102, 153]);
        assert_eq!(Hsl::from_rgb([51, 102, 153]).fmt(), "hsl(210, 50%, 40%)");
    }

    #[test]
    fn greys_black_and_white_keep_the_previous_hue() {
        let prev = Hsl::new(200.0, 0.8, 0.5);
        let grey = Hsl::from_rgb_keeping([128, 128, 128], prev);
        assert!(close(grey.h, 200.0) && grey.s == 0.0);
        let black = Hsl::from_rgb_keeping([0, 0, 0], prev);
        assert!(close(black.h, 200.0) && close(black.s, 0.8) && black.l == 0.0);
        let white = Hsl::from_rgb_keeping([255, 255, 255], prev);
        assert!(close(white.h, 200.0) && close(white.s, 0.8) && white.l == 1.0);
        assert_eq!(black.to_rgb(), [0, 0, 0]);
    }

    #[test]
    fn a_value_that_already_rounds_to_the_bytes_does_not_drift() {
        let prev = Hsl::new(33.3, 0.414, 0.617);
        assert_eq!(Hsl::from_rgb_keeping(prev.to_rgb(), prev), prev);
    }

    /// Every format writes a colour its own way, and reads back as the
    /// colour it was.
    #[test]
    fn every_format_writes_what_paste_reads() {
        let rgb = [51, 102, 153];
        for (f, text) in [
            (ColorFormat::Hsl, "hsl(210, 50%, 40%)"),
            (ColorFormat::Rgb, "rgb(51, 102, 153)"),
            (ColorFormat::Hex, "#336699"),
        ] {
            set_color_format(f);
            assert_eq!(fmt_rgb(rgb), text);
            assert_eq!(parse_color(&fmt_rgb(rgb)), Some(rgb));
            assert_eq!(ColorFormat::from_key(f.key()), f);
        }
        assert_eq!(ColorFormat::from_key("lab"), ColorFormat::Hsl, "one a newer build added");
    }

    /// The corners come out exactly, the cells between them step evenly, and
    /// half way is the average of the bytes.
    #[test]
    fn a_mix_runs_evenly_between_its_corners() {
        let mix = ColorMix {
            corners: [[255, 255, 0], [0, 0, 255], [10, 20, 30], [200, 100, 0]],
            cols: 3,
            rows: 5,
            ..ColorMix::default()
        };
        assert_eq!([mix.at(0, 0), mix.at(2, 0), mix.at(0, 4), mix.at(2, 4)], mix.corners);
        assert_eq!(mix.at(1, 0), [128, 128, 128], "yellow to blue, in RGB");
        assert_eq!(mix.at(0, 2), [133, 138, 15]);
        assert_eq!(mix.at(99, 99), mix.corners[3], "past the grid is its edge");
    }

    #[test]
    fn a_corner_goes_back_to_what_it_held() {
        let mut mix = ColorMix::default();
        let was = mix.corners[1];
        mix.restore_corner(1);
        assert_eq!(mix.corners[1], was, "nothing to go back to");
        mix.set_corner(1, [1, 2, 3]);
        mix.set_corner(1, [1, 2, 3]);
        mix.restore_corner(1);
        assert_eq!(mix.corners[1], was, "the same colour twice doesn't lose it");
        mix.restore_corner(1);
        assert_eq!(mix.corners[1], [1, 2, 3], "and back again");
    }

    /// A cell stays lit only while the brush has its colour, so a changed
    /// corner, grid or brush puts it out.
    #[test]
    fn the_picked_cell_is_lit_while_the_brush_has_its_colour() {
        let mut mix = ColorMix::default();
        let rgb = mix.pick(5, 5);
        assert_eq!(mix.lit(rgb), Some((5, 5)));
        assert_eq!(mix.lit([1, 2, 3]), None);
        mix.cols = 3;
        assert_eq!(mix.lit(rgb), None, "a cell the grid no longer has");
    }

    #[test]
    fn pasted_colours_in_every_form() {
        assert_eq!(parse_color("hsl(210, 50%, 40%)"), Some([51, 102, 153]));
        assert_eq!(parse_color("  HSL(210deg 50% 40%) "), Some([51, 102, 153]));
        assert_eq!(parse_color("hsla(210, 50%, 40%, 0.5)"), Some([51, 102, 153]));
        assert_eq!(parse_color("hsl(-150, 50%, 40%)"), Some([51, 102, 153]));
        assert_eq!(parse_color("rgb(157, 89, 76)"), Some([157, 89, 76]));
        assert_eq!(parse_color("RGB(157 89 76)"), Some([157, 89, 76]));
        assert_eq!(parse_color("#9D594C"), Some([157, 89, 76]));
        assert_eq!(parse_color("9d594c"), Some([157, 89, 76]));
        assert_eq!(parse_color("#fff"), Some([255, 255, 255]));
        for bad in ["", "hsl(210, 120%, 40%)", "hsl(210, 50%)", "rgb(300, 0, 0)", "#12345", "red", "#ggg"] {
            assert_eq!(parse_color(bad), None, "{bad}");
        }
    }

    fn hues(set: &HarmonySet) -> Vec<f32> {
        set.members().iter().map(|m| m.h.round()).collect()
    }

    #[test]
    fn each_scheme_lays_five_points_round_the_base() {
        let base = Hsl::new(30.0, 0.6, 0.5).to_rgb();
        let h = Hsl::from_rgb(base).h.round();
        let mut set = HarmonySet::new(Harmony::Complementary, base);
        for scheme in Harmony::ALL {
            set.pick(4);
            set.set_scheme(scheme);
            assert_eq!(set.members().len(), POINTS, "{scheme:?}");
            assert_eq!(set.active_rgb(), base, "{scheme:?}: switching puts the brush on the base");
            assert_eq!(Harmony::from_key(scheme.key()), Some(scheme));
        }
        set.set_scheme(Harmony::Analogous);
        assert_eq!(hues(&set), [wrap_hue(h - 50.0), wrap_hue(h - 25.0), h, h + 25.0, h + 50.0]);
        set.set_scheme(Harmony::Triad);
        assert_eq!(hues(&set), [h + 120.0, h + 120.0, h, h + 240.0, h + 240.0]);
        set.set_scheme(Harmony::DoubleSplit);
        assert_eq!(hues(&set), [wrap_hue(h - 30.0), h + 30.0, h, h + 150.0, h + 210.0]);
        set.set_scheme(Harmony::Monochromatic);
        let ls: Vec<f32> = set.members().iter().map(|m| (m.l * 100.0).round()).collect();
        assert_eq!(ls, [20.0, 35.0, 50.0, 65.0, 80.0], "darkest first, an even step apart");
        assert!(set.members().iter().all(|m| m.h == set.base.h && m.s == set.base.s));
    }

    #[test]
    fn picking_a_member_leaves_the_set_in_place() {
        let mut set = HarmonySet::new(Harmony::Analogous, [200, 80, 40]);
        let before = set.members();
        set.pick(4);
        assert_eq!(set.members(), before);
        assert_eq!(set.active_rgb(), before[4].to_rgb());
    }

    /// The base takes every point with it, each keeping where it sits from
    /// the base.
    #[test]
    fn dragging_the_base_takes_the_set_with_it() {
        let mut set = HarmonySet::new(Harmony::Triad, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        let before = set.members();
        let ds = 0.6 - set.base.s;
        set.move_member(BASE, 30.0, 0.6);
        assert_eq!(set.active, BASE);
        assert!(close(set.base.h, 30.0) && close(set.base.s, 0.6));
        for i in [0, 1, 3, 4] {
            let (was, now) = (before[i], set.member(i));
            assert!(close(now.h, wrap_hue(was.h + 30.0)), "{i}: turned with the base");
            assert!(close(now.s, (was.s + ds).max(0.0)) && close(now.l, was.l), "{i}: as far from the base as it was");
        }
        let dl = 0.3 - set.base.l;
        set.set_member_lightness(BASE, 0.3);
        assert!(close(set.member(1).l, before[1].l + dl), "and lightness too");
    }

    /// A set laid out round a grey brush takes colour when its base does,
    /// rather than staying grey.
    #[test]
    fn a_set_laid_out_round_grey_takes_colour_with_its_base() {
        let mut set = HarmonySet::new(Harmony::Complementary, [20, 20, 20]);
        set.move_member(BASE, 0.0, 0.9);
        set.set_member_lightness(BASE, 0.5);
        let m = set.member(0);
        assert!(close(m.h, 180.0) && close(m.s, 0.9) && close(m.l, 0.5), "{m:?}");
    }

    #[test]
    fn dragging_a_point_moves_only_it() {
        let mut set = HarmonySet::new(Harmony::Triad, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        let before = set.members();
        set.move_member(1, 200.0, 0.3);
        assert_eq!(set.active, 1);
        assert!(close(set.member(1).h, 200.0) && close(set.member(1).s, 0.3));
        for i in [0, 2, 3, 4] {
            assert_eq!(set.member(i), before[i], "{i} stays");
        }
        // It keeps where it sits from the base from then on.
        set.move_member(BASE, 10.0, 0.8);
        assert!(close(set.member(1).h, 210.0));
        set.set_member_lightness(4, 0.9);
        assert!(close(set.member(4).l, 0.9) && close(set.base.l, 0.5), "lightness is the point's own");
    }

    #[test]
    fn a_locked_point_stays_put() {
        let mut set = HarmonySet::new(Harmony::Complementary, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        set.toggle_lock(0);
        let held = set.member(0);
        set.move_member(BASE, 90.0, 0.8);
        assert_eq!(set.member(0), held, "the base turning leaves it");
        assert!(close(set.member(1).h, 270.0), "the unlocked one turned");
        set.set_scheme(Harmony::Square);
        assert_eq!(set.member(0), held, "another scheme leaves it");
        set.move_member(0, 100.0, 0.5);
        assert!(close(set.member(0).h, 100.0), "it can still be dragged");
        set.toggle_lock(0);
        set.move_member(BASE, 100.0, 0.8);
        assert!(close(set.member(0).h, 110.0), "unlocked, it follows from where it was");
        set.toggle_lock(BASE);
        assert!(!set.is_locked(BASE), "the base has no lock");
    }

    /// A monochrome point other than the base sets the step, so dragging the
    /// last one spreads the whole ladder; the base moves it all; any point
    /// takes the whole set round the wheel. No locks, and Reset brings the
    /// first step back.
    #[test]
    fn a_monochrome_tick_sets_the_step() {
        let mut set = HarmonySet::new(Harmony::Monochromatic, Hsl::new(0.0, 1.0, 0.5).to_rgb());
        assert!(!set.moved());
        set.set_member_lightness(4, 0.9);
        assert!(close(set.mono_step, 0.2), "two steps up to 90% from 50%");
        assert!(close(set.member(3).l, 0.7) && close(set.member(0).l, 0.1), "the rest spread with it");
        assert!(close(set.base.l, 0.5));
        set.set_member_lightness(1, 0.45);
        assert!(close(set.mono_step, 0.05), "one step down");
        set.set_member_lightness(0, 0.9);
        assert!(close(set.mono_step, *MONO_STEP.start()), "above the base, the narrowest");
        set.set_member_lightness(BASE, 0.4);
        assert!(close(set.base.l, 0.4) && close(set.member(4).l, 0.44), "the base tick moves the ladder");
        set.move_member(0, 90.0, 0.3);
        assert!(set.members().iter().all(|m| close(m.h, 90.0) && close(m.s, 0.3)));
        set.toggle_lock(1);
        assert!(!set.is_locked(1), "no locks on a ladder");
        assert!(set.moved());
        set.reset();
        assert!(close(set.mono_step, 0.15) && !set.moved());
        let back = HarmonySet::from_repr(&set.repr()).expect("a set");
        assert_eq!(back.members(), set.members());
    }

    #[test]
    fn reset_puts_back_every_point_but_the_locked() {
        let mut set = HarmonySet::new(Harmony::Analogous, Hsl::new(100.0, 0.8, 0.5).to_rgb());
        let fresh = set.clone();
        assert!(!set.moved());
        set.move_member(0, 300.0, 0.2);
        set.move_member(4, 10.0, 0.9);
        set.toggle_lock(4);
        assert!(set.moved());
        let held = set.member(4);
        set.reset();
        assert_eq!(set.member(0), fresh.member(0));
        assert_eq!(set.member(4), held);
    }

    #[test]
    fn a_black_base_still_matches_the_brush() {
        let mut set = HarmonySet::new(Harmony::Monochromatic, [0, 0, 0]);
        set.rebase([0, 0, 0]);
        assert_eq!(set.active_rgb(), [0, 0, 0]);
    }

    #[test]
    fn rebase_moves_the_base_onto_the_new_colour() {
        let mut set = HarmonySet::new(Harmony::Analogous, [255, 0, 0]);
        set.pick(0);
        let side = set.member(4);
        set.rebase([0, 0, 255]);
        assert_eq!(set.active, BASE);
        assert_eq!(set.active_rgb(), [0, 0, 255]);
        assert!(close(set.member(4).h, 290.0), "turned with the base");
        assert!(close(set.member(4).s, side.s) && close(set.member(4).l, side.l));
    }

    /// Prefs keep the set as it was left; prefs from before free points
    /// have no set, and their scheme maps over.
    #[test]
    fn the_set_comes_back_from_prefs() {
        let mut set = HarmonySet::new(Harmony::Compound, [200, 60, 30]);
        set.move_member(3, 77.0, 0.25);
        set.toggle_lock(1);
        set.set_member_lightness(0, 0.8);
        let back = HarmonySet::from_repr(&set.repr()).expect("a set");
        assert_eq!(back.members(), set.members());
        assert!(back.is_locked(1));
        assert_eq!(HarmonySet::from_repr(&HarmonyRepr::default()), None, "old prefs: none");
        let unknown = HarmonyRepr { scheme: "lab_wheel".into(), ..set.repr() };
        assert_eq!(HarmonySet::from_repr(&unknown), None, "a newer build's scheme");
        assert_eq!(Harmony::from_legacy(LegacyHarmony::Tetradic), Harmony::Square);
        assert_eq!(Harmony::from_legacy(LegacyHarmony::Triadic), Harmony::Triad);
        for h in [Harmony::Analogous, Harmony::Monochromatic, Harmony::Triad, Harmony::Complementary, Harmony::Square] {
            assert_eq!(Harmony::from_legacy(h.legacy()), h, "the five old ones go back and forth");
        }
    }
}
