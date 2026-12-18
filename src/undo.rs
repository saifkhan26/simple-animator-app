//! Undo / redo command stack.
//!
//! Each `Command` captures a localised before/after pixel snapshot, so undoing
//! a full-canvas stroke only costs the dirty-rect area in memory.

use std::sync::Arc;

use crate::doc::camera::{Camera, CameraKey};
use crate::doc::canvas::Canvas;
use crate::doc::layer::{CellId, Layer};
use crate::doc::project::Project;
use crate::tools::perspective::PerspectiveGrid;
use crate::tools::select_mask::{PackedMask, SelectionMask};

/// Bounded undo capacity — prevents memory blow-up on long sessions.
const MAX_HISTORY: usize = 80;

/// Bytes of paint patches the undo history may hold before its oldest steps
/// go, however few steps that leaves. A stroke across an 8K cell keeps ~70 MB
/// of before and after, so 80 of them would be several GB.
const MAX_PATCH_BYTES: usize = 2 << 30;

/// What an undo/redo touched, so the caller knows what to re-upload.
pub enum Touched {
    /// One cell's pixels changed, inside this box. Carried here, not read
    /// back from `Canvas::dirty`: a [`Command::Compound`] of patches on one
    /// cell (a symmetric stroke and its copies) has each patch overwrite
    /// that, so only the last box would go up to the screen.
    Cell(CellId, crate::doc::canvas::DirtyRect),
    /// These cells' pixels changed wholesale.
    Cells(Vec<CellId>),
    /// Only the timeline structure changed. Every pixel is where it was, so
    /// every texture is still good — on a big layer, re-uploading them all is
    /// what made undo stall.
    Structure,
    /// The selection became this.
    Selection(Option<SelectionMask>),
    /// A perspective grid's pose, keys or wall height went back to this.
    Grid(Box<PerspectiveGrid>),
    /// Several of the above, from a [`Command::Compound`].
    Many(Vec<Touched>),
}

/// Snapshot of the timeline structure (exposures + cursors), excluding the
/// heavy pixel buffers. Cheap to clone, so structural edits stay undoable
/// without blowing up history memory.
#[derive(Clone)]
pub struct TimelineState {
    pub layers: Vec<Layer>,
    pub frame_count: usize,
    pub current_frame: usize,
    pub current_layer: usize,
    pub loop_start: usize,
    pub loop_end: usize,
    pub camera: Camera,
    pub camera_keys: Vec<CameraKey>,
}

impl TimelineState {
    pub fn capture(project: &Project) -> Self {
        Self {
            layers: project.layers.clone(),
            frame_count: project.frame_count,
            current_frame: project.current_frame,
            current_layer: project.current_layer,
            loop_start: project.loop_start,
            loop_end: project.loop_end,
            camera: project.camera,
            camera_keys: project.camera_keys.clone(),
        }
    }

    /// Put the timeline back the way it is here, `left` being the step's
    /// other end: how the step left it, for an undo.
    ///
    /// Only what the step changed goes back. Hiding a layer, locking it,
    /// making it a reference, its onion and line links and the loop range
    /// are no undo steps, so any of them set since the step stays as it is:
    /// undoing a frame edit doesn't show a layer hidden after it.
    fn restore(&self, left: &Self, project: &mut Project) {
        let now = std::mem::replace(&mut project.layers, self.layers.clone());
        for (i, was) in self.layers.iter().enumerate() {
            let same = |l: &&Layer| l.uid == was.uid;
            let (Some(left_l), Some(now_l)) = (left.layers.iter().find(same), now.iter().find(same)) else {
                continue;
            };
            project.layers[i].keep_since(left_l, now_l, self.frame_count);
            // An index, so compared and carried over by the layer it names.
            if lines_uid(&self.layers, was) == lines_uid(&left.layers, left_l) {
                let lines = lines_uid(&now, now_l);
                project.layers[i].lines_from =
                    lines.and_then(|uid| self.layers.iter().position(|l| l.uid == uid));
            }
        }

        let now_loop = (project.loop_start, project.loop_end);
        let whole = project.whole_loop();
        project.frame_count = self.frame_count;
        if now_loop == (left.loop_start, left.loop_end) {
            (project.loop_start, project.loop_end) = (self.loop_start, self.loop_end);
        } else if whole {
            project.set_loop(0, self.frame_count);
        } else {
            project.set_loop(now_loop.0, now_loop.1);
        }

        project.current_frame = self.current_frame;
        project.current_layer = self.current_layer;
        // A group folded since stays folded, unless the active layer would
        // be out of sight in it.
        if let Some(g) = project.group_of(self.current_layer) {
            project.layers[g].collapsed = false;
        }
        project.camera = self.camera;
        project.camera_keys = self.camera_keys.clone();
    }
}

