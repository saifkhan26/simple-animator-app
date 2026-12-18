//! The Liquify tool's session: a warp of the current drawing — and the one on
//! show on each other layer picked — painted with the pen and kept live until
//! it is applied or cancelled.
//!
//! The drawing as the session found it is the stroke snapshot
//! (`stroke_pre_pixels`), held for the whole session; every frame the area
//! the brush reached is resampled from it through the warp field into the
//! cell itself, so what's on screen is the result and every texture that
//! follows the cell (clip cuts, onion) follows the warp too. See
//! [`crate::tools::liquify`] for the field.
//!
//! The other picked layers' drawings follow live, each resampled from a copy
//! of its own through the same field. The rest of what the reach takes in —
//! the drawings picked in the Timeline, or all of them — is warped as the
//! session lands (see [`crate::app::reach`]).
//!
//! The session ends — the warp lands as one undo step — on Enter, on a tool,
//! frame or layer change, on any edit that lands a float, or on a structural
//! edit. Esc throws it away; Ctrl+Z inside it takes back one stroke.
//!
//! A child of `app` for the same reason as `select`: it works on
//! `AppState`'s private state directly.

use std::sync::Arc;

use super::reach::Target;
use super::{AppState, Dirty};
use crate::tools::ribbon::union_rect;
use crate::doc::canvas::{Canvas, DirtyRect};
use crate::doc::layer::CellId;
use crate::input::pointer::PointerSample;
use crate::tools::lasso::Mask;
use crate::tools::liquify::{edge_weights, resample, resample_field, LiquifyField, LiquifyMode, PushDab, MIN_RADIUS, STEP};
use crate::tools::selection::Placement;
use crate::tools::symmetry::Affine;
use crate::tools::ActiveTool;
use crate::undo;

/// What the per-stroke copies of the field, kept for Ctrl+Z, may take
/// between them; the oldest go first.
const BACKUP_BYTES: usize = 256 << 20;

/// Grid points a side of a tile of the field, the unit a stroke's backup
/// keeps: 128 pixels.
const TILE: usize = 32;

/// A tile's (column, row) among the field's tiles.
type TileAt = (usize, usize);

/// The field as it was before one stroke, kept only where the stroke
/// wrote: each tile it reached, saved the first time a dab did. A copy of
/// the whole field at every pen-down was 16 MB on an 8K drawing.
#[derive(Default)]
struct StrokeBackup {
    /// Each tile kept, and the values its points had.
    tiles: Vec<(TileAt, Vec<[f32; 2]>)>,
    saved: std::collections::HashSet<TileAt>,
}

impl StrokeBackup {
    /// Keep the tiles under grid points `(i0..=i1, j0..=j1)` not kept yet,
    /// before a dab writes there.
    fn save(&mut self, field: &LiquifyField, (i0, i1, j0, j1): (usize, usize, usize, usize)) {
        for tj in j0 / TILE..=j1 / TILE {
            for ti in i0 / TILE..=i1 / TILE {
                if !self.saved.insert((ti, tj)) {
                    continue;
                }
                let (x0, x1) = (ti * TILE, ((ti + 1) * TILE).min(field.nw));
                let (y0, y1) = (tj * TILE, ((tj + 1) * TILE).min(field.nh));
                let mut v = Vec::with_capacity((x1 - x0) * (y1 - y0));
                for j in y0..y1 {
                    v.extend_from_slice(&field.d[j * field.nw + x0..j * field.nw + x1]);
                }
                self.tiles.push(((ti, tj), v));
            }
        }
    }

    /// Put the kept tiles back.
    fn restore(&self, field: &mut LiquifyField) {
        for &((ti, tj), ref v) in &self.tiles {
            let (x0, x1) = (ti * TILE, ((ti + 1) * TILE).min(field.nw));
            for (r, j) in (tj * TILE..((tj + 1) * TILE).min(field.nh)).enumerate() {
                let w = x1 - x0;
                field.d[j * field.nw + x0..j * field.nw + x1].copy_from_slice(&v[r * w..(r + 1) * w]);
            }
        }
    }

    fn bytes(&self) -> usize {
        self.tiles.iter().map(|(_, v)| v.len() * std::mem::size_of::<[f32; 2]>()).sum()
    }
}

/// What one brush — the pen's, or a symmetry copy of it — has changed the
/// field under since the drawings were last resampled.
#[derive(Clone, Default)]
struct Pending {
    rect: Option<DirtyRect>,
    /// Where its dabs landed.
    dabs: Vec<(f32, f32)>,
}

/// Another picked layer's drawing, warped live along with the one in hand.
struct Follower {
    cell: CellId,
    /// Its pixels as the session found them.
    pre: Vec<u8>,
    placement: Placement,
    clip: Option<Arc<Mask>>,
    alpha_lock: bool,
    /// Its pixels the warp has written since the session began.
    touched: Option<DirtyRect>,
}

