//! Symmetry drawing and Symmetrize, on `AppState`.
//!
//! Symmetry drawing makes every stroke paint copies of itself as it is
//! drawn (the maths is in [`crate::tools::symmetry`]), and Liquify push in
//! its copies; Symmetrize mirrors one side of the same axis onto the other in
//! drawings already made.
//! The axis is for this session only: nothing here is saved, and moving it
//! is not an undo step, like the camera's own options.
//!
//! A child of `app` for the same reason as `select`: it works on
//! `AppState`'s private state directly.

use std::f32::consts::{FRAC_PI_2, PI};
use std::sync::Mutex;

use super::reach::Target;
use super::AppState;
use crate::doc::canvas::{par_rows_as, Canvas, DirtyRect};
use crate::tools::fill::FillSession;
use crate::tools::lasso::Mask;
use crate::tools::ribbon::union_rect;
use crate::tools::selection::Placement;
use crate::tools::symmetry::{Affine, RADIAL_MAX, RADIAL_MIN};
use crate::undo;

/// Which handle on the axis a press took.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymGrab {
    /// The centre dot: slides the axis.
    Move,
    /// The ring further along: turns it about the centre.
    Turn,
}

/// A drag on one of the axis's handles, and the axis as it was at the press.
#[derive(Clone, Copy, Debug)]
pub struct SymDrag {
    pub grab: SymGrab,
    start: [f32; 2],
    centre: (f32, f32),
    angle: f32,
}

/// Which side of the axis Symmetrize copies, and onto which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymmetrizeDir {
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
}

impl SymmetrizeDir {
    pub const ALL: [SymmetrizeDir; 4] = [
        SymmetrizeDir::LeftToRight,
        SymmetrizeDir::RightToLeft,
        SymmetrizeDir::TopToBottom,
        SymmetrizeDir::BottomToTop,
    ];

    /// The side copied from and the side written over.
    pub fn sides(self) -> (&'static str, &'static str) {
        match self {
            SymmetrizeDir::LeftToRight => ("Left", "right"),
            SymmetrizeDir::RightToLeft => ("Right", "left"),
            SymmetrizeDir::TopToBottom => ("Top", "bottom"),
            SymmetrizeDir::BottomToTop => ("Bottom", "top"),
        }
    }
}

/// Turning steps while Shift holds a turn of the axis.
const TURN_STEP: f32 = PI / 12.0;

impl AppState {
    /// Whether the axis shows, with its handles: while anything makes
    /// copies, or the Symmetrize window is open to place it.
    pub fn symmetry_shown(&self) -> bool {
        self.symmetry.on() || self.show_symmetrize
    }

    /// The document size the axis is centred on by default.
    pub fn symmetry_canvas(&self) -> (f32, f32) {
        (self.project.width as f32, self.project.height as f32)
    }

    /// Where the axes cross, in document space.
    pub fn symmetry_centre(&self) -> (f32, f32) {
        self.symmetry.centre_in(self.symmetry_canvas())
    }

    /// The copies a stroke on the active cell paints now, in its pixels.
    /// Empty with symmetry off.
    pub fn cell_copies(&self) -> Vec<Affine> {
        self.copies_at(&self.active_placement())
    }

    /// The copies a stroke on a drawing placed `at` makes now, in that
    /// drawing's pixels.
    pub(super) fn copies_at(&self, at: &Placement) -> Vec<Affine> {
        let doc = self.symmetry.copies(self.symmetry_canvas());
        if doc.is_empty() {
            return doc;
        }
        let to = doc_to_cell_map(at);
        doc.iter().filter_map(|t| t.conjugate(&to)).collect()
    }

    /// The copies of a document point, the point itself left out.
    pub fn symmetry_points(&self, p: (f32, f32)) -> Vec<(f32, f32)> {
        self.symmetry.copies(self.symmetry_canvas()).iter().map(|t| t.apply(p)).collect()
    }

    pub fn toggle_mirror_left_right(&mut self) {
        self.symmetry.left_right = !self.symmetry.left_right;
    }

    pub fn toggle_mirror_top_bottom(&mut self) {
        self.symmetry.top_bottom = !self.symmetry.top_bottom;
    }

    pub fn toggle_radial(&mut self) {
        self.symmetry.radial_on = !self.symmetry.radial_on;
    }

