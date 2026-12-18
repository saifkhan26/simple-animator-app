//! Drawing tools — pencil, ink, eraser, fill.

pub mod axis_lock;
pub mod dab;
pub mod fill;
#[cfg(test)]
mod golden_tests;
pub mod guides;
pub mod krita;
pub mod lasso;
pub mod liquify;
pub mod noise;
pub mod perspective;
pub mod paper;
pub mod recolor;
pub mod ribbon;
pub mod scan;
pub mod select_mask;
pub mod selection;
pub mod shape;
pub mod stabilizer;
pub mod stroke;
pub mod symmetry;
pub mod tap_lasso;
pub mod wand;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActiveTool {
    /// A pen slot, by its place in the row: each holds any brush, with its
    /// own size, smoothing, colour, name and icon (`AppState::pens`). The
    /// first two start as the pencil and the ink.
    Pen(u8),
    Eraser,
    Fill,
    Shape,
    /// Stabilization tracker — places per-frame tracking points, draws nothing.
    Tracker,
    /// Selection — freehand, rectangle, ellipse or polygon. Draws nothing
    /// itself; while a selection exists, every paint edit stays inside it.
    Lasso,
    /// Perspective grids — edits the viewport guides, draws nothing.
    Perspective,
    /// Push the current drawing's pixels around inside the selection.
    Liquify,
}

impl ActiveTool {
    /// The first pen slot, which starts as the pencil.
    pub const PENCIL: ActiveTool = ActiveTool::Pen(0);
    /// The second pen slot, which starts as the ink.
    #[cfg(test)]
    pub const INK: ActiveTool = ActiveTool::Pen(1);

    /// The tools that are not pen slots, in [`Self::idx`] order.
    pub const OTHERS: [ActiveTool; 7] = [
        ActiveTool::Eraser,
        ActiveTool::Fill,
        ActiveTool::Shape,
        ActiveTool::Tracker,
        ActiveTool::Lasso,
        ActiveTool::Perspective,
        ActiveTool::Liquify,
    ];

    /// Where a tool that is not a pen keeps its brush and sizes in the
    /// per-tool arrays. `None` for a pen: each pen slot keeps its own.
    pub fn idx(self) -> Option<usize> {
        Some(match self {
            ActiveTool::Pen(_) => return None,
            ActiveTool::Eraser => 0,
            ActiveTool::Fill => 1,
            ActiveTool::Shape => 2,
            ActiveTool::Tracker => 3,
            ActiveTool::Lasso => 4,
            ActiveTool::Perspective => 5,
            ActiveTool::Liquify => 6,
        })
    }

    /// The pen slot this is, if it is one.
    pub fn pen(self) -> Option<usize> {
        match self {
            ActiveTool::Pen(i) => Some(i as usize),
            _ => None,
        }
    }

    pub fn is_pen(self) -> bool {
        self.pen().is_some()
    }
}

/// Outline shape drawn by the Shape tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum ShapeKind {
    Line,
    Rect,
    Ellipse,
}

/// Line smoothing, following Krita's `KisSmoothingOptions`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Smoothing {
    /// Straight lines between raw samples.
    None,
    /// Krita's "Basic": no positional filtering at all, but consecutive
    /// samples are joined by a cubic Bezier fitted to the local tangents.
    /// This is Krita's own default, and most of what makes its lines clean —
    /// its straight lines come from input fidelity and curve fitting rather
    /// than from averaging the hand's tremor away.
    Basic,
    /// Krita's "Weighted": a gaussian average over the recent samples, keyed
    /// to distance travelled rather than to time (timings are too unstable to
    /// key a filter on), then the same Bezier fit.
    Weighted,
    /// Krita's "Stabilizer": the line follows the pen on a timer, averaging
    /// the last `distance_max` milliseconds of movement, and with the delay
    /// on it trails the pen on a string `delay_distance` long.
    Stabilizer,
}