/// A warp under way: painted on one drawing, and followed by the drawing on
/// show on each other layer picked with it.
pub struct LiquifySession {
    /// The drawing the pen is on: the active layer's, or with nothing there
    /// to warp the first picked layer's that has something. The field is in
    /// its pixels.
    pub cell: CellId,
    pub field: LiquifyField,
    /// How far each grid point may move — the selection's soft edge.
    edge: Vec<f32>,
    /// The edge falloff `edge` was built for, to rebuild it when it changes.
    edge_width: f32,
    /// The selection as this drawing sees it; `None` warps the whole drawing.
    pub clip: Option<Arc<Mask>>,
    alpha_lock: bool,
    /// Where the drawing sits in the document: what carries the pen to it,
    /// and the warp from it to the others.
    pub placement: Placement,
    followers: Vec<Follower>,
    /// Pixels of `cell` the field has changed under since the session began.
    touched: Option<DirtyRect>,
    /// Where the last dab landed, while the pen is down.
    last: Option<(f32, f32)>,
    /// Where the pen has got to since, and its pressure there: dabbed toward
    /// once a frame (see [`AppState::flush_liquify`]).
    aim: Option<((f32, f32), f32)>,
    /// What each copy of the brush changed since the last resample, the
    /// pen's own first. Apart, because copies can land far from each other.
    pending: Vec<Pending>,
    /// The field before each stroke, newest last: what Ctrl+Z goes back to.
    backups: Vec<StrokeBackup>,
}

impl LiquifySession {
    /// The drawings it shows on, the pen's first.
    fn cells(&self) -> Vec<CellId> {
        std::iter::once(self.cell).chain(self.followers.iter().map(|f| f.cell)).collect()
    }
}

/// `r` kept inside a `cw`×`ch` cell, or `None` where they don't meet.
fn inside(r: DirtyRect, cw: u32, ch: u32) -> Option<DirtyRect> {
    let r = DirtyRect {
        min_x: r.min_x.min(cw),
        min_y: r.min_y.min(ch),
        max_x: r.max_x.min(cw),
        max_y: r.max_y.min(ch),
    };
    (r.max_x > r.min_x && r.max_y > r.min_y).then_some(r)
}

/// `p`, in the pixels of the drawing placed `from`, in those of the one
/// placed `to`.
fn carry(p: (f32, f32), from: &Placement, to: &Placement) -> (f32, f32) {
    let d = from.xf.cell_to_doc(p.0, p.1, from.cw as f32, from.ch as f32, from.pw, from.ph);
    to.xf.doc_to_cell(d.0, d.1, to.cw as f32, to.ch as f32, to.pw, to.ph)
}

/// How a drawing takes a warp: where it sits, and what holds it back.
struct Warped<'a> {
    at: &'a Placement,
    clip: Option<&'a Mask>,
    alpha_lock: bool,
}

/// Resample what `work` changed of a drawing from `pre`, its pixels as the
/// warp found it. The field is that of the drawing placed at `p0`, read as a
/// warp of the document: a drawing placed the same way takes it as it is, and
/// any other has each pixel sent into that drawing's space, warped there, and
/// sent back. With `reach`, only what `work`'s dabs reached (see
/// `resample_field`). Returns the boxes written.
fn warp_cell(
    c: &mut Canvas,
    pre: &[u8],
    to: &Warped,
    (field, p0): (&LiquifyField, &Placement),
    work: &[Pending],
    reach: Option<f32>,
) -> Vec<DirtyRect> {
    let (cw, ch) = (c.width, c.height);
    let same = to.at == p0;
    let mut out = Vec::new();
    for w in work {
        let Some(r) = w.rect else {
            continue;
        };
        if same {
            let Some(r) = inside(r, cw, ch) else {
                continue;
            };
            let dabs = reach.map(|reach| (w.dabs.as_slice(), reach));
            resample_field(pre, cw, ch, r, c.pixels_mut(), to.clip, to.alpha_lock, field, dabs);
            out.push(r);
            continue;
        }
        // Where the warp can reach in this drawing.
        let corner = |x: u32, y: u32| carry((x as f32, y as f32), p0, to.at);
        let at = [
            corner(r.min_x, r.min_y),
            corner(r.max_x, r.min_y),
            corner(r.min_x, r.max_y),
            corner(r.max_x, r.max_y),
        ];
        let lo = |v: f32| (v.floor() - 2.0).max(0.0) as u32;
        let hi = |v: f32| (v.ceil() + 2.0).max(0.0) as u32;
        let box_ = DirtyRect {
            min_x: lo(at.iter().map(|c| c.0).fold(f32::INFINITY, f32::min)),
            min_y: lo(at.iter().map(|c| c.1).fold(f32::INFINITY, f32::min)),
            max_x: hi(at.iter().map(|c| c.0).fold(f32::NEG_INFINITY, f32::max)),
            max_y: hi(at.iter().map(|c| c.1).fold(f32::NEG_INFINITY, f32::max)),
        };
        let Some(r) = inside(box_, cw, ch) else {
            continue;
        };
        let src = |x: f32, y: f32| -> Option<(f32, f32)> {
            let c0 = carry((x, y), to.at, p0);
            let d = field.at(c0.0, c0.1);
            (d != [0.0, 0.0]).then(|| carry((c0.0 + d[0], c0.1 + d[1]), p0, to.at))
        };
        resample(pre, cw, ch, r, c.pixels_mut(), to.clip, to.alpha_lock, &src);
        out.push(r);
    }
    for r in &out {
        c.mark_dirty(r.min_x, r.min_y, r.max_x - r.min_x, r.max_y - r.min_y);
    }
    out
}

impl AppState {
    /// The drawings a warp started now shows on: the one on this frame on
    /// each layer picked that shows and may be edited, the pen's first.
    pub(super) fn liquify_targets(&self) -> Vec<Target> {
        let f = self.project.current_frame;
        let mut out: Vec<Target> = Vec::new();
        for li in self.lift_layers() {
            let Some(cell) = self.project.layers[li].resolve(f).filter(|_| self.project.shows(li)) else {
                continue;
            };
            if !out.iter().any(|t| t.cell == cell) {
                out.push(Target { cell, li, f });
            }
        }
        out
    }

