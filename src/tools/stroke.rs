//! Stroke construction: input smoothing, cubic Bezier curve fitting, spine
//! node emission, ribbon capsule rasterization with per-stroke coverage
//! compositing (see `tools::ribbon`).
//!
//! The model is Krita's, ported from `kis_tool_freehand_helper.cpp`,
//! `kis_paintop.cc` and `kis_distance_information.cpp`:
//!
//! 1. Optionally smooth the incoming sample (gaussian over the recent
//!    history, keyed to distance). Krita's default does *not* do this.
//! 2. Fit a cubic Bezier through consecutive samples using the local tangents
//!    on either side, which is where the clean line quality actually comes
//!    from.
//! 3. Subdivide that Bezier until it is flat to within half a pixel, then walk
//!    the result at a fixed spacing, emitting one spine node per step.
//!
//! Step 3 replaces a fixed step count keyed to brush radius, which
//! tessellated *coarser* as the brush got bigger and was a direct source of
//! faceting on large brushes.
//!
//! The CPU rasterizer lives in `ribbon.rs`; a later wgpu compute port
//! replaces that module's internals while this input model stays the same.

use crate::doc::canvas::{Canvas, DirtyRect};
use crate::input::pointer::PointerSample;
use crate::tools::dab::Dab;
use std::sync::Arc;

use crate::tools::krita::{qt_tilt, KritaStroke, PixelBrush};
use crate::tools::ribbon::{union_rect, CapPlane, SpineNode, StrokeWorkspace};
use crate::tools::stabilizer::{Stabilizer, StabilizerSettings};
use crate::tools::symmetry::Affine;
use crate::tools::{
    ActiveTool, BrushMode, BrushSettings, Smoothing, SmoothingOptions, StrokeCap,
};

/// A control point closer than this to the chord means the Bezier is flat
/// enough to draw as a line. Krita's `BEZIER_FLATNESS_THRESHOLD`.
const BEZIER_FLATNESS: f32 = 0.5;

/// Recursion cap for the subdivision above. The flatness test terminates on
/// its own for any sane curve; this is here so a NaN or a wildly out-of-range
/// control point cannot blow the stack.
const MAX_BEZIER_DEPTH: u32 = 24;

/// Floor on node spacing, in canvas pixels. Krita's `MIN_DISTANCE_SPACING`.
const MIN_SPACING: f32 = 0.5;

/// Distance between samples, in screen pixels, at which the drawing-speed
/// term saturates. See [`StrokeBuilder::drawing_speed`].
const SPEED_REF: f32 = 30.0;

/// Builds up a stroke as the pointer moves and rasterizes it incrementally.
pub struct StrokeBuilder {
    pub brush: BrushSettings,
    pub tool: ActiveTool,
    opts: SmoothingOptions,
    /// Smoothed input samples for the whole stroke. Doubles as the weighted
    /// filter's history.
    samples: Vec<PointerSample>,
    /// Distance from the preceding sample, parallel to `samples`. The
    /// weighted filter walks distance, not time.
    distance_history: Vec<f32>,
    /// Committed spine nodes — append-only. Under `max()` coverage combining
    /// already-rasterized geometry can never be retracted, so nodes are only
    /// emitted for curve segments whose shape is final.
    spine: Vec<SpineNode>,
    /// Arc length from the first node to each spine node, parallel to
    /// `spine`. Says which segments are close enough to an end to be cut.
    arc: Vec<f32>,
    /// The flat cuts, once known: the start's as soon as the stroke has run
    /// far enough to have a direction, the end's at pen-up.
    start_cut: Option<CapPlane>,
    end_cut: Option<CapPlane>,
    /// Stamps, in `Dab` mode. Parallel to `spine`, which that mode keeps
    /// only so the live-tail overlay has something to draw.
    dabs: Vec<Dab>,
    /// First spine (or dab) index not yet rasterized.
    raster_from: usize,
    /// The sample before the current one, and the one before that. Krita's
    /// `previousPaintInformation` / `olderPaintInformation`: the curve fit
    /// needs a point on each side, so painting always trails input by one
    /// sample. The gap is covered by the UI's live-tail overlay.
    previous: Option<PointerSample>,
    older: Option<PointerSample>,
    have_tangent: bool,
    previous_tangent: (f32, f32),
    /// Distance walked since the last spine node, carried across curve
    /// segments so spacing is uniform along the whole stroke.
    spacing_accum: f32,
    /// Distance between emitted points, in canvas pixels. Fixed for a
    /// ribbon; in `Dab` mode it is recomputed after every stamp, because
    /// spacing is a fraction of a dab whose size follows pressure and tilt.
    spacing: f32,
    /// The pen-down node is in `spine` but has not been rasterized yet.
    dot_pending: bool,
    /// Latest smoothed position and pressure, for the live-tail overlay.
    smooth_pos: Option<(f32, f32)>,
    smooth_pressure: Option<f32>,
    /// Screen pixels per canvas pixel at the time the stroke started. Samples
    /// arrive already mapped into canvas space, so this is what lets the
    /// filter specify its width in the units the hand and the device actually
    /// work in. Latched per stroke — see `AppState::cell_view_scale`.
    view_scale: f32,
    /// The Krita engine's side of a `Krita`-mode stroke: its own spacing
    /// walker and the dabs waiting to be painted.
    krita: Option<KritaStroke>,
    /// Some segment has been handed to the walker: Krita's
    /// `hasPaintAtLeastOnce`, which decides how a stroke ends.
    painted_once: bool,
    /// The Stabilizer's timer-driven line, once the pen is down.
    stabilizer: Option<Stabilizer>,
    /// The stroke's clock, milliseconds, as `tick` last gave it.
    clock: f64,
    /// Symmetry: the copies this stroke paints of itself, in the cell's
    /// pixels, the stroke itself left out. Every node, dab and cut is
    /// painted once per map, all into the one coverage buffer, so where
    /// copies meet at an axis a ribbon stays even.
    copies: Vec<Affine>,
    /// Per map (the stroke itself first), what the last `flush` or
    /// `finish` changed: copies lie far apart, and one box round them all
    /// would upload and record the space between.
    last_rects: Vec<Option<DirtyRect>>,
    /// Per map, everything the stroke has changed so far.
    bounds: Vec<Option<DirtyRect>>,
}

impl StrokeBuilder {
    pub fn new(
        brush: BrushSettings,
        tool: ActiveTool,
        view_scale: f32,
        opts: SmoothingOptions,
    ) -> Self {
        let krita = brush.krita.brush();
        Self::new_with_krita(brush, tool, view_scale, opts, krita)
    }

    /// [`new`](Self::new) with the Krita preset given rather than taken from
    /// `brush.krita`: for presets the app loads at run time. Ignored unless
    /// `brush.mode` is `Krita`.
    pub fn new_with_krita(
        brush: BrushSettings,
        tool: ActiveTool,
        view_scale: f32,
        opts: SmoothingOptions,
        krita_brush: Arc<PixelBrush>,
    ) -> Self {
        let spacing = match brush.mode {
            // Fine enough that the capsule polyline reads as a curve.
            BrushMode::Ribbon => (brush.radius * 0.3).max(1.0),
            // A starting guess at full size; the first stamp replaces it.
            BrushMode::Dab => (brush.radius * 2.0 * brush.spacing).max(0.5),
            // Unused: the Krita engine walks its own spacing.
            BrushMode::Krita => 1.0,
        };
        let krita = (brush.mode == BrushMode::Krita).then(|| {
            KritaStroke::new(
                krita_brush,
                brush.radius as f64 * 2.0,
                brush.color,
                brush.opacity as f64,
                tool == ActiveTool::Eraser,
                0.0,
                (false, false),
            )
        });
        Self {
            brush,
            tool,
            opts,
            view_scale: view_scale.max(1e-6),
            samples: Vec::with_capacity(256),
            distance_history: Vec::with_capacity(256),
            spine: Vec::with_capacity(256),
            arc: Vec::with_capacity(256),
            start_cut: None,
            end_cut: None,
            dabs: Vec::new(),
            raster_from: 0,
            previous: None,
            older: None,
            have_tangent: false,
            previous_tangent: (0.0, 0.0),
            spacing_accum: 0.0,
            spacing,
            dot_pending: false,
            smooth_pos: None,
            smooth_pressure: None,
            krita,
            painted_once: false,
            stabilizer: None,
            clock: 0.0,
            copies: Vec::new(),
            last_rects: vec![None],
            bounds: vec![None],
        }
    }

    /// Paint copies of this stroke through each of `copies` (cell space),
    /// for symmetry. Call before the first sample.
    pub fn set_copies(&mut self, copies: Vec<Affine>) {
        if let Some(k) = &mut self.krita {
            k.set_copies(copies.clone());
        }
        self.last_rects = vec![None; copies.len() + 1];
        self.bounds = vec![None; copies.len() + 1];
        self.copies = copies;
    }

    /// The copies this stroke paints, in the cell's pixels.
    pub fn copies(&self) -> &[Affine] {
        &self.copies
    }

    /// Per map, the stroke itself first, what the last `flush` or `finish`
    /// changed. Empty boxes left out.
    pub fn last_rects(&self) -> Vec<DirtyRect> {
        self.last_rects.iter().flatten().copied().collect()
    }

    /// Per map, everything the stroke has changed so far.
    pub fn bounds(&self) -> Vec<DirtyRect> {
        self.bounds.iter().flatten().copied().collect()
    }

    /// The stroke's maps: itself, then each copy.
    fn maps(&self) -> Vec<Affine> {
        let mut m = Vec::with_capacity(self.copies.len() + 1);
        m.push(Affine::IDENTITY);
        m.extend_from_slice(&self.copies);
        m
    }

    /// Note what one `flush` or `finish` changed, per map, and hand back the
    /// box round all of it.
    fn settle(&mut self, acc: Vec<Option<DirtyRect>>) -> Option<DirtyRect> {
        let mut all = None;
        for (i, r) in acc.iter().enumerate() {
            if let Some(r) = *r {
                all = Some(union_rect(all, r));
                if let Some(b) = self.bounds.get_mut(i) {
                    *b = Some(union_rect(*b, r));
                }
            }
        }
        self.last_rects = acc;
        all
    }

    /// Tell a Krita-mode stroke how the view is turned: the rotation of
    /// canvas space on screen, degrees clockwise, and whether it is
    /// mirrored. Krita's tilt-direction rotation is measured on screen and
    /// corrected by this. Call before the first sample.
    pub fn orient(&mut self, rotation_deg: f64, mirrored: (bool, bool)) {
        if let Some(k) = &mut self.krita {
            *k = KritaStroke::new(
                k.brush().clone(),
                self.brush.radius as f64 * 2.0,
                self.brush.color,
                self.brush.opacity as f64,
                self.tool == ActiveTool::Eraser,
                rotation_deg,
                mirrored,
            );
        }
    }