/// Smoothing parameters. Defaults are Krita's own, read from
/// `kis_config.cc`: Basic smoothing, a 50-pixel filter width, 0.15 tail
/// aggressiveness, pressure unsmoothed, distances scaled by zoom.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct SmoothingOptions {
    pub kind: Smoothing,
    /// Filter width at low speed, in screen pixels. Krita's
    /// `LineSmoothingDistanceMax`.
    pub distance_max: f32,
    /// Filter width at high speed. Krita's `LineSmoothingDistanceMin`.
    /// Equal to `distance_max` by default, which makes speed irrelevant.
    pub distance_min: f32,
    /// How hard the filter resists the position drift caused by pressure
    /// rising at the start of a stroke. Krita's `LineSmoothingTailAggressiveness`.
    pub tail_aggressiveness: f32,
    /// Run pressure through the same filter as position.
    pub smooth_pressure: bool,
    /// Interpret the distances above in *screen* pixels rather than canvas
    /// pixels, so the filter feels identical at every zoom. This is what
    /// keeps a zoomed-out line as clean as a zoomed-in one.
    pub scalable_distance: bool,
    /// Stabilizer: the string's length, screen pixels. Krita's
    /// `LineSmoothingDelayDistance`.
    pub delay_distance: f32,
    /// Stabilizer: hold the line back on the string at all.
    pub use_delay: bool,
    /// Stabilizer: at pen-up, draw the line on to where the pen lifted.
    pub finish_stabilized: bool,
    /// Stabilizer: average pressure and tilt with position.
    pub stabilize_sensors: bool,
    /// Stabilizer: how often the line catches up, milliseconds. Krita's
    /// `stabilizerSampleSize`.
    pub stabilizer_poll_ms: u32,
}

impl Default for SmoothingOptions {
    fn default() -> Self {
        Self {
            kind: Smoothing::Basic,
            distance_max: 50.0,
            distance_min: 50.0,
            tail_aggressiveness: 0.15,
            smooth_pressure: false,
            scalable_distance: true,
            delay_distance: 50.0,
            use_delay: true,
            finish_stabilized: true,
            stabilize_sensors: true,
            // KisConfig::stabilizerSampleSize: longer on Windows, whose
            // timers are coarse.
            stabilizer_poll_ms: if cfg!(windows) { 50 } else { 15 },
        }
    }
}

/// How a stroke is turned into pixels.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum BrushMode {
    /// One variable-radius capsule per spine segment, coverage combined with
    /// `max()`. Uniform density however slowly the stroke is drawn, and no
    /// darkening where it crosses itself — what an ink line wants.
    Ribbon,
    /// Krita's pixel brush: a dab stamped every `spacing` of a diameter, each
    /// one accumulating into the coverage already there. Overlapping dabs
    /// darken, which is what makes graphite read as graphite rather than as
    /// flat fill.
    Dab,
    /// A real Krita preset on Krita's own pixel-brush engine
    /// ([`krita`]): its tip, sensors, texture and 8-bit build-up, painted
    /// dab by dab straight onto the layer. Which preset is `krita`.
    Krita,
}

/// How a ribbon stroke ends, at pen-down and at pen-up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum StrokeCap {
    /// A half-disc, the natural end of a capsule.
    #[default]
    Round,
    /// Cut straight across, square to the stroke, flush with where the pen
    /// touched down and lifted.
    Flat,
}

/// Response of a brush property to pressure or tilt.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Dyn {
    /// How much of the property the input controls. 0 leaves it constant; 1
    /// lets the input take it all the way down to nothing.
    pub amount: f32,
    /// Curve shape. Below 1 the property rises early, like a blunt nib that
    /// reaches full width the moment it touches the paper. Above 1 it holds
    /// back until you lean on it, which is what gives a pencil its long
    /// taper.
    pub gamma: f32,
}

impl Dyn {
    pub const fn new(amount: f32, gamma: f32) -> Self {
        Self { amount, gamma }
    }