    /// Whether the warp in hand is still the one of the drawings on show.
    fn liquify_is_here(&self) -> bool {
        self.liquify.as_ref().is_some_and(|l| {
            let here = self.liquify_targets();
            l.cells().into_iter().eq(here.into_iter().map(|t| t.cell))
        })
    }

    /// A pen position, given in the active layer's pixels, in those of the
    /// drawing in hand: the same, unless another picked layer's leads.
    fn liquify_point(&self, s: &PointerSample) -> (f32, f32) {
        let from = self.active_placement();
        match &self.liquify {
            Some(l) if l.placement != from => carry((s.x, s.y), &from, &l.placement),
            _ => (s.x, s.y),
        }
    }

    /// The brush's radius in the pixels of the drawing in hand.
    fn liquify_radius(&self) -> f32 {
        let scale = match &self.liquify {
            Some(l) => self.active_placement().xf.scale.abs() / l.placement.xf.scale.abs().max(1e-6),
            None => 1.0,
        };
        (self.effective_radius() * scale).max(MIN_RADIUS)
    }

    /// The pen went down with Liquify: carry on the warp in hand, or start
    /// one. Needs a drawing there already — a warp of nothing is nothing — on
    /// a layer that can be edited.
    pub(super) fn liquify_down(&mut self, s: PointerSample) {
        self.playback.stop();
        if self.liquify.is_some() && !self.liquify_is_here() {
            self.commit_liquify();
        }
        // Floating pixels land first, and the selection where they landed
        // holds the warp in.
        self.land_float_only();
        if self.liquify.is_none() && !self.start_liquify() {
            return;
        }
        let at = self.liquify_point(&s);
        let width = self.brush.liquify_edge.max(0.0);
        let Some(l) = self.liquify.as_mut() else {
            return;
        };
        if l.edge_width != width {
            l.edge = edge_weights(&l.field, l.clip.as_deref(), width);
            l.edge_width = width;
        }
        // The oldest strokes' backups go first past the cap.
        let mut kept: usize = l.backups.iter().map(StrokeBackup::bytes).sum();
        while !l.backups.is_empty() && kept > BACKUP_BYTES {
            kept -= l.backups.remove(0).bytes();
        }
        l.backups.push(StrokeBackup::default());
        l.last = Some(at);
        l.aim = None;
        if self.brush.liquify_mode == LiquifyMode::Smooth {
            self.liquify_dab(at, at, s.pressure);
        }
    }

    /// The pen moved on. A push is noted, and dabbed toward when the
    /// frame's samples are all in (see [`AppState::flush_liquify`]). A
    /// smooth dabs now, every sample as before: held still, a smooth keeps
    /// working at the pen's rate, and a frame's worth in one would ease less.
    pub(super) fn liquify_move(&mut self, s: PointerSample) {
        let smooth = self.brush.liquify_mode == LiquifyMode::Smooth;
        let at = self.liquify_point(&s);
        let Some(l) = self.liquify.as_mut().filter(|l| l.last.is_some()) else {
            return;
        };
        if smooth {
            if let Some(from) = l.last {
                self.liquify_dab(from, at, s.pressure);
            }
        } else {
            l.aim = Some((at, s.pressure));
        }
    }

    pub(super) fn liquify_up(&mut self) {
        self.flush_liquify();
        if let Some(l) = &mut self.liquify {
            l.last = None;
        }
    }

    /// Catch the warp up with the pen, once a frame: dab from where the last
    /// dab landed to where the pen is now, then resample what all of that
    /// changed. A pen sends several samples a frame, and every dab moves the
    /// field under the whole brush; dabbing and resampling a frame at a time,
    /// not a sample at a time, is what keeps a big brush smooth. The canvas
    /// calls it after each frame's samples; pen-up and landing the warp call
    /// it too.
    pub fn flush_liquify(&mut self) {
        let step = self.liquify.as_mut().and_then(|l| Some((l.last?, l.aim.take()?)));
        if let Some((from, (to, pressure))) = step {
            self.liquify_dab(from, to, pressure);
        }
        let Some(l) = self.liquify.as_mut() else {
            return;
        };
        let work = std::mem::take(&mut l.pending);
        if !work.is_empty() {
            // Past the brush's rim the field never moved; a grid step either
            // way more, the pixels between still read from points that did.
            let reach = self.liquify_radius() + 2.0 * STEP as f32;
            self.liquify_render(&work, Some(reach));
        }
    }