    /// Fix a Krita-mode stroke's random source (scatter, fuzzy sensors):
    /// for tests, which need the same stroke twice.
    #[cfg(test)]
    pub fn seed_random(&mut self, seed: u32) {
        if let Some(k) = &mut self.krita {
            k.seed(seed);
        }
    }

    /// Push a pointer sample: smooth it, then extend the stroke.
    ///
    /// Painting trails input by one sample, because the Bezier through
    /// `older -> previous` is only determined once the sample after
    /// `previous` has arrived.
    pub fn push(&mut self, mut s: PointerSample) {
        if let Some(k) = &mut self.krita {
            // Krita gets tilt from Qt in whole degrees, and measures speed
            // on every raw event.
            s.tilt_x = qt_tilt(s.tilt_x);
            s.tilt_y = qt_tilt(s.tilt_y);
            k.note_speed(&mut s, self.view_scale);
        }
        // Drop duplicate positions (egui emits zero-delta moves, and a
        // stationary pen still reports pressure changes). Expressed in screen
        // pixels so it means the same thing at every zoom.
        let dup = 0.05 / self.view_scale;
        let last_input = match &self.stabilizer {
            Some(st) => Some(st.last_event()),
            None => self.previous,
        };
        if let Some(p) = last_input {
            if (p.x - s.x).abs() < dup && (p.y - s.y).abs() < dup {
                return;
            }
        }

        let info = self.smooth(s);
        // The stabilizer paints on its timer, in `tick`; the pen only feeds it.
        if let Some(st) = &mut self.stabilizer {
            st.add_event(info);
            return;
        }
        self.smooth_pos = Some((info.x, info.y));
        self.smooth_pressure = Some(info.pressure);

        let Some(previous) = self.previous else {
            if self.opts.kind == Smoothing::Stabilizer {
                self.stabilizer = Some(Stabilizer::start(info, self.stabilizer_settings(), self.clock));
            }
            if let Some(k) = &mut self.krita {
                k.start(&info);
            }
            // Pen-down: ink immediately, exactly where the user pressed.
            // Krita does not: its first dab comes half a pixel along the
            // first segment, or at pen-up for a stroke that never moved.
            if self.krita.is_none() {
                self.emit(&info);
                self.dot_pending = true;
            }
            self.previous = Some(info);
            return;
        };

        match self.opts.kind {
            Smoothing::None | Smoothing::Stabilizer => self.paint_line(previous, info),
            Smoothing::Basic | Smoothing::Weighted => {
                if !self.have_tangent {
                    self.have_tangent = true;
                    self.previous_tangent = tangent(previous, info);
                } else {
                    let older = self.older.unwrap_or(previous);
                    let new_tangent = tangent(older, info);
                    if is_null(new_tangent) || is_null(self.previous_tangent) {
                        self.paint_line(previous, info);
                    } else {
                        self.paint_bezier_segment(
                            older,
                            previous,
                            self.previous_tangent,
                            new_tangent,
                        );
                    }
                    self.previous_tangent = new_tangent;
                }
                self.older = Some(previous);
            }
        }

        self.previous = Some(info);
    }

    /// The stabilizer's settings for this stroke, from Krita's options.
    fn stabilizer_settings(&self) -> StabilizerSettings {
        let o = &self.opts;
        // The stabilizer counts samples, not distance, so Krita inverts
        // "scalable distance" for it: scaled means the count stays put.
        let n = if o.scalable_distance { o.distance_max } else { o.distance_max / self.view_scale };
        StabilizerSettings {
            sample_size: (n.round().max(0.0) as usize).max(3),
            delay: o.use_delay.then(|| o.delay_distance / self.view_scale),
            finish: o.finish_stabilized,
            sensors: o.stabilize_sensors,
            poll_ms: o.stabilizer_poll_ms.max(1) as f64,
        }
    }

    /// Whether this stroke paints on the stabilizer's timer, so wants
    /// `tick` every frame while the pen is down.
    pub fn stabilized(&self) -> bool {
        self.opts.kind == Smoothing::Stabilizer
    }

    /// The stabilizer's string length, screen pixels, when this stroke holds
    /// its line back on one.
    pub fn stabilizer_delay(&self) -> Option<f32> {
        (self.stabilized() && self.opts.use_delay).then_some(self.opts.delay_distance)
    }

    /// The stabilized line's end, where Krita draws the delay circle.
    pub fn stabilizer_end(&self) -> Option<(f32, f32)> {
        self.stabilizer.as_ref().map(|st| {
            let p = st.end_point();
            (p.x, p.y)
        })
    }

    /// Tell the stroke the time, milliseconds on any steady clock. A
    /// stabilized stroke paints whatever its timer has made due since.
    pub fn tick(&mut self, now: f64) {
        self.clock = now;
        let Some(st) = &mut self.stabilizer else { return };
        if !st.due(now) {
            return;
        }
        let lines = st.poll(now);
        let end = st.end_point();
        for (a, b) in lines {
            self.paint_line(a, b);
        }
        self.previous = Some(end);
        self.smooth_pos = Some((end.x, end.y));
        self.smooth_pressure = Some(end.pressure);
    }

    /// Rasterize newly committed stroke geometry and composite it into the
    /// canvas. Returns the pixel rect updated this call (for partial texture
    /// upload), or `None` if nothing changed.
    pub fn flush(
        &mut self,
        canvas: &mut Canvas,
        ws: &mut StrokeWorkspace,
        pre: &[u8],
    ) -> Option<DirtyRect> {
        let mut acc = vec![None; self.copies.len() + 1];
        self.flush_into(canvas, ws, pre, &mut acc);
        self.settle(acc)
    }

    /// [`flush`](Self::flush), adding what each map changed to `acc`.
    fn flush_into(
        &mut self,
        canvas: &mut Canvas,
        ws: &mut StrokeWorkspace,
        pre: &[u8],
        acc: &mut [Option<DirtyRect>],
    ) {
        // Krita paints each dab straight onto the layer as it goes, the
        // pen-down dab included; there is no coverage to composite.
        if let Some(k) = &mut self.krita {
            self.dot_pending = false;
            k.drain_into(canvas, ws, pre, acc);
            return;
        }

        let maps = self.maps();
        // Pen-down dot: instant ink with zero latency. A lone disc rather
        // than a capsule, so it is rasterized here rather than by `drain`.
        if self.dot_pending {
            self.dot_pending = false;
            for (i, m) in maps.iter().enumerate() {
                let first = match self.brush.mode {
                    BrushMode::Dab => self.dabs.first().and_then(|&d| ws.raster_dab(if i == 0 { d } else { m.dab(d) })),
                    BrushMode::Ribbon => self.spine.first().and_then(|&n| ws.raster_dot(if i == 0 { n } else { m.node(n) })),
                    BrushMode::Krita => None,
                };
                if let Some(r) = first {
                    acc[i] = Some(union_rect(acc[i], r));
                }
            }
            self.raster_from = 1;
        }

        self.drain(ws, &maps, acc);
        self.composite_each(canvas, ws, pre, acc);

        // The start's direction is settled once the stroke has left the
        // start's neighbourhood; cut it now rather than at pen-up, so the
        // live stroke shows the end it will have.
        if self.flat_ends() && self.start_cut.is_none() && self.total_arc() >= self.cap_zone() {
            self.start_cut = self.start_plane();
            if self.start_cut.is_some() {
                let cut = self.recut(canvas, ws, pre, true, false);
                join_each(acc, &cut);
            }
        }
    }

    /// Paint the trailing segment and rasterize everything outstanding.
    /// Called on pointer-up.
    pub fn finish(
        &mut self,
        canvas: &mut Canvas,
        ws: &mut StrokeWorkspace,
        pre: &[u8],
    ) -> Option<DirtyRect> {
        let mut acc = vec![None; self.copies.len() + 1];
        self.flush_into(canvas, ws, pre, &mut acc);

        // Krita's `endPaint`: a stroke that never handed the walker a
        // segment gets one dab where the pen last was; one that did gets
        // its held-back segment closed, as below, if it smooths at all.
        if self.krita.is_some() {
            if !self.painted_once {
                if let (Some(k), Some(last)) = (&mut self.krita, self.previous) {
                    k.paint_at(&last);
                }
                self.have_tangent = false;
            } else if self.opts.kind == Smoothing::None {
                self.have_tangent = false;
            }
        }

        // Krita's `stabilizerEnd`, after the above as in `endPaint`.
        if let Some(mut st) = self.stabilizer.take() {
            for (a, b) in st.end(self.clock) {
                self.paint_line(a, b);
            }
            self.previous = Some(st.end_point());
        }

        // Krita's `finishStroke`: the segment `older -> previous` has been
        // held back waiting for a sample that will never come, so close it
        // with a tangent derived from the two points in hand.
        if self.have_tangent {
            self.have_tangent = false;
            if let (Some(older), Some(previous)) = (self.older, self.previous) {
                let new_tangent = tangent(older, previous);
                self.paint_bezier_segment(older, previous, self.previous_tangent, new_tangent);
            }
        }

        // Krita stops at the last whole step: no extra dab on the end point.
        if let Some(k) = &mut self.krita {
            k.drain_into(canvas, ws, pre, &mut acc);
            return self.settle(acc);
        }

        // Land the spine exactly on the stroke's end point. The spacing walker
        // stops at the last whole step, which on a short stroke can be well
        // short of where the pen actually lifted.
        if let Some(end) = self.previous {
            let needs_end_node = self
                .spine
                .last()
                .map(|n| (n.x - end.x).abs() > 0.01 || (n.y - end.y).abs() > 0.01)
                .unwrap_or(false);
            if needs_end_node {
                self.emit(&end);
                self.spacing_accum = 0.0;
            }
        }

        let maps = self.maps();
        self.drain(ws, &maps, &mut acc);
        self.composite_each(canvas, ws, pre, &acc);

        // Shorter than its own radius, a stroke is a tap with a little
        // tremor in it. Cut square at both ends it would be a sliver across
        // the pen's path rather than the dot the tap meant.
        if self.flat_ends() && self.total_arc() >= self.brush.radius {
            // A stroke too short to have cut its start yet gets both here.
            let redraw_start = self.start_cut.is_none();
            if redraw_start {
                self.start_cut = self.start_plane();
            }
            self.end_cut = self.end_plane();
            let redraw_start = redraw_start && self.start_cut.is_some();
            let redraw_end = self.end_cut.is_some();
            let cut = self.recut(canvas, ws, pre, redraw_start, redraw_end);
            join_each(&mut acc, &cut);
        }
        self.settle(acc)
    }

    /// The uncommitted stroke tail: last committed spine node plus the
    /// current smoothed pointer position. Drawn by the UI as an overlay so
    /// the one-sample paint lag is invisible.
    pub fn live_tail(&self) -> Option<(SpineNode, (f32, f32))> {
        Some((*self.spine.last()?, self.smooth_pos?))
    }

