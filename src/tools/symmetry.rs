//! Symmetry drawing: the copies a stroke makes of itself as it is drawn.
//!
//! The user turns on any of three things, each session-only:
//!
//! - **Mirror left ↔ right**: a reflection across the axis that stands
//!   upright when the axis is not turned.
//! - **Mirror top ↕ bottom**: a reflection across the axis lying level.
//! - **Radial**: `n` copies turned evenly about the axes' centre.
//!
//! Together they make a group of isometries about one centre, and every
//! element but the identity is a copy. Radial with a mirror is a true
//! kaleidoscope: each slice is mirrored too, so `n` slices make `2n` copies
//! (`4n` when both mirrors are on and `n` is odd, the two axes then falling
//! between each other's slices).
//!
//! Everything here is in document space. A stroke paints in its cell's own
//! pixels, so the app conjugates each copy into the cell (see
//! [`Affine::conjugate`]); a layer transform is a similarity, so a copy stays
//! an isometry there and a brush keeps its size.

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use crate::doc::canvas::DirtyRect;
use crate::tools::dab::Dab;
use crate::tools::ribbon::{CapPlane, SpineNode};

/// Fewest and most radial copies the menu offers.
pub const RADIAL_MIN: u8 = 3;
pub const RADIAL_MAX: u8 = 12;

/// A plane affine map: `(x, y) -> (a·x + b·y + e, c·x + d·y + f)`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub e: f32,
    pub f: f32,
}

impl Affine {
    pub const IDENTITY: Affine = Affine {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        e: 0.0,
        f: 0.0,
    };

    /// The point `p` lands on.
    #[inline]
    pub fn apply(&self, p: (f32, f32)) -> (f32, f32) {
        (
            self.a * p.0 + self.b * p.1 + self.e,
            self.c * p.0 + self.d * p.1 + self.f,
        )
    }

    /// Where a direction `v` points after the map: the linear part alone.
    #[inline]
    pub fn vec(&self, v: (f32, f32)) -> (f32, f32) {
        (self.a * v.0 + self.b * v.1, self.c * v.0 + self.d * v.1)
    }

    /// `self`, then `next`.
    pub fn then(&self, next: &Affine) -> Affine {
        Affine {
            a: next.a * self.a + next.b * self.c,
            b: next.a * self.b + next.b * self.d,
            c: next.c * self.a + next.d * self.c,
            d: next.c * self.b + next.d * self.d,
            e: next.a * self.e + next.b * self.f + next.e,
            f: next.c * self.e + next.d * self.f + next.f,
        }
    }

    pub fn det(&self) -> f32 {
        self.a * self.d - self.b * self.c
    }

    pub fn inverse(&self) -> Option<Affine> {
        let det = self.det();
        if det.abs() < 1e-12 || !det.is_finite() {
            return None;
        }
        let (a, b, c, d) = (self.d / det, -self.b / det, -self.c / det, self.a / det);
        Some(Affine {
            a,
            b,
            c,
            d,
            e: -(a * self.e + b * self.f),
            f: -(c * self.e + d * self.f),
        })
    }

    /// A mirror image rather than a turn.
    pub fn flips(&self) -> bool {
        self.det() < 0.0
    }

    /// The angle, radians, a direction at angle `r` points at after the map.
    pub fn angle(&self, r: f32) -> f32 {
        let (x, y) = self.vec((r.cos(), r.sin()));
        y.atan2(x)
    }

    /// The same map, to within `eps` in every coefficient.
    pub fn near(&self, o: &Affine, eps: f32) -> bool {
        (self.a - o.a).abs() <= 1e-4
            && (self.b - o.b).abs() <= 1e-4
            && (self.c - o.c).abs() <= 1e-4
            && (self.d - o.d).abs() <= 1e-4
            && (self.e - o.e).abs() <= eps
            && (self.f - o.f).abs() <= eps
    }