    fn start_liquify(&mut self) -> bool {
        let targets = self.liquify_targets();
        let Some((lead, rest)) = targets.split_first() else {
            return false;
        };
        let cell = lead.cell;
        let Some(placement) = self.target_placement(lead) else {
            return false;
        };
        let (cw, ch) = (placement.cw, placement.ch);
        let clip = self.clip_at(&placement).map(Arc::new);
        // The field covers the selection's box, a grid step to spare, so an
        // 8K drawing with a small selection doesn't pay for the whole canvas.
        let region = match &clip {
            Some(m) => DirtyRect {
                min_x: m.x.saturating_sub(STEP),
                min_y: m.y.saturating_sub(STEP),
                max_x: m.x + m.w + STEP,
                max_y: m.y + m.h + STEP,
            },
            None => DirtyRect {
                min_x: 0,
                min_y: 0,
                max_x: cw,
                max_y: ch,
            },
        };
        let Some(region) = inside(region, cw, ch) else {
            return false;
        };
        let field = LiquifyField::new(region);
        let edge_width = self.brush.liquify_edge.max(0.0);
        let edge = edge_weights(&field, clip.as_deref(), edge_width);
        let mut followers = Vec::new();
        for t in rest {
            let (Some(at), Some(c)) = (self.target_placement(t), self.project.cell(t.cell)) else {
                continue;
            };
            let clip = if at == placement { clip.clone() } else { self.clip_at(&at).map(Arc::new) };
            followers.push(Follower {
                cell: t.cell,
                pre: c.pixels().into_owned(),
                placement: at,
                clip,
                alpha_lock: self.project.layers[t.li].alpha_lock,
                touched: None,
            });
        }
        // Usually free: the drawing was readied while the pen rested (see
        // `warm_pre`).
        self.snapshot_pre(cell);
        if let Some(c) = self.project.cell_mut(cell) {
            c.dirty = None;
        }
        self.liquify = Some(LiquifySession {
            cell,
            field,
            edge,
            edge_width,
            clip,
            alpha_lock: self.project.layers[lead.li].alpha_lock,
            placement,
            followers,
            touched: None,
            last: None,
            aim: None,
            pending: Vec::new(),
            backups: Vec::new(),
        });
        self.hold_reach();
        true
    }

    /// Dabs from `from` to `to`, a quarter of the brush apart: close enough
    /// that a push never carries a point past the next dab, which is what
    /// keeps the warp from folding over itself. Each with its symmetry
    /// copies.
    fn liquify_dab(&mut self, from: (f32, f32), to: (f32, f32), pressure: f32) {
        let radius = self.liquify_radius();
        let strength = self.brush.liquify_strength.clamp(0.0, 1.0) * pressure.clamp(0.0, 1.0);
        let mode = self.brush.liquify_mode;
        let mut maps = vec![Affine::IDENTITY];
        if let Some(l) = &self.liquify {
            maps.extend(self.copies_at(&l.placement));
        }
        let Some(l) = self.liquify.as_mut() else {
            return;
        };
        let (dx, dy) = (to.0 - from.0, to.1 - from.1);
        let dist = dx.hypot(dy);
        let spacing = (radius / 4.0).max(1.0);
        let path: Vec<PushDab> = match mode {
            LiquifyMode::Push if dist > 0.0 => {
                let n = (dist / spacing).ceil().max(1.0);
                let by = (dx / n, dy / n);
                let at = |k: usize| (from.0 + by.0 * k as f32, from.1 + by.1 * k as f32);
                (0..n as usize).map(|k| PushDab { at: at(k), by }).collect()
            }
            LiquifyMode::Push => Vec::new(),
            LiquifyMode::Smooth => {
                let n = (dist / spacing).ceil() as usize;
                let t = |k: usize| if n == 0 { 0.0 } else { k as f32 / n as f32 };
                let at = |k: usize| (from.0 + dx * t(k), from.1 + dy * t(k));
                (0..=n).map(|k| PushDab { at: at(k), by: (0.0, 0.0) }).collect()
            }
        };
        if l.pending.len() < maps.len() {
            l.pending.resize(maps.len(), Pending::default());
        }
        for d in path {
            let dabs: Vec<PushDab> = maps.iter().map(|m| PushDab { at: m.apply(d.at), by: m.vec(d.by) }).collect();
            // What the dabs are about to write is kept first, for Ctrl+Z.
            for d in &dabs {
                if let (Some(b), Some(win)) = (l.backups.last_mut(), l.field.window(d.at.0, d.at.1, radius)) {
                    b.save(&l.field, win);
                }
            }
            let rects = match mode {
                LiquifyMode::Push => l.field.push_all(&dabs, radius, strength, &l.edge),
                LiquifyMode::Smooth => {
                    let at: Vec<(f32, f32)> = dabs.iter().map(|d| d.at).collect();
                    l.field.smooth_all(&at, radius, strength, &l.edge)
                }
            };
            for ((p, r), d) in l.pending.iter_mut().zip(rects).zip(&dabs) {
                if let Some(r) = r {
                    p.rect = Some(union_rect(p.rect, r));
                    p.dabs.push(d.at);
                }
            }
        }
        l.last = Some(to);
    }

    /// Resample what `work` changed of every drawing the warp shows on, from
    /// the originals: all of it, or with `reach` only what its dabs reached.
    fn liquify_render(&mut self, work: &[Pending], reach: Option<f32>) {
        let Some(mut l) = self.liquify.take() else {
            return;
        };
        for r in work.iter().filter_map(|w| w.rect) {
            l.touched = Some(union_rect(l.touched, r));
        }
        let warp = (&l.field, &l.placement);
        if let Some(c) = self.project.cells.get_mut(l.cell).map(Arc::make_mut) {
            let to = Warped {
                at: &l.placement,
                clip: l.clip.as_deref(),
                alpha_lock: l.alpha_lock,
            };
            let rects = warp_cell(c, &self.stroke_pre_pixels, &to, warp, work, reach);
            self.mark_regions(l.cell, &rects);
        }
        for f in &mut l.followers {
            let Some(c) = self.project.cells.get_mut(f.cell).map(Arc::make_mut) else {
                continue;
            };
            let to = Warped {
                at: &f.placement,
                clip: f.clip.as_deref(),
                alpha_lock: f.alpha_lock,
            };
            let rects = warp_cell(c, &f.pre, &to, warp, work, reach);
            for &r in &rects {
                f.touched = Some(union_rect(f.touched, r));
            }
            self.mark_regions(f.cell, &rects);
        }
        self.liquify = Some(l);
    }