    /// Radius / flow modulation at the current smoothed pressure, for the
    /// live-tail overlay.
    pub fn current_node(&self) -> Option<SpineNode> {
        let (x, y) = self.smooth_pos?;
        let s = PointerSample {
            x,
            y,
            pressure: self.smooth_pressure.unwrap_or(1.0),
            tilt_x: 0.0,
            tilt_y: 0.0,
            t: 0.0,
            ..Default::default()
        };
        Some(self.node_at(&s))
    }

    // --- Smoothing ---------------------------------------------------------

    /// Krita's weighted smoothing, from `KisToolFreehandHelper::paint`.
    ///
    /// A gaussian average of the recent samples where the weight falls off
    /// with *distance travelled* rather than with sample count or elapsed
    /// time — time measurements from real devices are too unstable to key a
    /// filter on. `Basic` and `None` return the sample untouched, which is
    /// what Krita's own default does.
    fn smooth(&mut self, info: PointerSample) -> PointerSample {
        let weighted = self.opts.kind == Smoothing::Weighted
            && (self.opts.distance_min > 0.0 || self.opts.distance_max > 0.0);

        let prev_pos = self
            .samples
            .last()
            .map(|p| (p.x, p.y))
            .or_else(|| self.previous.map(|p| (p.x, p.y)));
        let travelled = match prev_pos {
            Some((px, py)) => (info.x - px).hypot(info.y - py),
            None => 0.0,
        };
        self.distance_history.push(travelled);
        self.samples.push(info);

        if !weighted || self.samples.len() <= 3 {
            return info;
        }

        // '3.0' for the (3 * sigma) range: the "distance" parameter names the
        // full width of the filter, not its standard deviation.
        let sigma = self.effective_smoothness(self.drawing_speed()) / 3.0;
        if sigma <= 0.0 {
            return info;
        }
        let gaussian_weight = 1.0 / ((2.0 * std::f32::consts::PI).sqrt() * sigma);
        let gaussian_weight2 = sigma * sigma;

        let mut distance_sum = 0.0f32;
        let mut scale_sum = 0.0f32;
        let mut x = 0.0f32;
        let mut y = 0.0f32;
        let mut pressure = 0.0f32;
        let mut base_rate = 0.0f32;

        let n = self.samples.len();
        for i in (0..n).rev() {
            let next = self.samples[i];
            let mut distance = self.distance_history[i];

            // A rising pressure at the head of a stroke drags the average
            // backwards and thins the tail. Inflating the distance for those
            // samples pushes them out of the filter instead.
            if i < n - 1 {
                let mut pressure_grad = next.pressure - self.samples[i + 1].pressure;
                if pressure_grad > 0.0 {
                    let tail = 40.0 * self.opts.tail_aggressiveness;
                    pressure_grad *= tail * (1.0 - next.pressure);
                    distance += pressure_grad * 3.0 * sigma;
                }
            }

            distance_sum += distance;
            let rate = gaussian_weight * (-distance_sum * distance_sum / (2.0 * gaussian_weight2)).exp();

            if n - i == 1 {
                base_rate = rate;
            } else if rate > 0.0 && base_rate / rate > 100.0 {
                // Everything older contributes less than a hundredth of the
                // newest sample. Bail rather than walk the whole stroke.
                break;
            }

            scale_sum += rate;
            x += rate * next.x;
            y += rate * next.y;
            if self.opts.smooth_pressure {
                pressure += rate * next.pressure;
            }
        }

        if scale_sum == 0.0 {
            return info;
        }
        x /= scale_sum;
        y /= scale_sum;
        if self.opts.smooth_pressure {
            pressure /= scale_sum;
        }

        // Krita's own guard against a degenerate average landing on the
        // origin, kept as written.
        if !((x != 0.0 && y != 0.0) || (x == info.x && y == info.y)) {
            return info;
        }
        let mut out = info;
        out.x = x;
        out.y = y;
        if self.opts.smooth_pressure {
            out.pressure = pressure.clamp(0.0, 1.0);
        }
        if let Some(last) = self.samples.last_mut() {
            *last = out;
        }
        out
    }

    /// Filter width for the current speed, in canvas pixels.
    ///
    /// With `scalable_distance` the configured width means *screen* pixels,
    /// so it is divided back out by the zoom. That is the whole trick behind
    /// a zoomed-out line staying as clean as a zoomed-in one: the same hand
    /// tremor covers more canvas pixels when zoomed out, and so must the
    /// filter.
    fn effective_smoothness(&self, speed: f32) -> f32 {
        let zoom_coeff = if self.opts.scalable_distance {
            1.0 / self.view_scale
        } else {
            1.0
        };
        zoom_coeff * ((1.0 - speed) * self.opts.distance_max + speed * self.opts.distance_min)
    }

    /// Stand-in for Krita's `KisPaintInformation::drawingSpeed()`, 0..1.
    ///
    /// Krita derives it from device timings; ours comes from the distance
    /// between the last two samples in screen pixels, saturating at
    /// `SPEED_REF`. With the default options `distance_min == distance_max`,
    /// so this term cancels out entirely and only matters once the two are
    /// dialled apart.
    fn drawing_speed(&self) -> f32 {
        let last = self.distance_history.last().copied().unwrap_or(0.0);
        ((last * self.view_scale) / SPEED_REF).clamp(0.0, 1.0)
    }

    // --- Curve fitting -----------------------------------------------------

    /// Fit a cubic Bezier between two samples given the tangent at each, and
    /// paint it. Ported from `KisToolFreehandHelper::paintBezierSegment`.
    fn paint_bezier_segment(
        &mut self,
        pi1: PointerSample,
        pi2: PointerSample,
        tangent1: (f32, f32),
        tangent2: (f32, f32),
    ) {
        if is_null(tangent1) || is_null(tangent2) {
            return;
        }
        const MAX_SANE_POINT: f32 = 1e6;

        let p1 = (pi1.x, pi1.y);
        let p2 = (pi2.x, pi2.y);
        // Where the control points want to go, before their length is decided.
        let dir1 = (p1.0 + tangent1.0, p1.1 + tangent1.1);
        let dir2 = (p2.0 - tangent2.0, p2.1 - tangent2.1);

        let (target1, target2) = if segments_cross(dir1, dir2, p1, p2) {
            // The two tangents point across the chord at each other, so there
            // is no sensible single meeting point: give each control point
            // half the chord length along its own tangent instead.
            let control_length = (p2.0 - p1.0).hypot(p2.1 - p1.1) * 0.5;
            (
                extend(p1, dir1, control_length),
                extend(p2, dir2, control_length),
            )
        } else {
            let inter = line_intersection(p1, dir1, p2, dir2)
                .filter(|i| i.0.abs() + i.1.abs() <= MAX_SANE_POINT)
                .unwrap_or(((p1.0 + p2.0) * 0.5, (p1.1 + p2.1) * 0.5));
            (inter, inter)
        };

        // How near to the target the control point is allowed to rise.
        let mut coeff = 0.8;
        let v1 = len(tangent1).max(1e-6);
        let v2 = len(tangent2).max(1e-6);
        // The controls should not differ by more than 50%.
        let similarity = (v1 / v2).min(v2 / v1).max(0.5);
        // Symmetric controls want to be shorter, or the curve corners.
        coeff *= 1.0 - (similarity - 0.8).max(0.0);

        let (control1, control2) = if v1 > v2 {
            let c1 = lerp_pt(p1, target1, coeff);
            (c1, lerp_pt(p2, target2, coeff * similarity))
        } else {
            let c2 = lerp_pt(p2, target2, coeff);
            (lerp_pt(p1, target1, coeff * similarity), c2)
        };

        self.paint_bezier_curve(pi1, control1, control2, pi2, 0);
    }

    /// Midpoint subdivision until the curve is flat to within
    /// `BEZIER_FLATNESS`, then a straight walk. Foley & Van Dam p.508, via
    /// `kis_paintop.cc`.
    ///
    /// Subdividing on flatness rather than on a fixed step count is what
    /// keeps a big brush's curves smooth: the step count adapts to how
    /// curved the segment actually is, not to how wide the brush is.
    fn paint_bezier_curve(
        &mut self,
        pi1: PointerSample,
        control1: (f32, f32),
        control2: (f32, f32),
        pi2: PointerSample,
        depth: u32,
    ) {
        self.painted_once = true;
        let p1 = (pi1.x, pi1.y);
        let p2 = (pi2.x, pi2.y);
        let d1 = line_distance(control1, p1, p2);
        let d2 = line_distance(control2, p1, p2);

        if depth >= MAX_BEZIER_DEPTH
            || d1.is_nan()
            || d2.is_nan()
            || (d1 < BEZIER_FLATNESS && d2 < BEZIER_FLATNESS)
        {
            self.paint_line(pi1, pi2);
            return;
        }

        let l2 = mid(p1, control1);
        let h = mid(control1, control2);
        let l3 = mid(l2, h);
        let r3 = mid(control2, p2);
        let r2 = mid(h, r3);
        let l4 = mid(l3, r2);

        let mut middle = mix(pi1, pi2, 0.5);
        middle.x = l4.0;
        middle.y = l4.1;

        self.paint_bezier_curve(pi1, l2, l3, middle, depth + 1);
        self.paint_bezier_curve(middle, r2, r3, pi2, depth + 1);
    }

    /// Walk a straight segment at the node spacing, emitting a spine node per
    /// step. The leftover distance carries into the next call, so spacing is
    /// uniform across segment and curve boundaries alike.
    fn paint_line(&mut self, from: PointerSample, to: PointerSample) {
        self.painted_once = true;
        let mut cur = from;
        // The walker always makes progress or returns -1, but a cap costs
        // nothing and turns a hypothetical hang into a dropped segment.
        for _ in 0..100_000 {
            let t = match &mut self.krita {
                Some(k) => k.next_point((cur.x, cur.y), (to.x, to.y)),
                None => self.next_point_position((cur.x, cur.y), (to.x, to.y)),
            };
            if t < 0.0 {
                return;
            }
            cur = mix(cur, to, t);
            self.emit(&cur);
        }
    }

    /// Krita's `getNextPointPositionIsotropic`: how far along `start -> end`
    /// the next node falls, or a negative number if the segment ends first.
    fn next_point_position(&mut self, start: (f32, f32), end: (f32, f32)) -> f32 {
        if start == end {
            return -1.0;
        }
        let spacing = self.spacing.max(MIN_SPACING);
        let drag_len = (end.0 - start.0).hypot(end.1 - start.1);
        let next_point_distance = spacing - self.spacing_accum;

        if next_point_distance <= 0.0 {
            // The accumulator is already past the spacing — paint immediately.
            self.spacing_accum = 0.0;
            0.0
        } else if next_point_distance <= drag_len {
            self.spacing_accum = 0.0;
            next_point_distance / drag_len
        } else {
            self.spacing_accum += drag_len;
            -1.0
        }
    }