/// The layer whose lines bound `l`'s fills, by uid.
fn lines_uid(layers: &[Layer], l: &Layer) -> Option<u64> {
    l.lines_from.and_then(|i| layers.get(i)).map(|l| l.uid)
}

/// Before/after for a cell whose pixels a structural edit wiped (only the
/// "delete the last remaining frame" path clears pixels). The buffers
/// themselves, shared: holding them costs nothing the pool didn't hold.
pub struct CellPixelDelta {
    pub cell: CellId,
    pub before: Arc<Canvas>,
    pub after: Arc<Canvas>,
}

pub enum Command {
    /// A paint operation on a single cell within a sub-rect.
    PixelPatch {
        cell: CellId,
        x: u32,
        y: u32,
        w: u32,
        h: u32,
        before: Vec<u8>,
        after: Vec<u8>,
    },
    /// A timeline/layer edit (add/duplicate/delete frame, insert/hold key,
    /// add/delete layer). Restores the structure wholesale; `cell_pixels`
    /// carries pixel buffers only when the edit also wiped cell contents.
    Structural {
        before: TimelineState,
        after: TimelineState,
        cell_pixels: Vec<CellPixelDelta>,
    },
    /// A layer's drawable buffer was resized, re-padding every cell it owns.
    /// No existing command covers this — `Structural` restores layers but not
    /// `project.cells`.
    ///
    /// Only the originals are stored — the very buffers the resize replaced,
    /// shared rather than copied — and redo re-runs the deterministic re-pad
    /// rather than keeping a second full copy of every cell.
    LayerCanvasResize {
        layer: usize,
        before_size: (u32, u32),
        after_size: (u32, u32),
        before: Vec<(CellId, Arc<Canvas>)>,
    },
    /// The selection changed. Only the selection: the pixels it covers are
    /// untouched, so this restores no cell.
    Selection {
        before: Option<PackedMask>,
        after: Option<PackedMask>,
    },
    /// A perspective grid moved, or its keys changed. Grids live on the app,
    /// not in the project, so this restores nothing here: the caller puts
    /// the snapshot back by the grid's id.
    Grid {
        before: Box<PerspectiveGrid>,
        after: Box<PerspectiveGrid>,
    },
    /// Several commands that undo and redo as one step — a float landing is
    /// its pixels *and* the selection that moved with them. Applied in order
    /// on redo, in reverse on undo.
    Compound(Vec<Command>),
}

impl Command {
    /// Bytes of pixels this step holds of its own. Shared canvases aren't
    /// counted: the pool holds those anyway.
    fn patch_bytes(&self) -> usize {
        match self {
            Command::PixelPatch { before, after, .. } => before.len() + after.len(),
            Command::Compound(cmds) => cmds.iter().map(Command::patch_bytes).sum(),
            _ => 0,
        }
    }
}

#[derive(Default)]
pub struct History {
    undo_stack: Vec<Command>,
    redo_stack: Vec<Command>,
    /// Bumped by every push, undo and redo — whatever can change which cells
    /// the history still reaches. See [`History::for_each_cell`].
    revision: u64,
}

impl History {
    pub fn push(&mut self, cmd: Command) {
        self.push_within(cmd, MAX_PATCH_BYTES);
    }