    /// Multiplier in `1 - amount ..= 1` for an input in 0..=1.
    #[inline]
    pub fn apply(&self, p: f32) -> f32 {
        let lo = (1.0 - self.amount).clamp(0.0, 1.0);
        lo + (1.0 - lo) * p.clamp(0.0, 1.0).powf(self.gamma.max(0.01))
    }
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct BrushSettings {
    /// Brush radius in pixels at pressure = 1.0.
    pub radius: f32,
    /// Whole-stroke opacity, 0..=1, applied once at composite time.
    pub opacity: f32,
    /// Alpha of a single dab at full pressure. Below 1 the stroke builds its
    /// density out of overlapping dabs instead of laying it down in one pass,
    /// which is where a pencil's mottled darkness comes from. Ignored in
    /// `Ribbon` mode, where coverage cannot accumulate.
    pub flow: f32,
    /// Edge hardness, 0..=1: fraction of the radius that is fully solid.
    /// 1.0 = crisp edge (~1px AA rim only), 0.0 = airbrush falloff.
    pub hardness: f32,
    /// Exponent on the edge falloff. 1.0 is a plain smoothstep; higher values
    /// pull the taper inwards so the dab fades from well inside its rim —
    /// the difference between a hard pencil and a soft one.
    pub softness: f32,
    /// Distance between dabs as a fraction of the dab's *diameter*, which is
    /// Krita's convention. `Dab` mode only.
    pub spacing: f32,
    /// Paper-grain strength, 0..=1. Canvas-position noise eats into the
    /// coverage — pencil tooth. 0 = smooth ink.
    pub grain: f32,
    /// Canvas pixels per grain texel. Larger values magnify the tooth.
    pub grain_scale: f32,
    /// Midtone noise, 0..=1: the stroke's soft falloff broken into specks
    /// while its solid core and the bare paper stay clean — see [`noise`].
    /// 0 = smooth. Not for `Krita` brushes, which paint past where it
    /// applies.
    pub noise: f32,
    /// How big the noise's specks are: canvas pixels per fine speck, or the
    /// paper at that many times Pencil-5's scale.
    pub noise_size: f32,
    /// Where the noise comes from.
    pub noise_source: noise::NoiseSource,
    /// Each pixel fully inked or bare by the noise: pure dots.
    pub noise_stipple: bool,
    /// Ink color (unmultiplied RGBA).
    pub color: [u8; 4],
    /// Pressure → radius.
    pub size: Dyn,
    /// Pressure → per-dab alpha.
    pub flow_dyn: Dyn,
    /// How far tilting the pen flattens the dab into an ellipse, 0..=1. This
    /// is what turns a pencil onto its side for shading.
    pub tilt_elongation: f32,
    /// How much tilting the pen widens the dab, 0..=1. The side of a lead
    /// covers more paper than its point does.
    pub tilt_size: f32,
    /// Rasterization model. See [`BrushMode`].
    pub mode: BrushMode,
    /// The Krita preset `Krita` mode paints with. Its own curves, tip and
    /// texture replace everything above except radius (Krita's size),
    /// opacity (its opacity slider) and colour.
    pub krita: krita::KritaPreset,
    /// A Krita preset from the brush library (`krita/…` shipped,
    /// `user/…` imported), which takes the place of `krita` when set. Kept
    /// as an id so a preferences file names the brush, not its contents; an
    /// id the library no longer has falls back to `krita`.
    pub krita_id: Option<String>,
    /// The brush editor's changes to that preset: `(param, value)` pairs
    /// set over its own. Empty for the preset as it comes.
    pub krita_overrides: Vec<(String, String)>,
    /// The library brush this was picked as, whatever was changed since:
    /// the one to mark in the picker, to go back to with Reset, and to keep
    /// the changes under (see `brush_picker`). `None` on a brush from before
    /// it was noted.
    pub preset: Option<String>,
    /// Shape of the stroke's two ends. `Ribbon` mode only: a dab brush's
    /// coverage builds up, so its ends cannot be re-cut after the fact.
    pub cap: StrokeCap,
    /// Every pixel the tool reaches is either fully covered or left alone:
    /// no anti-aliased rim, so a fill meets the line exactly. Opacity still
    /// applies over that. Used by `Ribbon` and `Dab` brushes (pens, Eraser,
    /// Shape) and the Fill tool's lasso; a `Krita` preset keeps its own edge.
    pub aliased: bool,
    /// Flood-fill tolerance per channel (0..=255). Only used by Fill tool.
    pub fill_tolerance: u8,
    /// Grow the filled region by this many pixels after the flood, so colour
    /// tucks under the anti-aliased edge of lines living on another layer.
    /// Only used by the Fill tool.
    pub fill_expand: u8,
    /// Treat breaks in the lines up to this many pixels wide as shut. Only
    /// used by the Fill tool.
    pub fill_gap: u8,
    /// Read the lines from every visible layer at once, instead of the active
    /// layer's own pixels or its `lines_from` link. Only used by the Fill tool.
    pub fill_all_visible: bool,
    /// Paper-grain strength on fills, 0..=1 — see [`fill::Grain`]. Apart
    /// from `grain`, the pens' own tooth, which is a different paper on a
    /// different scale. Only used by the Fill tool.
    pub fill_grain: f32,
    /// Size of the fills' paper, 1 = Pencil-5 Tilted's. Only used by the
    /// Fill tool.
    pub fill_grain_size: f32,
    /// Contrast of the fills' paper, 1 = as scanned. Only used by the Fill
    /// tool.
    pub fill_grain_contrast: f32,
    /// Each drawing fills on its own patch of paper. Only used by the Fill
    /// tool.
    pub fill_grain_boil: bool,
    /// Outline shape to draw. Only used by the Shape tool.
    pub shape_kind: ShapeKind,
    /// How far the pixels follow the pen, 0..=1, at full pressure. Only used
    /// by Liquify.
    pub liquify_strength: f32,
    /// Push or smooth. Only used by Liquify.
    pub liquify_mode: liquify::LiquifyMode,
    /// How many pixels in from a selection's edge the warp eases out over.
    /// Only used by Liquify.
    pub liquify_edge: f32,
    /// Draw the warp as a deformed grid. Only used by Liquify.
    pub liquify_mesh: bool,
}

impl Default for BrushSettings {
    /// A plain ribbon brush. Every preset below is a delta on this, and
    /// `#[serde(default)]` fills in from it when a preference blob written by
    /// an older build is missing a field.
    fn default() -> Self {
        Self {
            radius: 4.0,
            opacity: 1.0,
            flow: 1.0,
            hardness: 0.9,
            softness: 1.0,
            spacing: 0.1,
            grain: 0.0,
            grain_scale: 1.5,
            noise: 0.0,
            noise_size: 1.0,
            noise_source: noise::NoiseSource::Fine,
            noise_stipple: false,
            color: [20, 20, 20, 255],
            size: Dyn::new(0.7, 1.0),
            flow_dyn: Dyn::new(0.5, 1.0),
            tilt_elongation: 0.0,
            tilt_size: 0.0,
            mode: BrushMode::Ribbon,
            krita: krita::KritaPreset::default(),
            krita_id: None,
            krita_overrides: Vec::new(),
            preset: None,
            cap: StrokeCap::Round,
            aliased: false,
            fill_tolerance: 16,
            fill_expand: 0,
            fill_gap: 0,
            fill_all_visible: false,
            fill_grain: 0.0,
            fill_grain_size: 1.0,
            fill_grain_contrast: 1.0,
            fill_grain_boil: false,
            shape_kind: ShapeKind::Line,
            liquify_strength: 0.6,
            liquify_mode: liquify::LiquifyMode::Push,
            liquify_edge: 16.0,
            liquify_mesh: false,
        }
    }
}

impl BrushSettings {
    /// This brush with what isn't the brush's own taken from `o`: the
    /// colour, and the settings the Fill, Shape and Liquify tools keep here.
    pub fn with_tool_settings_of(self, o: &Self) -> Self {
        Self {
            color: o.color,
            fill_tolerance: o.fill_tolerance,
            fill_expand: o.fill_expand,
            fill_gap: o.fill_gap,
            fill_all_visible: o.fill_all_visible,
            fill_grain: o.fill_grain,
            fill_grain_size: o.fill_grain_size,
            fill_grain_contrast: o.fill_grain_contrast,
            fill_grain_boil: o.fill_grain_boil,
            shape_kind: o.shape_kind,
            liquify_strength: o.liquify_strength,
            liquify_mode: o.liquify_mode,
            liquify_edge: o.liquify_edge,
            liquify_mesh: o.liquify_mesh,
            ..self
        }
    }