    /// A turn by `angle` radians (clockwise on screen, y down) about `p`.
    pub fn rotation(p: (f32, f32), angle: f32) -> Affine {
        let (s, c) = clean_sin_cos(angle);
        Affine {
            a: c,
            b: -s,
            c: s,
            d: c,
            e: p.0 - (c * p.0 - s * p.1),
            f: p.1 - (s * p.0 + c * p.1),
        }
    }

    /// The reflection across the line through `p` running at `angle`.
    pub fn reflection(p: (f32, f32), angle: f32) -> Affine {
        let (s, c) = clean_sin_cos(2.0 * angle);
        Affine {
            a: c,
            b: s,
            c: s,
            d: -c,
            e: p.0 - (c * p.0 + s * p.1),
            f: p.1 - (s * p.0 - c * p.1),
        }
    }

    /// The affine map `f` is, read off three points `span` apart. `span`
    /// keeps the coefficients exact for maps whose offsets are thousands
    /// of pixels: a unit step would lose them in f32 rounding.
    pub fn from_fn(f: impl Fn((f32, f32)) -> (f32, f32)) -> Affine {
        const SPAN: f32 = 1024.0;
        let o = f((0.0, 0.0));
        let x = f((SPAN, 0.0));
        let y = f((0.0, SPAN));
        Affine {
            a: (x.0 - o.0) / SPAN,
            b: (y.0 - o.0) / SPAN,
            c: (x.1 - o.1) / SPAN,
            d: (y.1 - o.1) / SPAN,
            e: o.0,
            f: o.1,
        }
    }

    /// This map seen through `to`: `to⁻¹`, then `self`, then `to`. A copy
    /// made in document space, brought into a cell's pixels by the
    /// document-to-cell map `to`.
    pub fn conjugate(&self, to: &Affine) -> Option<Affine> {
        Some(to.inverse()?.then(self).then(to))
    }

    /// A spine node's copy. Radius and flow stay: the map is an isometry.
    pub fn node(&self, n: SpineNode) -> SpineNode {
        let (x, y) = self.apply((n.x, n.y));
        SpineNode { x, y, ..n }
    }

    /// A flat end's copy: the point moves, the inward normal turns with it.
    pub fn plane(&self, p: CapPlane) -> CapPlane {
        let (x, y) = self.apply((p.x, p.y));
        let (ux, uy) = self.vec((p.ux, p.uy));
        CapPlane { x, y, ux, uy }
    }

    /// A stamp's copy. An ellipse is its own mirror image about its axes,
    /// so a flipped stamp is the same stamp at the mapped angle.
    pub fn dab(&self, d: Dab) -> Dab {
        let (x, y) = self.apply((d.x, d.y));
        Dab {
            x,
            y,
            angle: self.angle(d.angle),
            ..d
        }
    }