    /// Set the radial slice count, held to the menu's range.
    pub fn set_radial(&mut self, n: u8) {
        self.symmetry.radial = n.clamp(RADIAL_MIN, RADIAL_MAX);
    }

    /// The axis back on the canvas's centre, upright.
    pub fn reset_symmetry_axis(&mut self) {
        self.symmetry.reset_axis();
    }

    /// A press on the axis's handle `grab`, at document point `doc`.
    pub fn sym_down(&mut self, grab: SymGrab, doc: [f32; 2]) {
        self.sym_drag = Some(SymDrag {
            grab,
            start: doc,
            centre: self.symmetry_centre(),
            angle: self.symmetry.angle,
        });
    }

    /// The handle in hand is at document point `doc` now. The centre slides
    /// with the pointer; the ring turns the axis by the angle the pointer has
    /// swept about the centre, in 15° steps while Shift holds it.
    pub fn sym_drag_to(&mut self, doc: [f32; 2]) {
        let Some(d) = self.sym_drag else {
            return;
        };
        match d.grab {
            SymGrab::Move => {
                let (dx, dy) = (doc[0] - d.start[0], doc[1] - d.start[1]);
                self.symmetry.centre = Some([d.centre.0 + dx, d.centre.1 + dy]);
            }
            SymGrab::Turn => {
                let (cx, cy) = d.centre;
                let from = (d.start[1] - cy).atan2(d.start[0] - cx);
                let to = (doc[1] - cy).atan2(doc[0] - cx);
                let mut a = d.angle + (to - from);
                if self.axis_lock_on() {
                    a = (a / TURN_STEP).round() * TURN_STEP;
                }
                // (-π, π]: the same axis either way round.
                self.symmetry.angle = PI - (PI - a).rem_euclid(2.0 * PI);
            }
        }
    }

    pub fn sym_up(&mut self) {
        self.sym_drag = None;
    }

    /// Mirror one side of the axis onto the other in every drawing the reach
    /// takes in (see [`AppState::reach_targets`]): the side written over is
    /// cleared and takes the mirror image of the other. With a selection only
    /// what it covers is written. One undo step; `false` when nothing changed.
    ///
    /// Not a new drawing on a held frame, as a stroke would make (that
    /// would mirror nothing): the drawing on show, like Flip.
    pub fn symmetrize(&mut self, dir: SymmetrizeDir) -> bool {
        self.land_float();
        let mut parts = Vec::new();
        for t in self.reach_targets() {
            parts.extend(self.symmetrize_drawing(dir, &t));
        }
        let changed = !parts.is_empty();
        self.push_parts(parts);
        changed
    }

    /// [`AppState::symmetrize`] on one drawing: its undo patch, if anything
    /// in it changed.
    fn symmetrize_drawing(&mut self, dir: SymmetrizeDir, t: &Target) -> Option<undo::Command> {
        let at = self.target_placement(t)?;
        let target = t.cell;
        let s = self.symmetry;
        let centre = self.symmetry_centre();
        // The line mirrored across, and the normal pointing at the side
        // written over.
        let (line, normal) = match dir {
            SymmetrizeDir::LeftToRight | SymmetrizeDir::RightToLeft => (s.up_angle(), s.angle),
            SymmetrizeDir::TopToBottom | SymmetrizeDir::BottomToTop => (s.angle, s.angle + FRAC_PI_2),
        };
        let away = matches!(dir, SymmetrizeDir::RightToLeft | SymmetrizeDir::BottomToTop);
        let to = doc_to_cell_map(&at);
        let mut m = Affine::reflection(centre, line).conjugate(&to)?;
        let mut c = to.apply(centre);
        let n = to.vec((normal.cos(), normal.sin()));
        let len = n.0.hypot(n.1).max(1e-9);
        let sign = if away { -1.0 } else { 1.0 };
        let n = (sign * n.0 / len, sign * n.1 / len);
        // An upright or level axis on an unturned layer goes onto the pixel
        // grid, so the mirror copies whole pixels and nothing softens.
        if m.b.abs() < 1e-4 && m.c.abs() < 1e-4 {
            m.b = 0.0;
            m.c = 0.0;
            m.a = m.a.signum();
            m.d = m.d.signum();
            if m.a < 0.0 {
                m.e = m.e.round();
                c.0 = m.e * 0.5;
            }
            if m.d < 0.0 {
                m.f = m.f.round();
                c.1 = m.f * 0.5;
            }
        }
        let clip = self.clip_at(&at);
        self.snapshot_pre(target);
        let cell = self.project.cell_mut(target)?;
        cell.dirty = None;
        if let Some(r) = symmetrize_cell(cell, &self.stroke_pre_pixels, m, c, n, clip.as_ref()) {
            cell.mark_dirty(r.min_x, r.min_y, r.max_x - r.min_x, r.max_y - r.min_y);
            self.mark_dirty(target);
        }
        self.take_patch(target)
    }
}