    /// Whether this is the brush `o` is, size and opacity included.
    pub fn same_brush(&self, o: &Self) -> bool {
        let a = self.clone().with_tool_settings_of(o);
        // Which Krita preset a brush names only counts while it paints it.
        let krita_id = if a.mode == BrushMode::Krita { a.krita_id.clone() } else { o.krita_id.clone() };
        Self { preset: o.preset.clone(), krita_id, ..a } == *o
    }

    /// [`BrushSettings::same_brush`], at whatever size and opacity: those
    /// are turned all day, and don't make it an edited brush.
    pub fn same_but_size(&self, o: &Self) -> bool {
        Self { radius: o.radius, opacity: o.opacity, ..self.clone() }.same_brush(o)
    }

    /// Everyday pencil, after Krita's `Pencil-4_Soft`: a soft round tip with
    /// visible tooth, tapering at both ends because size and flow both follow
    /// pressure on a curve that holds back until pressed.
    pub fn default_pencil() -> Self {
        Self {
            radius: 6.0,
            flow: 0.15,
            hardness: 0.3,
            softness: 1.4,
            spacing: 0.08,
            grain: 0.5,
            grain_scale: 1.1,
            size: Dyn::new(0.7, 1.3),
            flow_dyn: Dyn::new(0.7, 1.4),
            tilt_elongation: 0.3,
            tilt_size: 0.25,
            mode: BrushMode::Dab,
            ..Self::default()
        }
    }