    /// A rect's copy: the box round its mapped corners, clamped to a
    /// `w`×`h` cell. `None` when it falls off the cell.
    pub fn rect(&self, r: DirtyRect, w: u32, h: u32) -> Option<DirtyRect> {
        let corners = [
            (r.min_x as f32, r.min_y as f32),
            (r.max_x as f32, r.min_y as f32),
            (r.max_x as f32, r.max_y as f32),
            (r.min_x as f32, r.max_y as f32),
        ]
        .map(|p| self.apply(p));
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in corners {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        // A corner a hair past a whole pixel is on it: f32 rounding, not
        // a pixel more of the copy.
        let snap = |v: f32| if (v - v.round()).abs() < 1e-3 { v.round() } else { v };
        let x0 = (snap(x0).floor().max(0.0) as u32).min(w);
        let y0 = (snap(y0).floor().max(0.0) as u32).min(h);
        let x1 = (snap(x1).ceil().max(0.0) as u32).min(w);
        let y1 = (snap(y1).ceil().max(0.0) as u32).min(h);
        (x1 > x0 && y1 > y0).then_some(DirtyRect {
            min_x: x0,
            min_y: y0,
            max_x: x1,
            max_y: y1,
        })
    }
}

/// `a.sin_cos()` with values a rounding error from 0 or ±1 made exact, so
/// an upright or level axis maps whole pixels onto whole pixels.
fn clean_sin_cos(a: f32) -> (f32, f32) {
    let tidy = |v: f32| {
        if v.abs() < 1e-6 {
            0.0
        } else if (v.abs() - 1.0).abs() < 1e-6 {
            v.signum()
        } else {
            v
        }
    };
    let (s, c) = a.sin_cos();
    (tidy(s), tidy(c))
}

/// The symmetry switches and axis, for this session only.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Symmetry {
    /// Mirror across the upright axis.
    pub left_right: bool,
    /// Mirror across the level axis.
    pub top_bottom: bool,
    /// Turned copies about the centre.
    pub radial_on: bool,
    /// How many slices radial makes, `RADIAL_MIN..=RADIAL_MAX`. Kept when
    /// radial is off, so turning it on again brings the same count.
    pub radial: u8,
    /// Where the axes cross, in document space. `None` is the canvas's
    /// centre, whatever size the canvas is.
    pub centre: Option<[f32; 2]>,
    /// How far the axes are turned, radians, clockwise on the canvas.
    pub angle: f32,
}

impl Default for Symmetry {
    fn default() -> Self {
        Self {
            left_right: false,
            top_bottom: false,
            radial_on: false,
            radial: 6,
            centre: None,
            angle: 0.0,
        }
    }
}

impl Symmetry {
    /// Whether any stroke makes copies now.
    pub fn on(&self) -> bool {
        self.left_right || self.top_bottom || self.radial_on
    }

    /// The slice count radial uses, held to the menu's range.
    pub fn slices(&self) -> u8 {
        self.radial.clamp(RADIAL_MIN, RADIAL_MAX)
    }

    /// Where the axes cross on a `canvas`-sized document.
    pub fn centre_in(&self, canvas: (f32, f32)) -> (f32, f32) {
        match self.centre {
            Some([x, y]) => (x, y),
            None => (canvas.0 * 0.5, canvas.1 * 0.5),
        }
    }

    /// The axis back on the canvas's centre, upright.
    pub fn reset_axis(&mut self) {
        self.centre = None;
        self.angle = 0.0;
    }

    /// What a new or opened document starts with: everything off and the
    /// axis centred, keeping only the radial count.
    pub fn for_new_document(&self) -> Symmetry {
        Symmetry {
            radial: self.radial,
            ..Symmetry::default()
        }
    }

    /// The direction the upright axis runs, radians: up the canvas when not
    /// turned.
    pub fn up_angle(&self) -> f32 {
        self.angle - FRAC_PI_2
    }

    /// Every copy a stroke makes, in document space, the stroke itself
    /// left out. Empty when symmetry is off.
    pub fn copies(&self, canvas: (f32, f32)) -> Vec<Affine> {
        if !self.on() {
            return Vec::new();
        }
        let c = self.centre_in(canvas);
        let mx = Affine::reflection(c, self.up_angle());
        let my = Affine::reflection(c, self.angle);
        let mut base = vec![Affine::IDENTITY];
        if self.left_right {
            base.push(mx);
        }
        if self.top_bottom {
            base.push(my);
        }
        if self.left_right && self.top_bottom {
            base.push(mx.then(&my));
        }
        let n = if self.radial_on { self.slices() as usize } else { 1 };
        let mut out: Vec<Affine> = Vec::with_capacity(n * base.len());
        for k in 0..n {
            let r = Affine::rotation(c, TAU * k as f32 / n as f32);
            for b in &base {
                let t = b.then(&r);
                if !t.near(&Affine::IDENTITY, 0.01) && !out.iter().any(|o| o.near(&t, 0.01)) {
                    out.push(t);
                }
            }
        }
        out
    }