    // --- Rasterization -----------------------------------------------------

    /// Emit one point of the walked curve: a spine node always, plus a dab
    /// when the brush stamps. The dab also sets the next spacing, since
    /// spacing is a fraction of a dab whose size follows pressure and tilt.
    fn emit(&mut self, s: &PointerSample) {
        let n = self.node_at(s);
        let arc = match (self.spine.last(), self.arc.last()) {
            (Some(p), Some(&a)) => a + (n.x - p.x).hypot(n.y - p.y),
            _ => 0.0,
        };
        self.arc.push(arc);
        self.spine.push(n);
        if let Some(k) = &mut self.krita {
            k.paint_at(s);
        } else if self.brush.mode == BrushMode::Dab {
            let d = Dab::from_sample(&self.brush, s);
            self.spacing = d.spacing(&self.brush);
            self.dabs.push(d);
        }
    }

    /// Rasterize geometry appended since the last drain.
    /// Once per map in `maps`, the stroke itself first; what each changed
    /// goes into its place in `acc`.
    fn drain(&mut self, ws: &mut StrokeWorkspace, maps: &[Affine], acc: &mut [Option<DirtyRect>]) {
        match self.brush.mode {
            BrushMode::Dab => {
                for i in self.raster_from..self.dabs.len() {
                    for (k, m) in maps.iter().enumerate() {
                        let d = if k == 0 { self.dabs[i] } else { m.dab(self.dabs[i]) };
                        if let Some(r) = ws.raster_dab(d) {
                            acc[k] = Some(union_rect(acc[k], r));
                        }
                    }
                }
                self.raster_from = self.dabs.len().max(self.raster_from);
            }
            // Drained by `KritaStroke` itself, onto the canvas.
            BrushMode::Krita => {}
            BrushMode::Ribbon => {
                for j in self.raster_from.max(1)..self.spine.len() {
                    for (k, m) in maps.iter().enumerate() {
                        let (a, b) = (self.spine[j - 1], self.spine[j]);
                        let (a, b) = if k == 0 { (a, b) } else { (m.node(a), m.node(b)) };
                        if let Some(r) = ws.raster_capsule(a, b) {
                            acc[k] = Some(union_rect(acc[k], r));
                        }
                    }
                }
                self.raster_from = self.spine.len().max(self.raster_from);
            }
        }
    }

    /// [`composite`](Self::composite) each map's box on its own: one box
    /// round copies far apart would composite the space between.
    fn composite_each(&self, canvas: &mut Canvas, ws: &StrokeWorkspace, pre: &[u8], acc: &[Option<DirtyRect>]) {
        for r in acc.iter().flatten() {
            self.composite(canvas, ws, pre, Some(*r));
        }
    }

    /// Composite the coverage inside `rect` over the pre-stroke snapshot.
    fn composite(
        &self,
        canvas: &mut Canvas,
        ws: &StrokeWorkspace,
        pre: &[u8],
        rect: Option<DirtyRect>,
    ) {
        let Some(rect) = rect else { return };
        match self.tool {
            ActiveTool::Eraser => ws.composite_erase(canvas, pre, rect, self.brush.opacity),
            _ => ws.composite_paint(canvas, pre, rect, self.brush.color, self.brush.opacity),
        }
        canvas.mark_dirty(
            rect.min_x,
            rect.min_y,
            rect.max_x - rect.min_x,
            rect.max_y - rect.min_y,
        );
    }

    // --- Flat ends --------------------------------------------------------
    //
    // Every capsule ends in a half-disc, and nodes sit a fraction of a radius
    // apart, so a flat end cannot be had by squaring off the last capsule
    // alone: the round caps of the nodes just before it bulge past the end
    // too. Instead the stroke is drawn round as usual and each end is then
    // cut — the coverage around it cleared and redrawn with a straight cut
    // applied. Compositing is a pure function of (pre-stroke pixels,
    // coverage), so redrawing a patch of it is exact.

    fn flat_ends(&self) -> bool {
        self.brush.cap == StrokeCap::Flat && self.brush.mode == BrushMode::Ribbon
    }

    /// Arc length from an end within which a node's round cap can reach past
    /// that end: the full-pressure radius, plus its anti-aliasing rim, plus a
    /// margin. Anything further along that crosses back over an end is the
    /// stroke returning, and stays.
    fn cap_zone(&self) -> f32 {
        self.brush.radius + 2.0
    }

    fn total_arc(&self) -> f32 {
        self.arc.last().copied().unwrap_or(0.0)
    }

    /// The start's cut, square to the direction the stroke leaves in: from
    /// the first node towards the first one past the cap zone (or the last,
    /// on a short stroke). `None` for a tap, which has no direction.
    fn start_plane(&self) -> Option<CapPlane> {
        let zone = self.cap_zone();
        let first = *self.spine.first()?;
        let k = self
            .arc
            .iter()
            .position(|&a| a >= zone)
            .unwrap_or(self.spine.len() - 1);
        cut_through(first, self.spine[k])
    }

    /// The end's cut, the mirror image of `start_plane`: facing back along
    /// the direction the stroke arrived from.
    fn end_plane(&self) -> Option<CapPlane> {
        let zone = self.cap_zone();
        let last = *self.spine.last()?;
        let total = self.total_arc();
        let k = self.arc.iter().rposition(|&a| total - a >= zone).unwrap_or(0);
        cut_through(last, self.spine[k])
    }

    /// Clear and redraw the neighbourhood of the start and/or end, applying
    /// each known cut to the segments within its zone. Returns, per map (the
    /// stroke itself first), the rect recomposited.
    ///
    /// With copies, every map's ends are cleared before any is redrawn, and
    /// everything crossing a cleared rect is redrawn, from whichever map:
    /// where a copy runs through another's end, clearing that end alone
    /// would cut a notch in the copy.
    fn recut(
        &self,
        canvas: &mut Canvas,
        ws: &mut StrokeWorkspace,
        pre: &[u8],
        redraw_start: bool,
        redraw_end: bool,
    ) -> Vec<Option<DirtyRect>> {
        let maps = self.maps();
        let zone = self.cap_zone();
        let total = self.total_arc();
        let near_start = |i: usize| self.arc[i] < zone;
        let near_end = |i: usize| total - self.arc[i] < zone;

        // Segment `j` joins node `j - 1` to node `j`; segment 0 is the
        // pen-down dot. One is near an end if the node nearer it is.
        let zones = |j: usize| -> (bool, bool) {
            match j {
                0 => (true, near_end(0)),
                _ => (near_start(j - 1), near_end(j)),
            }
        };
        // Segment `j` through map `k`.
        let seg = |k: usize, j: usize| {
            let (a, b) = match j {
                0 => (self.spine[0], self.spine[0]),
                _ => (self.spine[j - 1], self.spine[j]),
            };
            if k == 0 {
                (a, b)
            } else {
                (maps[k].node(a), maps[k].node(b))
            }
        };

        let mut regions: Vec<Option<DirtyRect>> = vec![None; maps.len()];
        for j in 0..self.spine.len() {
            let (s, e) = zones(j);
            if (redraw_start && s) || (redraw_end && e) {
                for (k, region) in regions.iter_mut().enumerate() {
                    let (a, b) = seg(k, j);
                    if let Some(r) = ws.capsule_rect(a, b) {
                        *region = Some(union_rect(*region, r));
                    }
                }
            }
        }
        let cleared: Vec<DirtyRect> = regions.iter().flatten().copied().collect();
        if cleared.is_empty() {
            return regions;
        }

        for &r in &cleared {
            ws.clear_coverage(r);
        }
        for j in 0..self.spine.len() {
            let (s, e) = zones(j);
            for k in 0..maps.len() {
                let (a, b) = seg(k, j);
                if !ws.capsule_rect(a, b).is_some_and(|r| cleared.iter().any(|&c| overlaps(r, c))) {
                    continue;
                }
                let mut clips = [self.start_cut, self.end_cut];
                if !s {
                    clips[0] = None;
                }
                if !e {
                    clips[1] = None;
                }
                let clips: Vec<CapPlane> = clips
                    .into_iter()
                    .flatten()
                    .map(|c| if k == 0 { c } else { maps[k].plane(c) })
                    .collect();
                match j {
                    0 => ws.raster_dot_clipped(a, &clips),
                    _ => ws.raster_capsule_clipped(a, b, &clips),
                };
            }
        }

        for &r in &cleared {
            ws.restore_pre(canvas, pre, r);
        }
        for &r in &cleared {
            self.composite(canvas, ws, pre, Some(r));
        }
        regions
    }

    /// Spine node at a curve sample: pressure-modulated radius and flow.
    /// `brush.opacity` is applied per-stroke at composite time, not here.
    fn node_at(&self, s: &PointerSample) -> SpineNode {
        let p = s.pressure.clamp(0.0, 1.0);
        SpineNode {
            x: s.x,
            y: s.y,
            radius: (self.brush.radius * self.brush.size.apply(p)).max(0.1),
            flow: self.brush.flow * self.brush.flow_dyn.apply(p),
        }
    }
}

// --- Geometry helpers ------------------------------------------------------

#[inline]
fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

#[inline]
fn lerp_pt(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32) {
    (lerp(a.0, b.0, t), lerp(a.1, b.1, t))
}

#[inline]
fn mid(a: (f32, f32), b: (f32, f32)) -> (f32, f32) {
    ((a.0 + b.0) * 0.5, (a.1 + b.1) * 0.5)
}

#[inline]
fn len(v: (f32, f32)) -> f32 {
    v.0.hypot(v.1)
}

#[inline]
fn is_null(v: (f32, f32)) -> bool {
    v.0 == 0.0 && v.1 == 0.0
}

/// Velocity between two samples. Time is in seconds here and milliseconds in
/// Krita, but `max(1, dt)` means both collapse to a plain position delta for
/// any realistic sample rate — and every packet drained in one frame shares
/// that frame's timestamp, so the delta is all there is to go on anyway. Only
/// the ratio of two tangent lengths is ever used, so a constant factor is
/// harmless.
#[inline]
fn tangent(from: PointerSample, to: PointerSample) -> (f32, f32) {
    let dt = ((to.t - from.t) * 1000.0).max(1.0);
    ((to.x - from.x) / dt, (to.y - from.y) / dt)
}

/// The cut through `at`, keeping the side `toward` is on. `None` when the two
/// are too close to say which way that is.
fn cut_through(at: SpineNode, toward: SpineNode) -> Option<CapPlane> {
    let (dx, dy) = (toward.x - at.x, toward.y - at.y);
    let l = dx.hypot(dy);
    if l < 0.5 {
        return None;
    }
    Some(CapPlane {
        x: at.x,
        y: at.y,
        ux: dx / l,
        uy: dy / l,
    })
}

