//! Flood fill tool — scanline-based, alpha + colour tolerance bounded.
//!
//! Algorithm: standard scanline span flood (Smith). Compares against the
//! sampled pixel at click point; expands while neighbouring pixels are within
//! tolerance and the slot is reachable.
//!
//! The region is computed as a mask first, then written in a second pass. That
//! split is what lets the *boundary* pixels come from a different canvas than
//! the one being painted — the animation workflow where line art lives on one
//! layer and flat colour on another.
//!
//! A press is a [`FillSession`]. It keeps what the press worked out, so a drag
//! that changes the gap or the expand afterwards only redoes the cheap part,
//! and the canvas can follow the pen live.
//!
//! Gap closing treats a break in the lines up to `gap` pixels wide as shut. It
//! works on the distance from each pixel to the nearest wall:
//!   * *open space* is everything farther from every wall than half the gap —
//!     too far out for a gap that narrow to carry it through. It comes in
//!     pieces, and the click's piece is the fill's core;
//!   * the band between open space and the walls is then shared out among all
//!     the pieces by a watershed, so the fill still reaches every corner right
//!     up to its lines, while the throat of a gap splits between its two sides.
//!
//! The result is always part of what the plain flood fills, so closing gaps can
//! hold a fill back but never push one through a line.
//!
//! Over bare canvas the flood takes only clear pixels, those no more covered
//! than the tolerance, and then shares the soft edges of its lines out with
//! every other clear place they touch (see [`soft_edges`]). A grainy or noisy
//! pencil line is full of pixels under half covered, and a flood let into
//! them pours straight through it.
//!
//! Every fill — bucket, lasso, Enclose & fill, Behind, Fill selection — lays
//! its pixels down through one writer, so paper [`Grain`] reaches them all.

use std::collections::VecDeque;
use std::ops::RangeInclusive;
use std::sync::{Arc, Mutex};

use crate::doc::canvas::{par_rows, Canvas, DirtyRect};
use crate::tools::lasso::Mask;
use crate::tools::noise::{paper_scan, Periodic, PeriodicRow};
use crate::tools::ribbon::union_rect;
use crate::tools::scan;

/// Upper bound on the expand radius, matching the UI slider.
pub const MAX_EXPAND: u8 = 32;
/// Upper bound on the gap setting, matching the UI slider.
pub const MAX_GAP: u8 = 255;
/// The grain sizes the UI offers, 1 being Pencil-5 Tilted's own.
pub const GRAIN_SIZES: RangeInclusive<f32> = 0.25..=4.0;
/// The grain contrasts the UI offers, 1 being the paper as scanned.
pub const GRAIN_CONTRASTS: RangeInclusive<f32> = 0.25..=4.0;

/// The gaps a drag steps through: every pixel while gaps are small, wider
/// strides as they grow, so the whole range is a comfortable pen's travel
/// either way.
const GAP_LADDER: [u8; 37] = [
    0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 16, 18, 20, 22, 24, 28, 32, 36, 40, 48, 56,
    64, 80, 96, 112, 128, 144, 160, 176, 192, 208, 224, 255,
];

#[derive(Clone, Copy)]
pub struct FillOptions {
    /// 0..=255 per-channel tolerance.
    pub tolerance: u8,
    /// Fill colour (RGBA8 unmultiplied).
    pub color: [u8; 4],
    /// Grow the filled region by this many pixels after the flood so the colour
    /// tucks under anti-aliased lines. 0 = off.
    pub expand: u8,
    /// Treat breaks in the lines up to this many pixels wide as shut. 0 = off.
    pub gap: u8,
    /// Recolour only pixels that already have paint, keeping their alpha.
    pub alpha_lock: bool,
    /// 0..=1. Below 1 the fill goes on over what is there, the way a stroke
    /// at that opacity does, instead of replacing it.
    pub opacity: f32,
    /// Paper showing through the fill. [`Grain::NONE`] for flat colour.
    pub grain: Grain,
}

/// Paper grain on a fill: the paper scan Krita's Pencil-5 Tilted draws on
/// thins the fill where the paper dips, the way a pencil's tooth does, so
/// whatever is under the fill shows through the specks.
///
/// The paper is anchored to the cell's pixels, as the brushes' grain is: it
/// stays put whatever shape is filled, every fill of a drawing shares one
/// sheet, and at size 1 with no offset its specks fall where a Pencil-5
/// stroke's do.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grain {
    /// 0..=1. 0 is flat colour; 1 leaves the paper's deepest valleys bare.
    pub amount: f32,
    /// Cell pixels per texel of the paper at Pencil-5's own scale. Larger
    /// magnifies the tooth.
    pub size: f32,
    /// Krita's texture contrast, pivoting on mid-grey: 1 is the paper as
    /// scanned, above it the tooth goes harder, below it softer.
    pub contrast: f32,
    /// Where the sheet sits, in cell pixels.
    pub offset: (i32, i32),
}

impl Grain {
    /// Flat colour.
    pub const NONE: Self = Self {
        amount: 0.0,
        size: 1.0,
        contrast: 1.0,
        offset: (0, 0),
    };

    /// The same grain on drawing `id`'s own patch of paper: every fill of
    /// that drawing lands on the same patch, and each drawing on a
    /// different one, the way each drawing of a hand-drawn scene gets its
    /// own sheet.
    pub fn boiled(self, id: usize) -> Self {
        // splitmix64: neighbouring ids land far apart.
        let mut h = (id as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^= h >> 31;
        Self {
            offset: ((h & 0xFFF) as i32, ((h >> 32) & 0xFFF) as i32),
            ..self
        }
    }

    /// The grain baked for the per-pixel loops, or `None` when it adds
    /// nothing. The last grain baked is kept, so a drag that re-applies a
    /// fill, or the next fill at the same settings, doesn't bake again.
    fn tooth(self) -> Option<Tooth> {
        /// Amount, size and contrast, then the bake.
        type Baked = ((u32, u32, u32), Periodic);
        static LAST: Mutex<Option<Baked>> = Mutex::new(None);
        if self.amount <= 0.0 {
            return None;
        }
        let key = (self.amount.to_bits(), self.size.to_bits(), self.contrast.to_bits());
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        let factors = match &*last {
            Some((k, f)) if *k == key => f.clone(),
            _ => {
                let f = self.bake();
                *last = Some((key, f.clone()));
                f
            }
        };
        Some(Tooth {
            factors,
            offset: self.offset,
        })
    }

    /// One period of the paper at this size, as what each pixel's coverage
    /// is multiplied by: 1 where the paper peaks, down to `1 - amount` in
    /// its valleys.
    ///
    /// Size 1 reads the texels as they are, the way Pencil-5's dabs do; any
    /// other size is [`Periodic::scaled`].
    fn bake(self) -> Periodic {
        let paper = paper_scan();
        let (amount, contrast) = (self.amount.min(1.0), self.contrast.max(0.0));
        let texels = (0..paper.h as i32)
            .flat_map(|y| (0..paper.w as i32).map(move |x| paper.at(x, y) as f32 / 255.0))
            .collect();
        let mut field = Periodic {
            period: (paper.w, paper.h),
            values: Arc::new(texels),
        };
        if (self.size - 1.0).abs() >= 1e-3 {
            field = field.scaled(self.size);
        }
        for v in Arc::make_mut(&mut field.values) {
            let p = ((*v - 0.5) * contrast + 0.5).clamp(0.0, 1.0);
            *v = 1.0 - amount * (1.0 - p);
        }
        field
    }
}

/// A [`Grain`] baked: one period of coverage factors (see [`Grain::bake`]),
/// laid on the cell at `offset`.
#[derive(Clone)]
struct Tooth {
    factors: Periodic,
    offset: (i32, i32),
}

impl Tooth {
    /// The factors along row `y`, starting at column `x`.
    fn row(&self, x: i32, y: i32) -> PeriodicRow<'_> {
        self.factors.row(x, y, self.offset)
    }
}

/// Inclusive pixel bounds, `(min_x, min_y, max_x, max_y)`.
pub(super) type Bbox = (i32, i32, i32, i32);

/// The gap `steps` rungs of [`GAP_LADDER`] away from `base`. No steps keeps
/// `base` as it is, even off the ladder; the first step lands on the next rung
/// in that direction.
pub fn step_gap(base: u8, steps: i32) -> u8 {
    step_ladder(&GAP_LADDER, base, steps)
}

/// The value `steps` rungs of `ladder` away from `base`, as [`step_gap`]
/// counts them.
pub(super) fn step_ladder(ladder: &[u8], base: u8, steps: i32) -> u8 {
    let rungs = ladder.len() as i32;
    let at = if steps > 0 {
        let above = ladder.iter().position(|&g| g > base).unwrap_or(ladder.len()) as i32;
        above + steps - 1
    } else if steps < 0 {
        let below = ladder.iter().rposition(|&g| g < base).map_or(-1, |i| i as i32);
        below + steps + 1
    } else {
        return base;
    };
    ladder[at.clamp(0, rungs - 1) as usize]
}

/// The flood's reach at one gap setting: a `w * h` bitmap and its bounds.
struct Region {
    gap: u8,
    mask: Vec<bool>,
    bbox: Bbox,
}

/// Squared distance to the nearest wall over a window of the cell, 0 on the
/// walls. The window is the plain flood's bounds grown by `reach`, which puts
/// every wall close enough to matter for a gap up to `2 * (reach - 1)` inside
/// it; a gap fill never reaches past the plain flood, so nothing outside is
/// needed.
pub(super) struct Field {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    pub(super) reach: i32,
    /// The window is the whole cell, so it serves any gap.
    pub(super) whole: bool,
    dist: Vec<f32>,
}

/// One press of the bucket. Built at pen-down; [`apply`](Self::apply) paints
/// it, and may be called again as a drag changes the gap or the expand — each
/// call puts back what the last one painted first.
pub struct FillSession {
    w: i32,
    h: i32,
    seed: (i32, i32),
    target: [u8; 4],
    tolerance: u8,
    color: [u8; 4],
    alpha_lock: bool,
    opacity: f32,
    grain: Grain,
    /// Lines from another layer, already in the cell's pixels — every pixel,
    /// since the flood reads them one by one all press long. `None` reads
    /// the cell's own pixels as they were before the press.
    boundary: Option<Arc<Vec<u8>>>,
    clip: Option<Arc<Mask>>,
    /// A same-layer refill with the colour already there: nothing to do.
    inert: bool,
    /// The plain flood, gap 0. Every gap region lies inside it. Over bare
    /// canvas it holds only clear pixels, short of the soft edges of its
    /// lines.
    plain: Option<Region>,
    /// Over bare canvas, once worked out, `plain` with the soft edges of its
    /// lines: what a press with no gap paints. `None` inside when there are
    /// none.
    edged: Option<Option<Region>>,
    /// Built the first time a gap is asked for, then kept for the press.
    field: Option<Field>,
    /// The last gap region worked out, for a gap above 0.
    region: Option<Region>,
    /// Bounds of what the last `apply` painted.
    written: Option<Bbox>,
    /// Everything any `apply` of this press changed, for the undo record.
    touched: Option<DirtyRect>,
    /// The gap the last `apply` painted with: which region `paints` reads.
    last_gap: u8,
}

impl FillSession {
    /// [`new_shared`](Self::new_shared) with the boundary as a canvas of
    /// its own, for tests. `None` too for a boundary whose size doesn't
    /// match the cell's.
    #[cfg(test)]
    pub fn new(
        pre: &[u8],
        size: (u32, u32),
        seed: (i32, i32),
        opts: &FillOptions,
        boundary: Option<Canvas>,
        clip: Option<Arc<Mask>>,
    ) -> Option<Self> {
        let (w, h) = (size.0 as i32, size.1 as i32);
        let (x, y) = seed;
        if x < 0 || y < 0 || x >= w || y >= h || pre.len() != size.0 as usize * size.1 as usize * 4
        {
            return None;
        }
        if clip.as_ref().is_some_and(|m| m.at(x as u32, y as u32) == 0) {
            return None;
        }
        if boundary
            .as_ref()
            .is_some_and(|b| b.width != size.0 || b.height != size.1)
        {
            return None;
        }
        let boundary = boundary.map(|b| Arc::new(b.into_pixels()));
        Self::new_shared(pre, size, seed, opts, boundary, clip)
    }

    /// A press at `seed` on a `size` cell whose pixels before the press are
    /// `pre`.
    ///
    /// When `boundary` is `Some`, the region is grown by looking at *those*
    /// pixels instead of the cell's own — the line art that walls the fill in
    /// lives on another layer. They are shared: symmetry's copies of one
    /// press read the same lines, and an 8K cell's are over 100 MB. `clip`
    /// holds the fill to a selection.
    ///
    /// `None` when the press can't fill anything: outside the cell or the
    /// selection, or a boundary of the wrong length.
    pub fn new_shared(
        pre: &[u8],
        size: (u32, u32),
        seed: (i32, i32),
        opts: &FillOptions,
        boundary: Option<Arc<Vec<u8>>>,
        clip: Option<Arc<Mask>>,
    ) -> Option<Self> {
        let (w, h) = (size.0 as i32, size.1 as i32);
        let (x, y) = seed;
        if x < 0 || y < 0 || x >= w || y >= h || pre.len() != size.0 as usize * size.1 as usize * 4
        {
            return None;
        }
        if clip.as_ref().is_some_and(|m| m.at(x as u32, y as u32) == 0) {
            return None;
        }
        if boundary.as_ref().is_some_and(|b| b.len() != pre.len()) {
            return None;
        }
        let target = src_px(boundary.as_ref().map_or(pre, |b| b.as_slice()), w, x, y);
        let opacity = opts.opacity.clamp(0.0, 1.0);
        Some(Self {
            w,
            h,
            seed,
            target,
            tolerance: opts.tolerance,
            color: opts.color,
            alpha_lock: opts.alpha_lock,
            opacity,
            grain: opts.grain,
            // Without a boundary, filling a region that already *is* the fill
            // colour is a no-op. With one, the sampled colour comes from a
            // different layer, so it says nothing about what is already painted.
            inert: opacity <= 0.0 || (boundary.is_none() && px_eq(target, opts.color)),
            boundary,
            clip,
            plain: None,
            edged: None,
            field: None,
            region: None,
            written: None,
            touched: None,
            last_gap: 0,
        })
    }

    /// Where the press landed, in the cell's pixels.
    pub fn seed(&self) -> (i32, i32) {
        self.seed
    }

    /// Whether the last [`apply`](Self::apply) filled pixel `p`: another
    /// press landing there is in the same region, and filling it again
    /// would lay a see-through fill on twice.
    pub fn paints(&self, (x, y): (i32, i32)) -> bool {
        if self.written.is_none() || x < 0 || y < 0 || x >= self.w || y >= self.h {
            return false;
        }
        let region = if self.last_gap == 0 {
            self.edged.as_ref().and_then(Option::as_ref).or(self.plain.as_ref())
        } else {
            self.region.as_ref()
        };
        region.is_some_and(|r| r.mask[(y * self.w + x) as usize])
    }

    /// Paint the fill for `gap` and `expand` into `canvas`, first putting back
    /// what the previous call painted. `pre` is the cell as it was before the
    /// press. Returns the pixels this call changed — the old fill's bounds and
    /// the new one's — and marks them dirty on `canvas`. `None` when the press
    /// fills nothing.
    ///
    /// With `expand > 0` the grown ring overwrites whatever is already on the
    /// canvas within that many pixels of the region edge. That is the intended
    /// trade — the overwritten band normally sits underneath the line art.
    pub fn apply(
        &mut self,
        canvas: &mut Canvas,
        pre: &[u8],
        gap: u8,
        expand: u8,
    ) -> Option<DirtyRect> {
        if self.inert || !self.fits(canvas, pre) {
            return None;
        }
        let old = self.written.take();
        if let Some(b) = old {
            restore(canvas, pre, b);
        }
        self.ensure_regions(pre, gap);
        self.last_gap = gap;
        let region = if gap == 0 {
            self.edged.as_ref().and_then(Option::as_ref).or(self.plain.as_ref())
        } else {
            self.region.as_ref()
        }?;
        let clip = self.clip.as_deref();
        let ink = Ink {
            color: self.color,
            opacity: self.opacity,
            alpha_lock: self.alpha_lock,
            behind: false,
            tooth: self.grain.tooth(),
        };
        let r = expand.min(MAX_EXPAND) as i32;
        let bbox = if r > 0 {
            let grown = dilate_window(&region.mask, self.w, self.h, region.bbox, r);
            let b = grown.bbox();
            paint(canvas, b, |x, y| grown.at(x, y), &ink, clip);
            b
        } else {
            let (mask, w) = (&region.mask, self.w);
            paint(canvas, region.bbox, |x, y| mask[(y * w + x) as usize], &ink, clip);
            region.bbox
        };
        self.written = Some(bbox);
        let rect = to_rect(old.map_or(bbox, |o| join(o, bbox)));
        mark(canvas, rect);
        self.touched = Some(union_rect(self.touched, rect));
        Some(rect)
    }

    /// Put back what the last [`apply`](Self::apply) painted, as if the press
    /// never happened. Returns the pixels restored, also marked dirty.
    pub fn revert(&mut self, canvas: &mut Canvas, pre: &[u8]) -> Option<DirtyRect> {
        if !self.fits(canvas, pre) {
            return None;
        }
        let b = self.written.take()?;
        restore(canvas, pre, b);
        let rect = to_rect(b);
        mark(canvas, rect);
        Some(rect)
    }