/// Document space to the pixels of a drawing placed `at`, as a map.
fn doc_to_cell_map(at: &Placement) -> Affine {
    Affine::from_fn(|q| at.xf.doc_to_cell(q.0, q.1, at.cw as f32, at.ch as f32, at.pw, at.ph))
}

/// A bucket press and its symmetry copies, painted again for `gap` and
/// `expand`: every press's last fill put back first, then each painted in
/// turn, so one press putting back its box never wipes another's paint. A
/// copy landing in a region an earlier press already fills is left out:
/// filling it twice would lay a see-through fill on twice. Returns what
/// changed, press by press.
pub(super) fn fill_all(
    main: &mut FillSession,
    copies: &mut [FillSession],
    canvas: &mut Canvas,
    pre: &[u8],
    gap: u8,
    expand: u8,
) -> Vec<DirtyRect> {
    let mut rects: Vec<DirtyRect> = Vec::new();
    rects.extend(main.revert(canvas, pre));
    for s in copies.iter_mut() {
        rects.extend(s.revert(canvas, pre));
    }
    rects.extend(main.apply(canvas, pre, gap, expand));
    let mut filled: Vec<usize> = Vec::new();
    for i in 0..copies.len() {
        let seed = copies[i].seed();
        if main.paints(seed) || filled.iter().any(|&j| copies[j].paints(seed)) {
            continue;
        }
        if let Some(r) = copies[i].apply(canvas, pre, gap, expand) {
            rects.push(r);
            filled.push(i);
        }
    }
    rects
}

/// Write over every pixel of `canvas` on the side of the line through `c`
/// that normal `n` points at with the pixel the reflection `m` brings it
/// from, read from `pre` (the canvas as it was). Pixels on the line and
/// behind it stay. With `clip`, only what it covers, by how much. Returns
/// the box of what changed.
fn symmetrize_cell(
    canvas: &mut Canvas,
    pre: &[u8],
    m: Affine,
    c: (f32, f32),
    n: (f32, f32),
    clip: Option<&Mask>,
) -> Option<DirtyRect> {
    let (w, h) = (canvas.width as usize, canvas.height as usize);
    if w == 0 || h == 0 || pre.len() != w * h * 4 {
        return None;
    }
    let found: Mutex<Option<DirtyRect>> = Mutex::new(None);
    let px = canvas.pixels_mut();
    // A bilinear read is a few times a copy's cost.
    par_rows_as(px, w * 4, 16, |first, band| {
        let mut local: Option<DirtyRect> = None;
        for (i, row) in band.chunks_exact_mut(w * 4).enumerate() {
            let y = first + i;
            let fy = y as f32 + 0.5;
            let mut span: Option<(usize, usize)> = None;
            for x in 0..w {
                let fx = x as f32 + 0.5;
                if (fx - c.0) * n.0 + (fy - c.1) * n.1 <= 1e-3 {
                    continue;
                }
                let cov = clip.map_or(255, |k| k.at(x as u32, y as u32));
                if cov == 0 {
                    continue;
                }
                let (sx, sy) = m.apply((fx, fy));
                let v = sample(pre, w, h, sx - 0.5, sy - 0.5);
                let at = x * 4;
                let old = [row[at], row[at + 1], row[at + 2], row[at + 3]];
                let out = if cov == 255 { v } else { mix(old, v, cov) };
                if out != old {
                    row[at..at + 4].copy_from_slice(&out);
                    span = Some(span.map_or((x, x), |(a, _)| (a, x)));
                }
            }
            if let Some((a, b)) = span {
                let r = DirtyRect {
                    min_x: a as u32,
                    min_y: y as u32,
                    max_x: b as u32 + 1,
                    max_y: y as u32 + 1,
                };
                local = Some(union_rect(local, r));
            }
        }
        if let Some(r) = local {
            let mut g = found.lock().unwrap_or_else(|e| e.into_inner());
            *g = Some(union_rect(*g, r));
        }
    });
    found.into_inner().unwrap_or_else(|e| e.into_inner())
}