    /// Land the warp, if one is under way: one undo step, for the drawings it
    /// shows on and every other one the reach takes in.
    pub fn commit_liquify(&mut self) {
        self.flush_liquify();
        let Some(mut l) = self.liquify.take() else {
            return;
        };
        let Some(touched) = l.touched else {
            self.stroke_pre_live = false;
            return;
        };
        if let Some(c) = self.project.cell_mut(l.cell) {
            c.dirty = inside(touched, c.width, c.height);
        }
        let mut parts: Vec<undo::Command> = self.take_patch(l.cell).into_iter().collect();
        for f in &mut l.followers {
            let Some(r) = f.touched else {
                continue;
            };
            self.stroke_pre_pixels = std::mem::take(&mut f.pre);
            self.pre_replaced(f.cell);
            parts.extend(self.patch_rect(f.cell, r));
        }
        for t in self.reach_rest(&l.cells()) {
            parts.extend(self.liquify_onto(&l, touched, &t));
        }
        self.push_parts(parts);
    }

    /// The same warp on another drawing, `t`, as it lands: its undo patch.
    fn liquify_onto(&mut self, l: &LiquifySession, touched: DirtyRect, t: &Target) -> Option<undo::Command> {
        let at = self.target_placement(t)?;
        let alpha_lock = self.project.layers.get(t.li)?.alpha_lock;
        let clip = if at == l.placement { l.clip.clone() } else { self.clip_at(&at).map(Arc::new) };
        self.snapshot_pre(t.cell);
        let c = self.project.cells.get_mut(t.cell).map(Arc::make_mut)?;
        c.dirty = None;
        let to = Warped {
            at: &at,
            clip: clip.as_deref(),
            alpha_lock,
        };
        let work = [Pending {
            rect: Some(touched),
            dabs: Vec::new(),
        }];
        if !warp_cell(c, &self.stroke_pre_pixels, &to, (&l.field, &l.placement), &work, None).is_empty() {
            self.mark_dirty(t.cell);
        }
        self.take_patch(t.cell)
    }

    /// Esc: put the drawings back as the session found them and forget the
    /// warp. `true` if there was one.
    pub fn cancel_liquify(&mut self) -> bool {
        let Some(l) = self.liquify.take() else {
            return false;
        };
        if let Some(r) = l.touched {
            let pre = std::mem::take(&mut self.stroke_pre_pixels);
            self.put_back(l.cell, &pre, r);
            self.stroke_pre_pixels = pre;
        }
        for f in &l.followers {
            if let Some(r) = f.touched {
                self.put_back(f.cell, &f.pre, r);
            }
        }
        self.stroke_pre_live = false;
        true
    }

    /// Box `r` of cell `id` as `pre`, the whole cell's pixels, has it.
    fn put_back(&mut self, id: CellId, pre: &[u8], r: DirtyRect) {
        let Some(c) = self.project.cells.get_mut(id).map(Arc::make_mut) else {
            return;
        };
        let Some(r) = inside(r, c.width, c.height) else {
            return;
        };
        let w4 = c.width as usize * 4;
        let (x0, x1) = (r.min_x as usize * 4, r.max_x as usize * 4);
        let px = c.pixels_mut();
        for y in r.min_y as usize..r.max_y as usize {
            px[y * w4 + x0..y * w4 + x1].copy_from_slice(&pre[y * w4 + x0..y * w4 + x1]);
        }
        c.mark_dirty(r.min_x, r.min_y, r.max_x - r.min_x, r.max_y - r.min_y);
        self.mark_region(id, Dirty::Rect(r));
    }

    /// Ctrl+Z inside a session: take back the last stroke, or — with none
    /// left to take back — the whole session. `true` if there was a session.
    pub(super) fn liquify_step_back(&mut self) -> bool {
        let Some(l) = self.liquify.as_mut() else {
            return false;
        };
        let Some(prev) = l.backups.pop() else {
            return self.cancel_liquify();
        };
        prev.restore(&mut l.field);
        l.last = None;
        l.aim = None;
        l.pending.clear();
        if l.touched.is_some() {
            let all = Pending {
                rect: l.touched,
                dabs: Vec::new(),
            };
            self.liquify_render(&[all], None);
        }
        true
    }