    /// Everything this press has changed so far, over every `apply`.
    pub fn touched(&self) -> Option<DirtyRect> {
        self.touched
    }

    fn fits(&self, canvas: &Canvas, pre: &[u8]) -> bool {
        canvas.width as i32 == self.w
            && canvas.height as i32 == self.h
            && pre.len() == canvas.byte_len()
    }

    /// Work out the plain flood, and the region for `gap` when that is above
    /// 0, unless they are already to hand.
    fn ensure_regions(&mut self, pre: &[u8], gap: u8) {
        let (w, h, seed) = (self.w, self.h, self.seed);
        let (target, tol) = (self.target, self.tolerance);
        let src = self.boundary.as_ref().map_or(pre, |b| b.as_slice());
        let bare = over_bare(target);
        let lo = target[3].saturating_add(tol);
        let plain = self.plain.get_or_insert_with(|| {
            let (mask, bbox) = span_flood(w, h, seed, |x, y| is_clear(src, w, x, y, target, tol));
            Region { gap: 0, mask, bbox }
        });
        if gap == 0 {
            if bare {
                self.edged.get_or_insert_with(|| {
                    let ours = bytemuck::cast_slice(&plain.mask);
                    let soft =
                        soft_pixels(Cover::rgba(src), w, h, ours, 1, plain.bbox, lo, |_| false);
                    (!soft.is_empty()).then(|| {
                        let mut mask = plain.mask.clone();
                        let bbox = take(&mut mask, w, plain.bbox, &soft);
                        Region { gap: 0, mask, bbox }
                    })
                });
            }
            return;
        }
        if self.region.as_ref().is_some_and(|r| r.gap == gap) {
            return;
        }
        // A wider gap needs walls from farther out. Rebuild in doubling
        // steps, so a long drag outward rebuilds only a few times.
        let needed = gap.div_ceil(2) as i32 + 1;
        if self.field.as_ref().is_some_and(|f| !f.whole && f.reach < needed) {
            self.field = None;
        }
        let field = self.field.get_or_insert_with(|| {
            let reach = (needed as u32).next_power_of_two().max(16) as i32;
            wall_distance(w, h, plain.bbox, reach, |x, y| is_clear(src, w, x, y, target, tol))
        });
        let (mask, bbox) = gap_flood(field, &plain.mask, w, h, seed, gap);
        // The plain flood past the gap is someone else's, however small.
        let (mask, bbox) = if bare {
            soft_edges(src, w, h, mask, bbox, lo, |i| plain.mask[i])
        } else {
            (mask, bbox)
        };
        self.region = Some(Region { gap, mask, bbox });
    }
}

/// Flood fill on `canvas` starting at integer pixel `(x, y)` using `opts` —
/// one press with no drag. `boundary` as in [`FillSession::new_shared`]; `None` is
/// the plain bucket: read and write the same pixels.
#[cfg(test)]
pub fn flood(canvas: &mut Canvas, boundary: Option<&Canvas>, x: i32, y: i32, opts: FillOptions) {
    flood_clipped(canvas, boundary, x, y, opts, None);
}

/// [`flood`] held to a selection: only pixels `clip` covers are written, a
/// partly covered one is blended toward the fill colour by its coverage, and
/// a click outside the selection does nothing.
#[cfg(test)]
pub fn flood_clipped(
    canvas: &mut Canvas,
    boundary: Option<&Canvas>,
    x: i32,
    y: i32,
    opts: FillOptions,
    clip: Option<&Mask>,
) {
    let pre = canvas.pixels().into_owned();
    let size = (canvas.width, canvas.height);
    let clip = clip.map(|m| Arc::new(m.clone()));
    if let Some(mut s) = FillSession::new(&pre, size, (x, y), &opts, boundary.cloned(), clip) {
        s.apply(canvas, &pre, opts.gap, opts.expand);
    }
}

/// Fill everything `mask` covers with `color` at `opacity` — Fill selection,
/// and the lasso fill. Fully covered pixels are replaced at full opacity, as
/// the bucket does; a feathered edge or a lower opacity blends. With
/// `alpha_lock`, only pixels that already have paint change, and keep their
/// alpha. With `behind`, the fill goes under what is there instead (see
/// [`Ink::behind`]). `grain` thins it where the paper dips. Returns whether
/// anything was inside the canvas to fill.
pub fn fill_masked(
    canvas: &mut Canvas,
    mask: &Mask,
    color: [u8; 4],
    opacity: f32,
    alpha_lock: bool,
    behind: bool,
    grain: Grain,
) -> bool {
    let (x1, y1) = (
        (mask.x + mask.w).min(canvas.width),
        (mask.y + mask.h).min(canvas.height),
    );
    if x1 <= mask.x || y1 <= mask.y {
        return false;
    }
    let ink = Ink {
        color,
        opacity: opacity.clamp(0.0, 1.0),
        alpha_lock,
        behind,
        tooth: grain.tooth(),
    };
    for y in mask.y..y1 {
        let mut paper = ink.tooth.as_ref().map(|t| t.row(mask.x as i32, y as i32));
        for x in mask.x..x1 {
            let g = paper.as_mut().map_or(1.0, PeriodicRow::next);
            put(canvas, x as i32, y as i32, &ink, mask.at(x, y), g);
        }
    }
    canvas.mark_dirty(mask.x, mask.y, x1 - mask.x, y1 - mask.y);
    true
}

/// What a fill puts down, and how.
struct Ink {
    color: [u8; 4],
    /// 0..=1, scaling every pixel's coverage.
    opacity: f32,
    alpha_lock: bool,
    /// Go under the paint already there, as if on a layer below: bare
    /// pixels fill, line art keeps its colour, and its soft edges get the
    /// fill behind them. Nothing at all under an alpha lock, which forbids
    /// the only thing behind does — adding paint where there is none.
    behind: bool,
    /// Paper grain thinning the coverage, when there is any.
    tooth: Option<Tooth>,
}

/// Write `ink` over every pixel of `bbox` that `inside` says belongs to the
/// fill, held to `clip` when there is one.
fn paint(
    canvas: &mut Canvas,
    bbox: Bbox,
    inside: impl Fn(i32, i32) -> bool,
    ink: &Ink,
    clip: Option<&Mask>,
) {
    for yi in bbox.1..=bbox.3 {
        let mut paper = ink.tooth.as_ref().map(|t| t.row(bbox.0, yi));
        for xi in bbox.0..=bbox.2 {
            let g = paper.as_mut().map_or(1.0, PeriodicRow::next);
            if inside(xi, yi) {
                let k = clip.map_or(255, |m| m.at(xi as u32, yi as u32));
                put(canvas, xi, yi, ink, k, g);
            }
        }
    }
}

/// Fill one pixel with `ink` at coverage `k`, scaled by its opacity and by
/// `grain`, the paper's factor there (1 for none): replaced when fully
/// covered at full opacity, otherwise blended toward the colour — over what
/// is there, as a stroke at that opacity lands. With `alpha_lock` only the
/// colour moves: the pixel's alpha stays, and a bare pixel stays bare.
fn put(canvas: &mut Canvas, x: i32, y: i32, ink: &Ink, k: u8, grain: f32) {
    let t = k as f32 / 255.0 * ink.opacity * grain;
    if t <= 0.0 {
        return;
    }
    let color = ink.color;
    if ink.behind {
        if !ink.alpha_lock {
            put_behind(canvas, x, y, color, t);
        }
        return;
    }
    if ink.alpha_lock {
        let p = read_px(canvas, x, y);
        if p[3] == 0 {
            return;
        }
        let mix = |c: u8, q: u8| (c as f32 * t + q as f32 * (1.0 - t)).round() as u8;
        write_px(canvas, x, y, [mix(color[0], p[0]), mix(color[1], p[1]), mix(color[2], p[2]), p[3]]);
    } else if t >= 1.0 {
        write_px(canvas, x, y, color);
    } else {
        blend_toward(canvas, x, y, color, t);
    }
}

/// `color` at strength `t` slid under pixel `(x, y)`: what is there composited
/// over it.
fn put_behind(canvas: &mut Canvas, x: i32, y: i32, color: [u8; 4], t: f32) {
    let p = read_px(canvas, x, y);
    let a_d = p[3] as f32 / 255.0;
    let a_s = t * color[3] as f32 / 255.0 * (1.0 - a_d);
    let a = a_d + a_s;
    if a_s <= 0.0 || a <= 0.0 {
        return;
    }
    let mix = |d: u8, s: u8| ((d as f32 * a_d + s as f32 * a_s) / a).round().clamp(0.0, 255.0) as u8;
    write_px(
        canvas,
        x,
        y,
        [
            mix(p[0], color[0]),
            mix(p[1], color[1]),
            mix(p[2], color[2]),
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        ],
    );
}

/// Enclose and fill: paint every area the lines shut in inside `lasso`, and
/// nothing the lasso only cuts across — lasso round a drawing and each of
/// its closed shapes fills, while the space between the drawing and the
/// lasso stays bare.
///
/// A line is paint more than `opts.tolerance` covered in `boundary`
/// (another layer's line art, already in this cell's pixels), or without one
/// in `pre`, the cell as it was; each area takes the soft edges of its lines
/// as the bucket does. A break up to `opts.gap` wide counts as shut, as for
/// the bucket, and each area grows by `opts.expand` to tuck under its lines.
/// The canvas edge shuts an area in as a line does, as it does for the
/// bucket: two strokes across a corner make a shape with it. So a lasso
/// round the whole canvas fills the background too. `clip` holds the paint
/// to a selection. Returns the pixels changed, marked dirty.
pub fn enclose_fill(
    canvas: &mut Canvas,
    pre: &[u8],
    boundary: Option<&[u8]>,
    lasso: &Mask,
    opts: &FillOptions,
    behind: bool,
    clip: Option<&Mask>,
) -> Option<DirtyRect> {
    const CLEAR: [u8; 4] = [0; 4];
    let (w, h) = (canvas.width as i32, canvas.height as i32);
    if pre.len() != canvas.byte_len() || boundary.is_some_and(|b| b.len() != pre.len()) || lasso.w == 0 {
        return None;
    }
    let src = boundary.unwrap_or(pre);
    let tol = opts.tolerance;
    let open = |x: i32, y: i32| is_clear(src, w, x, y, CLEAR, tol);
    // One label map for every area's soft edges, wiped back as it goes.
    let mut label = vec![UNSEEN; (w * h) as usize];
    let mut edged = |core: Option<&[bool]>, area: Vec<bool>, b: Bbox| {
        soft_edges_in(&mut label, src, w, h, area, b, tol, |i| core.is_some_and(|c| c[i]))
    };
    let inside = |x: i32, y: i32| lasso.at(x as u32, y as u32) > 0;
    // Shut in: every pixel of it inside the lasso.
    let held = |mask: &[bool], b: Bbox| {
        (b.1..=b.3).all(|y| (b.0..=b.2).all(|x| !mask[(y * w + x) as usize] || inside(x, y)))
    };
    // Nothing that reaches past the lasso can be shut in it, so the floods
    // stop a little way out: far enough that every wall a gap fill inside
    // needs is still seen, and anything at the edge is plainly outside.
    let reach = ((opts.gap.div_ceil(2) as u32 + 1).next_power_of_two().max(16)) as i32;
    let (lx0, ly0, lw, lh) = (lasso.x as i32, lasso.y as i32, lasso.w as i32, lasso.h as i32);
    let win = (
        (lx0 - reach - 2).max(0),
        (ly0 - reach - 2).max(0),
        (lx0 + lw + reach + 1).min(w - 1),
        (ly0 + lh + reach + 1).min(h - 1),
    );
    let in_win = |x: i32, y: i32| x >= win.0 && y >= win.1 && x <= win.2 && y <= win.3;
    let ink = Ink {
        color: opts.color,
        opacity: opts.opacity.clamp(0.0, 1.0),
        alpha_lock: opts.alpha_lock,
        behind,
        tooth: opts.grain.tooth(),
    };
    if ink.opacity <= 0.0 {
        return None;
    }
    let r = opts.expand.min(MAX_EXPAND) as i32;
    let mut done: Option<Bbox> = None;
    let mut fill_area = |canvas: &mut Canvas, mask: &[bool], b: Bbox| {
        let painted = if r > 0 {
            let grown = dilate_window(mask, w, h, b, r);
            let gb = grown.bbox();
            paint(canvas, gb, |x, y| grown.at(x, y), &ink, clip);
            gb
        } else {
            paint(canvas, b, |x, y| mask[(y * w + x) as usize], &ink, clip);
            b
        };
        done = Some(done.map_or(painted, |d| join(d, painted)));
    };
    // Marks over the lasso's box: pixels already part of an area worked out.
    let see = |seen: &mut [bool], mask: &[bool], b: Bbox| {
        for y in b.1.max(ly0)..=b.3.min(ly0 + lh - 1) {
            for x in b.0.max(lx0)..=b.2.min(lx0 + lw - 1) {
                if mask[(y * w + x) as usize] {
                    seen[((y - ly0) * lw + x - lx0) as usize] = true;
                }
            }
        }
    };
    let mut seen = vec![false; (lw * lh) as usize];
    // One cell-sized bitmap each for the plain flood and the area grown from
    // it, made once and cleared box by box: a lasso over a busy drawing shuts
    // in hundreds of areas, and a fresh pair per area cost more than the
    // floods themselves.
    let mut plain = vec![false; (w * h) as usize];
    let mut spare = vec![false; (w * h) as usize];
    for y in ly0..ly0 + lh {
        for x in lx0..lx0 + lw {
            if seen[((y - ly0) * lw + x - lx0) as usize] || !inside(x, y) || !open(x, y) {
                continue;
            }
            let pb = span_flood_into(&mut plain, w, h, (x, y), |a, b| in_win(a, b) && open(a, b));
            see(&mut seen, &plain, pb);
            copy_box(&plain, &mut spare, w, pb);
            let (mut area, ab) = edged(None, std::mem::take(&mut spare), pb);
            let shut = held(&area, ab);
            if shut {
                fill_area(canvas, &area, ab);
            }
            clear_box(&mut area, w, ab);
            spare = area;
            if shut || opts.gap == 0 {
                clear_box(&mut plain, w, pb);
                continue;
            }
            // Open to the outside, perhaps only through gaps: the pieces of
            // it that shutting them leaves inside.
            let field = wall_distance(w, h, pb, reach, |x, y| is_clear(src, w, x, y, CLEAR, tol));
            let mut taken = vec![false; (lw * lh) as usize];
            for py in pb.1.max(ly0)..=pb.3.min(ly0 + lh - 1) {
                for px in pb.0.max(lx0)..=pb.2.min(lx0 + lw - 1) {
                    let k = ((py - ly0) * lw + px - lx0) as usize;
                    if taken[k] || !plain[(py * w + px) as usize] || !inside(px, py) {
                        continue;
                    }
                    taken[k] = true;
                    let (piece, gb) = gap_flood_in(&field, &plain, w, h, (px, py), opts.gap, true);
                    if gb.2 < gb.0 {
                        continue;
                    }
                    see(&mut taken, &piece, gb);
                    // The rest of the plain flood is the far side of a gap.
                    let (piece, gb) = edged(Some(&plain), piece, gb);
                    if held(&piece, gb) {
                        fill_area(canvas, &piece, gb);
                    }
                }
            }
            clear_box(&mut plain, w, pb);
        }
    }
    let rect = to_rect(done?);
    mark(canvas, rect);
    Some(rect)
}

/// Copy `bbox` of `pre` back over `canvas`, row by row.
fn restore(canvas: &mut Canvas, pre: &[u8], b: Bbox) {
    let w = canvas.width as usize;
    let px = canvas.pixels_mut();
    for y in b.1 as usize..=b.3 as usize {
        let s = (y * w + b.0 as usize) * 4;
        let e = (y * w + b.2 as usize + 1) * 4;
        px[s..e].copy_from_slice(&pre[s..e]);
    }
}

fn mark(canvas: &mut Canvas, r: DirtyRect) {
    canvas.mark_dirty(r.min_x, r.min_y, r.max_x - r.min_x, r.max_y - r.min_y);
}

fn to_rect(b: Bbox) -> DirtyRect {
    DirtyRect {
        min_x: b.0 as u32,
        min_y: b.1 as u32,
        max_x: b.2 as u32 + 1,
        max_y: b.3 as u32 + 1,
    }
}

fn join(a: Bbox, b: Bbox) -> Bbox {
    (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))
}

/// Move a pixel `t` of the way toward `color`, lerping premultiplied so a
/// half-covered pixel over transparency keeps the fill's own colour rather
/// than going muddy.
fn blend_toward(canvas: &mut Canvas, x: i32, y: i32, color: [u8; 4], t: f32) {
    let p = read_px(canvas, x, y);
    if p[3] == 0 {
        // Over nothing the colour is the fill's own; only the alpha blends.
        // What the general case works out, without its divides.
        let a = color[3] as f32 / 255.0 * t;
        let px = if a <= 0.0 {
            [0; 4]
        } else {
            [color[0], color[1], color[2], (a * 255.0).round().clamp(0.0, 255.0) as u8]
        };
        write_px(canvas, x, y, px);
        return;
    }
    let (a0, a1) = (p[3] as f32 / 255.0, color[3] as f32 / 255.0);
    let a = a0 + (a1 - a0) * t;
    if a <= 0.0 {
        write_px(canvas, x, y, [0, 0, 0, 0]);
        return;
    }
    let ch = |i: usize| {
        let v = (p[i] as f32 * a0 * (1.0 - t) + color[i] as f32 * a1 * t) / a;
        v.round().clamp(0.0, 255.0) as u8
    };
    write_px(
        canvas,
        x,
        y,
        [
            ch(0),
            ch(1),
            ch(2),
            (a * 255.0).round().clamp(0.0, 255.0) as u8,
        ],
    );
}