    /// The mirror lines to show, as angles through the centre, radians in
    /// `0..PI`: one per reflection among the copies. With radial alone there
    /// are none (see [`Self::spokes`]).
    pub fn mirror_lines(&self, canvas: (f32, f32)) -> Vec<f32> {
        let mut lines: Vec<f32> = Vec::new();
        for t in self.copies(canvas).iter().filter(|t| t.flips()) {
            // [[cos 2θ, sin 2θ], [sin 2θ, -cos 2θ]] runs along θ.
            let a = (t.c.atan2(t.a) * 0.5).rem_euclid(PI);
            let same = |b: &f32| {
                let d = (a - b).abs();
                d < 1e-3 || (PI - d) < 1e-3
            };
            if !lines.iter().any(same) {
                lines.push(a);
            }
        }
        lines
    }

    /// The slice edges radial alone shows, as angles from the centre: rays,
    /// the first up the upright axis. Empty unless radial is on with no
    /// mirror, when [`Self::mirror_lines`] shows the slices instead.
    pub fn spokes(&self) -> Vec<f32> {
        if !self.radial_on || self.left_right || self.top_bottom {
            return Vec::new();
        }
        let n = self.slices() as usize;
        (0..n).map(|k| self.up_angle() + TAU * k as f32 / n as f32).collect()
    }
}