    /// After Krita's `Pencil-3_Large_4B`: soft graphite laid down broad and
    /// dark, with the grain doing most of the work.
    pub fn pencil_4b() -> Self {
        Self {
            radius: 14.0,
            flow: 0.16,
            hardness: 0.2,
            softness: 1.1,
            spacing: 0.07,
            grain: 0.62,
            grain_scale: 1.3,
            size: Dyn::new(0.45, 1.0),
            flow_dyn: Dyn::new(0.85, 1.5),
            tilt_elongation: 0.35,
            tilt_size: 0.35,
            mode: BrushMode::Dab,
            ..Self::default()
        }
    }

    /// After Krita's `Pencil-5_Tilted`: the shading pencil. Leaning the pen
    /// flattens the dab into a broad ellipse across the direction of lean, so
    /// the side of the lead covers ground the point never could.
    pub fn pencil_tilted() -> Self {
        Self {
            radius: 18.0,
            flow: 0.12,
            hardness: 0.1,
            softness: 1.5,
            spacing: 0.06,
            grain: 0.55,
            grain_scale: 1.4,
            size: Dyn::new(0.4, 1.0),
            flow_dyn: Dyn::new(0.6, 1.2),
            tilt_elongation: 0.75,
            tilt_size: 0.6,
            mode: BrushMode::Dab,
            ..Self::default()
        }
    }

    /// Krita's own `Pencil-5_Tilted`, on the Krita engine: the gradient bar
    /// tip turned with the pen's lean and grown as it tilts, opacity from
    /// pressure, the preset's paper texture. The radius is half Krita's
    /// 40 px brush size.
    pub fn pencil5_krita() -> Self {
        let b = krita::KritaPreset::Pencil5Tilted.brush();
        Self {
            radius: (b.diameter() / 2.0) as f32,
            opacity: 1.0,
            mode: BrushMode::Krita,
            krita: krita::KritaPreset::Pencil5Tilted,
            ..Self::default()
        }
    }

    /// After Krita's `Ink-3_G-Pen`: opaque, crisp, no tooth, with the sharp
    /// pressure taper a G-pen nib gives. A ribbon rather than dabs — an ink
    /// line must not darken where it crosses itself.
    pub fn default_ink() -> Self {
        Self {
            radius: 6.0,
            hardness: 0.95,
            color: [10, 10, 10, 255],
            size: Dyn::new(0.92, 1.6),
            flow_dyn: Dyn::new(0.15, 1.0),
            mode: BrushMode::Ribbon,
            ..Self::default()
        }
    }