/// Scanline span flood over a `w`×`h` grid from `(x, y)`, entering every
/// pixel `pass` accepts. The start itself is taken as given. Returns the
/// reached pixels as a `w * h` bitmap plus their bounding box.
pub(super) fn span_flood(
    w: i32,
    h: i32,
    seed: (i32, i32),
    pass: impl Fn(i32, i32) -> bool,
) -> (Vec<bool>, Bbox) {
    let mut visited = vec![false; (w * h) as usize];
    let bbox = span_flood_into(&mut visited, w, h, seed, pass);
    (visited, bbox)
}

/// [`span_flood`] into `visited`, a `w * h` bitmap that is all `false`
/// where the flood can reach, so a caller flooding many small areas reuses
/// one (clearing each area's box after, see [`clear_box`]) rather than
/// making a whole cell's worth per area. Returns the bounding box.
pub(super) fn span_flood_into(
    visited: &mut [bool],
    w: i32,
    h: i32,
    (x, y): (i32, i32),
    pass: impl Fn(i32, i32) -> bool,
) -> Bbox {
    let mut queue: VecDeque<(i32, i32)> = VecDeque::new();
    queue.push_back((x, y));

    let mut min_x = x;
    let mut min_y = y;
    let mut max_x = x;
    let mut max_y = y;

    while let Some((sx, sy)) = queue.pop_front() {
        // Walk left to span start.
        let mut x0 = sx;
        while x0 > 0 && pass(x0 - 1, sy) {
            x0 -= 1;
        }
        // Walk right to span end.
        let mut x1 = sx;
        while x1 + 1 < w && pass(x1 + 1, sy) {
            x1 += 1;
        }

        // Mark the span and seed neighbouring rows.
        let row = sy * w;
        let mut span_above_open = false;
        let mut span_below_open = false;
        for xi in x0..=x1 {
            let idx = (row + xi) as usize;
            if visited[idx] {
                continue;
            }
            visited[idx] = true;

            if sy > 0 {
                let above_match = pass(xi, sy - 1);
                if above_match && !span_above_open {
                    queue.push_back((xi, sy - 1));
                    span_above_open = true;
                } else if !above_match {
                    span_above_open = false;
                }
            }
            if sy + 1 < h {
                let below_match = pass(xi, sy + 1);
                if below_match && !span_below_open {
                    queue.push_back((xi, sy + 1));
                    span_below_open = true;
                } else if !below_match {
                    span_below_open = false;
                }
            }
        }

        min_x = min_x.min(x0);
        max_x = max_x.max(x1);
        min_y = min_y.min(sy);
        max_y = max_y.max(sy);
    }

    (min_x, min_y, max_x, max_y)
}

/// Set `bbox` of a `w`-wide bitmap back to all `false`.
fn clear_box(mask: &mut [bool], w: i32, b: Bbox) {
    if b.2 < b.0 {
        return;
    }
    for y in b.1..=b.3 {
        mask[(y * w + b.0) as usize..=(y * w + b.2) as usize].fill(false);
    }
}

/// Copy `bbox` of `from` into `to`, both `w` wide.
fn copy_box(from: &[bool], to: &mut [bool], w: i32, b: Bbox) {
    for y in b.1..=b.3 {
        let r = (y * w + b.0) as usize..=(y * w + b.2) as usize;
        to[r.clone()].copy_from_slice(&from[r]);
    }
}

/// The in-bounds 4-neighbours of `(x, y)`.
fn neighbours(x: i32, y: i32, w: i32, h: i32) -> impl Iterator<Item = (i32, i32)> {
    [(x - 1, y), (x + 1, y), (x, y - 1), (x, y + 1)]
        .into_iter()
        .filter(move |&(a, b)| a >= 0 && b >= 0 && a < w && b < h)
}

/// Who a pixel belongs to while [`gap_flood`] runs.
const FREE: u8 = 0;
const OURS: u8 = 1;
const THEIRS: u8 = 2;
/// A wall, or a pixel the plain flood never reached: nobody's.
const OUT: u8 = 3;

/// The region of a fill from `seed` that shuts gaps up to `gap` pixels wide,
/// on a `cw`×`ch` cell whose plain flood is `plain`. See the module docs.
///
/// A watershed with markers. Open space — farther from every wall than half
/// the gap — comes in pieces that only gaps join. The piece the click belongs
/// to is ours; every other piece is someone else's. The narrow band between
/// open space and the walls is then handed out by flooding down from all of
/// them at once, highest distance first, each pixel going to whoever reaches
/// it first. The band inside a gap's throat is the last to go, and splits
/// between the two sides, so neither pours through.
///
/// Works in the field's window, which holds the whole plain flood.
pub(super) fn gap_flood(
    field: &Field,
    plain: &[bool],
    cw: i32,
    ch: i32,
    seed: (i32, i32),
    gap: u8,
) -> (Vec<bool>, Bbox) {
    gap_flood_in(field, plain, cw, ch, seed, gap, false)
}

/// [`gap_flood`], with `stay` keeping the climb to the hilltop on the plain
/// flood. A plain flood cut short (Enclose stops its floods a little way
/// past the lasso) has open space beyond it that the field still counts, and
/// a climb that walks out into it finds a hilltop the flood never reached:
/// the piece is then little more than the climb's own path, and a lasso
/// round one shape took thousands of them. Elsewhere the plain flood runs
/// until walls stop it, so the climb never leaves it and `stay` changes
/// nothing; it is left off there.
#[allow(clippy::too_many_arguments)]
pub(super) fn gap_flood_in(
    field: &Field,
    plain: &[bool],
    cw: i32,
    ch: i32,
    seed: (i32, i32),
    gap: u8,
    stay: bool,
) -> (Vec<bool>, Bbox) {
    let (fx, fy, w, h) = (field.x0, field.y0, field.w, field.h);
    let dist = &field.dist[..];
    let at = |x: i32, y: i32| dist[(y * w + x) as usize];
    // On a pixel grid a gap an odd number of pixels wide has a centre pixel as
    // far out as the next even width's, so odd settings shut one pixel more.
    let half = gap.div_ceil(2) as f32;
    let open = half * half;
    let (wu, cwu) = (w as usize, cw as usize);
    let mut label = vec![OUT; wu * h as usize];
    par_rows(&mut label, wu, |r0, band| {
        for (k, row) in band.chunks_exact_mut(wu).enumerate() {
            let at = (r0 + k + fy as usize) * cwu + fx as usize;
            for (l, &p) in row.iter_mut().zip(&plain[at..at + wu]) {
                *l = if p { FREE } else { OUT };
            }
        }
    });

    // Climb from the click to the top of its hill, so a click right beside a
    // line is judged by the open space it belongs to. Steepest ascent, and
    // across a level stretch when one blocks the way up.
    let seed = (seed.0 - fx, seed.1 - fy);
    let mut path = vec![seed];
    let mut seen: Vec<bool> = Vec::new();
    let mut flat: Vec<(i32, i32)> = Vec::new();
    let mut p = seed;
    let on = |q: (i32, i32)| !stay || label[(q.1 * w + q.0) as usize] != OUT;
    loop {
        let best = neighbours(p.0, p.1, w, h)
            .filter(|&q| on(q))
            .fold(p, |b, q| if at(q.0, q.1) > at(b.0, b.1) { q } else { b });
        if best != p {
            p = best;
            path.push(p);
            continue;
        }
        let level = at(p.0, p.1);
        if level > open {
            break;
        }
        if seen.is_empty() {
            seen = vec![false; (w * h) as usize];
        }
        flat.clear();
        let mut queue = VecDeque::from([p]);
        seen[(p.1 * w + p.0) as usize] = true;
        let mut up = None;
        while let Some(q) = queue.pop_front() {
            flat.push(q);
            for r in neighbours(q.0, q.1, w, h).filter(|&r| on(r)) {
                let d = at(r.0, r.1);
                if d > level {
                    up = up.or(Some(r));
                } else if d == level && !seen[(r.1 * w + r.0) as usize] {
                    seen[(r.1 * w + r.0) as usize] = true;
                    queue.push_back(r);
                }
            }
        }
        match up {
            Some(r) => {
                p = r;
                path.push(p);
            }
            None => break,
        }
    }

    if at(p.0, p.1) > open {
        // The open space joined to the hilltop. All of it is in the plain
        // flood, so it is the free pixels farther out than `open`, flooded.
        let mut core = vec![scan::SHUT; label.len()];
        par_rows(&mut core, wu, |r0, band| {
            let (l, d) = (&label[r0 * wu..][..band.len()], &dist[r0 * wu..][..band.len()]);
            for ((c, &l), &d) in band.iter_mut().zip(l).zip(d) {
                *c = if l == FREE && d > open { scan::OPEN } else { scan::SHUT };
            }
        });
        scan::flood(&mut core, wu, p);
        for (l, &c) in label.iter_mut().zip(&core) {
            if c == scan::TAKEN {
                *l = OURS;
            }
        }
    } else {
        // The hill never reaches open space: a shape smaller than the gap
        // itself. Its own top stands in, so it fills instead of vanishing.
        for &(x, y) in &flat {
            label[(y * w + x) as usize] = OURS;
        }
    }
    for &(x, y) in &path {
        label[(y * w + x) as usize] = OURS;
    }
    for (l, &d) in label.iter_mut().zip(dist) {
        if *l == FREE && d > open {
            *l = THEIRS;
        }
    }

    // Everything still free is band, no farther out than `open`, so its
    // squared distance — a whole number — indexes a bucket directly.
    let top = open as usize;
    let mut buckets: Vec<VecDeque<u32>> = vec![VecDeque::new(); top + 1];
    let claim = |label: &mut [u8], buckets: &mut [VecDeque<u32>], from: u8, x: i32, y: i32| {
        let mut highest = 0;
        for (a, b) in neighbours(x, y, w, h) {
            let i = (b * w + a) as usize;
            if label[i] == FREE {
                label[i] = from;
                let k = dist[i] as usize;
                buckets[k].push_back(i as u32);
                highest = highest.max(k);
            }
        }
        highest
    };
    // Gather the markers before any claim: a pixel claimed during this pass
    // must wait its turn in the buckets, or labels would creep along the band
    // in scan order instead of by distance. A marker borders the band, so
    // they are found from the band's side and put back in scan order.
    let mut markers: Vec<u32> = Vec::new();
    let mut from = 0;
    while let Some(k) = scan::find(&label[from..], FREE) {
        let i = from + k;
        let (x, y) = ((i % wu) as i32, (i / wu) as i32);
        for (a, b) in neighbours(x, y, w, h) {
            let j = (b * w + a) as usize;
            if matches!(label[j], OURS | THEIRS) {
                markers.push(j as u32);
            }
        }
        from = i + 1;
    }
    markers.sort_unstable();
    markers.dedup();
    for i in markers {
        let (x, y) = (i as i32 % w, i as i32 / w);
        let l = label[i as usize];
        claim(&mut label, &mut buckets, l, x, y);
    }
    let mut cur = top;
    loop {
        while cur > 0 && buckets[cur].is_empty() {
            cur -= 1;
        }
        let Some(i) = buckets[cur].pop_front() else {
            break;
        };
        let (x, y) = (i as i32 % w, i as i32 / w);
        let l = label[i as usize];
        // A spot that rises again past a dip is reached from below, so the
        // flood may have to step back up a level.
        cur = cur.max(claim(&mut label, &mut buckets, l, x, y));
    }

    let (mut x0, mut y0, mut x1, mut y1) = (cw, ch, -1, -1);
    let mut fill = vec![false; (cw * ch) as usize];
    for (y, row) in label.chunks_exact(wu).enumerate() {
        let Some(first) = scan::find(row, OURS) else {
            continue;
        };
        let last = row.iter().rposition(|&l| l == OURS).unwrap_or(first);
        let (cy, at) = (y as i32 + fy, (y + fy as usize) * cwu + fx as usize);
        for (o, &l) in fill[at..at + wu].iter_mut().zip(row) {
            *o = l == OURS;
        }
        x0 = x0.min(fx + first as i32);
        x1 = x1.max(fx + last as i32);
        y0 = y0.min(cy);
        y1 = y1.max(cy);
    }
    (fill, (x0, y0, x1, y1))
}

/// How covered a pixel over bare canvas can be and still be the soft edge
/// of a line rather than its body: half. A fill over bare canvas reaches
/// this far into its lines, so it meets them without a gap.
pub(super) const SOFT_EDGE: u8 = 128;

/// The most pixels a clear patch walled in by a line's soft edge can have
/// and still be a speck of its grain or noise rather than a place of its own.
/// A speck goes with the edge round it.
const SPECK: usize = 16;

/// How far round each soft pixel [`soft_edges`] averages the coverage it
/// floods by.
const RIDGE_BLUR: i32 = 4;

/// How covered each pixel of a cell is: a byte every `stride` of `px`.
#[derive(Clone, Copy)]
pub(super) struct Cover<'a> {
    px: &'a [u8],
    stride: usize,
}

impl<'a> Cover<'a> {
    /// The alpha of RGBA8 pixels.
    pub(super) fn rgba(src: &'a [u8]) -> Self {
        Self { px: &src[3..], stride: 4 }
    }

    /// A byte a pixel.
    pub(super) fn bytes(px: &'a [u8]) -> Self {
        Self { px, stride: 1 }
    }

    fn at(self, i: usize) -> u8 {
        self.px[i * self.stride]
    }

    /// The coverage of pixels `i0..=i1`, added up.
    fn sum(self, i0: usize, i1: usize) -> u32 {
        let s = self.stride;
        self.px[i0 * s..=i1 * s].iter().step_by(s).map(|&a| a as u32).sum()
    }
}

/// A fill over bare canvas, `ours` (bounds `bbox`), grown into the soft
/// edges of its lines.
///
/// `ours` holds clear pixels only, no more than `lo` covered, so even a
/// line's faintest edge walls it in: grain and noise riddle a pencil line
/// with pixels under half covered, and a flood let into those runs right
/// through it. The edge still belongs to the fill, or it would stop short of
/// its lines. So the soft pixels it touches, up to [`SOFT_EDGE`] covered, are
/// shared out by a watershed on coverage between it and every other clear
/// place they reach: flooding up from all of them at once, faintest first,
/// each pixel going to whoever reaches it first. The coverage it floods by is
/// averaged a little, so the split follows the line rather than its specks.
/// However full of holes a line is, it splits along its ridge, and nobody's
/// flood comes down the far side. With nobody to share with, the fill takes
/// every soft pixel it reaches, as a flood into everything at most half
/// covered would.
///
/// `theirs` marks clear pixels that are someone else's whatever their size:
/// the far side of a gap.
fn soft_edges(
    src: &[u8],
    w: i32,
    h: i32,
    ours: Vec<bool>,
    bbox: Bbox,
    lo: u8,
    theirs: impl Fn(usize) -> bool,
) -> (Vec<bool>, Bbox) {
    soft_edges_in(&mut Vec::new(), src, w, h, ours, bbox, lo, theirs)
}

/// [`soft_edges`] reusing `label` (see [`soft_pixels_in`]).
#[allow(clippy::too_many_arguments)]
fn soft_edges_in(
    label: &mut Vec<u8>,
    src: &[u8],
    w: i32,
    h: i32,
    mut ours: Vec<bool>,
    bbox: Bbox,
    lo: u8,
    theirs: impl Fn(usize) -> bool,
) -> (Vec<bool>, Bbox) {
    let soft = soft_pixels_in(label, Cover::rgba(src), w, h, bytemuck::cast_slice(&ours), 1, bbox, lo, theirs);
    let bbox = take(&mut ours, w, bbox, &soft);
    (ours, bbox)
}

/// The soft pixels [`soft_edges`] gives a fill. Here the fill is the pixels
/// of `ours` that hold `mine`, and `cover` says how covered each pixel is.
#[allow(clippy::too_many_arguments)]
pub(super) fn soft_pixels(
    cover: Cover,
    w: i32,
    h: i32,
    ours: &[u8],
    mine: u8,
    bbox: Bbox,
    lo: u8,
    theirs: impl Fn(usize) -> bool,
) -> Vec<u32> {
    soft_pixels_in(&mut Vec::new(), cover, w, h, ours, mine, bbox, lo, theirs)
}

/// [`soft_pixels`] working in `label`: a cell's worth of [`UNSEEN`], which
/// it leaves all [`UNSEEN`] again, so a caller sorting out many small fills
/// reuses one rather than making a cell's worth per fill; or empty, to have
/// one made (and left as it ends up).
#[allow(clippy::too_many_arguments)]
fn soft_pixels_in(
    label: &mut Vec<u8>,
    cover: Cover,
    w: i32,
    h: i32,
    ours: &[u8],
    mine: u8,
    bbox: Bbox,
    lo: u8,
    theirs: impl Fn(usize) -> bool,
) -> Vec<u32> {
    if lo >= SOFT_EDGE || bbox.2 < bbox.0 {
        return Vec::new();
    }
    // A map made here is dropped by the caller, so only one handed in is
    // wiped after.
    let reused = label.len() == ours.len();
    if !reused {
        *label = vec![UNSEEN; ours.len()];
    }
    let rim = rim(ours, mine, w, h, bbox);
    let mut e = Edges {
        cover,
        w,
        h,
        lo,
        ours,
        mine,
        theirs,
        label: std::mem::take(label),
        labelled: (i32::MAX, i32::MAX, -1, -1),
        soft: Vec::new(),
        todo: Vec::new(),
        patch: Vec::new(),
        shared: false,
    };
    for i in rim {
        e.look(i as i32 % w, i as i32 / w);
    }
    while let Some(i) = e.todo.pop() {
        for (a, b) in neighbours(i as i32 % w, i as i32 / w, w, h) {
            e.look(a, b);
        }
    }
    if e.shared {
        e.share();
    }
    let Edges {
        label: mut used,
        labelled,
        mut soft,
        ..
    } = e;
    soft.retain(|&i| used[i as usize] != OTHER);
    if reused && labelled.2 >= labelled.0 {
        for y in labelled.1..=labelled.3 {
            used[(y * w + labelled.0) as usize..=(y * w + labelled.2) as usize].fill(UNSEEN);
        }
    }
    *label = used;
    soft
}