    /// Per-frame upkeep: a warp lands once its drawings stop being the ones
    /// in hand — another frame, other layers, or another tool.
    pub(super) fn sync_liquify(&mut self) {
        if self.liquify.is_none() {
            return;
        }
        if self.tool == ActiveTool::Liquify && self.liquify_is_here() {
            self.hold_reach();
        } else {
            self.commit_liquify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::button_drag::ButtonDrag;

    const RED: [u8; 4] = [200, 0, 0, 255];

    /// Paint an 8×8 dot with its corner at `(x, y)` in `cell`, outside the
    /// history.
    fn dot(st: &mut AppState, cell: CellId, x: u32, y: u32) {
        let c = st.project.cell_mut(cell).unwrap();
        for yy in y..y + 8 {
            for xx in x..x + 8 {
                let i = ((yy * c.width + xx) * 4) as usize;
                c.pixels_mut()[i..i + 4].copy_from_slice(&RED);
            }
        }
    }

    /// Alpha-weighted centre of `cell`'s pixels.
    fn centre(st: &AppState, cell: CellId) -> (f32, f32) {
        let c = st.project.cell(cell).unwrap();
        let (mut sx, mut sy, mut n) = (0.0, 0.0, 0.0);
        for (i, p) in c.pixels().chunks_exact(4).enumerate() {
            let a = p[3] as f32;
            sx += (i as u32 % c.width) as f32 * a;
            sy += (i as u32 / c.width) as f32 * a;
            n += a;
        }
        (sx / n, sy / n)
    }

    fn pixels(st: &AppState, cell: CellId) -> Vec<u8> {
        st.project.cell(cell).unwrap().pixels().into_owned()
    }

    /// A drawing with a dot at (100, 100), Liquify up with a big brush.
    fn liquify() -> (AppState, CellId) {
        let mut st = AppState::for_test();
        let cell = st.project.ensure_active_cell();
        dot(&mut st, cell, 100, 100);
        st.set_tool(ActiveTool::Liquify);
        st.brush.radius = 30.0;
        st.brush.liquify_strength = 1.0;
        (st, cell)
    }

    /// A push from `(x, y)` by `dx` to the right, in a few moves.
    fn push(st: &mut AppState, (x, y): (f32, f32), dx: f32) {
        st.pointer_down(st.make_sample(x, y, 0.0));
        for i in 1..=6 {
            let t = i as f32 / 6.0;
            st.pointer_move(st.make_sample(x + dx * t, y, t));
        }
        st.pointer_up();
    }

    #[test]
    fn a_liquify_session_commits_as_one_undo_step() {
        let (mut st, cell) = liquify();
        let before = pixels(&st, cell);
        let start = centre(&st, cell);
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 6.0);
        push(&mut st, (110.0, 104.0), 6.0);
        assert!(st.liquify.is_some(), "still live between strokes");
        assert_eq!(st.history.undo_len(), steps, "nothing recorded yet");
        let moved = centre(&st, cell).0 - start.0;
        assert!(moved > 6.0, "moved {moved}");
        st.land_float();
        assert!(st.liquify.is_none());
        assert_eq!(st.history.undo_len(), steps + 1);
        st.undo();
        assert!(pixels(&st, cell) == before, "undo is byte-exact");
        st.redo();
        assert!((centre(&st, cell).0 - start.0 - moved).abs() < 1e-3);
    }

    /// Ctrl+Z puts the field back exactly as it was before each stroke, from
    /// the tiles the stroke kept — at the drawing's edge too, where the
    /// tiles are cut short.
    #[test]
    fn ctrl_z_restores_the_field_exactly_from_its_tiles() {
        let (mut st, _) = liquify();
        st.brush.radius = 60.0;
        let (w, h) = (st.project.width as f32, st.project.height as f32);
        push(&mut st, (w - 20.0, h - 20.0), -40.0);
        let after_one = st.liquify.as_ref().unwrap().field.d.clone();
        push(&mut st, (100.0, 104.0), 50.0);
        assert_ne!(st.liquify.as_ref().unwrap().field.d, after_one);
        st.undo();
        assert_eq!(st.liquify.as_ref().unwrap().field.d, after_one, "back to after the first stroke");
        st.undo();
        assert!(st.liquify.as_ref().unwrap().field.d.iter().all(|d| *d == [0.0, 0.0]), "and before it");
    }

    #[test]
    fn esc_restores_exactly() {
        let (mut st, cell) = liquify();
        let before = pixels(&st, cell);
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 10.0);
        assert!(pixels(&st, cell) != before);
        assert!(st.cancel_liquify());
        assert!(pixels(&st, cell) == before);
        assert_eq!(st.history.undo_len(), steps);
        assert!(!st.cancel_liquify(), "nothing left to cancel");
    }

    #[test]
    fn switching_tool_or_frame_commits() {
        let (mut st, _) = liquify();
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 8.0);
        st.set_tool(ActiveTool::PENCIL);
        st.sync_liquify();
        assert!(st.liquify.is_none());
        assert_eq!(st.history.undo_len(), steps + 1);