    /// `push`, dropping the oldest steps until at most `MAX_HISTORY` are left
    /// and they hold at most `max_bytes` of patches. The newest always stays.
    fn push_within(&mut self, cmd: Command, max_bytes: usize) {
        self.redo_stack.clear();
        self.undo_stack.push(cmd);
        let mut bytes: usize = self.undo_stack.iter().map(Command::patch_bytes).sum();
        let mut drop = 0;
        while self.undo_stack.len() - drop > 1
            && (self.undo_stack.len() - drop > MAX_HISTORY || bytes > max_bytes)
        {
            bytes -= self.undo_stack[drop].patch_bytes();
            drop += 1;
        }
        self.undo_stack.drain(..drop);
        self.revision += 1;
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Bytes of pixels the undo stack holds in paint patches.
    #[cfg(test)]
    pub fn patch_bytes(&self) -> usize {
        self.undo_stack.iter().map(Command::patch_bytes).sum()
    }

    /// Every cell an undo or redo could put back on a layer or write to:
    /// while any step still names a cell, its pixels must be kept.
    pub fn for_each_cell(&self, f: &mut impl FnMut(CellId)) {
        fn walk(cmd: &Command, f: &mut impl FnMut(CellId)) {
            match cmd {
                Command::PixelPatch { cell, .. } => f(*cell),
                Command::Structural {
                    before,
                    after,
                    cell_pixels,
                } => {
                    for state in [before, after] {
                        for l in &state.layers {
                            l.exposures.iter().flatten().for_each(|&id| f(id));
                        }
                    }
                    cell_pixels.iter().for_each(|d| f(d.cell));
                }
                Command::LayerCanvasResize { before, .. } => before.iter().for_each(|(id, _)| f(*id)),
                Command::Selection { .. } | Command::Grid { .. } => {}
                Command::Compound(cmds) => cmds.iter().for_each(|c| walk(c, f)),
            }
        }
        self.undo_stack.iter().chain(&self.redo_stack).for_each(|c| walk(c, f));
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    #[cfg(test)]
    pub fn undo_len(&self) -> usize {
        self.undo_stack.len()
    }

    /// Pixel bytes the newest undo step holds.
    #[cfg(test)]
    pub fn last_patch_bytes(&self) -> usize {
        self.undo_stack.last().map_or(0, Command::patch_bytes)
    }

    /// Undo the last command. Returns what was touched (so the caller can
    /// mark it dirty for re-upload).
    pub fn undo(&mut self, project: &mut Project) -> Option<Touched> {
        let cmd = self.undo_stack.pop()?;
        let touched = apply(project, &cmd, false);
        self.redo_stack.push(cmd);
        self.revision += 1;
        Some(touched)
    }

    pub fn redo(&mut self, project: &mut Project) -> Option<Touched> {
        let cmd = self.redo_stack.pop()?;
        let touched = apply(project, &cmd, true);
        self.undo_stack.push(cmd);
        self.revision += 1;
        Some(touched)
    }
}

/// Apply a command in forward (`forward = true`) or reverse direction.
fn apply(project: &mut Project, cmd: &Command, forward: bool) -> Touched {
    match cmd {
        Command::PixelPatch {
            cell,
            x,
            y,
            w,
            h,
            before,
            after,
        } => {
            let bytes = if forward { after } else { before };
            // Exactly the patch, not unioned with whatever the last edit
            // left there: this is what gets re-uploaded.
            let rect = crate::doc::canvas::DirtyRect {
                min_x: *x,
                min_y: *y,
                max_x: x + w,
                max_y: y + h,
            };
            if let Some(c) = project.cell_mut(*cell) {
                blit_subrect(c, *x, *y, *w, *h, bytes);
                c.dirty = Some(rect);
            }
            Touched::Cell(*cell, rect)
        }
        Command::Structural {
            before,
            after,
            cell_pixels,
        } => {
            let (state, left) = if forward { (after, before) } else { (before, after) };
            state.restore(left, project);
            // Shared back, not copied; `Touched::Cells` says they changed whole.
            for d in cell_pixels {
                if let Some(c) = project.cells.get_mut(d.cell) {
                    *c = Arc::clone(if forward { &d.after } else { &d.before });
                }
            }
            if cell_pixels.is_empty() {
                Touched::Structure
            } else {
                Touched::Cells(cell_pixels.iter().map(|d| d.cell).collect())
            }
        }
        Command::LayerCanvasResize {
            layer,
            before_size,
            after_size,
            before,
        } => {
            if forward {
                project.expand_layer_canvas(*layer, after_size.0, after_size.1);
            } else {
                // Shared back, not copied: the history keeps its handle for a
                // redo. `Touched::Cells` tells the caller they changed whole.
                for (id, canvas) in before {
                    if let Some(c) = project.cells.get_mut(*id) {
                        *c = Arc::clone(canvas);
                    }
                }
                if let Some(l) = project.layers.get_mut(*layer) {
                    l.cell_w = before_size.0;
                    l.cell_h = before_size.1;
                }
            }
            Touched::Cells(project.layer_cell_ids(*layer))
        }
        Command::Selection { before, after } => {
            let m = if forward { after } else { before };
            Touched::Selection(m.as_ref().map(PackedMask::unpack))
        }
        Command::Grid { before, after } => {
            Touched::Grid(if forward { after.clone() } else { before.clone() })
        }
        Command::Compound(cmds) => {
            let mut out = Vec::with_capacity(cmds.len());
            if forward {
                for c in cmds {
                    out.push(apply(project, c, true));
                }
            } else {
                for c in cmds.iter().rev() {
                    out.push(apply(project, c, false));
                }
            }
            Touched::Many(out)
        }
    }
}

/// Copy `bytes` (length = w * h * 4) into `canvas` at (x, y).
fn blit_subrect(canvas: &mut Canvas, x: u32, y: u32, w: u32, h: u32, bytes: &[u8]) {
    let row_bytes = w as usize * 4;
    let stride = canvas.width as usize;
    let px = canvas.pixels_mut();
    for row in 0..h as usize {
        let dst_off = ((y as usize + row) * stride + x as usize) * 4;
        let src_off = row * row_bytes;
        px[dst_off..dst_off + row_bytes].copy_from_slice(&bytes[src_off..src_off + row_bytes]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::select_mask::SelectionMask;

    /// Run `edit` as a structural step.
    fn step(h: &mut History, p: &mut Project, edit: impl FnOnce(&mut Project)) {
        let before = TimelineState::capture(p);
        edit(p);
        let after = TimelineState::capture(p);
        h.push(Command::Structural { before, after, cell_pixels: Vec::new() });
    }

    /// Two layers, six frames.
    fn two_layers() -> Project {
        let mut p = Project::new(8, 8, 12.0);
        p.ensure_frame_count(6);
        p.add_layer();
        p.current_layer = 0;
        p
    }

    /// Undoing and redoing a frame edit leaves what was hidden, locked,
    /// made a reference or linked after it as it is now.
    #[test]
    fn undo_leaves_the_layer_switches_set_since_the_step() {
        let (mut h, mut p) = (History::default(), two_layers());
        step(&mut h, &mut p, Project::add_frame);
        p.layers[0].visible = false;
        p.layers[0].locked = true;
        p.layers[1].reference = true;
        p.layers[1].onion = true;
        p.layers[1].lines_from = Some(0);
        let check = |p: &Project| {
            assert!(!p.layers[0].visible && p.layers[0].locked);
            assert!(p.layers[1].reference && p.layers[1].onion);
            assert_eq!(p.layers[1].lines_from, Some(0));
        };
        h.undo(&mut p);
        assert_eq!(p.frame_count, 6);
        check(&p);
        h.redo(&mut p);
        assert_eq!(p.frame_count, 7);
        check(&p);
    }

    /// A step that changed a switch itself takes it back.
    #[test]
    fn undo_takes_back_a_switch_the_step_changed() {
        let (mut h, mut p) = (History::default(), two_layers());
        step(&mut h, &mut p, |p| p.layers[0].visible = false);
        step(&mut h, &mut p, |p| p.layers[1].name = "Ink".into());
        p.layers[0].locked = true;
        h.undo(&mut p);
        h.undo(&mut p);
        assert!(p.layers[0].visible, "the step hid it");
        assert!(p.layers[0].locked, "this came after");
        assert_ne!(p.layers[1].name, "Ink");
    }

    /// The link to a line layer is an index: it follows its layer when the
    /// undo takes one from under it, and goes when the undo takes that one.
    #[test]
    fn a_line_link_set_since_follows_its_layer() {
        let (mut h, mut p) = (History::default(), two_layers());
        step(&mut h, &mut p, |p| {
            p.add_background_layer("BG");
        });
        let (bg, a, b) = (0, 1, 2);
        p.layers[a].lines_from = Some(b);
        p.layers[b].lines_from = Some(bg);
        h.undo(&mut p);
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.layers[0].lines_from, Some(1), "one lower, as its layer is");
        assert_eq!(p.layers[1].lines_from, None, "that layer is gone");
    }

    /// Points tracked since a step stay, as many as there are frames.
    #[test]
    fn tracker_points_set_since_the_step_stay() {
        use crate::doc::layer::TrackSample;
        let (mut h, mut p) = (History::default(), two_layers());
        step(&mut h, &mut p, Project::add_frame);
        let point = TrackSample { a: Some([3.0, 4.0]), b: None };
        p.layers[0].track_points = vec![point; 7];
        h.undo(&mut p);
        assert_eq!(p.layers[0].track_points.len(), 6);
        assert!(p.layers[0].track_points.iter().all(|t| *t == point));
    }

    /// A loop set since a step stays through its undo, cut to the timeline;
    /// one the step moved goes back with it.
    #[test]
    fn a_loop_set_since_the_step_stays() {
        let range = |p: &Project| (p.loop_start, p.loop_end);
        let (mut h, mut p) = (History::default(), two_layers());
        step(&mut h, &mut p, Project::add_frame);
        p.set_loop(2, 7);
        h.undo(&mut p);
        assert_eq!((p.frame_count, range(&p)), (6, (2, 6)));
        h.redo(&mut p);
        assert_eq!((p.frame_count, range(&p)), (7, (2, 6)));
        p.set_loop(0, 7);
        h.undo(&mut p);
        assert_eq!(range(&p), (0, 6), "whole stays whole");

        p.set_loop(2, 4);
        p.goto(0);
        step(&mut h, &mut p, Project::add_frame);
        assert_eq!(range(&p), (3, 5));
        h.undo(&mut p);
        assert_eq!(range(&p), (2, 4));
        h.redo(&mut p);
        assert_eq!(range(&p), (3, 5));
    }

    /// Undo leaves a fold alone, unless it would hide the layer it lands on.
    #[test]
    fn a_group_folded_since_opens_only_for_the_active_layer() {
        let mut p = two_layers();
        let frames = p.frame_count;
        p.layers.push(Layer::group("G", frames));
        p.layers[1].in_group = true;
        for (active, folded) in [(0, true), (1, false)] {
            let mut h = History::default();
            p.current_layer = active;
            p.layers[2].collapsed = false;
            step(&mut h, &mut p, Project::add_frame);
            p.layers[2].collapsed = true;
            h.undo(&mut p);
            assert_eq!(p.layers[2].collapsed, folded, "active layer {active}");
            assert_eq!(p.current_layer, active);
        }
    }

    fn rect(x: i32, w: u32) -> SelectionMask {
        SelectionMask {
            x,
            y: 0,
            w,
            h: 1,
            cov: vec![255; w as usize],
            outside: 0,
        }
    }

    fn selection_of(t: Option<Touched>) -> Option<SelectionMask> {
        match t {
            Some(Touched::Selection(m)) => m,
            _ => panic!("not a selection change"),
        }
    }

    /// A paint step holding `n` bytes of before and `n` of after.
    fn patch(n: usize) -> Command {
        Command::PixelPatch {
            cell: 0,
            x: 0,
            y: 0,
            w: 1,
            h: 1,
            before: vec![0; n],
            after: vec![1; n],
        }
    }

    /// Big patches push the oldest out before the step count would; the
    /// newest stays even when it alone is over.
    #[test]
    fn the_history_keeps_its_patches_within_a_byte_cap() {
        let mut h = History::default();
        for _ in 0..5 {
            h.push_within(patch(100), 500);
        }
        assert_eq!((h.undo_len(), h.patch_bytes()), (2, 400), "two 200-byte steps fit 500");
        h.push_within(Command::Compound(vec![patch(50), patch(50)]), 500);
        assert_eq!((h.undo_len(), h.patch_bytes()), (2, 400), "a compound counts its parts");
        h.push_within(patch(1000), 500);
        assert_eq!((h.undo_len(), h.patch_bytes()), (1, 2000), "the newest stays");
        for _ in 0..MAX_HISTORY + 5 {
            h.push_within(patch(1), usize::MAX);
        }
        assert_eq!(h.undo_len(), MAX_HISTORY, "and the step count still holds");
    }

    #[test]
    fn a_selection_step_undoes_and_redoes() {
        let mut p = Project::new(8, 8, 12.0);
        let mut h = History::default();
        h.push(Command::Selection {
            before: None,
            after: Some(rect(2, 3).pack()),
        });
        assert_eq!(selection_of(h.undo(&mut p)), None);
        assert_eq!(selection_of(h.redo(&mut p)), Some(rect(2, 3)));
    }

    /// A compound undoes its parts last-first, so a later part that depends on
    /// an earlier one is always taken back before it.
    #[test]
    fn a_compound_undoes_in_reverse() {
        let mut p = Project::new(8, 8, 12.0);
        let id = p.ensure_active_cell();
        let mut h = History::default();
        h.push(Command::Compound(vec![
            Command::PixelPatch {
                cell: id,
                x: 0,
                y: 0,
                w: 1,
                h: 1,
                before: vec![0, 0, 0, 0],
                after: vec![9, 9, 9, 255],
            },
            Command::Selection {
                before: Some(rect(0, 1).pack()),
                after: Some(rect(5, 1).pack()),
            },
        ]));
        match h.undo(&mut p) {
            Some(Touched::Many(v)) => {
                assert!(matches!(&v[0], Touched::Selection(Some(m)) if m.x == 0));
                assert!(matches!(v[1], Touched::Cell(c, _) if c == id));
            }
            _ => panic!("expected a compound"),
        }
        assert_eq!(&p.cells[id].pixels()[..4], &[0, 0, 0, 0]);
        match h.redo(&mut p) {
            Some(Touched::Many(v)) => {
                assert!(matches!(v[0], Touched::Cell(..)));
                assert!(matches!(&v[1], Touched::Selection(Some(m)) if m.x == 5));
            }
            _ => panic!("expected a compound"),
        }
        assert_eq!(&p.cells[id].pixels()[..4], &[9, 9, 9, 255]);
    }
}