/// The straight-alpha pixel of `pre` at pixel coordinates `(x, y)`: that
/// pixel itself when the point is one's centre, else the four round it
/// mixed by area, through premultiplied alpha so a clear neighbour lends no
/// colour. Off the cell is clear.
fn sample(pre: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4] {
    let at = |ix: i32, iy: i32| -> [u8; 4] {
        if ix < 0 || iy < 0 || ix as usize >= w || iy as usize >= h {
            return [0; 4];
        }
        let i = (iy as usize * w + ix as usize) * 4;
        [pre[i], pre[i + 1], pre[i + 2], pre[i + 3]]
    };
    let (rx, ry) = (x.round(), y.round());
    if (x - rx).abs() < 1e-3 && (y - ry).abs() < 1e-3 {
        return at(rx as i32, ry as i32);
    }
    let (x0, y0) = (x.floor(), y.floor());
    let (tx, ty) = (x - x0, y - y0);
    let (x0, y0) = (x0 as i32, y0 as i32);
    let mut acc = [0f32; 4];
    for (dx, dy, k) in [
        (0, 0, (1.0 - tx) * (1.0 - ty)),
        (1, 0, tx * (1.0 - ty)),
        (0, 1, (1.0 - tx) * ty),
        (1, 1, tx * ty),
    ] {
        let p = at(x0 + dx, y0 + dy);
        let a = p[3] as f32 * k;
        acc[0] += p[0] as f32 * a;
        acc[1] += p[1] as f32 * a;
        acc[2] += p[2] as f32 * a;
        acc[3] += a;
    }
    unpremul(acc)
}

/// `old` moved toward `new` by `cov`/255, through premultiplied alpha.
fn mix(old: [u8; 4], new: [u8; 4], cov: u8) -> [u8; 4] {
    let t = cov as f32 / 255.0;
    let mut acc = [0f32; 4];
    for (p, k) in [(old, 1.0 - t), (new, t)] {
        let a = p[3] as f32 * k;
        acc[0] += p[0] as f32 * a;
        acc[1] += p[1] as f32 * a;
        acc[2] += p[2] as f32 * a;
        acc[3] += a;
    }
    unpremul(acc)
}