/// `rects` with every pair that overlaps, or that one box would hold with
/// little to spare, made one: the undo record and upload of a symmetric
/// stroke, whose copies meet near the centre and lie far apart elsewhere.
pub fn merge_rects(rects: impl IntoIterator<Item = DirtyRect>) -> Vec<DirtyRect> {
    let area = |r: &DirtyRect| (r.max_x - r.min_x) as u64 * (r.max_y - r.min_y) as u64;
    let join = |a: &DirtyRect, b: &DirtyRect| DirtyRect {
        min_x: a.min_x.min(b.min_x),
        min_y: a.min_y.min(b.min_y),
        max_x: a.max_x.max(b.max_x),
        max_y: a.max_y.max(b.max_y),
    };
    let mut out: Vec<DirtyRect> = rects
        .into_iter()
        .filter(|r| r.max_x > r.min_x && r.max_y > r.min_y)
        .collect();
    loop {
        let mut merged = false;
        'scan: for i in 0..out.len() {
            for j in i + 1..out.len() {
                let u = join(&out[i], &out[j]);
                if area(&u) <= area(&out[i]) + area(&out[j]) {
                    out[i] = u;
                    out.swap_remove(j);
                    merged = true;
                    break 'scan;
                }
            }
        }
        if !merged {
            return out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CANVAS: (f32, f32) = (200.0, 100.0);

    fn close(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1e-3 && (a.1 - b.1).abs() < 1e-3
    }

    fn images(s: &Symmetry, p: (f32, f32)) -> Vec<(f32, f32)> {
        s.copies(CANVAS).iter().map(|t| t.apply(p)).collect()
    }

    fn has(ps: &[(f32, f32)], q: (f32, f32)) -> bool {
        ps.iter().any(|&p| close(p, q))
    }

    #[test]
    fn off_makes_no_copies() {
        assert!(Symmetry::default().copies(CANVAS).is_empty());
    }

    #[test]
    fn left_right_mirrors_across_the_upright_axis_through_the_canvas_centre() {
        let s = Symmetry { left_right: true, ..Default::default() };
        let ps = images(&s, (30.0, 20.0));
        assert_eq!(ps.len(), 1);
        assert!(close(ps[0], (170.0, 20.0)), "{ps:?}");
        assert!(s.copies(CANVAS)[0].flips());
    }

    #[test]
    fn top_bottom_mirrors_across_the_level_axis() {
        let s = Symmetry { top_bottom: true, ..Default::default() };
        let ps = images(&s, (30.0, 20.0));
        assert_eq!(ps.len(), 1);
        assert!(close(ps[0], (30.0, 80.0)), "{ps:?}");
    }

    #[test]
    fn both_mirrors_make_three_copies_the_diagonal_one_too() {
        let s = Symmetry { left_right: true, top_bottom: true, ..Default::default() };
        let ps = images(&s, (30.0, 20.0));
        assert_eq!(ps.len(), 3);
        for q in [(170.0, 20.0), (30.0, 80.0), (170.0, 80.0)] {
            assert!(has(&ps, q), "{q:?} in {ps:?}");
        }
        // The diagonal copy is a half turn, not a mirror image.
        assert_eq!(s.copies(CANVAS).iter().filter(|t| t.flips()).count(), 2);
    }

    #[test]
    fn a_moved_axis_mirrors_about_where_it_is() {
        let s = Symmetry { left_right: true, centre: Some([50.0, 50.0]), ..Default::default() };
        assert!(close(images(&s, (30.0, 20.0))[0], (70.0, 20.0)));
    }

    #[test]
    fn a_turned_axis_turns_the_mirror() {
        // Turned a quarter, the upright axis lies level.
        let s = Symmetry { left_right: true, angle: FRAC_PI_2, ..Default::default() };
        assert!(close(images(&s, (30.0, 20.0))[0], (30.0, 80.0)));
    }

    #[test]
    fn radial_turns_copies_evenly_round_the_centre() {
        let s = Symmetry { radial_on: true, radial: 4, ..Default::default() };
        let ps = images(&s, (100.0, 10.0));
        assert_eq!(ps.len(), 3);
        for q in [(140.0, 50.0), (100.0, 90.0), (60.0, 50.0)] {
            assert!(has(&ps, q), "{q:?} in {ps:?}");
        }
        assert!(s.copies(CANVAS).iter().all(|t| !t.flips()));
    }

    #[test]
    fn radial_with_a_mirror_is_a_kaleidoscope() {
        let s = Symmetry { radial_on: true, radial: 6, left_right: true, ..Default::default() };
        let t = s.copies(CANVAS);
        assert_eq!(t.len(), 11, "2n copies, the stroke itself one of them");
        assert_eq!(t.iter().filter(|t| t.flips()).count(), 6);
        assert_eq!(s.mirror_lines(CANVAS).len(), 6);
        assert!(s.spokes().is_empty(), "the mirror lines show the slices");
    }

    #[test]
    fn odd_radial_with_both_mirrors_doubles_the_slices() {
        let s = Symmetry {
            radial_on: true,
            radial: 3,
            left_right: true,
            top_bottom: true,
            ..Default::default()
        };
        assert_eq!(s.copies(CANVAS).len(), 11, "4n copies for odd n");
        let even = Symmetry { radial: 4, ..s };
        assert_eq!(even.copies(CANVAS).len(), 7, "the second mirror is already among 2n");
    }

    #[test]
    fn the_copies_are_a_group() {
        // Every copy of a copy is already a copy (or the stroke itself), so
        // a stroke drawn over one of its own copies makes nothing new.
        let s = Symmetry {
            radial_on: true,
            radial: 5,
            left_right: true,
            top_bottom: true,
            angle: 0.3,
            centre: Some([80.0, 40.0]),
        };
        let mut all = s.copies(CANVAS);
        all.push(Affine::IDENTITY);
        for a in &all {
            for b in &all {
                let ab = a.then(b);
                assert!(all.iter().any(|t| t.near(&ab, 0.01)), "closed");
            }
        }
    }

    #[test]
    fn radial_alone_shows_spokes() {
        let s = Symmetry { radial_on: true, radial: 5, ..Default::default() };
        assert_eq!(s.spokes().len(), 5);
        assert!(s.mirror_lines(CANVAS).is_empty());
        let mirrored = Symmetry { left_right: true, top_bottom: true, ..Default::default() };
        let mut lines = mirrored.mirror_lines(CANVAS);
        lines.sort_by(f32::total_cmp);
        assert_eq!(lines.len(), 2);
        assert!(lines[0].abs() < 1e-4 && (lines[1] - FRAC_PI_2).abs() < 1e-4, "{lines:?}");
    }

    #[test]
    fn a_new_document_keeps_only_the_radial_count() {
        let s = Symmetry {
            left_right: true,
            radial_on: true,
            radial: 9,
            centre: Some([1.0, 2.0]),
            angle: 1.0,
            ..Default::default()
        };
        assert_eq!(s.for_new_document(), Symmetry { radial: 9, ..Default::default() });
    }

    #[test]
    fn conjugating_brings_a_copy_into_a_cell() {
        // A cell drawn at half size, turned a quarter and moved: the copy
        // made there must land on the cell pixel of the document copy.
        let cell_of = |p: (f32, f32)| {
            let (x, y) = (p.0 - 40.0, p.1 - 10.0);
            (y * 2.0, -x * 2.0)
        };
        let to = Affine::from_fn(cell_of);
        let doc = Symmetry { left_right: true, ..Default::default() }.copies(CANVAS)[0];
        let cell = doc.conjugate(&to).unwrap();
        let p = (37.0, 61.0);
        assert!(close(cell.apply(cell_of(p)), cell_of(doc.apply(p))));
        assert!(cell.flips());
        assert!((cell.det().abs() - 1.0).abs() < 1e-4, "still an isometry");
    }

    #[test]
    fn from_fn_holds_offsets_thousands_of_pixels_out() {
        let f = |p: (f32, f32)| (p.0 * 0.6 - p.1 * 0.8 + 7000.0, p.0 * 0.8 + p.1 * 0.6 - 4321.5);
        let t = Affine::from_fn(f);
        let p = (7680.0, 4320.0);
        let (a, b) = (t.apply(p), f(p));
        assert!((a.0 - b.0).abs() < 0.01 && (a.1 - b.1).abs() < 0.01, "{a:?} vs {b:?}");
    }

    #[test]
    fn a_mirrored_dab_and_cut_turn_with_it() {
        let m = Affine::reflection((0.0, 0.0), FRAC_PI_2);
        let d = m.dab(Dab { x: 3.0, y: 1.0, radius: 2.0, ratio: 0.5, angle: 0.3, flow: 1.0 });
        assert!(close((d.x, d.y), (-3.0, 1.0)));
        assert!((d.angle - (PI - 0.3)).abs() < 1e-4, "{}", d.angle);
        let c = m.plane(CapPlane { x: 3.0, y: 1.0, ux: 1.0, uy: 0.0 });
        assert!(close((c.ux, c.uy), (-1.0, 0.0)));
    }

    #[test]
    fn rects_far_apart_stay_apart_and_touching_ones_merge() {
        let r = |x0, y0, x1, y1| DirtyRect { min_x: x0, min_y: y0, max_x: x1, max_y: y1 };
        let apart = merge_rects([r(0, 0, 10, 10), r(1000, 1000, 1010, 1010)]);
        assert_eq!(apart.len(), 2);
        let near = merge_rects([r(0, 0, 10, 10), r(5, 0, 15, 10), r(1000, 0, 1010, 10)]);
        assert_eq!(near.len(), 2);
        assert!(near.contains(&r(0, 0, 15, 10)));
    }

    #[test]
    fn a_mapped_rect_is_clamped_to_the_cell() {
        let m = Affine::reflection((50.0, 0.0), FRAC_PI_2);
        let r = DirtyRect { min_x: 10, min_y: 5, max_x: 20, max_y: 9 };
        assert_eq!(m.rect(r, 100, 100), Some(DirtyRect { min_x: 80, min_y: 5, max_x: 90, max_y: 9 }));
        assert_eq!(m.rect(r, 60, 100), None, "off the cell");
    }
}