/// Add pixels `px` to `mask`, a `w` wide cell's, whose bounds were `bbox`.
/// Returns the new bounds.
pub(super) fn take(mask: &mut [bool], w: i32, bbox: Bbox, px: &[u32]) -> Bbox {
    let (mut x0, mut y0, mut x1, mut y1) = bbox;
    for &i in px {
        mask[i as usize] = true;
        let (x, y) = (i as i32 % w, i as i32 / w);
        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
    }
    (x0, y0, x1, y1)
}

/// The pixels just outside the region of `map` that holds `mine` (bounds
/// `bbox`) on a `w`×`h` cell: those beside one of its pixels, some more than
/// once. Found a row at a time, eight pixels to a compare, so the inside of a
/// big fill costs little.
fn rim(map: &[u8], mine: u8, w: i32, h: i32, bbox: Bbox) -> Vec<u32> {
    let (wu, x0, x1) = (w as usize, bbox.0 as usize, bbox.2 as usize);
    let row = |y: usize| &map[y * wu + x0..=y * wu + x1];
    let mut out = Vec::new();
    // Each row against the one below, from the row above the bounds to the
    // row past them, which hold nothing of it: one compare finds either way.
    let (top, bottom) = ((bbox.1 - 1).max(0) as usize, (bbox.3 + 1).min(h - 1) as usize);
    for y in top..bottom {
        let (a, b) = (row(y), row(y + 1));
        if a != b {
            only_in(a, b, mine, |k| out.push(((y + 1) * wu + x0 + k) as u32));
            only_in(b, a, mine, |k| out.push((y * wu + x0 + k) as u32));
        }
    }
    for y in bbox.1 as usize..=bbox.3 as usize {
        let (r, row) = (y * wu, row(y));
        // Either side.
        if row[0] == mine && x0 > 0 {
            out.push((r + x0 - 1) as u32);
        }
        if row[row.len() - 1] == mine && x1 + 1 < wu {
            out.push((r + x1 + 1) as u32);
        }
        let (left, right) = (&row[..row.len() - 1], &row[1..]);
        if left != right {
            only_in(left, right, mine, |k| out.push((r + x0 + k + 1) as u32));
            only_in(right, left, mine, |k| out.push((r + x0 + k) as u32));
        }
    }
    out
}

/// Calls `hit` with each `k` where `a[k]` is `v` and `b[k]` isn't: stretches
/// where the two are the same skipped whole, the rest eight at a compare.
fn only_in(a: &[u8], b: &[u8], v: u8, mut hit: impl FnMut(usize)) {
    const STRETCH: usize = 64;
    let word = |s: &[u8]| u64::from_le_bytes(s.try_into().expect("eight bytes"));
    for (s, (a, b)) in a.chunks(STRETCH).zip(b.chunks(STRETCH)).enumerate() {
        if a == b {
            continue;
        }
        let k0 = s * STRETCH;
        let (ca, cb) = (a.chunks_exact(8), b.chunks_exact(8));
        let tail = (ca.remainder(), cb.remainder());
        let mut k = k0;
        for (x, y) in ca.zip(cb) {
            let mut m = bytes_eq(word(x), v) & !bytes_eq(word(y), v);
            while m != 0 {
                hit(k + (m.trailing_zeros() / 8) as usize);
                m &= m - 1;
            }
            k += 8;
        }
        for (j, (&x, &y)) in tail.0.iter().zip(tail.1).enumerate() {
            if x == v && y != v {
                hit(k + j);
            }
        }
    }
}

/// The top bit of each byte of `x` that is `v`, and nothing else.
#[inline]
fn bytes_eq(x: u64, v: u8) -> u64 {
    const LOW7: u64 = 0x7F7F_7F7F_7F7F_7F7F;
    let z = x ^ (0x0101_0101_0101_0101 * v as u64);
    // A byte's top bit comes out set only when none of its bits were. The
    // add can't carry out of a byte.
    !(((z & LOW7) + LOW7) | z | LOW7)
}

/// What a pixel outside the fill is while [`soft_edges`] runs.
const UNSEEN: u8 = 0;
/// Soft edge, or a speck in it, not yet shared out.
const SOFT: u8 = 1;
/// Clear and someone else's, or soft and gone to them.
const OTHER: u8 = 2;
/// Soft and gone to the fill.
const MINE: u8 = 3;
/// Too covered to be an edge.
const BODY: u8 = 4;
/// Clear, in a patch still being sized up.
const PATCH: u8 = 5;

/// [`soft_edges`] at work.
struct Edges<'a, F> {
    cover: Cover<'a>,
    w: i32,
    h: i32,
    lo: u8,
    /// The fill: its pixels hold `mine`.
    ours: &'a [u8],
    mine: u8,
    theirs: F,
    label: Vec<u8>,
    /// The box round every pixel given a label, so a reused `label` can be
    /// wiped back to [`UNSEEN`] there and nowhere else.
    labelled: Bbox,
    /// Every pixel labelled [`SOFT`], in the order found.
    soft: Vec<u32>,
    /// Soft pixels whose neighbours are still to look at.
    todo: Vec<u32>,
    /// The clear patch being sized up.
    patch: Vec<u32>,
    /// Some soft pixel touches a clear place that isn't the fill's.
    shared: bool,
}

impl<F: Fn(usize) -> bool> Edges<'_, F> {
    fn ours(&self, i: usize) -> bool {
        self.ours[i] == self.mine
    }

    /// Note that pixel `i` is getting a label.
    fn mark(&mut self, i: usize) {
        let (x, y) = (i as i32 % self.w, i as i32 / self.w);
        let b = &mut self.labelled;
        *b = (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y));
    }

    /// How covered the neighbourhood of `i` is, on average: what the
    /// watershed floods by. A grainy line's own pixels jump about too much
    /// to find its ridge by, and the flood would race along every dip.
    fn level(&self, i: usize) -> usize {
        let (x, y) = (i as i32 % self.w, i as i32 / self.w);
        let (x0, x1) = ((x - RIDGE_BLUR).max(0), (x + RIDGE_BLUR).min(self.w - 1));
        let (y0, y1) = ((y - RIDGE_BLUR).max(0), (y + RIDGE_BLUR).min(self.h - 1));
        let sum: u32 = (y0..=y1)
            .map(|b| self.cover.sum((b * self.w + x0) as usize, (b * self.w + x1) as usize))
            .sum();
        (sum / ((x1 - x0 + 1) * (y1 - y0 + 1)) as u32) as usize
    }

    /// Sort out the pixel at `(x, y)`, beside the fill or a soft pixel.
    fn look(&mut self, x: i32, y: i32) {
        let i = (y * self.w + x) as usize;
        if self.ours(i) || self.label[i] != UNSEEN {
            return;
        }
        self.mark(i);
        let a = self.cover.at(i);
        if a > SOFT_EDGE {
            self.label[i] = BODY;
            return;
        }
        if a > self.lo {
            self.label[i] = SOFT;
            self.soft.push(i as u32);
            self.todo.push(i as u32);
            return;
        }
        // Clear, and not the fill's: a speck in the edge, or a place of its
        // own. Its patch, as far as it takes to tell.
        let mut other = (self.theirs)(i);
        self.patch.clear();
        self.patch.push(i as u32);
        self.label[i] = PATCH;
        let mut k = 0;
        while !other && k < self.patch.len() {
            let j = self.patch[k] as i32;
            k += 1;
            for (a, b) in neighbours(j % self.w, j / self.w, self.w, self.h) {
                let q = (b * self.w + a) as usize;
                match self.label[q] {
                    OTHER => other = true,
                    UNSEEN if !self.ours(q) && self.cover.at(q) <= self.lo => {
                        other |= (self.theirs)(q);
                        self.mark(q);
                        self.label[q] = PATCH;
                        self.patch.push(q as u32);
                    }
                    _ => {}
                }
            }
            other |= self.patch.len() > SPECK;
        }
        // A patch too big to be a speck is left partly unexplored; the rest
        // of it, met again, runs into the part labelled here.
        let to = if other { OTHER } else { SOFT };
        self.shared |= other;
        for &j in &self.patch {
            self.label[j as usize] = to;
        }
        if !other {
            self.soft.extend_from_slice(&self.patch);
            self.todo.extend_from_slice(&self.patch);
        }
    }

    /// The watershed: hand every soft pixel to the fill or to the clear
    /// places beside it, flooding up from them all at once by coverage.
    fn share(&mut self) {
        let mut buckets: Vec<VecDeque<u32>> = vec![VecDeque::new(); 256];
        // Gather the markers before any claim, as `gap_flood` does, so labels
        // spread by coverage rather than in the order they were found.
        let mut markers: Vec<u32> = Vec::new();
        for &i in &self.soft {
            for (a, b) in neighbours(i as i32 % self.w, i as i32 / self.w, self.w, self.h) {
                let q = (b * self.w + a) as usize;
                if self.ours(q) || self.label[q] == OTHER {
                    markers.push(q as u32);
                }
            }
        }
        markers.sort_unstable();
        markers.dedup();
        for i in markers {
            let from = if self.ours(i as usize) { MINE } else { OTHER };
            self.claim(&mut buckets, i, from);
        }
        let mut cur = 0;
        loop {
            while cur < buckets.len() && buckets[cur].is_empty() {
                cur += 1;
            }
            let Some(i) = buckets.get_mut(cur).and_then(VecDeque::pop_front) else {
                break;
            };
            let from = self.label[i as usize];
            // A pocket past a rise is reached from above, so the flood may
            // have to step back down to it.
            cur = cur.min(self.claim(&mut buckets, i, from));
        }
    }

    /// Give the soft neighbours of `i` to `from`, queued by their
    /// [`level`](Self::level). Returns the lowest level queued.
    fn claim(&mut self, buckets: &mut [VecDeque<u32>], i: u32, from: u8) -> usize {
        let mut lowest = usize::MAX;
        for (a, b) in neighbours(i as i32 % self.w, i as i32 / self.w, self.w, self.h) {
            let q = (b * self.w + a) as usize;
            if self.label[q] == SOFT {
                self.label[q] = from;
                let k = self.level(q);
                buckets[k].push_back(q as u32);
                lowest = lowest.min(k);
            }
        }
        lowest
    }
}

/// Squared distance of a parabola that never touches down — a line with no
/// wall on it. Finite, so the arithmetic below never meets `inf - inf`.
const FAR: f64 = 1e30;

/// The [`Field`] for a plain flood with bounds `bbox` on a `w`×`h` cell:
/// squared Euclidean distance from each pixel to the nearest wall — a pixel
/// the flood would not enter, which is any `pass` turns away — with the cell
/// edge counting as one, so a line that stops just short of the edge still
/// shuts. 0 on the walls. Felzenszwalb & Huttenlocher's exact transform: along
/// each row, then down each column.
///
/// The window is `bbox` grown by `reach`. Walls outside it are farther from
/// the flood than the gaps it serves look, so leaving them out changes nothing
/// that matters.
pub(super) fn wall_distance(
    w: i32,
    h: i32,
    bbox: Bbox,
    reach: i32,
    pass: impl Fn(i32, i32) -> bool + Sync,
) -> Field {
    let (x0, y0) = ((bbox.0 - reach).max(0), (bbox.1 - reach).max(0));
    let (x1, y1) = ((bbox.2 + reach).min(w - 1), (bbox.3 + reach).min(h - 1));
    let (fw, fh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
    // Along each row, a band of rows to a thread.
    let mut dist = vec![0f32; fw * fh];
    par_rows(&mut dist, fw, |r0, band| {
        let mut s = EdtScratch::new(fw);
        for (k, out) in band.chunks_exact_mut(fw).enumerate() {
            let cy = y0 + (r0 + k) as i32;
            for (x, fx) in s.f.iter_mut().enumerate() {
                let wall = !pass(x0 + x as i32, cy);
                *fx = if wall { 0.0 } else { FAR };
            }
            s.run();
            for (o, &dx) in out.iter_mut().zip(&s.d) {
                *o = dx as f32;
            }
        }
    });
    // Then down each column. The columns are turned into rows, a band of
    // them to a thread, a few at a time so both sides of the turn stay in
    // the cache; then turned back.
    let mut cols = vec![0f32; fw * fh];
    par_rows(&mut cols, fh, |c0, band| {
        let mut s = EdtScratch::new(fh);
        let mut tile = vec![0f64; TURN * fh];
        let n = band.len() / fh;
        for t0 in (0..n).step_by(TURN) {
            let tn = TURN.min(n - t0);
            for y in 0..fh {
                let row = &dist[y * fw + c0 + t0..][..tn];
                for (k, &v) in row.iter().enumerate() {
                    tile[k * fh + y] = v as f64;
                }
            }
            for k in 0..tn {
                s.f.copy_from_slice(&tile[k * fh..(k + 1) * fh]);
                s.run();
                let cx = x0 + (c0 + t0 + k) as i32;
                let edge_x = (cx + 1).min(w - cx);
                let col = &mut band[(t0 + k) * fh..(t0 + k + 1) * fh];
                for (y, (o, &dy)) in col.iter_mut().zip(&s.d).enumerate() {
                    let cy = y0 + y as i32;
                    let edge = edge_x.min(cy + 1).min(h - cy) as f64;
                    *o = dy.min(edge * edge) as f32;
                }
            }
        }
    });
    par_rows(&mut dist, fw, |r0, band| {
        let n = band.len() / fw;
        for t0 in (0..n).step_by(TURN) {
            let tn = TURN.min(n - t0);
            for x in 0..fw {
                let col = &cols[x * fh + r0 + t0..][..tn];
                for (k, &v) in col.iter().enumerate() {
                    band[(t0 + k) * fw + x] = v;
                }
            }
        }
    });
    Field {
        x0,
        y0,
        w: fw as i32,
        h: fh as i32,
        reach,
        whole: x0 == 0 && y0 == 0 && x1 == w - 1 && y1 == h - 1,
        dist,
    }
}

/// Rows or columns turned at a time by [`wall_distance`].
const TURN: usize = 16;

/// One line of [`edt_line`] and its scratch: `f` in, `d` out.
struct EdtScratch {
    f: Vec<f64>,
    d: Vec<f64>,
    v: Vec<usize>,
    z: Vec<f64>,
}

impl EdtScratch {
    fn new(n: usize) -> Self {
        Self {
            f: vec![0.0; n],
            d: vec![0.0; n],
            v: vec![0; n],
            z: vec![0.0; n + 1],
        }
    }

    fn run(&mut self) {
        edt_line(&self.f, &mut self.d, &mut self.v, &mut self.z);
    }
}

/// One line of the squared distance transform: `d[q] = min over p of
/// (q - p)² + f[p]`, via the lower envelope of those parabolas. `v` and `z`
/// are scratch, at least `f.len()` and one more.
fn edt_line(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64]) {
    let n = f.len();
    if n == 0 {
        return;
    }
    let meet = |q: usize, p: usize| {
        ((f[q] + (q * q) as f64) - (f[p] + (p * p) as f64)) / (2.0 * (q - p) as f64)
    };
    let mut k = 0usize;
    v[0] = 0;
    z[0] = f64::NEG_INFINITY;
    z[1] = f64::INFINITY;
    for q in 1..n {
        let mut s = meet(q, v[k]);
        // `z[0]` is -inf and `s` is finite, so this stops before `k` runs out.
        while s <= z[k] {
            k -= 1;
            s = meet(q, v[k]);
        }
        k += 1;
        v[k] = q;
        z[k] = s;
        z[k + 1] = f64::INFINITY;
    }
    k = 0;
    for (q, dq) in d.iter_mut().enumerate() {
        while z[k + 1] < q as f64 {
            k += 1;
        }
        let p = v[k];
        let t = q as f64 - p as f64;
        *dq = t * t + f[p];
    }
}

/// A grown region: a window of the canvas and its bits.
pub(super) struct Grown {
    x0: i32,
    y0: i32,
    w: i32,
    h: i32,
    bits: Vec<bool>,
}

impl Grown {
    pub(super) fn at(&self, x: i32, y: i32) -> bool {
        self.bits[((y - self.y0) * self.w + (x - self.x0)) as usize]
    }

    pub(super) fn bbox(&self) -> Bbox {
        (self.x0, self.y0, self.x0 + self.w - 1, self.y0 + self.h - 1)
    }
}