#[inline]
fn overlaps(a: DirtyRect, b: DirtyRect) -> bool {
    a.min_x < b.max_x && b.min_x < a.max_x && a.min_y < b.max_y && b.min_y < a.max_y
}

/// Each of `more`'s boxes added to the one in the same place in `acc`.
fn join_each(acc: &mut [Option<DirtyRect>], more: &[Option<DirtyRect>]) {
    for (a, m) in acc.iter_mut().zip(more) {
        if let Some(r) = *m {
            *a = Some(union_rect(*a, r));
        }
    }
}

/// `from` moved `length` along the direction of `toward`.
#[inline]
fn extend(from: (f32, f32), toward: (f32, f32), length: f32) -> (f32, f32) {
    let d = (toward.0 - from.0, toward.1 - from.1);
    let l = len(d);
    if l < 1e-9 {
        return from;
    }
    (from.0 + d.0 / l * length, from.1 + d.1 / l * length)
}

/// Distance from `p` to the infinite line through `a` and `b`. NaN when the
/// line is degenerate, which the flatness test treats as "draw it straight".
#[inline]
fn line_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let dx = b.0 - a.0;
    let dy = b.1 - a.1;
    let l = dx.hypot(dy);
    if l == 0.0 {
        return f32::NAN;
    }
    ((p.0 - a.0) * dy - (p.1 - a.1) * dx).abs() / l
}

/// Intersection of the infinite lines `a1->a2` and `b1->b2`, or `None` when
/// they are parallel.
fn line_intersection(
    a1: (f32, f32),
    a2: (f32, f32),
    b1: (f32, f32),
    b2: (f32, f32),
) -> Option<(f32, f32)> {
    let r = (a2.0 - a1.0, a2.1 - a1.1);
    let s = (b2.0 - b1.0, b2.1 - b1.1);
    let denom = r.0 * s.1 - r.1 * s.0;
    if denom == 0.0 {
        return None;
    }
    let d = (b1.0 - a1.0, b1.1 - a1.1);
    let t = (d.0 * s.1 - d.1 * s.0) / denom;
    Some((a1.0 + r.0 * t, a1.1 + r.1 * t))
}

/// Whether the two *segments* properly cross, i.e. Qt's
/// `QLineF::BoundedIntersection`.
fn segments_cross(a1: (f32, f32), a2: (f32, f32), b1: (f32, f32), b2: (f32, f32)) -> bool {
    let r = (a2.0 - a1.0, a2.1 - a1.1);
    let s = (b2.0 - b1.0, b2.1 - b1.1);
    let denom = r.0 * s.1 - r.1 * s.0;
    if denom == 0.0 {
        return false;
    }
    let d = (b1.0 - a1.0, b1.1 - a1.1);
    let t = (d.0 * s.1 - d.1 * s.0) / denom;
    let u = (d.0 * r.1 - d.1 * r.0) / denom;
    (0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)
}

/// Blend two samples. Position is included, so callers that want a different
/// position (the Bezier midpoint) overwrite it afterwards.
pub(crate) fn mix(a: PointerSample, b: PointerSample, t: f32) -> PointerSample {
    PointerSample {
        x: lerp(a.x, b.x, t),
        y: lerp(a.y, b.y, t),
        pressure: lerp(a.pressure, b.pressure, t).clamp(0.0, 1.0),
        tilt_x: lerp(a.tilt_x, b.tilt_x, t),
        tilt_y: lerp(a.tilt_y, b.tilt_y, t),
        t: lerp(a.t, b.t, t),
        time_ms: a.time_ms + (b.time_ms - a.time_ms) * t as f64,
        rotation: mix_rotation(a.rotation, b.rotation, t),
        tangential: lerp(a.tangential, b.tangential, t),
        speed: lerp(a.speed, b.speed, t),
    }
}