    /// After Krita's `Airbrush_Soft`: a wide dab with no hard core and very
    /// little flow, so colour builds up over repeated passes. Pressure sets
    /// how much lands, not how wide the spray is. No grain — a spray has no
    /// tooth. Unlike Krita's, holding the pen still adds nothing.
    ///
    /// Softness stays at the plain smoothstep: any higher and the falloff,
    /// already the whole radius at zero hardness, dies out well short of the
    /// rim and the spray reads as a small soft brush instead.
    pub fn airbrush() -> Self {
        Self {
            radius: 30.0,
            flow: 0.06,
            hardness: 0.0,
            softness: 1.0,
            spacing: 0.05,
            grain: 0.0,
            size: Dyn::new(0.15, 1.0),
            flow_dyn: Dyn::new(0.9, 1.3),
            mode: BrushMode::Dab,
            ..Self::default()
        }
    }

    /// The airbrush with midtone noise: fine specks through its soft falloff.
    pub fn grainy_airbrush() -> Self {
        Self {
            noise: 0.7,
            ..Self::airbrush()
        }
    }

    pub fn default_eraser() -> Self {
        Self {
            radius: 16.0,
            color: [0, 0, 0, 0],
            size: Dyn::new(0.5, 1.0),
            flow_dyn: Dyn::new(0.3, 1.0),
            ..Self::default()
        }
    }

    pub fn default_fill() -> Self {
        Self {
            radius: 1.0,
            hardness: 1.0,
            size: Dyn::new(0.0, 1.0),
            flow_dyn: Dyn::new(0.0, 1.0),
            fill_tolerance: 24,
            // Off by default: on a same-layer fill, growing the region eats
            // into the user's own strokes. It is opt-in for the line-art-on-
            // another-layer workflow, where the grown ring hides under the ink.
            fill_expand: 0,
            ..Self::default()
        }
    }

    /// A warp brush big enough to move a limb at once.
    pub fn default_liquify() -> Self {
        Self {
            radius: 60.0,
            ..Self::default()
        }
    }

    /// Crisp outline shapes — full opacity, hard edge, no pressure dynamics.
    pub fn default_shape() -> Self {
        Self {
            radius: 3.0,
            hardness: 1.0,
            size: Dyn::new(0.0, 1.0),
            flow_dyn: Dyn::new(0.0, 1.0),
            ..Self::default()
        }
    }

    /// Presets offered in the brush panel, as (label, tooltip, builder).
    /// Most are starting points matched to the Krita brushes they are named
    /// after, not copies of them; "Pencil-5" is the Krita preset itself, on
    /// the Krita engine.
    pub const PRESETS: &'static [(&'static str, &'static str, fn() -> Self)] = &[
        (
            "Pencil",
            "Soft round pencil with visible tooth. After Krita's Pencil-4_Soft.",
            BrushSettings::default_pencil,
        ),
        (
            "4B",
            "Broad soft graphite, dark and grainy. After Krita's Pencil-3_Large_4B.",
            BrushSettings::pencil_4b,
        ),
        (
            "Tilted",
            "Shading pencil: lean the pen and the dab flattens across the lean. \
             After Krita's Pencil-5_Tilted. Needs a tilt-capable tablet.",
            BrushSettings::pencil_tilted,
        ),
        (
            "Pencil-5",
            "Krita's own Pencil-5 Tilted preset, painted the way Krita paints it: the \
             bar tip turns with the pen's lean and widens as it tilts, pressure sets how \
             dark, over Krita's paper texture. Needs a tilt-capable tablet.",
            BrushSettings::pencil5_krita,
        ),
        (
            "G-Pen",
            "Opaque ink with a sharp pressure taper. After Krita's Ink-3_G-Pen.",
            BrushSettings::default_ink,
        ),
        (
            "Airbrush",
            "Soft, low-flow spray that builds up as you pass over it; pressure sets \
             how much lands. After Krita's Airbrush_Soft.",
            BrushSettings::airbrush,
        ),
        (
            "Grainy airbrush",
            "The Airbrush with its soft edge broken into fine specks, while what \
             builds up solid stays solid.",
            BrushSettings::grainy_airbrush,
        ),
    ];
}