/// `mask` grown by `r` pixels with a square kernel, clamped to the canvas —
/// the same pixels as a plain separable dilate of the whole canvas, but worked
/// over the region's bounds grown by `r` only, with running counts, so the
/// cost depends on neither `r` nor the canvas size.
pub(super) fn dilate_window(mask: &[bool], w: i32, h: i32, bbox: Bbox, r: i32) -> Grown {
    let (x0, y0) = ((bbox.0 - r).max(0), (bbox.1 - r).max(0));
    let (x1, y1) = ((bbox.2 + r).min(w - 1), (bbox.3 + r).min(h - 1));
    let (gw, gh) = (x1 - x0 + 1, y1 - y0 + 1);

    // Horizontal: count the set pixels in [x - r, x + r] along each row of the
    // region. Nothing outside `bbox` is set, so no other row needs a look.
    let mut rows = vec![false; (gw * gh) as usize];
    for y in bbox.1..=bbox.3 {
        let src = &mask[(y * w) as usize..((y + 1) * w) as usize];
        let set = |x: i32| x >= bbox.0 && x <= bbox.2 && src[x as usize];
        let out = ((y - y0) * gw) as usize;
        let mut count = (x0 - r..=x0 + r).filter(|&x| set(x)).count() as i32;
        for x in x0..=x1 {
            if x > x0 {
                count += set(x + r) as i32 - set(x - r - 1) as i32;
            }
            rows[out + (x - x0) as usize] = count > 0;
        }
    }

    // Vertical, the same down the rows just built.
    let mut bits = vec![false; (gw * gh) as usize];
    for x in 0..gw {
        let set = |y: i32| y >= 0 && y < gh && rows[(y * gw + x) as usize];
        let mut count = (-r..=r).filter(|&y| set(y)).count() as i32;
        for y in 0..gh {
            if y > 0 {
                count += set(y + r) as i32 - set(y - r - 1) as i32;
            }
            bits[(y * gw + x) as usize] = count > 0;
        }
    }
    Grown {
        x0,
        y0,
        w: gw,
        h: gh,
        bits,
    }
}

#[inline]
fn read_px(canvas: &Canvas, x: i32, y: i32) -> [u8; 4] {
    canvas.px(x as u32, y as u32)
}

/// Pixel `(x, y)` of an RGBA8 buffer `w` pixels wide.
#[inline]
pub(super) fn src_px(src: &[u8], w: i32, x: i32, y: i32) -> [u8; 4] {
    let idx = ((y * w + x) * 4) as usize;
    [src[idx], src[idx + 1], src[idx + 2], src[idx + 3]]
}

#[inline]
fn write_px(canvas: &mut Canvas, x: i32, y: i32, p: [u8; 4]) {
    let idx = ((y as u32 * canvas.width + x as u32) * 4) as usize;
    canvas.pixels_mut()[idx..idx + 4].copy_from_slice(&p);
}

/// Whether a fill started on `target` is over bare canvas, where only how
/// covered a pixel is matters, not its colour.
#[inline]
fn over_bare(target: [u8; 4]) -> bool {
    target[3] < 8
}

/// Whether a fill started on `target` floods into the pixel at `(x, y)`: as
/// [`matches_target`], but over bare canvas only a pixel no more than `tol`
/// more covered than `target` is clear. Paint past that is a line, and the
/// fill reaches into its soft edge through [`soft_edges`] instead.
#[inline]
fn is_clear(src: &[u8], w: i32, x: i32, y: i32, target: [u8; 4], tol: u8) -> bool {
    if over_bare(target) {
        return src_px(src, w, x, y)[3] <= target[3].saturating_add(tol);
    }
    matches_target(src, w, x, y, target, tol)
}

/// Whether the pixel at `(x, y)` is within `tol` of `target` on every
/// channel, or over bare canvas, at most half covered whatever its colour —
/// the rule the wand picks by. The bucket floods by [`is_clear`].
#[inline]
pub(super) fn matches_target(src: &[u8], w: i32, x: i32, y: i32, target: [u8; 4], tol: u8) -> bool {
    let p = src_px(src, w, x, y);
    let t = tol as i32;
    // Over transparent space, ignore RGB — only check alpha, and take a
    // stroke's anti-aliased edge along with the space beside it.
    if over_bare(target) {
        return p[3] <= SOFT_EDGE;
    }
    (p[0] as i32 - target[0] as i32).abs() <= t
        && (p[1] as i32 - target[1] as i32).abs() <= t
        && (p[2] as i32 - target[2] as i32).abs() <= t
        && (p[3] as i32 - target[3] as i32).abs() <= t
}