        // Another frame with a drawing of its own.
        let (mut st, _) = liquify();
        st.structural_edit(false, |p| {
            p.add_frame();
            p.insert_blank_key_here();
        });
        st.project.goto(0);
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 8.0);
        st.project.goto(1);
        st.sync_liquify();
        assert!(st.liquify.is_none());
        assert_eq!(st.history.undo_len(), steps + 1);
    }

    #[test]
    fn ctrl_z_steps_back_one_stroke_in_the_session() {
        let (mut st, cell) = liquify();
        let before = pixels(&st, cell);
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 6.0);
        let after_one = pixels(&st, cell);
        push(&mut st, (110.0, 104.0), 6.0);
        st.undo();
        assert!(pixels(&st, cell) == after_one, "back one stroke");
        assert!(st.liquify.is_some());
        st.undo();
        assert!(pixels(&st, cell) == before, "back to the start");
        st.undo();
        assert!(st.liquify.is_none(), "and out of the session");
        assert!(pixels(&st, cell) == before);
        assert_eq!(st.history.undo_len(), steps, "nothing recorded or undone");
    }

    /// Reaching all, every drawing of the layer takes the same warp, in one
    /// undo step — including one drawn on a bigger canvas, where the
    /// same place in the document is elsewhere in the cell.
    #[test]
    fn all_frames_lands_the_warp_on_every_drawing() {
        let (mut st, first) = liquify();
        st.structural_edit(false, |p| {
            p.add_frame();
            p.insert_blank_key_here();
        });
        let second = st.project.resolved_current().unwrap();
        let (w, h) = (st.project.width, st.project.height);
        st.project.cells[second] = Arc::new(crate::doc::canvas::Canvas::new(w + 40, h + 40));
        dot(&mut st, second, 120, 120);
        st.project.goto(0);
        let starts = [centre(&st, first), centre(&st, second)];
        let befores = [pixels(&st, first), pixels(&st, second)];
        st.reach = crate::app::Reach::All;
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 8.0);
        st.land_float();
        assert_eq!(st.history.undo_len(), steps + 1, "one step for both");
        let moved = [centre(&st, first).0 - starts[0].0, centre(&st, second).0 - starts[1].0];
        assert!(moved[0] > 4.0, "{moved:?}");
        assert!((moved[0] - moved[1]).abs() < 0.5, "the same warp: {moved:?}");
        st.undo();
        assert!(pixels(&st, first) == befores[0]);
        assert!(pixels(&st, second) == befores[1]);
    }

    /// A second layer over the first, active, with a dot of its own at
    /// `(x, 100)`; both picked. The drawings, bottom first.
    fn two_layers(x: u32) -> (AppState, [CellId; 2]) {
        let (mut st, below) = liquify();
        st.project.add_layer();
        let above = st.project.ensure_active_cell();
        dot(&mut st, above, x, 100);
        st.selected_layers.insert(st.project.layers[0].uid);
        (st, [below, above])
    }

    #[test]
    fn a_push_takes_every_picked_layer_along_live() {
        let (mut st, cells) = two_layers(100);
        let was = cells.map(|c| centre(&st, c).0);
        let before = cells.map(|c| pixels(&st, c));
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 8.0);
        let moved = [0, 1].map(|i| centre(&st, cells[i]).0 - was[i]);
        assert!(moved[0] > 4.0, "the layer below moves as the pen does: {moved:?}");
        assert!((moved[0] - moved[1]).abs() < 1e-3, "the same: {moved:?}");
        st.land_float();
        assert_eq!(st.history.undo_len(), steps + 1, "one step");
        let after = cells.map(|c| pixels(&st, c));
        st.undo();
        assert!(cells.map(|c| pixels(&st, c)) == before, "undone exactly");
        st.redo();
        assert!(cells.map(|c| pixels(&st, c)) == after, "redone exactly");
    }

    #[test]
    fn esc_and_ctrl_z_put_the_picked_layers_back_too() {
        let (mut st, cells) = two_layers(100);
        let before = cells.map(|c| pixels(&st, c));
        push(&mut st, (104.0, 104.0), 6.0);
        let one = cells.map(|c| pixels(&st, c));
        push(&mut st, (110.0, 104.0), 6.0);
        st.undo();
        assert!(cells.map(|c| pixels(&st, c)) == one, "back one stroke");
        assert!(st.cancel_liquify());
        assert!(cells.map(|c| pixels(&st, c)) == before);
    }

    /// The layer below is drawn moved 15 pixels right, so its dot sits 15
    /// further left in its own pixels to show in the same place.
    #[test]
    fn a_moved_layer_follows_the_same_on_screen() {
        let (mut st, cells) = two_layers(100);
        let below = cells[0];
        *st.project.cell_mut(below).unwrap() = Canvas::new(st.project.width, st.project.height);
        dot(&mut st, below, 85, 100);
        st.project.layers[0].transform.tx = 15.0;
        let was = cells.map(|c| centre(&st, c).0);
        push(&mut st, (104.0, 104.0), 8.0);
        let moved = [0, 1].map(|i| centre(&st, cells[i]).0 - was[i]);
        assert!(moved[0] > 4.0 && (moved[0] - moved[1]).abs() < 0.1, "{moved:?}");
    }

    #[test]
    fn a_locked_or_hidden_layer_stays_out_and_an_alpha_lock_is_its_own() {
        for hide in [false, true] {
            let (mut st, cells) = two_layers(100);
            st.project.layers[0].locked = !hide;
            st.project.layers[0].visible = !hide;
            let before = pixels(&st, cells[0]);
            push(&mut st, (104.0, 104.0), 8.0);
            st.land_float();
            assert!(pixels(&st, cells[0]) == before);
        }
        let (mut st, cells) = two_layers(100);
        st.project.layers[0].alpha_lock = true;
        let was = cells.map(|c| centre(&st, c));
        push(&mut st, (104.0, 104.0), 8.0);
        assert_eq!(centre(&st, cells[0]), was[0], "its shape is locked");
        assert!(centre(&st, cells[1]).0 > was[1].0 + 4.0, "the other's isn't");
    }

    /// A picked group has no drawing of its own: its layers warp.
    #[test]
    fn a_picked_group_warps_its_layers() {
        let (mut st, cells) = two_layers(100);
        st.group_selected_layers();
        let g = st.project.current_layer;
        assert!(st.project.is_group(g), "the group is what's active");
        assert_eq!(st.paint_refusal(), None);
        let was = cells.map(|c| centre(&st, c).0);
        push(&mut st, (104.0, 104.0), 8.0);
        for i in 0..2 {
            assert!(centre(&st, cells[i]).0 > was[i] + 4.0, "layer {i}");
        }
    }

    #[test]
    fn changing_which_layers_are_picked_lands_the_warp() {
        let (mut st, _) = two_layers(100);
        push(&mut st, (104.0, 104.0), 8.0);
        st.sync_liquify();
        assert!(st.liquify.is_some());
        st.selected_layers.clear();
        st.sync_liquify();
        assert!(st.liquify.is_none());
    }

    /// Four drawings with the same dot. The warp lands on the one it was
    /// painted on and the ones picked, and on no other — though what ends it
    /// is a click in the Timeline, which changes both the picks and the frame.
    #[test]
    fn picked_drawings_take_the_warp_and_the_rest_dont() {
        let (mut st, first) = liquify();
        let mut cells = vec![first];
        for _ in 0..3 {
            st.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
            cells.push(st.project.resolved_current().unwrap());
            dot(&mut st, cells[cells.len() - 1], 100, 100);
        }
        st.project.goto(0);
        st.reach = crate::app::Reach::Picked;
        st.track_sel = [(0, 0), (0, 2)].into_iter().collect();
        st.canvas_pressed();
        let before: Vec<_> = cells.iter().map(|&c| pixels(&st, c)).collect();
        let steps = st.history.undo_len();
        push(&mut st, (104.0, 104.0), 8.0);
        st.sync_liquify();
        assert!(pixels(&st, cells[2]) == before[2], "it waits for the warp to land");
        st.track_sel = [(0, 3)].into_iter().collect();
        st.project.goto(3);
        st.sync_liquify();
        assert!(st.liquify.is_none());
        assert!(pixels(&st, cells[0]) == pixels(&st, cells[2]), "the same warp");
        assert!(pixels(&st, cells[0]) != before[0]);
        assert!(pixels(&st, cells[1]) == before[1], "not picked");
        assert!(pixels(&st, cells[3]) == before[3], "picked only after");
        assert_eq!(st.history.undo_len(), steps + 1);
        st.undo();
        assert!(cells.iter().zip(&before).all(|(&c, b)| pixels(&st, c) == *b));
    }

    /// Mirrored left to right, a push on one side makes the mirror image on
    /// the other, and one across the axis stays the mirror image of itself.
    #[test]
    fn a_push_follows_symmetry() {
        let (mut st, cell) = liquify();
        let w = st.project.width;
        dot(&mut st, cell, w - 108, 100);
        // And something on the axis itself.
        dot(&mut st, cell, w / 2 - 4, 200);
        st.toggle_mirror_left_right();
        let before = pixels(&st, cell);
        let mirrored = |st: &AppState| {
            let c = st.project.cell(cell).unwrap();
            let px = c.pixels();
            let mut worst = 0;
            for y in 60..260 {
                for x in 0..w / 2 {
                    let at = |x: u32| px[((y * w + x) * 4 + 3) as usize] as i32;
                    worst = worst.max((at(x) - at(w - 1 - x)).abs());
                }
            }
            worst
        };
        assert_eq!(mirrored(&st), 0);
        push(&mut st, (104.0, 104.0), 12.0);
        assert!(pixels(&st, cell) != before);
        assert!(mirrored(&st) <= 1, "off by {}", mirrored(&st));
        push(&mut st, (w as f32 / 2.0 - 10.0, 204.0), 24.0);
        assert!(mirrored(&st) <= 1, "across the axis, off by {}", mirrored(&st));
        st.brush.liquify_mode = LiquifyMode::Smooth;
        push(&mut st, (w as f32 / 2.0 - 10.0, 204.0), 24.0);
        assert!(mirrored(&st) <= 1, "smoothed, off by {}", mirrored(&st));
        assert!(st.cancel_liquify());
        assert!(pixels(&st, cell) == before);
    }

    #[test]
    fn a_float_is_landed_before_liquify() {
        let (mut st, _) = liquify();
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = crate::tools::select_mask::SelShape::Rect;
        st.select_down((90.0, 90.0), None);
        st.select_move((130.0, 130.0));
        st.select_up();
        assert!(st.make_float());
        st.nudge_selection(3, 0);
        st.tool = ActiveTool::Liquify;
        push(&mut st, (107.0, 104.0), 6.0);
        assert!(st.selection.is_none(), "landed first");
        assert!(st.liquify.is_some());
    }

    #[test]
    fn a_locked_or_reference_layer_is_refused() {
        for lock in [true, false] {
            let (mut st, cell) = liquify();
            st.project.layers[0].locked = lock;
            st.project.layers[0].reference = !lock;
            let before = pixels(&st, cell);
            push(&mut st, (104.0, 104.0), 10.0);
            assert!(st.liquify.is_none());
            assert!(pixels(&st, cell) == before);
        }
    }

    #[test]
    fn nothing_to_warp_on_an_empty_frame() {
        let mut st = AppState::for_test();
        st.project.layers[0].exposures[0] = None;
        st.set_tool(ActiveTool::Liquify);
        let cells = st.project.cells.len();
        push(&mut st, (50.0, 50.0), 10.0);
        assert!(st.liquify.is_none());
        assert_eq!(st.project.cells.len(), cells, "no drawing made for it");
    }

    #[test]
    fn tool_adjust_sets_liquify_size_and_strength() {
        let (mut st, _) = liquify();
        st.brush.liquify_strength = 0.5;
        let at = egui::pos2(400.0, 300.0);
        st.begin_button_drag(ButtonDrag::ToolAdjust, at);
        st.button_drag_to(at + egui::vec2(200.0, -150.0));
        assert!(st.brush.radius > 45.0, "{}", st.brush.radius);
        assert!(st.brush.liquify_strength > 0.8, "{}", st.brush.liquify_strength);
        assert!(st.button_drag_readout().unwrap().starts_with("Size"));
        st.cancel_button_drag();
        assert_eq!(st.brush.radius, 30.0);
        assert_eq!(st.brush.liquify_strength, 0.5);
    }
}