/// Barrel rotation between two samples the short way round, as
/// `KisPaintInformation::mixOtherImpl` does it, degrees in -180..=180.
fn mix_rotation(a: f32, b: f32, t: f32) -> f32 {
    if a == b {
        return a;
    }
    let mut d = (b - a) % 360.0;
    if d > 180.0 {
        d -= 360.0;
    } else if d < -180.0 {
        d += 360.0;
    }
    let r = a + d * t;
    if r > 180.0 {
        r - 360.0
    } else if r < -180.0 {
        r + 360.0
    } else {
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(x: f32, y: f32) -> PointerSample {
        PointerSample {
            x,
            y,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 0.0,
            t: 0.0,
            ..Default::default()
        }
    }

    fn builder(view_scale: f32, opts: SmoothingOptions) -> StrokeBuilder {
        StrokeBuilder::new(
            BrushSettings::default_ink(),
            ActiveTool::INK,
            view_scale,
            opts,
        )
    }

    fn weighted() -> SmoothingOptions {
        SmoothingOptions {
            kind: Smoothing::Weighted,
            ..SmoothingOptions::default()
        }
    }

    /// Run a screen-space path through the builder at a given view scale,
    /// returning the emitted spine mapped back into screen pixels.
    ///
    /// Both the sample positions and the brush radius are divided by the
    /// scale, which is exactly what the screen-size brush lock does — so the
    /// two runs describe the same gesture drawn with the same on-screen pen at
    /// two different zooms.
    fn spine_in_screen_px(
        view_scale: f32,
        opts: SmoothingOptions,
        screen_path: &[(f32, f32)],
    ) -> Vec<(f32, f32)> {
        let mut brush = BrushSettings::default_ink();
        brush.radius = 8.0 / view_scale;

        let mut canvas = Canvas::new(512, 512);
        let pre = canvas.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(512, 512, &brush);

        let mut b = StrokeBuilder::new(brush, ActiveTool::INK, view_scale, opts);
        for &(x, y) in screen_path {
            b.push(sample(x / view_scale, y / view_scale));
            b.flush(&mut canvas, &mut ws, &pre);
        }
        b.finish(&mut canvas, &mut ws, &pre);

        b.spine
            .iter()
            .map(|n| (n.x * view_scale, n.y * view_scale))
            .collect()
    }

    /// A zigzag with a sharp reversal — the shape whose corners are the first
    /// thing a badly-scaled filter rounds off.
    fn zigzag() -> Vec<(f32, f32)> {
        let mut p = Vec::new();
        for i in 0..40 {
            let t = i as f32;
            p.push((60.0 + t * 3.0, 120.0 + if i % 2 == 0 { 0.0 } else { 14.0 }));
        }
        p
    }

    /// The same gesture at two zooms must be smoothed identically.
    ///
    /// This guards the `1 / view_scale` term in `effective_smoothness`:
    /// without it the weighted filter would measure its width in canvas
    /// pixels, which means a different amount of smoothing at every zoom —
    /// and a line that gets wavier the further out you go.
    ///
    /// Measured on the filtered input rather than on the emitted spine. The
    /// spine also depends on Bezier subdivision, whose flatness threshold is
    /// deliberately a canvas-pixel tolerance (that is the space being
    /// rasterized), so it is finer relative to the gesture when zoomed out and
    /// would blur what this test is asking about.
    #[test]
    fn weighted_smoothing_is_zoom_independent() {
        let path = zigzag();
        let out = smoothed_in_screen_px(0.5, weighted(), &path);
        let zin = smoothed_in_screen_px(2.0, weighted(), &path);

        assert!(out.len() > 20, "test is vacuous on {} samples", out.len());
        assert_eq!(out.len(), zin.len());
        for (i, (a, b)) in out.iter().zip(zin.iter()).enumerate() {
            assert!(
                (a.0 - b.0).abs() < 0.02 && (a.1 - b.1).abs() < 0.02,
                "sample {i} smoothed differently between zooms: {a:?} vs {b:?}"
            );
        }
    }

    /// Run a screen-space path through the filter at a given view scale and
    /// return the smoothed positions, back in screen pixels. Positions are
    /// divided by the scale on the way in, which is the same gesture drawn
    /// with the same on-screen pen at two different zooms.
    fn smoothed_in_screen_px(
        view_scale: f32,
        opts: SmoothingOptions,
        screen_path: &[(f32, f32)],
    ) -> Vec<(f32, f32)> {
        let mut b = builder(view_scale, opts);
        let mut out = Vec::new();
        for &(x, y) in screen_path {
            b.push(sample(x / view_scale, y / view_scale));
            let (sx, sy) = b.smooth_pos.unwrap();
            out.push((sx * view_scale, sy * view_scale));
        }
        out
    }

    /// The reported bug, as a test: a straight line drawn with one screen
    /// pixel of jitter — the pointer's own quantization, not hand motion —
    /// must come out straighter than it went in, at any zoom.
    #[test]
    fn weighted_smoothing_rejects_one_pixel_jitter() {
        for view_scale in [0.25, 1.0, 4.0] {
            let mut b = builder(view_scale, weighted());
            // Peak-to-peak, not distance from the baseline: a one-sided filter
            // settles on the jitter's *mean*, half a pixel off the line, and
            // that offset is not wobble.
            let mut ys: Vec<f32> = Vec::new();
            for i in 0..60 {
                let x = 100.0 + i as f32 * 4.0 / view_scale;
                // Alternating one screen pixel off the line y = 100.
                let jitter = if i % 2 == 0 { 0.0 } else { 1.0 / view_scale };
                b.push(sample(x, 100.0 + jitter));
                // Skip the filter's warm-up, where there is not yet a window
                // of history to average over.
                if i >= 20 {
                    ys.push(b.smooth_pos.unwrap().1 * view_scale);
                }
            }
            let lo = ys.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = ys.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let wobble = hi - lo;
            // Roughly 2.4x attenuation, not the 10x the nominal 50-pixel
            // window suggests. That is Krita's own behaviour, and the reason
            // is worth knowing: the filter measures distance from its *own*
            // lagging output back to the raw incoming sample, so its lag
            // inflates every distance in the history and shrinks the effective
            // window. It settles at an equilibrium well short of the
            // configured width. Weighted smoothing is a taste option; the
            // actual fix for a wavy line is sub-pixel input, which is why
            // Krita ships Basic as the default.
            assert!(
                wobble < 0.5,
                "1px jitter survived at scale {view_scale}: {wobble} screen px peak-to-peak,                  against 1.0 raw"
            );
        }
    }

    /// The reported bug, end to end: a perfectly straight gesture must
    /// produce a perfectly straight stroke, at any zoom, with the default
    /// (Basic) smoothing that does no positional filtering at all.
    ///
    /// This is the shape of the failure the user saw — a slow straight line
    /// coming out wavy when zoomed out. What made it wave was the input, not
    /// the curve fit: whole-screen-pixel mouse positions become a staircase
    /// several canvas pixels wide once one screen pixel covers several canvas
    /// pixels. Fed clean samples, the fit is exact.
    #[test]
    fn a_straight_gesture_stays_straight_at_any_zoom() {
        let path: Vec<(f32, f32)> = (0..80)
            .map(|i| (60.0 + i as f32 * 3.0, 120.0 + i as f32 * 1.5))
            .collect();
        for scale in [0.25, 1.0, 4.0] {
            let spine = spine_in_screen_px(scale, SmoothingOptions::default(), &path);
            assert!(spine.len() > 10, "vacuous at scale {scale}");
            let a = *spine.first().unwrap();
            let b = *spine.last().unwrap();
            let worst = spine
                .iter()
                .map(|p| line_distance(*p, a, b))
                .fold(0.0f32, f32::max);
            assert!(
                worst < 0.1,
                "straight gesture bowed by {worst} screen px at scale {scale}"
            );
        }
    }

    /// What the tablet actually delivers: dense packets on a quarter-pixel
    /// grid. Fed only those — no whole-pixel cursor positions slipped in
    /// between — a slow straight line must stay straight however far out the
    /// view is zoomed.
    #[test]
    fn quarter_pixel_pen_samples_stay_straight_zoomed_out() {
        let q = |v: f32| (v * 4.0).round() / 4.0;
        let path: Vec<(f32, f32)> = (0..300)
            .map(|i| {
                let t = i as f32 * 1.3;
                (q(60.0 + t), q(120.0 + t * 0.4))
            })
            .collect();
        for scale in [0.25, 1.0] {
            let spine = spine_in_screen_px(scale, SmoothingOptions::default(), &path);
            let a = *spine.first().unwrap();
            let b = *spine.last().unwrap();
            let worst = spine
                .iter()
                .map(|p| line_distance(*p, a, b))
                .fold(0.0f32, f32::max);
            assert!(
                worst < 0.25,
                "quarter-pixel input wandered {worst} screen px at scale {scale}"
            );
        }
    }

    /// A tablet delivers several packets per frame, a fraction of a pixel
    /// apart. Consecutive tangents are then nearly collinear, and the meeting
    /// point of two nearly-parallel lines runs off towards infinity — so a
    /// control point placed at that meeting point drags the curve with it.
    ///
    /// The stroke must stay where it was drawn no matter how densely it is
    /// sampled.
    #[test]
    fn dense_nearly_collinear_samples_do_not_bulge() {
        let mut b = builder(1.0, SmoothingOptions::default());
        // 0.3 px apart, with a third of a pixel of tremor: a real pen.
        let mut input: Vec<(f32, f32)> = Vec::new();
        for i in 0..120 {
            let t = i as f32;
            let x = 100.0 + t * 0.3;
            let y = 100.0 + t * 0.12 + ((i % 5) as f32 - 2.0) * 0.06;
            input.push((x, y));
            b.push(sample(x, y));
        }

        let (x0, y0) = input[0];
        let (x1, y1) = *input.last().unwrap();
        assert!(
            b.spine.iter().all(|n| n.x.is_finite() && n.y.is_finite()),
            "spine went non-finite"
        );
        assert!(b.spine.len() > 5, "vacuous: {} nodes", b.spine.len());
        let worst = b
            .spine
            .iter()
            .map(|n| line_distance((n.x, n.y), (x0, y0), (x1, y1)))
            .fold(0.0f32, f32::max);
        assert!(
            worst < 2.0,
            "curve bulged {worst} px off a path drawn within half a pixel of straight"
        );
    }

    /// Krita's stabilizer: the line follows on its timer, trailing the pen,
    /// keeps catching up while the pen is held, and pen-up finishes it on
    /// the point where the pen lifted.
    #[test]
    fn the_stabilizer_trails_then_lands_on_the_pen() {
        let opts = SmoothingOptions {
            kind: Smoothing::Stabilizer,
            use_delay: false,
            distance_max: 20.0,
            distance_min: 20.0,
            stabilizer_poll_ms: 50,
            ..SmoothingOptions::default()
        };
        let mut b = builder(1.0, opts);
        let mut c = Canvas::new(300, 40);
        let pre = c.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(300, 40, &b.brush.clone());
        // 1 px per ms along y = 20.
        for t in 0..=200 {
            b.tick(t as f64);
            b.push(sample(20.0 + t as f32, 20.0));
            b.flush(&mut c, &mut ws, &pre);
        }
        let last = b.spine.last().copied().unwrap();
        assert!(last.x < 215.0 && last.x > 190.0, "trails the pen at 220: {}", last.x);
        assert!(b.spine.iter().all(|n| (n.y - 20.0).abs() < 1e-3), "a straight hand stays straight");
        // Held still for 100 ms, the line reaches the pen.
        b.tick(300.0);
        assert!((b.spine.last().unwrap().x - 220.0).abs() < 1.5, "{}", b.spine.last().unwrap().x);
        b.push(sample(240.0, 20.0));
        b.tick(310.0);
        b.finish(&mut c, &mut ws, &pre);
        assert!((b.spine.last().unwrap().x - 240.0).abs() < 0.01, "lands where the pen lifted");
        assert!(c.pixels()[((20 * 300 + 239) * 4 + 3) as usize] > 0);
    }

    /// With the delay, a stroke that never leaves the string is one dot.
    #[test]
    fn the_stabilizer_string_holds_a_short_stroke() {
        let opts = SmoothingOptions {
            kind: Smoothing::Stabilizer,
            delay_distance: 50.0,
            stabilizer_poll_ms: 50,
            ..SmoothingOptions::default()
        };
        let mut b = builder(1.0, opts);
        for t in 0..=100 {
            b.tick(t as f64);
            b.push(sample(20.0 + t as f32 * 0.3, 20.0));
        }
        b.tick(150.0);
        assert_eq!(b.stabilizer_end(), Some((20.0, 20.0)), "the line has not moved");
    }

    /// Basic smoothing does not touch positions — that is the point of it,
    /// and of Krita choosing it as the default. Clean lines come from the
    /// curve fit and from the sample fidelity underneath it.
    #[test]
    fn basic_smoothing_leaves_positions_alone() {
        let mut b = builder(1.0, SmoothingOptions::default());
        b.push(sample(10.0, 10.0));
        b.push(sample(20.0, 31.0));
        assert_eq!(b.smooth_pos, Some((20.0, 31.0)));
    }

    /// Pen-down must land exactly where the user pressed — no filter warm-up.
    #[test]
    fn first_sample_is_exact() {
        for opts in [SmoothingOptions::default(), weighted()] {
            let mut b = builder(1.0, opts);
            b.push(sample(42.0, 77.0));
            assert_eq!(b.smooth_pos, Some((42.0, 77.0)));
            assert_eq!(b.spine.len(), 1, "the pen-down dot is a spine node");
            assert_eq!((b.spine[0].x, b.spine[0].y), (42.0, 77.0));
        }
    }

    /// The spacing walker must emit at a uniform interval, and must carry its
    /// remainder across segment boundaries rather than restarting at each one.
    #[test]
    fn spacing_is_uniform_across_segment_boundaries() {
        let mut b = builder(1.0, SmoothingOptions::default());
        b.spacing = 4.0;
        b.spacing_accum = 0.0;
        // Three collinear segments walked one after another.
        b.paint_line(sample(0.0, 0.0), sample(10.0, 0.0));
        b.paint_line(sample(10.0, 0.0), sample(20.0, 0.0));
        b.paint_line(sample(20.0, 0.0), sample(30.0, 0.0));

        let xs: Vec<f32> = b.spine.iter().map(|n| n.x).collect();
        assert!(xs.len() >= 7, "expected ~7 nodes over 30px at 4px, got {xs:?}");
        for w in xs.windows(2) {
            let gap = w[1] - w[0];
            assert!(
                (gap - 4.0).abs() < 1e-3,
                "uneven spacing across a boundary: {xs:?}"
            );
        }
    }

    /// Subdivision must stop once the control points are within the flatness
    /// threshold of the chord — that is what bounds the work, and a curve
    /// that never flattens would recurse to the depth cap on every segment.
    #[test]
    fn bezier_subdivision_terminates_on_flatness() {
        let a = (0.0, 0.0);
        let b = (100.0, 0.0);
        // A control point 30px off the chord is not flat...
        assert!(line_distance((50.0, 30.0), a, b) >= BEZIER_FLATNESS);
        // ...but one midpoint subdivision halves its offset, so a handful of
        // levels is enough to reach the threshold.
        let mut off = 30.0f32;
        let mut levels = 0;
        while off >= BEZIER_FLATNESS {
            off *= 0.5;
            levels += 1;
        }
        assert!(
            levels < MAX_BEZIER_DEPTH,
            "flatness should be reached well inside the depth cap, took {levels}"
        );
    }

    /// A curved stroke drawn with a large brush must still be tessellated
    /// finely. The old fixed step count was `chord / (radius * 0.25)`, which
    /// bottomed out at two evaluations per segment once the brush got wide —
    /// visible faceting exactly where a wide brush shows it most.
    #[test]
    fn large_brushes_do_not_facet() {
        let mut brush = BrushSettings::default_ink();
        brush.radius = 60.0;
        let mut b = StrokeBuilder::new(
            brush,
            ActiveTool::INK,
            1.0,
            SmoothingOptions::default(),
        );
        // A quarter circle of radius 200, sampled every ~10 degrees.
        for i in 0..10 {
            let a = i as f32 * std::f32::consts::FRAC_PI_2 / 9.0;
            b.push(sample(256.0 + 200.0 * a.cos(), 256.0 + 200.0 * a.sin()));
        }

        // Every emitted node must sit on the circle: a faceted spine cuts the
        // corner and lands inside it.
        let mut worst: f32 = 0.0;
        for n in b.spine.iter().skip(1) {
            let r = (n.x - 256.0).hypot(n.y - 256.0);
            worst = worst.max((r - 200.0).abs());
        }
        assert!(
            worst < 2.0,
            "spine deviates from the arc by {worst}px — the curve is faceted"
        );
    }

    // --- Flat ends ---------------------------------------------------------

    const GROUND: [u8; 4] = [200, 200, 200, 255];

    /// Draw `path` at full pressure with `brush` on a grey canvas, flushing
    /// after every sample as the app does. Returns the canvas and the
    /// pre-stroke pixels.
    fn draw(brush: BrushSettings, w: u32, h: u32, path: &[(f32, f32)]) -> (Canvas, Vec<u8>) {
        let mut canvas = Canvas::new(w, h);
        for px in canvas.pixels_mut().chunks_mut(4) {
            px.copy_from_slice(&GROUND);
        }
        let pre = canvas.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(w, h, &brush);
        let mut b = StrokeBuilder::new(brush, ActiveTool::INK, 1.0, SmoothingOptions::default());
        for &(x, y) in path {
            b.push(sample(x, y));
            b.flush(&mut canvas, &mut ws, &pre);
        }
        b.finish(&mut canvas, &mut ws, &pre);
        (canvas, pre)
    }

    fn ink(cap: StrokeCap) -> BrushSettings {
        let mut brush = BrushSettings::default_ink();
        brush.radius = 8.0;
        brush.cap = cap;
        brush
    }

    fn px(c: &Canvas, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * c.width + x) * 4) as usize;
        [c.pixels()[i], c.pixels()[i + 1], c.pixels()[i + 2], c.pixels()[i + 3]]
    }

    fn horizontal(x0: i32, x1: i32, y: f32) -> Vec<(f32, f32)> {
        (x0..=x1).map(|x| (x as f32, y)).collect()
    }

    /// A flat end stops at the pen, square across. Beyond it the canvas must
    /// be exactly what it was — the round end the live stroke showed before
    /// the cut must not be left behind.
    #[test]
    fn flat_ends_stop_square_at_the_pen() {
        let (c, pre) = draw(ink(StrokeCap::Flat), 64, 64, &horizontal(16, 48, 32.0));
        let untouched = |x, y| px(&c, x, y) == px_of(&pre, c.width, x, y);
        for y in [28, 32, 36] {
            assert!(untouched(12, y), "ink left before the start at y={y}");
            assert!(untouched(52, y), "ink left past the end at y={y}");
        }
        // Square, not rounded: the corners are solid right up to the cut.
        for y in [27, 32, 37] {
            assert_eq!(px(&c, 17, y)[..3], [10, 10, 10], "start corner at y={y}");
            assert_eq!(px(&c, 46, y)[..3], [10, 10, 10], "end corner at y={y}");
        }
    }

    #[test]
    fn round_ends_reach_past_the_pen() {
        let (c, pre) = draw(ink(StrokeCap::Round), 64, 64, &horizontal(16, 48, 32.0));
        assert_ne!(px(&c, 12, 32), px_of(&pre, c.width, 12, 32));
        assert_ne!(px(&c, 52, 32), px_of(&pre, c.width, 52, 32));
    }

    fn px_of(pixels: &[u8], w: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * w + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    }

    /// A tap has no direction to cut across, and a tap with a pixel or two of
    /// tremor must not become a sliver: both stay round dots.
    #[test]
    fn a_flat_tap_is_still_a_dot() {
        for path in [vec![(32.0, 32.0)], vec![(31.0, 32.0), (32.0, 32.0), (33.0, 32.0)]] {
            let (c, pre) = draw(ink(StrokeCap::Flat), 64, 64, &path);
            for (x, y) in [(26, 32), (38, 32), (32, 26), (32, 38)] {
                assert_ne!(
                    px(&c, x, y),
                    px_of(&pre, c.width, x, y),
                    "tap {path:?} lost its round edge at ({x}, {y})"
                );
            }
        }
    }

    /// Only the stroke's own end is cut. A later stretch of the same stroke
    /// that runs back past the start is ink, and stays.
    #[test]
    fn a_stroke_returning_past_its_start_keeps_that_ink() {
        let mut path = horizontal(30, 60, 32.0);
        path.extend((33..=36).map(|y| (60.0, y as f32)));
        path.extend((14..=59).rev().map(|x| (x as f32, 36.0)));
        let (c, _) = draw(ink(StrokeCap::Flat), 80, 64, &path);
        assert_eq!(px(&c, 22, 36)[..3], [10, 10, 10], "the return was cut with the start");
    }

    /// Dab coverage builds up, so it cannot be redrawn after the fact; the
    /// setting must leave a dab brush alone.
    #[test]
    fn a_dab_brush_ignores_the_cap() {
        let path = horizontal(16, 48, 32.0);
        let mut round = BrushSettings::default_pencil();
        round.cap = StrokeCap::Round;
        let mut flat = round.clone();
        flat.cap = StrokeCap::Flat;
        let (a, _) = draw(round, 64, 64, &path);
        let (b, _) = draw(flat, 64, 64, &path);
        assert!(a.pixels() == b.pixels());
    }

    // --- Krita engine ------------------------------------------------------

    /// One straight stroke with a Krita brush: `n` samples from `from` to
    /// `to`, flushed after each like the app does. A zero-length stroke is
    /// a tap.
    #[allow(clippy::too_many_arguments)]
    fn krita_stroke(
        canvas: &mut Canvas,
        brush: BrushSettings,
        tool: ActiveTool,
        from: (f32, f32),
        to: (f32, f32),
        pressure: f32,
        tilt: (f32, f32),
        setup: impl FnOnce(&mut StrokeWorkspace),
        rotation_deg: f64,
    ) {
        let pre = canvas.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(canvas.width, canvas.height, &brush);
        setup(&mut ws);
        let mut b = StrokeBuilder::new(brush, tool, 1.0, SmoothingOptions::default());
        b.orient(rotation_deg, (false, false));
        let n = 40;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            b.push(PointerSample {
                x: from.0 + (to.0 - from.0) * t,
                y: from.1 + (to.1 - from.1) * t,
                pressure,
                tilt_x: tilt.0,
                tilt_y: tilt.1,
                t: 0.0,
                ..Default::default()
            });
            b.flush(canvas, &mut ws, &pre);
        }
        b.finish(canvas, &mut ws, &pre);
    }

    /// Total alpha, and its variance along x and along y.
    fn spread(c: &Canvas) -> (f64, f64, f64) {
        let (mut n, mut sx, mut sy, mut xx, mut yy) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for y in 0..c.height {
            for x in 0..c.width {
                let a = c.pixels()[((y * c.width + x) * 4 + 3) as usize] as f64;
                let (fx, fy) = (x as f64, y as f64);
                n += a;
                sx += fx * a;
                sy += fy * a;
                xx += fx * fx * a;
                yy += fy * fy * a;
            }
        }
        let (mx, my) = (sx / n, sy / n);
        (n, xx / n - mx * mx, yy / n - my * my)
    }

    #[test]
    fn krita_pencil_paints_only_its_colour_and_is_deterministic() {
        let mut brush = BrushSettings::pencil5_krita();
        brush.color = [30, 60, 90, 255];
        let draw = || {
            let mut c = Canvas::new(200, 120);
            krita_stroke(
                &mut c,
                brush.clone(),
                ActiveTool::PENCIL,
                (30.0, 60.0),
                (170.0, 60.0),
                0.8,
                (40.0, 10.0),
                |_| {},
                0.0,
            );
            c
        };
        let a = draw();
        let painted = a.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 500, "painted {painted}");
        assert!(a
            .pixels()
            .chunks(4)
            .filter(|p| p[3] > 0)
            .all(|p| p[..3] == [30, 60, 90]));
        assert_eq!(a.pixels(), draw().pixels());
    }

    /// Pencil-5's size follows tilt elevation: a quarter size upright, full
    /// size laid flat. A tap shows it without the stroke's own length.
    #[test]
    fn krita_pencil_grows_as_the_pen_tilts() {
        let tap = |tilt: (f32, f32)| {
            let mut c = Canvas::new(120, 120);
            krita_stroke(
                &mut c,
                BrushSettings::pencil5_krita(),
                ActiveTool::PENCIL,
                (60.0, 60.0),
                (60.0, 60.0),
                1.0,
                tilt,
                |_| {},
                0.0,
            );
            let (_, vx, vy) = spread(&c);
            vx + vy
        };
        let upright = tap((0.0, 0.0));
        let flat = tap((60.0, 0.0));
        assert!(flat > upright * 6.0, "upright spread {upright}, flat {flat}");
    }

    /// The tip is a thin bar that turns with the lean: leaning towards x and
    /// towards y lays the bar at right angles to each other.
    #[test]
    fn krita_pencil_turns_with_the_lean() {
        let tap = |tilt: (f32, f32), rot: f64| {
            let mut c = Canvas::new(120, 120);
            krita_stroke(
                &mut c,
                BrushSettings::pencil5_krita(),
                ActiveTool::PENCIL,
                (60.0, 60.0),
                (60.0, 60.0),
                1.0,
                tilt,
                |_| {},
                rot,
            );
            let (_, vx, vy) = spread(&c);
            vx / vy
        };
        let lean_x = tap((60.0, 0.0), 0.0);
        let lean_y = tap((0.0, 60.0), 0.0);
        assert!(
            (lean_x > 3.0 && lean_y < 1.0 / 3.0) || (lean_x < 1.0 / 3.0 && lean_y > 3.0),
            "{lean_x} {lean_y}"
        );
        // A quarter turn of the view turns the dab a quarter the other way
        // in the canvas, so on screen it keeps its angle to the pen.
        let lean_x_turned = tap((60.0, 0.0), 90.0);
        assert!((lean_x > 1.0) != (lean_x_turned > 1.0), "{lean_x} vs {lean_x_turned}");
    }

    /// Krita puts no dab down at pen-down: the first comes half a pixel
    /// along the first segment, and a stroke that never moves gets its one
    /// dab at pen-up.
    #[test]
    fn krita_pencil_starts_and_ends_like_krita() {
        let brush = BrushSettings::pencil5_krita();
        let mut c = Canvas::new(120, 120);
        let pre = c.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(c.width, c.height, &brush);
        let mut b = StrokeBuilder::new(brush, ActiveTool::PENCIL, 1.0, SmoothingOptions::default());
        let at = |x: f32| PointerSample {
            x,
            y: 60.0,
            pressure: 1.0,
            tilt_x: 0.0,
            tilt_y: 60.0,
            t: 0.0,
            ..Default::default()
        };
        b.push(at(60.0));
        assert!(b.flush(&mut c, &mut ws, &pre).is_none(), "painted at pen-down");
        assert!(c.pixels().iter().all(|&v| v == 0));
        b.finish(&mut c, &mut ws, &pre);
        assert!(c.pixels().chunks(4).any(|p| p[3] > 0), "a tap must still leave a dab");
    }

    #[test]
    fn krita_pencil_honours_selection_and_alpha_lock() {
        let mut c = Canvas::new(160, 80);
        let clip = std::sync::Arc::new(crate::tools::lasso::Mask {
            x: 0,
            y: 0,
            w: 80,
            h: 80,
            cov: vec![255; 80 * 80],
        });
        krita_stroke(
            &mut c,
            BrushSettings::pencil5_krita(),
            ActiveTool::PENCIL,
            (20.0, 40.0),
            (140.0, 40.0),
            1.0,
            (60.0, 0.0),
            |ws| ws.set_clip(Some(clip.clone())),
            0.0,
        );
        let outside = (0..80u32)
            .flat_map(|y| (80..160u32).map(move |x| (x, y)))
            .any(|(x, y)| c.pixels()[((y * 160 + x) * 4 + 3) as usize] > 0);
        assert!(!outside, "painted outside the selection");
        let inside = c.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert!(inside > 100, "painted nothing inside the selection");

        let mut c = Canvas::new(160, 80);
        c.pixels_mut()[((40 * 160 + 50) * 4 + 3) as usize] = 255;
        krita_stroke(
            &mut c,
            BrushSettings::pencil5_krita(),
            ActiveTool::PENCIL,
            (20.0, 40.0),
            (140.0, 40.0),
            1.0,
            (60.0, 0.0),
            |ws| ws.set_alpha_lock(true),
            0.0,
        );
        let painted = c.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert_eq!(painted, 1, "alpha lock must not add paint");
    }

    #[test]
    fn krita_eraser_takes_alpha_away() {
        let mut c = Canvas::new(160, 80);
        for px in c.pixels_mut().chunks_mut(4) {
            px.copy_from_slice(&[10, 10, 10, 255]);
        }
        krita_stroke(
            &mut c,
            BrushSettings::pencil5_krita(),
            ActiveTool::Eraser,
            (20.0, 40.0),
            (140.0, 40.0),
            1.0,
            (60.0, 0.0),
            |_| {},
            0.0,
        );
        let min = c.pixels().chunks(4).map(|p| p[3]).min().unwrap();
        assert!(min < 255, "nothing erased");
        assert!(c.pixels().chunks(4).all(|p| p[3] == 0 || p[..3] == [10, 10, 10]));
    }

    /// A full-tilt diagonal across a 1080p cell, timed. Spacing and the dab
    /// cache keep it well inside a frame's budget per flush.
    #[test]
    fn krita_pencil_across_1080p_is_quick() {
        let mut c = Canvas::new(1920, 1080);
        let brush = BrushSettings::pencil5_krita();
        let pre = c.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(c.width, c.height, &brush);
        let mut b = StrokeBuilder::new(brush, ActiveTool::PENCIL, 1.0, SmoothingOptions::default());
        let t0 = std::time::Instant::now();
        let mut worst = std::time::Duration::ZERO;
        let n = 400;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            b.push(PointerSample {
                x: 40.0 + t * 1840.0,
                y: 40.0 + t * 1000.0,
                pressure: 0.9,
                tilt_x: 50.0 * (t * 9.0).cos(),
                tilt_y: 50.0 * (t * 9.0).sin(),
                t: 0.0,
                ..Default::default()
            });
            let f0 = std::time::Instant::now();
            b.flush(&mut c, &mut ws, &pre);
            worst = worst.max(f0.elapsed());
        }
        b.finish(&mut c, &mut ws, &pre);
        let dt = t0.elapsed();
        println!("1080p Pencil-5 diagonal: {dt:?} total, worst flush {worst:?}");
        assert!(dt.as_secs_f64() < 3.0, "{dt:?}");
    }

    /// Render every preset as a stroke on a grey ground, for eyeballing brush
    /// feel against a reference. Ignored by default — it writes a file:
    ///
    /// ```text
    /// PREVIEW_OUT=sheet.png cargo test brush_sheet -- --ignored --nocapture
    /// ```
    ///
    /// Tuning a brush by slider means a round trip through the GUI and a
    /// tablet. This is the short loop for the part you can judge from a
    /// picture — density, tooth, taper, how far tilt opens the dab up.
    #[test]
    #[ignore]
    fn brush_sheet() {
        let Ok(path) = std::env::var("PREVIEW_OUT") else {
            panic!("set PREVIEW_OUT to the .png to write");
        };
        let (w, h) = (900u32, 1070u32);
        let mut canvas = Canvas::new(w, h);
        for px in canvas.pixels_mut().chunks_mut(4) {
            px.copy_from_slice(&[205, 205, 205, 255]);
        }

        // (brush, tilt in degrees, peak pressure)
        let rows: [(BrushSettings, (f32, f32), f32); 12] = [
            (BrushSettings::default_pencil(), (0.0, 0.0), 1.0),
            (BrushSettings::default_pencil(), (0.0, 0.0), 0.45),
            (BrushSettings::pencil_4b(), (0.0, 0.0), 1.0),
            (BrushSettings::pencil_tilted(), (0.0, 0.0), 1.0),
            (BrushSettings::pencil_tilted(), (55.0, 20.0), 1.0),
            (BrushSettings::default_ink(), (0.0, 0.0), 1.0),
            // Krita's Pencil-5 Tilted: upright, half tilted, flat, in
            // three directions, and light.
            (BrushSettings::pencil5_krita(), (0.0, 0.0), 1.0),
            (BrushSettings::pencil5_krita(), (30.0, 0.0), 1.0),
            (BrushSettings::pencil5_krita(), (60.0, 0.0), 1.0),
            (BrushSettings::pencil5_krita(), (0.0, 60.0), 1.0),
            (BrushSettings::pencil5_krita(), (-42.0, 42.0), 1.0),
            (BrushSettings::pencil5_krita(), (60.0, 0.0), 0.4),
        ];
        for (i, (brush, tilt, peak)) in rows.into_iter().enumerate() {
            sheet_stroke(&mut canvas, brush, 60.0 + i as f32 * 85.0, tilt, peak);
        }

        image::RgbaImage::from_raw(w, h, canvas.pixels().into_owned())
            .expect("canvas is RGBA8")
            .save(&path)
            .expect("write preview");
        println!("wrote {path}");
    }

    /// Krita's shipped presets, one S-stroke each with pressure easing in
    /// and out, for comparing against the same presets in Krita. Ignored by
    /// default — it writes a file:
    ///
    /// ```text
    /// PREVIEW_OUT=krita.png cargo test krita_preset_sheet -- --ignored
    /// ```
    #[test]
    #[ignore]
    fn krita_preset_sheet() {
        let Ok(path) = std::env::var("PREVIEW_OUT") else {
            panic!("set PREVIEW_OUT to the .png to write");
        };
        use crate::tools::krita::defaults;
        let names: Vec<&str> = defaults::PRESETS.iter().copied().filter(|n| defaults::brush(n).is_ok()).collect();
        let (w, h) = (900u32, 70 * names.len() as u32 + 20);
        let mut canvas = Canvas::new(w, h);
        for px in canvas.pixels_mut().chunks_mut(4) {
            px.copy_from_slice(&[235, 235, 235, 255]);
        }
        for (i, name) in names.iter().enumerate() {
            let brush = defaults::brush(name).unwrap();
            let y0 = 45.0 + i as f32 * 70.0;
            if brush.erase {
                // Something to erase.
                for y in (y0 as u32 - 25)..(y0 as u32 + 25) {
                    for x in 30..870 {
                        let k = ((y * w + x) * 4) as usize;
                        canvas.pixels_mut()[k..k + 4].copy_from_slice(&[40, 40, 40, 255]);
                    }
                }
            }
            let settings = BrushSettings {
                radius: (brush.diameter() / 2.0).min(30.0) as f32,
                color: [20, 20, 20, 255],
                mode: BrushMode::Krita,
                ..BrushSettings::default()
            };
            let pre = canvas.pixels().into_owned();
            let mut ws = StrokeWorkspace::new();
            ws.begin(w, h, &settings);
            let mut b = StrokeBuilder::new_with_krita(settings, ActiveTool::PENCIL, 1.0, SmoothingOptions::default(), brush);
            b.seed_random(1);
            for k in 0..=120 {
                let t = k as f32 / 120.0;
                let p = (t * std::f32::consts::PI).sin().powf(0.6).clamp(0.02, 1.0);
                b.push(PointerSample {
                    x: 40.0 + t * 820.0,
                    y: y0 + (t * 6.0).sin() * 12.0,
                    pressure: p,
                    tilt_x: 40.0 * (t * 3.0).cos(),
                    tilt_y: 40.0 * (t * 3.0).sin(),
                    ..Default::default()
                });
                b.flush(&mut canvas, &mut ws, &pre);
            }
            b.finish(&mut canvas, &mut ws, &pre);
        }
        image::RgbaImage::from_raw(w, h, canvas.pixels().into_owned())
            .expect("canvas is RGBA8")
            .save(&path)
            .expect("write preview");
        println!("wrote {path}: {}", names.join(", "));
    }

    /// The airbrush preset sprays: one pass leaves a soft band that is
    /// densest along the stroke, fades toward its edge, and is still far from
    /// opaque — the rest comes from going over it again.
    #[test]
    fn the_airbrush_preset_builds_a_soft_translucent_band() {
        let brush = BrushSettings::airbrush();
        let mut canvas = Canvas::new(300, 100);
        let pass = |canvas: &mut Canvas| {
            let pre = canvas.pixels().into_owned();
            let mut ws = StrokeWorkspace::new();
            ws.begin(canvas.width, canvas.height, &brush);
            let mut b =
                StrokeBuilder::new(brush.clone(), ActiveTool::PENCIL, 1.0, SmoothingOptions::default());
            for i in 0..=60 {
                b.push(PointerSample {
                    x: 40.0 + i as f32 * 3.5,
                    y: 50.0,
                    pressure: 1.0,
                    tilt_x: 0.0,
                    tilt_y: 0.0,
                    t: 0.0,
                    ..Default::default()
                });
                b.flush(canvas, &mut ws, &pre);
            }
            b.finish(canvas, &mut ws, &pre);
        };
        let alpha = |c: &Canvas, y: u32| c.pixels()[((y * c.width + 150) * 4 + 3) as usize];
        pass(&mut canvas);
        let (core, mid, edge) = (alpha(&canvas, 50), alpha(&canvas, 65), alpha(&canvas, 76));
        assert!(core > mid && mid > edge && edge > 0, "{core} {mid} {edge}");
        assert!(core < 200, "one pass is far from opaque: {core}");
        pass(&mut canvas);
        assert!(alpha(&canvas, 50) > core, "a second pass builds on the first");
    }

    /// One stroke for `brush_sheet`: a shallow S with pressure ramping in and
    /// out, plus a little tremor so grain and smoothing both have something to
    /// work on.
    fn sheet_stroke(
        canvas: &mut Canvas,
        brush: BrushSettings,
        y0: f32,
        tilt: (f32, f32),
        peak: f32,
    ) {
        let pre = canvas.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(canvas.width, canvas.height, &brush);
        let mut b = StrokeBuilder::new(brush, ActiveTool::PENCIL, 1.0, SmoothingOptions::default());

        let n = 90;
        for i in 0..=n {
            let t = i as f32 / n as f32;
            let p = (peak * (t * std::f32::consts::PI).sin().powf(0.6)).clamp(0.02, 1.0);
            b.push(PointerSample {
                x: 40.0 + t * 800.0,
                y: y0 + (t * 6.0).sin() * 10.0 + ((i % 3) as f32 - 1.0) * 0.4,
                pressure: p,
                tilt_x: tilt.0,
                tilt_y: tilt.1,
                t: 0.0,
                ..Default::default()
            });
            b.flush(canvas, &mut ws, &pre);
        }
        b.finish(canvas, &mut ws, &pre);
    }
}