/// Premultiplied sums (colour × alpha, alpha) back to straight RGBA8.
fn unpremul(acc: [f32; 4]) -> [u8; 4] {
    if acc[3] < 0.5 {
        return [0; 4];
    }
    let a = acc[3];
    let c = |v: f32| (v / a).round().clamp(0.0, 255.0) as u8;
    [c(acc[0]), c(acc[1]), c(acc[2]), a.round().clamp(0.0, 255.0) as u8]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::select_mask::SelShape;
    use crate::tools::ActiveTool;

    const RED: [u8; 4] = [255, 0, 0, 255];

    fn sized(w: u32, h: u32) -> AppState {
        let mut st = AppState::for_test();
        st.reset_with(w, h, 24.0);
        st.brush.color = RED;
        st.brush.opacity = 1.0;
        st
    }

    fn state() -> AppState {
        sized(64, 32)
    }

    fn px(st: &AppState, x: u32, y: u32) -> [u8; 4] {
        let id = st.project.resolved_current().expect("a drawing");
        let c = st.project.cell(id).unwrap();
        let i = ((y * c.width + x) * 4) as usize;
        let p = c.pixels();
        [p[i], p[i + 1], p[i + 2], p[i + 3]]
    }

    fn paint(st: &mut AppState, (x0, y0, x1, y1): (u32, u32, u32, u32), rgba: [u8; 4]) {
        let id = st.project.ensure_active_cell();
        let c = st.project.cell_mut(id).unwrap();
        let w = c.width;
        let p = c.pixels_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                p[i..i + 4].copy_from_slice(&rgba);
            }
        }
    }

    /// A plain round stroke from `from` to `to`. No grain or noise: those
    /// are anchored to the paper, so a copy is meant to differ there.
    fn stroke(st: &mut AppState, from: (f32, f32), to: (f32, f32)) {
        st.set_tool(ActiveTool::PENCIL);
        st.brush.mode = crate::tools::BrushMode::Ribbon;
        st.brush.grain = 0.0;
        st.brush.noise = 0.0;
        st.pointer_down(st.make_sample(from.0, from.1, 0.0));
        for i in 1..=8 {
            let t = i as f32 / 8.0;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            st.pointer_move(st.make_sample(p.0, p.1, 0.01 * i as f32));
        }
        st.pointer_up();
    }

    fn alpha_at(st: &AppState, x: u32, y: u32) -> u8 {
        px(st, x, y)[3]
    }

    #[test]
    fn a_stroke_paints_its_mirror_image_across_the_canvas_centre() {
        let mut st = state();
        st.toggle_mirror_left_right();
        stroke(&mut st, (8.0, 8.0), (20.0, 8.0));
        for x in [8, 14, 20] {
            let mx = 63 - x;
            assert!(alpha_at(&st, x, 8) > 0, "the stroke at {x}");
            assert_eq!(alpha_at(&st, x, 8), alpha_at(&st, mx, 8), "its copy at {mx}");
        }
        assert_eq!(alpha_at(&st, 32, 8), 0, "nothing between");
    }

    #[test]
    fn a_symmetric_stroke_is_one_undo_step_of_two_small_patches() {
        let mut st = state();
        st.toggle_mirror_left_right();
        stroke(&mut st, (4.0, 4.0), (10.0, 4.0));
        let id = st.project.resolved_current().unwrap();
        let bytes = st.history.last_patch_bytes();
        // Two boxes round the copies, not one across the canvas.
        let whole = 2 * 64 * 32 * 4;
        assert!(bytes > 0 && bytes < whole / 2, "{bytes} bytes");
        st.undo();
        assert_eq!(alpha_at(&st, 6, 4), 0);
        assert_eq!(alpha_at(&st, 57, 4), 0);
        assert!(st.project.cell(id).is_some());
        st.redo();
        assert!(alpha_at(&st, 6, 4) > 0 && alpha_at(&st, 57, 4) > 0);
    }

    /// Every box of cell `id` waiting to go up to the GPU.
    fn queued(st: &AppState, id: crate::doc::layer::CellId) -> Vec<DirtyRect> {
        use crate::app::Dirty;
        let mut out: Vec<DirtyRect> = st.split_dirty.get(&id).cloned().unwrap_or_default();
        match st.cell_dirty.get(&id) {
            Some(Dirty::Rect(r)) => out.push(*r),
            Some(Dirty::Clean) => {}
            // No texture yet, or a whole upload: everything goes.
            _ => out.push(DirtyRect { min_x: 0, min_y: 0, max_x: u32::MAX, max_y: u32::MAX }),
        }
        out
    }

    fn goes_up(st: &AppState, id: crate::doc::layer::CellId, x: u32, y: u32) -> bool {
        queued(st, id).iter().any(|r| (r.min_x..r.max_x).contains(&x) && (r.min_y..r.max_y).contains(&y))
    }

    #[test]
    fn undo_and_redo_send_every_copy_back_to_the_screen() {
        use crate::app::Dirty;
        let mut st = state();
        st.toggle_mirror_left_right();
        stroke(&mut st, (4.0, 4.0), (10.0, 4.0));
        let id = st.project.resolved_current().unwrap();
        // The texture is up to date, as it is between frames in the app.
        st.cell_dirty.insert(id, Dirty::Clean);
        st.split_dirty.clear();
        st.undo();
        assert!(goes_up(&st, id, 6, 4), "the stroke");
        assert!(goes_up(&st, id, 57, 4), "its copy: undone in memory, still on screen");
        assert!(!goes_up(&st, id, 32, 4), "not one box across the space between");
        st.cell_dirty.insert(id, Dirty::Clean);
        st.split_dirty.clear();
        st.redo();
        assert!(goes_up(&st, id, 6, 4) && goes_up(&st, id, 57, 4), "redo too");
    }

    #[test]
    fn four_way_strokes_land_in_every_quarter() {
        let mut st = state();
        st.toggle_mirror_left_right();
        st.toggle_mirror_top_bottom();
        stroke(&mut st, (6.0, 6.0), (10.0, 6.0));
        for (x, y) in [(8, 6), (55, 6), (8, 25), (55, 25)] {
            assert!(alpha_at(&st, x, y) > 0, "a copy at {x},{y}");
        }
    }

    #[test]
    fn off_paints_the_stroke_alone() {
        let mut st = state();
        stroke(&mut st, (8.0, 8.0), (20.0, 8.0));
        assert!(alpha_at(&st, 14, 8) > 0);
        assert_eq!(alpha_at(&st, 49, 8), 0);
    }

    #[test]
    fn a_moved_and_turned_axis_moves_the_copies() {
        let mut st = state();
        st.toggle_mirror_left_right();
        st.sym_down(SymGrab::Move, [32.0, 16.0]);
        st.sym_drag_to([22.0, 16.0]);
        st.sym_up();
        assert_eq!(st.symmetry_centre(), (22.0, 16.0));
        let pts = st.symmetry_points((10.0, 5.0));
        assert!((pts[0].0 - 34.0).abs() < 1e-3 && (pts[0].1 - 5.0).abs() < 1e-3, "{pts:?}");
        // A quarter turn swings the ring from straight up to straight right.
        st.sym_down(SymGrab::Turn, [22.0, 6.0]);
        st.sym_drag_to([32.0, 16.0]);
        st.sym_up();
        assert!((st.symmetry.angle - FRAC_PI_2).abs() < 1e-4, "{}", st.symmetry.angle);
        st.reset_symmetry_axis();
        assert_eq!(st.symmetry_centre(), (32.0, 16.0));
        assert_eq!(st.symmetry.angle, 0.0);
    }

    #[test]
    fn a_new_document_turns_symmetry_off() {
        let mut st = state();
        st.toggle_mirror_left_right();
        st.set_radial(9);
        st.symmetry.centre = Some([1.0, 1.0]);
        st.reset_with(32, 32, 24.0);
        assert!(!st.symmetry.on());
        assert_eq!(st.symmetry.centre, None);
        assert_eq!(st.symmetry.radial, 9, "the count is kept");
    }

    /// Total alpha over `x0..x1, y0..y1`.
    fn ink(st: &AppState, (x0, y0, x1, y1): (u32, u32, u32, u32)) -> u32 {
        let mut sum = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                sum += alpha_at(st, x, y) as u32;
            }
        }
        sum
    }

    #[test]
    fn a_flat_end_cut_leaves_no_notch_in_a_copy_running_through_it() {
        let mut st = state();
        st.toggle_mirror_left_right();
        st.set_tool(ActiveTool::PENCIL);
        st.brush.mode = crate::tools::BrushMode::Ribbon;
        st.brush.grain = 0.0;
        st.brush.noise = 0.0;
        st.brush.radius = 2.0;
        st.brush.cap = crate::tools::StrokeCap::Flat;
        // Starts at x = 36, past the axis at 32, heading left: the copy
        // starts at 27 heading right, straight through the stroke's start.
        // The start is cut while the pen is still down; cutting it must not
        // take a bite out of the copy there.
        let (from, to) = ((36.0, 16.0), (8.0, 16.0));
        st.pointer_down(st.make_sample(from.0, from.1, 0.0));
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            st.pointer_move(st.make_sample(p.0, p.1, 0.01 * i as f32));
        }
        for x in 34..44 {
            assert!(alpha_at(&st, x, 16) > 0, "a notch at {x} while drawing");
        }
        st.pointer_up();
        for x in 10..54 {
            assert!(alpha_at(&st, x, 16) > 0, "a gap at {x}");
        }
        for x in 10..30 {
            assert_eq!(alpha_at(&st, x, 16), alpha_at(&st, 63 - x, 16), "mirrored at {x}");
        }
    }

    fn stroke_flat(st: &mut AppState, from: (f32, f32), to: (f32, f32)) {
        st.pointer_down(st.make_sample(from.0, from.1, 0.0));
        for i in 1..=16 {
            let t = i as f32 / 16.0;
            let p = (from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t);
            st.pointer_move(st.make_sample(p.0, p.1, 0.01 * i as f32));
        }
        st.pointer_up();
    }

    #[test]
    fn a_krita_brush_paints_its_copies_too() {
        let mut st = sized(128, 64);
        st.toggle_mirror_left_right();
        st.set_tool(ActiveTool::PENCIL);
        st.brush.mode = crate::tools::BrushMode::Krita;
        st.brush.radius = 6.0;
        stroke_flat(&mut st, (10.0, 20.0), (40.0, 30.0));
        let left = ink(&st, (0, 0, 64, 64));
        let right = ink(&st, (64, 0, 128, 64));
        assert!(left > 0, "the stroke");
        // The same dabs mirrored; the paper grain stays where it is.
        let ratio = right as f32 / left as f32;
        assert!((0.8..1.25).contains(&ratio), "{left} vs {right}");
        st.undo();
        assert_eq!(ink(&st, (0, 0, 128, 64)), 0, "one undo step takes both");
    }

    #[test]
    fn a_shape_paints_its_copies() {
        let mut st = state();
        st.toggle_mirror_top_bottom();
        st.set_tool(ActiveTool::Shape);
        st.brush.shape_kind = crate::tools::ShapeKind::Line;
        st.brush.radius = 1.0;
        st.pointer_down(st.make_sample(10.0, 4.5, 0.0));
        st.pointer_move(st.make_sample(30.0, 4.5, 0.1));
        st.pointer_up();
        assert!(alpha_at(&st, 20, 4) > 0, "the line");
        assert!(alpha_at(&st, 20, 27) > 0, "its copy below");
        st.undo();
        assert_eq!(alpha_at(&st, 20, 27), 0);
    }

    #[test]
    fn a_fill_fills_each_side_of_a_wall_and_one_region_once() {
        let mut st = state();
        st.set_tool(ActiveTool::Fill);
        st.brush.color = RED;
        st.brush.opacity = 0.5;
        st.toggle_mirror_left_right();
        // Bare canvas is one region: the copy lands in it and is skipped,
        // so a half-strength fill isn't laid on twice.
        st.pointer_down(st.make_sample(10.0, 10.0, 0.0));
        st.pointer_up();
        let once = px(&st, 50, 10)[3];
        assert!((120..=135).contains(&once), "half strength, once: {once}");
        st.undo();
        // A wall down the middle: two regions, one filled by each press.
        paint(&mut st, (31, 0, 33, 32), [0, 0, 0, 255]);
        st.brush.opacity = 1.0;
        st.pointer_down(st.make_sample(10.0, 10.0, 0.0));
        st.pointer_up();
        assert_eq!(px(&st, 10, 10), RED);
        assert_eq!(px(&st, 50, 10), RED, "the copy's side");
        st.undo();
        assert_eq!(px(&st, 50, 10)[3], 0, "one undo step takes both");
    }

    #[test]
    fn a_lasso_fill_fills_its_copies() {
        use crate::app::lasso_fill::{FillMode, LassoHeld};
        let mut st = state();
        st.set_tool(ActiveTool::Fill);
        st.set_fill_mode(FillMode::Lasso);
        st.brush.color = RED;
        st.brush.opacity = 1.0;
        st.toggle_mirror_left_right();
        st.fill_lasso_down((4.0, 4.0), LassoHeld::default());
        for p in [(12.0, 4.0), (12.0, 12.0), (4.0, 12.0)] {
            st.fill_lasso_move(p);
        }
        st.fill_lasso_up();
        assert_eq!(px(&st, 8, 8), RED);
        assert_eq!(px(&st, 55, 8), RED, "the mirrored square");
        assert_eq!(px(&st, 32, 8)[3], 0, "nothing between");
        st.undo();
        assert_eq!(px(&st, 55, 8)[3], 0);
    }

    #[test]
    fn far_apart_regions_wait_to_go_up_one_by_one() {
        use crate::app::Dirty;
        let mut st = state();
        let id = st.project.ensure_active_cell();
        st.cell_dirty.insert(id, Dirty::Clean);
        let r = |x0, x1| DirtyRect { min_x: x0, min_y: 0, max_x: x1, max_y: 4 };
        st.mark_regions(id, &[r(0, 4), r(60, 64)]);
        assert_eq!(st.cell_dirty[&id], Dirty::Clean, "not one box across the cell");
        assert_eq!(st.split_dirty[&id].len(), 2);
        // With a whole upload already coming, nothing waits on the side.
        st.cell_dirty.insert(id, Dirty::Full);
        st.split_dirty.clear();
        st.mark_regions(id, &[r(0, 4), r(60, 64)]);
        assert!(st.split_dirty.get(&id).is_none());
    }

    #[test]
    fn symmetrize_left_to_right_replaces_the_right_side_exactly() {
        let mut st = state();
        paint(&mut st, (4, 4, 10, 8), RED);
        // Something already on the right goes: that side is replaced.
        paint(&mut st, (40, 20, 44, 24), [0, 0, 255, 255]);
        assert!(st.symmetrize(SymmetrizeDir::LeftToRight));
        for y in 4..8 {
            for x in 4..10 {
                assert_eq!(px(&st, x, y), RED, "source kept at {x},{y}");
                assert_eq!(px(&st, 63 - x, y), RED, "mirrored to {},{y}", 63 - x);
            }
        }
        assert_eq!(px(&st, 42, 22), [0; 4], "the right side was cleared");
        st.undo();
        assert_eq!(px(&st, 42, 22), [0, 0, 255, 255]);
        assert_eq!(px(&st, 55, 5), [0; 4]);
    }

    #[test]
    fn symmetrize_right_to_left_and_top_to_bottom_go_the_way_they_say() {
        let mut st = state();
        paint(&mut st, (50, 2, 54, 6), RED);
        assert!(st.symmetrize(SymmetrizeDir::RightToLeft));
        assert_eq!(px(&st, 63 - 51, 3), RED);
        assert_eq!(px(&st, 51, 3), RED, "the source stays");
        assert!(st.symmetrize(SymmetrizeDir::TopToBottom));
        assert_eq!(px(&st, 51, 31 - 3), RED);
        assert_eq!(px(&st, 12, 28), RED);
        assert!(!st.symmetrize(SymmetrizeDir::BottomToTop), "already symmetric: nothing to do");
        paint(&mut st, (20, 24, 22, 26), [0, 0, 255, 255]);
        assert!(st.symmetrize(SymmetrizeDir::BottomToTop));
        assert_eq!(px(&st, 21, 31 - 25), [0, 0, 255, 255], "the top takes the bottom");
    }

    #[test]
    fn symmetrize_holds_to_the_selection() {
        let mut st = state();
        paint(&mut st, (4, 4, 10, 28), RED);
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = SelShape::Rect;
        // A box over the right half's top only.
        st.select_down((32.0, 0.0), None);
        st.select_move((64.0, 16.0));
        st.select_up();
        assert!(st.symmetrize(SymmetrizeDir::LeftToRight));
        assert_eq!(px(&st, 56, 8), RED, "inside the selection");
        assert_eq!(px(&st, 56, 24), [0; 4], "outside it, left alone");
    }

    #[test]
    fn symmetrize_takes_every_picked_layer_and_picked_drawing_in_one_undo() {
        let mut st = state();
        paint(&mut st, (4, 4, 10, 8), RED);
        for _ in 0..2 {
            st.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
            paint(&mut st, (4, 4, 10, 8), RED);
        }
        st.project.goto(0);
        st.project.add_layer();
        paint(&mut st, (4, 4, 10, 8), RED);
        st.selected_layers.insert(st.project.layers[0].uid);
        let at = |st: &AppState, li: usize, f: usize, x: u32| {
            let id = st.project.layers[li].resolve(f).unwrap();
            st.project.cell(id).unwrap().px(x, 5)
        };
        let steps = st.history.undo_len();
        assert!(st.symmetrize(SymmetrizeDir::LeftToRight));
        assert_eq!((at(&st, 0, 0, 57), at(&st, 1, 0, 57)), (RED, RED), "both layers");
        assert_eq!(at(&st, 0, 1, 57), [0; 4], "this frame's drawings only");
        assert_eq!(st.history.undo_len(), steps + 1);
        st.undo();
        assert_eq!((at(&st, 0, 0, 57), at(&st, 1, 0, 57)), ([0; 4], [0; 4]));

        st.selected_layers.clear();
        st.reach = crate::app::Reach::Picked;
        st.track_sel = [(0, 2)].into_iter().collect();
        assert!(st.symmetrize(SymmetrizeDir::LeftToRight));
        assert_eq!((at(&st, 1, 0, 57), at(&st, 0, 2, 57)), (RED, RED), "this one and the picked one");
        assert_eq!((at(&st, 0, 0, 57), at(&st, 0, 1, 57)), ([0; 4], [0; 4]));
        assert_eq!(st.track_sel.len(), 1, "still picked");
    }

    #[test]
    fn symmetrize_on_no_drawing_does_nothing() {
        let mut st = state();
        assert!(!st.symmetrize(SymmetrizeDir::LeftToRight));
        assert!(!st.history.can_undo());
    }

    #[test]
    fn a_turned_axis_symmetrizes_through_its_own_line() {
        let mut st = sized(64, 64);
        paint(&mut st, (28, 4, 36, 12), RED);
        // Turned a quarter, left → right mirrors the top onto the bottom.
        st.symmetry.angle = FRAC_PI_2;
        assert!(st.symmetrize(SymmetrizeDir::LeftToRight));
        assert_eq!(px(&st, 32, 63 - 8), RED);
    }
}