#[inline]
fn px_eq(a: [u8; 4], b: [u8; 4]) -> bool {
    a[0] == b[0] && a[1] == b[1] && a[2] == b[2] && a[3] == b[3]
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- The gap code as first written, one thread and per pixel: what the
    // faster one must match exactly. ---

    fn old_wall_distance(
        w: i32,
        h: i32,
        bbox: Bbox,
        reach: i32,
        pass: impl Fn(i32, i32) -> bool,
    ) -> Field {
        let (x0, y0) = ((bbox.0 - reach).max(0), (bbox.1 - reach).max(0));
        let (x1, y1) = ((bbox.2 + reach).min(w - 1), (bbox.3 + reach).min(h - 1));
        let (fw, fh) = ((x1 - x0 + 1) as usize, (y1 - y0 + 1) as usize);
        let n = fw.max(fh);
        let mut f = vec![0f64; n];
        let mut d = vec![0f64; n];
        let mut v = vec![0usize; n];
        let mut z = vec![0f64; n + 1];
        let mut dist = vec![0f32; fw * fh];
        for y in 0..fh {
            let cy = y0 + y as i32;
            for (x, fx) in f[..fw].iter_mut().enumerate() {
                let wall = !pass(x0 + x as i32, cy);
                *fx = if wall { 0.0 } else { FAR };
            }
            edt_line(&f[..fw], &mut d[..fw], &mut v, &mut z);
            for (o, &dx) in dist[y * fw..(y + 1) * fw].iter_mut().zip(&d[..fw]) {
                *o = dx as f32;
            }
        }
        for x in 0..fw {
            for (y, fy) in f[..fh].iter_mut().enumerate() {
                *fy = dist[y * fw + x] as f64;
            }
            edt_line(&f[..fh], &mut d[..fh], &mut v, &mut z);
            let cx = x0 + x as i32;
            let edge_x = (cx + 1).min(w - cx);
            for (y, &dy) in d[..fh].iter().enumerate() {
                let cy = y0 + y as i32;
                let edge = edge_x.min(cy + 1).min(h - cy) as f64;
                dist[y * fw + x] = dy.min(edge * edge) as f32;
            }
        }
        Field {
            x0,
            y0,
            w: fw as i32,
            h: fh as i32,
            reach,
            whole: x0 == 0 && y0 == 0 && x1 == w - 1 && y1 == h - 1,
            dist,
        }
    }

    fn old_gap_flood(
        field: &Field,
        plain: &[bool],
        cw: i32,
        ch: i32,
        seed: (i32, i32),
        gap: u8,
    ) -> (Vec<bool>, Bbox) {
        let (fx, fy, w, h) = (field.x0, field.y0, field.w, field.h);
        let dist = &field.dist[..];
        let at = |x: i32, y: i32| dist[(y * w + x) as usize];
        // On a pixel grid a gap an odd number of pixels wide has a centre pixel as
        // far out as the next even width's, so odd settings shut one pixel more.
        let half = gap.div_ceil(2) as f32;
        let open = half * half;
        let mut label: Vec<u8> = (0..h)
            .flat_map(|y| (0..w).map(move |x| ((y + fy) * cw + x + fx) as usize))
            .map(|i| if plain[i] { FREE } else { OUT })
            .collect();

        // Climb from the click to the top of its hill, so a click right beside a
        // line is judged by the open space it belongs to. Steepest ascent, and
        // across a level stretch when one blocks the way up.
        let seed = (seed.0 - fx, seed.1 - fy);
        let mut path = vec![seed];
        let mut seen: Vec<bool> = Vec::new();
        let mut flat: Vec<(i32, i32)> = Vec::new();
        let mut p = seed;
        loop {
            let best =
                neighbours(p.0, p.1, w, h)
                    .fold(p, |b, q| if at(q.0, q.1) > at(b.0, b.1) { q } else { b });
            if best != p {
                p = best;
                path.push(p);
                continue;
            }
            let level = at(p.0, p.1);
            if level > open {
                break;
            }
            if seen.is_empty() {
                seen = vec![false; (w * h) as usize];
            }
            flat.clear();
            let mut queue = VecDeque::from([p]);
            seen[(p.1 * w + p.0) as usize] = true;
            let mut up = None;
            while let Some(q) = queue.pop_front() {
                flat.push(q);
                for r in neighbours(q.0, q.1, w, h) {
                    let d = at(r.0, r.1);
                    if d > level {
                        up = up.or(Some(r));
                    } else if d == level && !seen[(r.1 * w + r.0) as usize] {
                        seen[(r.1 * w + r.0) as usize] = true;
                        queue.push_back(r);
                    }
                }
            }
            match up {
                Some(r) => {
                    p = r;
                    path.push(p);
                }
                None => break,
            }
        }

        if at(p.0, p.1) > open {
            let (core, _) = span_flood(w, h, p, |x, y| at(x, y) > open);
            for (l, _) in label.iter_mut().zip(&core).filter(|(_, &c)| c) {
                *l = OURS;
            }
        } else {
            // The hill never reaches open space: a shape smaller than the gap
            // itself. Its own top stands in, so it fills instead of vanishing.
            for &(x, y) in &flat {
                label[(y * w + x) as usize] = OURS;
            }
        }
        for &(x, y) in &path {
            label[(y * w + x) as usize] = OURS;
        }
        for (l, &d) in label.iter_mut().zip(dist) {
            if *l == FREE && d > open {
                *l = THEIRS;
            }
        }

        // Everything still free is band, no farther out than `open`, so its
        // squared distance — a whole number — indexes a bucket directly.
        let top = open as usize;
        let mut buckets: Vec<VecDeque<u32>> = vec![VecDeque::new(); top + 1];
        let claim = |label: &mut [u8], buckets: &mut [VecDeque<u32>], from: u8, x: i32, y: i32| {
            let mut highest = 0;
            for (a, b) in neighbours(x, y, w, h) {
                let i = (b * w + a) as usize;
                if label[i] == FREE {
                    label[i] = from;
                    let k = dist[i] as usize;
                    buckets[k].push_back(i as u32);
                    highest = highest.max(k);
                }
            }
            highest
        };
        // Gather the markers before any claim: a pixel claimed during this pass
        // must wait its turn in the buckets, or labels would creep along the band
        // in scan order instead of by distance.
        let markers: Vec<(i32, i32)> = (0..h)
            .flat_map(|y| (0..w).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                matches!(label[(y * w + x) as usize], OURS | THEIRS)
                    && neighbours(x, y, w, h).any(|(a, b)| label[(b * w + a) as usize] == FREE)
            })
            .collect();
        for (x, y) in markers {
            let l = label[(y * w + x) as usize];
            claim(&mut label, &mut buckets, l, x, y);
        }
        let mut cur = top;
        loop {
            while cur > 0 && buckets[cur].is_empty() {
                cur -= 1;
            }
            let Some(i) = buckets[cur].pop_front() else {
                break;
            };
            let (x, y) = (i as i32 % w, i as i32 / w);
            let l = label[i as usize];
            // A spot that rises again past a dip is reached from below, so the
            // flood may have to step back up a level.
            cur = cur.max(claim(&mut label, &mut buckets, l, x, y));
        }

        let (mut x0, mut y0, mut x1, mut y1) = (cw, ch, -1, -1);
        let mut fill = vec![false; (cw * ch) as usize];
        for y in 0..h {
            for x in 0..w {
                if label[(y * w + x) as usize] == OURS {
                    let (x, y) = (x + fx, y + fy);
                    fill[(y * cw + x) as usize] = true;
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x);
                    y1 = y1.max(y);
                }
            }
        }
        (fill, (x0, y0, x1, y1))
    }

    /// A small xorshift, so the random scenes are the same every run.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }

        fn below(&mut self, n: u32) -> u32 {
            (self.next() % n as u64) as u32
        }
    }

    /// The threaded wall distance and the band-side watershed against the
    /// first ones, over random broken line art, presses and gaps — including
    /// fields big enough to be split between threads.
    #[test]
    fn the_fast_gap_matches_the_first_one_exactly() {
        let mut rng = Rng(0xD1B5_4A32_D192_ED03);
        for round in 0..40 {
            let (w, h) = if round % 10 == 9 {
                (900 + rng.below(300) as i32, 700 + rng.below(200) as i32)
            } else {
                (20 + rng.below(90) as i32, 12 + rng.below(70) as i32)
            };
            let mut wall = vec![false; (w * h) as usize];
            for _ in 0..8 + rng.below(10) {
                let (cx, cy) = (rng.below(w as u32) as i32, rng.below(h as u32) as i32);
                let r = 3 + rng.below((w.min(h) / 2).max(4) as u32) as i32;
                for k in 0..(r * 8) {
                    let t = k as f32 / (r * 8) as f32 * std::f32::consts::TAU;
                    let (x, y) = ((cx as f32 + r as f32 * t.cos()) as i32, (cy as f32 + r as f32 * t.sin()) as i32);
                    // Broken here and there, so gaps have something to shut.
                    if rng.below(17) != 0 && x >= 0 && y >= 0 && x < w && y < h {
                        wall[(y * w + x) as usize] = true;
                    }
                }
            }
            let pass = |x: i32, y: i32| !wall[(y * w + x) as usize];
            for _ in 0..3 {
                let seed = (rng.below(w as u32) as i32, rng.below(h as u32) as i32);
                if !pass(seed.0, seed.1) {
                    continue;
                }
                let (plain, pbox) = span_flood(w, h, seed, pass);
                let gap = [1u8, 2, 3, 6, 9, 20][rng.below(6) as usize];
                let reach = ((gap.div_ceil(2) as u32 + 1).next_power_of_two().max(16)) as i32;
                let new = wall_distance(w, h, pbox, reach, pass);
                let old = old_wall_distance(w, h, pbox, reach, pass);
                assert_eq!((new.x0, new.y0, new.w, new.h, new.whole), (old.x0, old.y0, old.w, old.h, old.whole));
                assert!(new.dist == old.dist, "round {round}: the fields differ");
                assert_eq!(
                    gap_flood(&new, &plain, w, h, seed, gap),
                    old_gap_flood(&old, &plain, w, h, seed, gap),
                    "round {round}, {w}x{h}, seed {seed:?}, gap {gap}"
                );
            }
        }
    }


    const RED: [u8; 4] = [255, 0, 0, 255];

    /// A 40x40 canvas with two black squares drawn as 1px outlines: one
    /// closed, x 5..=15, and one with a 2px break in its top edge, x 22..=32.
    fn two_boxes() -> Canvas {
        let mut c = Canvas::new(40, 40);
        let black = [0, 0, 0, 255];
        for (x0, gap) in [(5, false), (22, true)] {
            for i in 0..=10 {
                let top_open = gap && (4..6).contains(&i);
                if !top_open {
                    write_px(&mut c, x0 + i, 10, black);
                }
                write_px(&mut c, x0 + i, 20, black);
                write_px(&mut c, x0, 10 + i, black);
                write_px(&mut c, x0 + 10, 10 + i, black);
            }
        }
        c
    }

    /// A lasso box from `(x0, y0)` to `(x1, y1)`, fully covered.
    fn lasso_box(x0: u32, y0: u32, x1: u32, y1: u32) -> Mask {
        let (w, h) = (x1 - x0, y1 - y0);
        Mask { x: x0, y: y0, w, h, cov: vec![255; (w * h) as usize] }
    }

    #[test]
    fn enclose_fills_only_what_the_lines_shut_in() {
        let mut c = two_boxes();
        let pre = c.pixels().into_owned();
        // Round both boxes, with room to spare.
        let lasso = lasso_box(1, 3, 38, 30);
        assert!(enclose_fill(&mut c, &pre, None, &lasso, &opts(0), false, None).is_some());
        assert!(filled_at(&c, 10, 15), "the closed box fills");
        assert!(!filled_at(&c, 27, 15), "the open one leaks to outside, so stays bare");
        assert!(!filled_at(&c, 2, 5), "between the drawing and the lasso stays bare");
        assert_eq!(read_px(&c, 5, 10), [0, 0, 0, 255], "the lines are left alone");

        // With the gap shut, the broken box fills too, and still not round it.
        let mut c = two_boxes();
        let o = FillOptions { gap: 4, ..opts(0) };
        enclose_fill(&mut c, &pre, None, &lasso, &o, false, None);
        assert!(filled_at(&c, 10, 15) && filled_at(&c, 27, 15));
        assert!(!filled_at(&c, 2, 5) && !filled_at(&c, 27, 5));
    }

    /// Two strokes across a corner make a shape with the canvas's edges.
    #[test]
    fn enclose_counts_the_canvas_edge_as_a_line() {
        let corner = || {
            let mut c = Canvas::new(40, 40);
            for i in 0..=12 {
                write_px(&mut c, 12, i, [0, 0, 0, 255]);
                write_px(&mut c, i, 12, [0, 0, 0, 255]);
            }
            c
        };
        let mut c = corner();
        let pre = c.pixels().into_owned();
        assert!(enclose_fill(&mut c, &pre, None, &lasso_box(0, 0, 25, 25), &opts(0), false, None).is_some());
        assert!(filled_at(&c, 0, 0) && filled_at(&c, 5, 5), "the corner shape, up to the edge");
        assert!(!filled_at(&c, 20, 20), "round it, open to the rest of the canvas");

        // Round the whole canvas, the frame shuts the background in too.
        let mut c = corner();
        enclose_fill(&mut c, &pre, None, &lasso_box(0, 0, 40, 40), &opts(0), false, None);
        assert!(filled_at(&c, 5, 5) && filled_at(&c, 30, 30));
    }

    #[test]
    fn enclose_leaves_a_shape_the_lasso_cuts_through() {
        let mut c = two_boxes();
        let pre = c.pixels().into_owned();
        // Through the middle of the closed box.
        let lasso = lasso_box(1, 3, 10, 30);
        assert!(enclose_fill(&mut c, &pre, None, &lasso, &opts(0), false, None).is_none());
        assert!(!filled_at(&c, 7, 15));
    }

    #[test]
    fn enclose_reads_another_layer_s_lines_and_keeps_to_the_selection() {
        let lines = two_boxes();
        let mut c = Canvas::new(40, 40);
        let pre = c.pixels().into_owned();
        let lasso = lasso_box(1, 3, 38, 30);
        let clip = lasso_box(0, 0, 10, 40);
        let src = lines.pixels().into_owned();
        enclose_fill(&mut c, &pre, Some(&src), &lasso, &opts(0), false, Some(&clip));
        assert!(filled_at(&c, 7, 15), "inside the box and the selection");
        assert!(!filled_at(&c, 12, 15), "inside the box, outside the selection");
    }

    #[test]
    fn a_fill_behind_keeps_the_lines_and_fills_round_them() {
        let mut c = Canvas::new(16, 16);
        write_px(&mut c, 3, 3, [0, 0, 0, 255]);
        write_px(&mut c, 4, 3, [0, 0, 0, 128]);
        let all = lasso_box(0, 0, 16, 16);
        assert!(fill_masked(&mut c, &all, RED, 1.0, false, true, Grain::NONE));
        assert_eq!(read_px(&c, 3, 3), [0, 0, 0, 255], "solid line untouched");
        assert_eq!(read_px(&c, 0, 0), RED, "bare pixels fill");
        let soft = read_px(&c, 4, 3);
        assert_eq!(soft[3], 255, "a soft edge gets the fill behind it");
        assert!(soft[0] > 100 && soft[0] < 160, "half line, half fill: {soft:?}");

        // An alpha lock forbids the only thing behind does.
        let mut c = Canvas::new(16, 16);
        write_px(&mut c, 4, 3, [0, 0, 0, 128]);
        fill_masked(&mut c, &all, RED, 1.0, true, true, Grain::NONE);
        assert_eq!(read_px(&c, 4, 3), [0, 0, 0, 128]);
        assert_eq!(read_px(&c, 0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn masks_intersect_by_coverage() {
        let a = lasso_box(0, 0, 10, 10);
        let b = Mask { x: 5, y: 5, w: 10, h: 10, cov: vec![128; 100] };
        let m = a.intersect(&b).expect("they overlap");
        assert_eq!((m.x, m.y, m.w, m.h), (5, 5, 5, 5));
        assert_eq!(m.at(6, 6), 128);
        assert!(a.intersect(&lasso_box(20, 20, 30, 30)).is_none());
    }

    fn grain(amount: f32) -> Grain {
        Grain { amount, ..Grain::NONE }
    }

    fn alphas(c: &Canvas) -> Vec<u8> {
        c.pixels().chunks_exact(4).map(|p| p[3]).collect()
    }

    /// Mean step between horizontal neighbours: low for a coarse tooth.
    fn roughness(a: &[u8], w: usize) -> f32 {
        let steps = a.chunks_exact(w).flat_map(|row| row.windows(2).map(|p| p[0].abs_diff(p[1]) as f32));
        let n = (a.len() - a.len() / w) as f32;
        steps.sum::<f32>() / n
    }

    fn spread(a: &[u8]) -> f32 {
        let mean = a.iter().map(|&v| v as f32).sum::<f32>() / a.len() as f32;
        (a.iter().map(|&v| (v as f32 - mean).powi(2)).sum::<f32>() / a.len() as f32).sqrt()
    }

    #[test]
    fn grain_lets_the_paper_show_through_the_fill() {
        let mut c = Canvas::new(64, 64);
        flood(&mut c, None, 10, 10, FillOptions { grain: grain(0.8), ..opts(0) });
        let a = alphas(&c);
        let (lo, hi) = (*a.iter().min().unwrap(), *a.iter().max().unwrap());
        assert!(lo < 120 && hi > 230, "specks from bare-ish to solid: {lo}..{hi}");
        assert!(lo as f32 >= 255.0 * 0.2 - 1.0, "no deeper than 1 - amount: {lo}");
        for p in c.pixels().chunks_exact(4) {
            assert_eq!(p[..3], RED[..3], "grain thins the fill, never its colour");
        }
        // Halfway, half as deep.
        let mut half = Canvas::new(64, 64);
        flood(&mut half, None, 10, 10, FillOptions { grain: grain(0.4), ..opts(0) });
        let h = alphas(&half);
        assert!(*h.iter().min().unwrap() as f32 >= 255.0 * 0.6 - 1.0);
        assert!(spread(&h) < spread(&a));
    }

    /// At size 1 with no offset a fill's specks are the Pencil-5 paper's
    /// texels, where that pencil's dabs read them, so the two line up.
    #[test]
    fn grain_at_size_one_lines_up_with_pencil_5s_paper() {
        let brush = crate::tools::krita::KritaPreset::Pencil5Tilted.brush();
        let paper = brush.texture.as_ref().unwrap();
        let mut c = Canvas::new(48, 48);
        flood(&mut c, None, 0, 0, FillOptions { grain: grain(1.0), ..opts(0) });
        for y in 0..48 {
            for x in 0..48 {
                let (a, t) = (read_px(&c, x, y)[3] as i32, paper.at(x, y) as i32);
                assert!((a - t).abs() <= 1, "({x}, {y}): alpha {a}, paper {t}");
            }
        }
    }

    /// The paper belongs to the canvas, not to the gesture: every way of
    /// filling the same pixels gives the same specks.
    #[test]
    fn every_fill_lands_on_the_same_paper() {
        let g = Grain { amount: 0.9, size: 1.7, contrast: 1.5, offset: (3, -7) };
        let o = FillOptions { grain: g, ..opts(0) };
        let mut bucket = Canvas::new(40, 40);
        flood(&mut bucket, None, 20, 20, o);

        let mut masked = Canvas::new(40, 40);
        fill_masked(&mut masked, &lasso_box(0, 0, 40, 40), RED, 1.0, false, false, g);
        assert!(masked.pixels() == bucket.pixels(), "lasso fill vs bucket");

        // A lasso round the bare canvas: the frame shuts it all in.
        let mut enclosed = Canvas::new(40, 40);
        let pre = enclosed.pixels().into_owned();
        enclose_fill(&mut enclosed, &pre, None, &lasso_box(0, 0, 40, 40), &o, false, None);
        assert!(enclosed.pixels() == bucket.pixels(), "enclose vs bucket");

        let mut behind = Canvas::new(40, 40);
        fill_masked(&mut behind, &lasso_box(0, 0, 40, 40), RED, 1.0, false, true, g);
        assert!(behind.pixels() == bucket.pixels(), "behind, on bare paper");

        // Across a drag, re-applying puts the same paper back.
        let pre = vec![0u8; 40 * 40 * 4];
        let mut dragged = Canvas::new(40, 40);
        let mut s = FillSession::new(&pre, (40, 40), (20, 20), &o, None, None).unwrap();
        s.apply(&mut dragged, &pre, 0, 3);
        s.apply(&mut dragged, &pre, 0, 0);
        assert!(dragged.pixels() == bucket.pixels(), "after an expand and back");
    }

    #[test]
    fn grain_under_an_alpha_lock_mottles_the_colour_and_keeps_the_alpha() {
        let blue = [0, 0, 255, 255];
        let mut c = Canvas::new(32, 32);
        for px in c.pixels_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&blue);
        }
        fill_masked(&mut c, &lasso_box(0, 0, 32, 32), RED, 1.0, true, false, grain(1.0));
        let reds: Vec<u8> = c.pixels().chunks_exact(4).map(|p| p[0]).collect();
        assert!(c.pixels().chunks_exact(4).all(|p| p[3] == 255), "alpha kept");
        assert!(spread(&reds) > 10.0, "the old blue shows through the specks");
    }

    #[test]
    fn grain_size_and_contrast_shape_the_tooth() {
        let fill = |g: Grain| {
            let mut c = Canvas::new(96, 96);
            fill_masked(&mut c, &lasso_box(0, 0, 96, 96), RED, 1.0, false, false, g);
            alphas(&c)
        };
        let plain = fill(grain(0.7));
        let big = fill(Grain { size: 4.0, ..grain(0.7) });
        let hard = fill(Grain { contrast: 2.5, ..grain(0.7) });
        let soft = fill(Grain { contrast: 0.4, ..grain(0.7) });
        assert!(roughness(&big, 96) < roughness(&plain, 96) * 0.6, "bigger tooth, smoother steps");
        assert!(spread(&hard) > spread(&plain) * 1.2, "harder tooth");
        assert!(spread(&soft) < spread(&plain) * 0.7, "softer tooth");
    }

    #[test]
    fn boiling_gives_each_drawing_its_own_patch_of_paper() {
        let g = grain(1.0);
        assert_eq!(g.boiled(7), g.boiled(7), "the same drawing, the same patch");
        assert_ne!(g.boiled(7).offset, g.boiled(8).offset);
        let fill = |g: Grain| {
            let mut c = Canvas::new(32, 32);
            fill_masked(&mut c, &lasso_box(0, 0, 32, 32), RED, 1.0, false, false, g);
            c.into_pixels()
        };
        assert!(fill(g.boiled(7)) != fill(g.boiled(8)));
        assert!(fill(g.boiled(7)) == fill(g.boiled(7)));
    }

    #[test]
    fn no_grain_is_flat_colour() {
        assert!(grain(0.0).tooth().is_none());
        let mut c = Canvas::new(16, 16);
        fill_masked(&mut c, &lasso_box(0, 0, 16, 16), RED, 1.0, false, false, grain(0.0));
        assert!(c.pixels().chunks_exact(4).all(|p| p == RED));
    }

    fn opts(expand: u8) -> FillOptions {
        FillOptions {
            tolerance: 24,
            color: RED,
            expand,
            gap: 0,
            alpha_lock: false,
            opacity: 1.0,
            grain: Grain::NONE,
        }
    }

    /// 16x16 transparent canvas with an opaque black wall down column 5.
    fn walled() -> Canvas {
        let mut c = Canvas::new(16, 16);
        for y in 0..16 {
            write_px(&mut c, 5, y, [0, 0, 0, 255]);
        }
        c
    }

    fn filled_at(c: &Canvas, x: i32, y: i32) -> bool {
        read_px(c, x, y) == RED
    }

    #[test]
    fn boundary_layer_walls_the_fill() {
        let boundary = walled();
        let mut target = Canvas::new(16, 16);
        flood(&mut target, Some(&boundary), 2, 8, opts(0));

        for y in 0..16 {
            for x in 0..16 {
                let want = x < 5;
                assert_eq!(
                    filled_at(&target, x, y),
                    want,
                    "pixel ({x},{y}) should {}be filled",
                    if want { "" } else { "not " }
                );
            }
        }
    }

    #[test]
    fn no_boundary_floods_everything() {
        let mut target = Canvas::new(16, 16);
        flood(&mut target, None, 2, 8, opts(0));
        for y in 0..16 {
            for x in 0..16 {
                assert!(filled_at(&target, x, y), "pixel ({x},{y}) should be filled");
            }
        }
    }

    #[test]
    fn boundary_dimensions_must_match() {
        let boundary = Canvas::new(8, 8);
        let mut target = Canvas::new(16, 16);
        flood(&mut target, Some(&boundary), 2, 8, opts(0));
        assert!(!filled_at(&target, 2, 8), "mismatched boundary must no-op");
    }

    #[test]
    fn expand_grows_region_under_the_wall() {
        let boundary = walled();
        let mut target = Canvas::new(16, 16);
        flood(&mut target, Some(&boundary), 2, 8, opts(2));

        // The fill now reaches into and past the wall columns.
        assert!(filled_at(&target, 5, 8), "expand should reach the wall");
        assert!(
            filled_at(&target, 6, 8),
            "expand should tuck under the wall"
        );
        // But only by the expand radius.
        assert!(!filled_at(&target, 7, 8), "expand must stop at radius 2");
    }

    #[test]
    fn expand_clamps_to_canvas_edges() {
        let boundary = walled();
        let mut target = Canvas::new(16, 16);
        // Must not panic or wrap rows when the region touches the border.
        flood(&mut target, Some(&boundary), 0, 0, opts(8));
        assert!(filled_at(&target, 0, 15), "left column stays filled");
        assert!(
            !filled_at(&target, 15, 8),
            "no wrap past the wall to the far edge"
        );
    }

    #[test]
    fn expand_zero_matches_unexpanded() {
        let boundary = walled();
        let mut a = Canvas::new(16, 16);
        let mut b = Canvas::new(16, 16);
        flood(&mut a, Some(&boundary), 2, 8, opts(0));
        flood(&mut b, Some(&boundary), 2, 8, opts(0));
        assert_eq!(a.pixels(), b.pixels());
    }

    #[test]
    fn same_colour_refill_is_a_noop_without_boundary() {
        let mut target = Canvas::new(4, 4);
        for y in 0..4 {
            for x in 0..4 {
                write_px(&mut target, x, y, RED);
            }
        }
        target.dirty = None;
        flood(&mut target, None, 1, 1, opts(0));
        assert!(target.dirty.is_none(), "no-op fill must not dirty the cell");
    }

    /// Left half of a 16x16 canvas selected at coverage `k`.
    fn left_half(k: u8) -> Mask {
        Mask {
            x: 0,
            y: 0,
            w: 8,
            h: 16,
            cov: vec![k; 8 * 16],
        }
    }

    #[test]
    fn an_alpha_locked_fill_recolours_only_what_is_painted() {
        // Same-layer bucket: a translucent grey blob in an empty canvas.
        let mut target = Canvas::new(16, 16);
        for y in 4..8 {
            for x in 4..8 {
                write_px(&mut target, x, y, [90, 90, 90, 100]);
            }
        }
        let o = FillOptions {
            alpha_lock: true,
            ..opts(0)
        };
        flood(&mut target, None, 5, 5, o);
        assert_eq!(read_px(&target, 5, 5), [255, 0, 0, 100], "recoloured, alpha kept");
        // Clicking the empty canvas around it fills nothing.
        flood(&mut target, None, 0, 0, o);
        assert_eq!(read_px(&target, 0, 0)[3], 0);
        // Fill selection obeys it too.
        let mut t2 = Canvas::new(16, 16);
        write_px(&mut t2, 2, 2, [90, 90, 90, 60]);
        assert!(fill_masked(&mut t2, &left_half(255), RED, 1.0, true, false, Grain::NONE));
        assert_eq!(read_px(&t2, 2, 2), [255, 0, 0, 60]);
        assert_eq!(read_px(&t2, 3, 3)[3], 0);
    }

    #[test]
    fn a_selection_holds_the_fill_inside_it() {
        let mut target = Canvas::new(16, 16);
        flood_clipped(&mut target, None, 2, 8, opts(0), Some(&left_half(255)));
        assert!(filled_at(&target, 7, 3));
        assert!(!filled_at(&target, 8, 3), "past the selection edge");
        assert_eq!(read_px(&target, 12, 3)[3], 0);
    }

    #[test]
    fn a_click_outside_the_selection_fills_nothing() {
        let mut target = Canvas::new(16, 16);
        target.dirty = None;
        flood_clipped(&mut target, None, 12, 8, opts(0), Some(&left_half(255)));
        assert!(target.pixels().iter().all(|&b| b == 0));
        assert!(target.dirty.is_none());
    }

    #[test]
    fn a_feathered_selection_blends_the_fill() {
        let mut target = Canvas::new(16, 16);
        flood_clipped(&mut target, None, 2, 8, opts(0), Some(&left_half(128)));
        let p = read_px(&target, 3, 3);
        assert!((p[3] as i32 - 128).abs() <= 1, "alpha {}", p[3]);
        assert_eq!(&p[..3], &RED[..3], "colour stays the fill's own");
    }

    #[test]
    fn fill_selection_paints_only_the_mask() {
        let mut target = Canvas::new(16, 16);
        assert!(fill_masked(&mut target, &left_half(255), RED, 1.0, false, false, Grain::NONE));
        assert!(filled_at(&target, 0, 0) && filled_at(&target, 7, 15));
        assert_eq!(read_px(&target, 8, 0)[3], 0);
    }

    // --- Opacity ---

    const BLUE: [u8; 4] = [0, 0, 255, 255];

    fn half(expand: u8) -> FillOptions {
        FillOptions {
            opacity: 0.5,
            ..opts(expand)
        }
    }

    fn solid(w: u32, h: u32, rgba: [u8; 4]) -> Canvas {
        let mut c = Canvas::new(w, h);
        for px in c.pixels_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&rgba);
        }
        c
    }

    fn near(a: [u8; 4], b: [u8; 4]) -> bool {
        a.iter().zip(&b).all(|(&x, &y)| (x as i32 - y as i32).abs() <= 1)
    }

    #[test]
    fn a_half_opacity_fill_goes_on_over_what_is_there() {
        // Bare canvas: the fill's own colour at half alpha.
        let mut bare = Canvas::new(16, 16);
        flood(&mut bare, None, 2, 8, half(0));
        assert!(near(read_px(&bare, 2, 8), [255, 0, 0, 128]), "{:?}", read_px(&bare, 2, 8));
        // Opaque blue, walled by lines on another layer: half-way and still
        // opaque, as an Ink stroke at 0.5 lands.
        let mut blue = solid(16, 16, BLUE);
        flood(&mut blue, Some(&walled()), 2, 8, half(0));
        assert!(near(read_px(&blue, 2, 8), [128, 0, 128, 255]), "{:?}", read_px(&blue, 2, 8));
        assert_eq!(read_px(&blue, 8, 8), BLUE, "past the wall");
    }

    #[test]
    fn an_alpha_locked_half_fill_moves_the_colour_half_way() {
        let mut target = Canvas::new(16, 16);
        for y in 4..8 {
            for x in 4..8 {
                write_px(&mut target, x, y, [0, 0, 255, 100]);
            }
        }
        let o = FillOptions {
            alpha_lock: true,
            ..half(0)
        };
        flood(&mut target, None, 5, 5, o);
        assert_eq!(read_px(&target, 5, 5), [128, 0, 128, 100]);
        flood(&mut target, None, 0, 0, o);
        assert_eq!(read_px(&target, 0, 0)[3], 0, "bare stays bare");
    }

    #[test]
    fn a_half_opacity_drag_never_builds_up() {
        let b = lines(64, 64, box_outline(16, 16, 48, 48, 30, 4));
        let mut canvas = solid(64, 64, BLUE);
        let pre = canvas.pixels().into_owned();
        let o = half(0);
        let mut s = FillSession::new(&pre, (64, 64), (32, 32), &o, Some(b.clone()), None).unwrap();
        for (gap, expand) in [(0, 0), (4, 0), (4, 3), (4, 0), (4, 0)] {
            s.apply(&mut canvas, &pre, gap, expand).unwrap();
            let mut fresh = solid(64, 64, BLUE);
            flood(&mut fresh, Some(&b), 32, 32, FillOptions { gap, expand, ..o });
            assert!(canvas.pixels() == fresh.pixels(), "gap {gap}, expand {expand}");
        }
        assert!(near(read_px(&canvas, 32, 32), [128, 0, 128, 255]));
        s.revert(&mut canvas, &pre).unwrap();
        assert!(canvas.pixels() == pre);
    }

    #[test]
    fn a_zero_opacity_fill_does_nothing() {
        let mut canvas = Canvas::new(8, 8);
        let pre = canvas.pixels().into_owned();
        let o = FillOptions {
            opacity: 0.0,
            ..opts(0)
        };
        let mut s = FillSession::new(&pre, (8, 8), (1, 1), &o, None, None).unwrap();
        assert!(s.apply(&mut canvas, &pre, 0, 2).is_none());
        assert!(s.touched().is_none());
        assert!(canvas.pixels() == pre);
    }

    #[test]
    fn fill_selection_takes_the_opacity_too() {
        let mut target = Canvas::new(16, 16);
        assert!(fill_masked(&mut target, &left_half(255), RED, 0.5, false, false, Grain::NONE));
        assert!(near(read_px(&target, 3, 3), [255, 0, 0, 128]), "{:?}", read_px(&target, 3, 3));
        assert_eq!(read_px(&target, 8, 3)[3], 0);
        // A feathered edge and the opacity multiply.
        let mut soft = Canvas::new(16, 16);
        fill_masked(&mut soft, &left_half(128), RED, 0.5, false, false, Grain::NONE);
        assert!(near(read_px(&soft, 3, 3), [255, 0, 0, 64]), "{:?}", read_px(&soft, 3, 3));
        // The bucket held to the same selection lands the same.
        let mut clipped = Canvas::new(16, 16);
        flood_clipped(&mut clipped, None, 2, 8, half(0), Some(&left_half(128)));
        assert_eq!(read_px(&clipped, 3, 3), read_px(&soft, 3, 3));
    }

    // --- Gap closing ---

    const INK: [u8; 4] = [0, 0, 0, 255];

    /// A `w`×`h` line layer with opaque ink wherever `wall` says.
    fn lines(w: u32, h: u32, wall: impl Fn(i32, i32) -> bool) -> Canvas {
        let mut c = Canvas::new(w, h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                if wall(x, y) {
                    write_px(&mut c, x, y, INK);
                }
            }
        }
        c
    }

    /// A fresh paint layer filled from `(x, y)` against `boundary`.
    fn fill_on(boundary: &Canvas, x: i32, y: i32, gap: u8, expand: u8) -> Canvas {
        let mut target = Canvas::new(boundary.width, boundary.height);
        let o = FillOptions {
            gap,
            ..opts(expand)
        };
        flood(&mut target, Some(boundary), x, y, o);
        target
    }

    fn count_filled(c: &Canvas) -> usize {
        c.pixels().chunks_exact(4).filter(|p| *p == RED).count()
    }

    /// 1-px outline of the box `x0..=x1` × `y0..=y1`, its top edge broken by a
    /// hole `hole` pixels wide starting at `hole_x`.
    fn box_outline(
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        hole_x: i32,
        hole: i32,
    ) -> impl Fn(i32, i32) -> bool {
        move |x, y| {
            let edge = ((x == x0 || x == x1) && (y0..=y1).contains(&y))
                || ((y == y0 || y == y1) && (x0..=x1).contains(&x));
            let in_hole = y == y0 && x >= hole_x && x < hole_x + hole;
            edge && !in_hole
        }
    }

    fn seg_dist(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let t = (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / (dx * dx + dy * dy)).clamp(0.0, 1.0);
        (p.0 - a.0 - t * dx).hypot(p.1 - a.1 - t * dy)
    }

    /// Anti-aliased ring of radius 20 round (32, 32): the core is solid and the
    /// rim fades, so the walls the flood sees are ragged.
    fn soft_ring() -> Canvas {
        let mut c = Canvas::new(64, 64);
        for y in 0..64 {
            for x in 0..64 {
                let d = ((x - 32) as f32).hypot((y - 32) as f32);
                let cov = (1.8 - (d - 20.0).abs()).clamp(0.0, 1.0);
                if cov > 0.0 {
                    write_px(&mut c, x, y, [0, 0, 0, (cov * 255.0) as u8]);
                }
            }
        }
        c
    }

    /// A `w`×`h` line layer of grainy pencil, `offset` being each pixel's
    /// signed distance from the middle of a line: about 80% covered at
    /// most, fading over 4 px each side, and thinned by a hash of the
    /// pixel to as little as a third — so pixels under half covered run
    /// right through it, as through a grainy pencil line.
    fn grainy_lines(w: u32, h: u32, offset: impl Fn(i32, i32) -> f32) -> Canvas {
        let mut c = Canvas::new(w, h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let body = (1.0 - offset(x, y).abs() / 4.0).clamp(0.0, 1.0);
                if body > 0.0 {
                    let mut k = ((x as u64) << 32) | y as u64;
                    k = (k ^ (k >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
                    k = (k ^ (k >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
                    let n = ((k ^ (k >> 31)) & 0xFFFF) as f32 / 65535.0;
                    let a = 0.8 * body * (0.35 + 0.65 * n);
                    write_px(&mut c, x, y, [40, 40, 40, (a * 255.0) as u8]);
                }
            }
        }
        c
    }

    /// A grainy ring of radius 20 round (32, 32).
    fn grainy_ring() -> Canvas {
        grainy_lines(64, 64, |x, y| ((x - 32) as f32).hypot((y - 32) as f32) - 20.0)
    }

    /// What a press at `seed` on `c` itself would have filled when anything
    /// at most half covered let it through.
    fn half_covered_flood(c: &Canvas, seed: (i32, i32)) -> Vec<bool> {
        let (px, w) = (c.pixels(), c.width as i32);
        span_flood(w, c.height as i32, seed, |x, y| matches_target(&px, w, x, y, [0; 4], 24)).0
    }

    #[test]
    fn a_grainy_line_holds_the_fill() {
        let b = grainy_ring();
        assert!(half_covered_flood(&b, (32, 32))[0], "the ring is porous at half covered");
        for gap in [0, 4] {
            let out = fill_on(&b, 32, 32, gap, 0);
            for y in 0..64 {
                for x in 0..64 {
                    let d = ((x - 32) as f32).hypot((y - 32) as f32);
                    if d < 17.0 {
                        assert!(filled_at(&out, x, y), "gap {gap}: ({x}, {y}) inside, up to the line");
                    } else if d > 22.0 {
                        assert!(!filled_at(&out, x, y), "gap {gap}: ({x}, {y}) past the line");
                    }
                }
            }
        }
    }

    #[test]
    fn a_grainy_line_holds_a_fill_on_its_own_layer_too() {
        let mut c = grainy_ring();
        let pre = c.pixels().into_owned();
        flood(&mut c, None, 32, 32, opts(0));
        assert!(filled_at(&c, 32, 32));
        assert_eq!(&c.pixels()[..4], &pre[..4], "the corner stays bare");
        // The far side of the line keeps its own pixels.
        for y in 0..64 {
            for x in 0..64 {
                if ((x - 32) as f32).hypot((y - 32) as f32) > 22.0 {
                    assert_eq!(read_px(&c, x, y), src_px(&pre, 64, x, y), "({x}, {y})");
                }
            }
        }
    }

    /// Where a flood through everything at most half covered stayed inside
    /// its lines, a fill takes exactly what it took.
    #[test]
    fn a_line_with_no_holes_fills_as_it_always_did() {
        let box_aa = {
            let mut c = Canvas::new(48, 48);
            for y in 0..48 {
                for x in 0..48 {
                    let d = (x - 24i32).abs().max((y - 24i32).abs()) as f32;
                    let cov = (2.2 - (d - 15.0).abs()).clamp(0.0, 1.0);
                    if cov > 0.0 {
                        write_px(&mut c, x, y, [0, 0, 0, (cov * 255.0) as u8]);
                    }
                }
            }
            c
        };
        for (c, seed) in [(soft_ring(), (32, 32)), (soft_ring(), (2, 2)), (box_aa.clone(), (24, 24)), (box_aa, (1, 40))] {
            let want = half_covered_flood(&c, seed);
            for boundary in [None, Some(&c)] {
                let mut out = if boundary.is_some() { Canvas::new(c.width, c.height) } else { c.clone() };
                flood(&mut out, boundary, seed.0, seed.1, opts(0));
                let got: Vec<bool> = out.pixels().chunks_exact(4).map(|p| p == RED).collect();
                assert_eq!(got, want, "seed {seed:?}, own layer {}", boundary.is_none());
            }
        }
    }

    #[test]
    fn the_rim_is_every_pixel_beside_the_fill() {
        let (w, h) = (37, 23);
        let mut seed = 0x2545_F491_4F6C_DD1Du64;
        for _ in 0..40 {
            let mask: Vec<bool> = (0..w * h)
                .map(|_| {
                    seed ^= seed << 13;
                    seed ^= seed >> 7;
                    seed ^= seed << 17;
                    seed % 3 == 0
                })
                .collect();
            let at = |x: i32, y: i32| mask[(y * w + x) as usize];
            let Some(bbox) = (0..w * h).filter(|&i| mask[i as usize]).fold(None, |b: Option<Bbox>, i| {
                let (x, y) = (i % w, i / w);
                Some(b.map_or((x, y, x, y), |b| (b.0.min(x), b.1.min(y), b.2.max(x), b.3.max(y))))
            }) else {
                continue;
            };
            let mut got = rim(bytemuck::cast_slice(&mask), 1, w, h, bbox);
            got.sort_unstable();
            got.dedup();
            let want: Vec<u32> = (0..w * h)
                .filter(|&i| {
                    let (x, y) = (i % w, i / w);
                    !at(x, y) && neighbours(x, y, w, h).any(|(a, b)| at(a, b))
                })
                .map(|i| i as u32)
                .collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn enclose_fills_inside_a_grainy_line() {
        let mut c = grainy_ring();
        let pre = c.pixels().into_owned();
        assert!(enclose_fill(&mut c, &pre, None, &lasso_box(2, 2, 62, 62), &opts(0), false, None).is_some());
        assert!(filled_at(&c, 32, 32), "the ring shuts its middle in");
        assert_eq!(read_px(&c, 4, 4)[3], 0, "between the ring and the lasso stays bare");
    }

    #[test]
    fn closed_shapes_fill_the_same_at_any_gap() {
        let ring = |x: i32, y: i32| (((x - 32) as f32).hypot((y - 32) as f32) - 20.0).abs() <= 1.0;
        let tri = |x: i32, y: i32| {
            let p = (x as f32, y as f32);
            let (a, b, c) = ((8.0, 56.0), (56.0, 56.0), (18.0, 6.0));
            seg_dist(p, a, b)
                .min(seg_dist(p, b, c))
                .min(seg_dist(p, c, a))
                <= 1.0
        };
        // An L-shaped room: everything in the box but the L is ink.
        let l_room = |x: i32, y: i32| {
            let in_box = (8..=56).contains(&x) && (8..=56).contains(&y);
            let in_l = ((9..=31).contains(&x) && (9..=55).contains(&y))
                || ((9..=55).contains(&x) && (33..=55).contains(&y));
            in_box && !in_l
        };
        let shapes = [
            ("ring", lines(64, 64, ring), (32, 32)),
            (
                "box",
                lines(64, 64, box_outline(8, 8, 56, 56, 0, 0)),
                (30, 30),
            ),
            (
                "outside the box",
                lines(64, 64, box_outline(8, 8, 56, 56, 0, 0)),
                (2, 2),
            ),
            ("triangle", lines(64, 64, tri), (28, 45)),
            ("acute corner", lines(64, 64, tri), (19, 12)),
            ("L", lines(64, 64, l_room), (15, 50)),
            ("soft ring", soft_ring(), (32, 32)),
        ];
        for (name, b, (x, y)) in &shapes {
            let plain = fill_on(b, *x, *y, 0, 0);
            assert!(count_filled(&plain) > 0, "{name}");
            for gap in [2, 5, 6, 12, MAX_GAP] {
                let closed = fill_on(b, *x, *y, gap, 0);
                assert_eq!(
                    count_filled(&closed),
                    count_filled(&plain),
                    "{name}: gap {gap} changed a closed fill"
                );
                assert!(closed.pixels() == plain.pixels(), "{name}: gap {gap}");
            }
        }
    }

    #[test]
    fn a_gap_up_to_the_setting_holds_the_fill() {
        // (hole width, gap setting, holds)
        for (hole, gap, holds) in [
            (4, 4, true),
            (4, 6, true),
            (4, 2, false),
            (4, 0, false),
            (6, 6, true),
            (6, 4, false),
            (5, 5, true),
            (3, 3, true),
            (1, 1, true),
        ] {
            let b = lines(64, 64, box_outline(16, 16, 48, 48, 30, hole));
            let out = fill_on(&b, 32, 32, gap, 0);
            assert_eq!(!filled_at(&out, 2, 2), holds, "hole {hole}, gap {gap}");
            assert!(
                filled_at(&out, 17, 17) && filled_at(&out, 47, 47),
                "corners: hole {hole}, gap {gap}"
            );
            if holds {
                // Right up to the hole on the inside, nothing beyond it.
                assert!(filled_at(&out, 30, 17), "hole {hole}, gap {gap}");
                assert!(!filled_at(&out, 31, 14), "hole {hole}, gap {gap}");
            }
        }
    }

    #[test]
    fn a_line_ending_short_of_another_does_not_leak_along_it() {
        // A T whose stem stops 2 px short of the bar: the classic gap. The band
        // along the bar runs straight past the stem's end at one distance.
        let b = lines(64, 64, |x, y| y == 10 || (x == 32 && y >= 13));
        assert!(
            filled_at(&fill_on(&b, 16, 40, 0, 0), 48, 40),
            "no gap: leaks"
        );
        let out = fill_on(&b, 16, 40, 4, 0);
        assert!(!filled_at(&out, 48, 40));
        assert!(!filled_at(&out, 48, 11), "not even along the bar");
        assert!(filled_at(&out, 16, 11) && filled_at(&out, 31, 63));
    }

    #[test]
    fn a_click_beside_a_line_still_shuts_the_gap() {
        let b = lines(64, 64, box_outline(16, 16, 48, 48, 30, 4));
        let out = fill_on(&b, 31, 17, 4, 0);
        assert!(!filled_at(&out, 2, 2));
        assert!(filled_at(&out, 40, 40));
    }

    #[test]
    fn a_shape_smaller_than_the_gap_still_fills() {
        // A 4×4 room.
        let b = lines(32, 32, box_outline(10, 10, 15, 15, 0, 0));
        let plain = fill_on(&b, 12, 12, 0, 0);
        assert_eq!(count_filled(&plain), 16);
        assert!(fill_on(&b, 12, 12, 12, 0).pixels() == plain.pixels());
    }

    #[test]
    fn a_line_stopping_short_of_the_edge_counts_as_shut() {
        // Down x = 24, stopping 2 px short of the top.
        let b = lines(48, 48, |x, y| x == 24 && y >= 2);
        assert!(
            filled_at(&fill_on(&b, 8, 24, 0, 0), 40, 24),
            "no gap: leaks round the end"
        );
        let out = fill_on(&b, 8, 24, 4, 0);
        assert!(!filled_at(&out, 40, 24) && !filled_at(&out, 40, 0));
        assert!(filled_at(&out, 0, 0) && filled_at(&out, 23, 47));
    }

    // --- Drag session ---

    #[test]
    fn a_session_redoes_the_fill_as_the_values_change() {
        let b = lines(64, 64, box_outline(16, 16, 48, 48, 30, 4));
        let mut canvas = Canvas::new(64, 64);
        let pre = canvas.pixels().into_owned();
        let o = opts(0);
        let mut s = FillSession::new(&pre, (64, 64), (32, 32), &o, Some(b.clone()), None).unwrap();
        for (gap, expand) in [(0, 0), (4, 0), (4, 3), (0, 2), (6, 1)] {
            s.apply(&mut canvas, &pre, gap, expand).unwrap();
            assert!(
                canvas.pixels() == fill_on(&b, 32, 32, gap, expand).pixels(),
                "gap {gap}, expand {expand}"
            );
        }
        // The first apply flooded everything; undo must cover all of it.
        let t = s.touched().unwrap();
        assert_eq!((t.min_x, t.min_y, t.max_x, t.max_y), (0, 0, 64, 64));
        s.revert(&mut canvas, &pre).unwrap();
        assert!(canvas.pixels() == pre);
    }

    #[test]
    fn a_same_layer_session_reads_its_lines_from_before_the_press() {
        // Expand paints over the layer's own lines; a later apply must still
        // see them as they were.
        let lines_here = lines(64, 64, box_outline(16, 16, 48, 48, 30, 4));
        let mut canvas = lines_here.clone();
        let pre = canvas.pixels().into_owned();
        let o = opts(0);
        let mut s = FillSession::new(&pre, (64, 64), (32, 32), &o, None, None).unwrap();
        s.apply(&mut canvas, &pre, 4, 3).unwrap();
        s.apply(&mut canvas, &pre, 4, 0).unwrap();
        let mut fresh = lines_here.clone();
        flood(&mut fresh, None, 32, 32, FillOptions { gap: 4, ..o });
        assert!(canvas.pixels() == fresh.pixels());
        assert!(filled_at(&canvas, 20, 20) && !filled_at(&canvas, 2, 2));
    }

    #[test]
    fn an_inert_press_never_paints() {
        let mut canvas = Canvas::new(8, 8);
        let pre = [255u8, 0, 0, 255].repeat(64);
        canvas.pixels_mut().copy_from_slice(&pre);
        let mut s = FillSession::new(&pre, (8, 8), (1, 1), &opts(0), None, None).unwrap();
        assert!(s.apply(&mut canvas, &pre, 4, 4).is_none());
        assert!(s.touched().is_none());
    }

    #[test]
    fn the_window_dilate_matches_the_plain_one() {
        /// The whole-canvas dilate this module used to run.
        fn reference(mask: &mut [bool], w: i32, h: i32, r: i32) {
            let mut tmp = vec![false; mask.len()];
            for y in 0..h {
                for x in 0..w {
                    let (lo, hi) = ((x - r).max(0), (x + r).min(w - 1));
                    tmp[(y * w + x) as usize] = (lo..=hi).any(|xi| mask[(y * w + xi) as usize]);
                }
            }
            for y in 0..h {
                let (lo, hi) = ((y - r).max(0), (y + r).min(h - 1));
                for x in 0..w {
                    mask[(y * w + x) as usize] = (lo..=hi).any(|yi| tmp[(yi * w + x) as usize]);
                }
            }
        }
        let (w, h) = (37, 29);
        let mut seed = 12345u32;
        for round in 0..6 {
            // A sparse random blob, kept off one side so the window clamps on
            // some edges and not others.
            let mut mask = vec![false; (w * h) as usize];
            let (mut x0, mut y0, mut x1, mut y1) = (w, h, -1, -1);
            for y in 3..h - round {
                for x in round..w - 5 {
                    seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
                    if (seed >> 16) % 23 == 0 {
                        mask[(y * w + x) as usize] = true;
                        (x0, y0, x1, y1) = (x0.min(x), y0.min(y), x1.max(x), y1.max(y));
                    }
                }
            }
            for r in 1..=MAX_EXPAND as i32 {
                let grown = dilate_window(&mask, w, h, (x0, y0, x1, y1), r);
                let mut want = mask.clone();
                reference(&mut want, w, h, r);
                for y in 0..h {
                    for x in 0..w {
                        let (gx0, gy0, gx1, gy1) = grown.bbox();
                        let got = x >= gx0 && x <= gx1 && y >= gy0 && y <= gy1 && grown.at(x, y);
                        assert_eq!(
                            got,
                            want[(y * w + x) as usize],
                            "round {round}, r {r}, ({x}, {y})"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn a_wide_gap_holds_and_the_field_grows_to_serve_it() {
        // A closed room split down the middle by a wall with a 40-px doorway.
        // The room is small against the cell, so the field starts out as a
        // window, too narrow for the second gap asked for.
        let room = |x: i32, y: i32| {
            let outer = ((x == 40 || x == 216) && (40..=216).contains(&y))
                || ((y == 40 || y == 216) && (40..=216).contains(&x));
            let split = x == 128 && (40..=216).contains(&y) && !(108..148).contains(&y);
            outer || split
        };
        let b = lines(512, 512, room);
        let mut canvas = Canvas::new(512, 512);
        let pre = canvas.pixels().into_owned();
        let mut s = FillSession::new(&pre, (512, 512), (80, 128), &opts(0), Some(b.clone()), None)
            .unwrap();
        s.apply(&mut canvas, &pre, 4, 0).unwrap();
        assert!(filled_at(&canvas, 170, 128), "gap 4: pours through the doorway");
        s.apply(&mut canvas, &pre, 48, 0).unwrap();
        assert!(!filled_at(&canvas, 170, 128), "gap 48: held");
        assert!(filled_at(&canvas, 41, 41) && filled_at(&canvas, 127, 215));
        assert!(canvas.pixels() == fill_on(&b, 80, 128, 48, 0).pixels());
    }

    #[test]
    fn gap_drags_climb_a_ladder_that_spreads_out() {
        assert_eq!(step_gap(0, 0), 0);
        assert_eq!(step_gap(0, 4), 4);
        assert_eq!(step_gap(12, 1), 14);
        assert_eq!(step_gap(0, -3), 0);
        assert_eq!(step_gap(0, 1000), MAX_GAP);
        // Off the ladder: stays put until moved, then takes the next rung.
        assert_eq!(step_gap(50, 0), 50);
        assert_eq!(step_gap(50, 1), 56);
        assert_eq!(step_gap(50, -1), 48);
        assert_eq!(step_gap(13, -1), 12);
        // Every rung is reachable, and in order.
        let mut last = 0;
        for n in 1..GAP_LADDER.len() as i32 {
            let g = step_gap(0, n);
            assert!(g > last, "rung {n}");
            last = g;
        }
        assert_eq!(last, MAX_GAP);
    }

    /// A plain flood cut short (as Enclose's are, a little past the lasso)
    /// leaves open space past its edge that the wall field still counts.
    /// Kept to the flood, one gap flood takes the whole open area; let loose,
    /// the climb walks out to a hilltop the flood never reached and brings
    /// back little more than its own path, which a lasso round one closed
    /// shape then repeated thousands of times.
    #[test]
    fn a_gap_flood_kept_to_a_cut_short_flood_takes_its_whole_area() {
        // A ring in the middle of a canvas much bigger than the window.
        let (w, h) = (900u32, 600u32);
        let b = lines(w, h, |x, y| (((x - 450) as f32).hypot((y - 300) as f32) - 40.0).abs() <= 1.5);
        let px = b.pixels();
        let src: &[u8] = px.as_ref();
        let (wi, hi) = (w as i32, h as i32);
        let win = (380, 230, 520, 370);
        let in_win = |x: i32, y: i32| x >= win.0 && y >= win.1 && x <= win.2 && y <= win.3;
        let seed = (385, 235);
        let (plain, pb) = span_flood(wi, hi, seed, |x, y| in_win(x, y) && is_clear(src, wi, x, y, [0; 4], 24));
        let field = wall_distance(wi, hi, pb, 16, |x, y| is_clear(src, wi, x, y, [0; 4], 24));
        let count = |m: &[bool]| m.iter().filter(|&&b| b).count();
        let (kept, _) = gap_flood_in(&field, &plain, wi, hi, seed, 6, true);
        assert!(count(&kept) * 10 > count(&plain) * 9, "{} of {}", count(&kept), count(&plain));
        let (loose, _) = gap_flood(&field, &plain, wi, hi, seed, 6);
        assert!(count(&loose) * 10 < count(&plain), "the loose climb walks out: {} of {}", count(&loose), count(&plain));
    }

    /// Enclose & fill's cost with a lasso over many shut-in areas, for the
    /// record: `cargo test --release enclose_timing -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn enclose_timing() {
        use std::time::Instant;
        for (w, h, cell) in [(1920u32, 1080u32, 40i32), (1920, 1080, 120), (3840, 2160, 60)] {
            // A grid of lines: (w / cell) × (h / cell) closed squares, the
            // kind of many-celled drawing a lasso sweeps over.
            let b = lines(w, h, |x, y| x % cell < 3 || y % cell < 3);
            let pre = vec![0u8; (w * h * 4) as usize];
            let shape = Mask {
                x: 30,
                y: 30,
                w: w - 60,
                h: h - 60,
                cov: vec![255; ((w - 60) * (h - 60)) as usize],
            };
            for gap in [0u8, 6] {
                let mut canvas = Canvas::new(w, h);
                let o = FillOptions { gap, ..opts(0) };
                let t = Instant::now();
                let r = enclose_fill(&mut canvas, &pre, Some(b.pixels().as_ref()), &shape, &o, false, None);
                let painted = canvas.pixels().chunks_exact(4).filter(|p| p[3] > 0).count();
                println!(
                    "enclose {w}x{h}, {}-px squares ({} areas), gap {gap}: {:.0} ms, {painted} px, {:?}",
                    cell,
                    (w as i32 / cell) * (h as i32 / cell),
                    t.elapsed().as_secs_f64() * 1e3,
                    r.is_some()
                );
            }
        }
    }

    /// Cost at a 1080p frame, for the record: `cargo test --release fill_timing
    /// -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn fill_timing() {
        use std::time::Instant;
        let (w, h) = (1920u32, 1080u32);
        // A grid of rings over an otherwise empty frame; every other one is
        // broken top and bottom.
        let b = lines(w, h, |x, y| {
            let (cx, cy) = ((x / 160) * 160 + 80, (y / 160) * 160 + 80);
            let d = ((x - cx) as f32).hypot((y - cy) as f32);
            let broken = (x / 160 + y / 160) % 2 == 0 && (x - cx).abs() <= 3;
            (d - 60.0).abs() <= 1.5 && !broken
        });
        let pre = vec![0u8; (w * h * 4) as usize];
        let o = opts(0);
        let mut canvas = Canvas::new(w, h);
        let time = |label: &str, f: &mut dyn FnMut()| {
            let t = Instant::now();
            f();
            println!("{label}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        };
        // (240, 80) is the middle of a closed ring.
        let mut s = FillSession::new(&pre, (w, h), (240, 80), &o, Some(b.clone()), None).unwrap();
        time("ring: plain press", &mut || {
            s.apply(&mut canvas, &pre, 0, 0);
        });
        time("ring: expand 4 step", &mut || {
            s.apply(&mut canvas, &pre, 0, 4);
        });
        time("ring: gap 6 step (builds the field)", &mut || {
            s.apply(&mut canvas, &pre, 6, 0);
        });
        time("ring: gap 8 step", &mut || {
            s.apply(&mut canvas, &pre, 8, 0);
        });
        time("ring: gap 64 step (grows the field)", &mut || {
            s.apply(&mut canvas, &pre, 64, 0);
        });
        s.revert(&mut canvas, &pre);
        let mut s = FillSession::new(&pre, (w, h), (5, 5), &o, Some(b.clone()), None).unwrap();
        time("background: press with expand 4", &mut || {
            s.apply(&mut canvas, &pre, 0, 4);
        });
        s.revert(&mut canvas, &pre);
        let mut s = FillSession::new(&pre, (w, h), (5, 5), &o, Some(b.clone()), None).unwrap();
        time("background: plain press", &mut || {
            s.apply(&mut canvas, &pre, 0, 0);
        });
        time("background: expand 4 step", &mut || {
            s.apply(&mut canvas, &pre, 0, 4);
        });
        time("background: gap 6 step (builds the field)", &mut || {
            s.apply(&mut canvas, &pre, 6, 0);
        });
        time("background: gap 8 step", &mut || {
            s.apply(&mut canvas, &pre, 8, 0);
        });
        time("background: expand 3 step at gap 8", &mut || {
            s.apply(&mut canvas, &pre, 8, 3);
        });
        time("background: gap 64 step", &mut || {
            s.apply(&mut canvas, &pre, 64, 0);
        });
        time("background: gap 255 step", &mut || {
            s.apply(&mut canvas, &pre, 255, 0);
        });

        // Grainy pencil rings, soft and riddled with holes under half
        // covered: the soft edges are shared out by the watershed.
        let porous = grainy_lines(w, h, |x, y| {
            let (cx, cy) = ((x / 160) * 160 + 80, (y / 160) * 160 + 80);
            ((x - cx) as f32).hypot((y - cy) as f32) - 60.0
        });
        let mut s = FillSession::new(&pre, (w, h), (240, 80), &o, Some(porous.clone()), None).unwrap();
        time("grainy ring: plain press", &mut || {
            s.apply(&mut canvas, &pre, 0, 0);
        });
        time("grainy ring: gap 6 step", &mut || {
            s.apply(&mut canvas, &pre, 6, 0);
        });
        s.revert(&mut canvas, &pre);
        let mut s = FillSession::new(&pre, (w, h), (5, 5), &o, Some(porous), None).unwrap();
        time("grainy background: plain press", &mut || {
            s.apply(&mut canvas, &pre, 0, 0);
        });
        time("grainy background: gap 6 step", &mut || {
            s.apply(&mut canvas, &pre, 6, 0);
        });
        s.revert(&mut canvas, &pre);

        // Grain: the first press bakes the paper (and the very first loads
        // it), a drag step only reads it.
        for (label, g) in [("size 1", grain(0.6)), ("size 2.5", Grain { size: 2.5, ..grain(0.6) })] {
            let o = FillOptions { grain: g, ..opts(0) };
            let mut s = FillSession::new(&pre, (w, h), (5, 5), &o, Some(b.clone()), None).unwrap();
            time(&format!("background: grain {label}, press"), &mut || {
                s.apply(&mut canvas, &pre, 0, 0);
            });
            time(&format!("background: grain {label}, expand 4 step"), &mut || {
                s.apply(&mut canvas, &pre, 0, 4);
            });
            s.revert(&mut canvas, &pre);
        }
    }

    /// Writes grainy fills, under line art on its own layer, over grey
    /// paper, as `fill_grain_render.png` into `SNAPSHOT_DIR`: flat; grain
    /// 0.6; grain 0.6 at size 2.5 and contrast 1.8; a lasso Enclose &
    /// fill, Behind, boiled. `SNAPSHOT_DIR=... cargo test -- --ignored grain_render`
    #[test]
    #[ignore]
    fn grain_render() {
        let Some(dir) = std::env::var_os("SNAPSHOT_DIR").map(std::path::PathBuf::from) else {
            return;
        };
        let (w, h) = (200u32, 150u32);
        let teal = [47, 72, 80, 255];
        // An anti-aliased ring, pencil green.
        let mut ring = Canvas::new(w, h);
        for y in 0..h as i32 {
            for x in 0..w as i32 {
                let d = ((x as f32 - 95.0) / 1.2).hypot(y as f32 - 72.0);
                let a = (2.2 - (d - 58.0).abs()).clamp(0.0, 1.0);
                if a > 0.0 {
                    write_px(&mut ring, x, y, [34, 53, 36, (a * 255.0) as u8]);
                }
            }
        }
        let bucket = |g: Grain| {
            let mut c = Canvas::new(w, h);
            let o = FillOptions { color: teal, expand: 2, grain: g, ..opts(0) };
            flood(&mut c, Some(&ring), 95, 72, o);
            c
        };
        let enclosed = {
            let mut c = Canvas::new(w, h);
            let pre = c.pixels().into_owned();
            let src = ring.pixels().into_owned();
            let o = FillOptions { color: teal, expand: 2, grain: grain(0.6).boiled(1), ..opts(0) };
            enclose_fill(&mut c, &pre, Some(&src), &lasso_box(10, 4, 190, 146), &o, true, None);
            c
        };
        let tiles = [
            bucket(Grain::NONE),
            bucket(grain(0.6)),
            bucket(Grain { size: 2.5, contrast: 1.8, ..grain(0.6) }),
            enclosed,
        ];
        let over = |dst: [f32; 3], p: &[u8]| {
            let a = p[3] as f32 / 255.0;
            [0, 1, 2].map(|i| dst[i] * (1.0 - a) + p[i] as f32 * a)
        };
        let (gap, z) = (8u32, 2u32);
        let mut sheet = image::RgbaImage::from_pixel(2 * w + gap, 2 * h + gap, image::Rgba([40, 40, 44, 255]));
        for (i, fill) in tiles.iter().enumerate() {
            let (ox, oy) = ((i as u32 % 2) * (w + gap), (i as u32 / 2) * (h + gap));
            let (f, l) = (fill.pixels(), ring.pixels());
            for y in 0..h {
                for x in 0..w {
                    let k = ((y * w + x) * 4) as usize;
                    let c = over(over([195.0; 3], &f[k..k + 4]), &l[k..k + 4]);
                    let rgb = c.map(|v| v.round().clamp(0.0, 255.0) as u8);
                    sheet.put_pixel(ox + x, oy + y, image::Rgba([rgb[0], rgb[1], rgb[2], 255]));
                }
            }
        }
        let (sw, sh) = sheet.dimensions();
        image::imageops::resize(&sheet, sw * z, sh * z, image::imageops::FilterType::Nearest)
            .save(dir.join("fill_grain_render.png"))
            .unwrap();
    }
}
