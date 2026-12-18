//! Project — canvas size, fps, cell pool, layers, current edit cursor.
//!
//! Phase C model:
//!   * `cells`  — flat pool of pixel buffers, indexed by `CellId = usize`.
//!   * `layers` — ordered bottom-to-top. Each layer stores per-frame exposures.
//!   * `frame_count` — total timeline length; every layer.exposures matches.
//!   * `current_frame`, `current_layer` — the editing cursor.

use std::ops::Range;
use std::sync::Arc;

use crate::doc::camera::{Camera, CameraKey, CameraOpts};
use crate::doc::canvas::Canvas;
use crate::doc::layer::{CellId, Layer, TrackSample};

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Project {
    /// Canvas size: the document rect, and the size of a layer's cells unless
    /// it has its own. The camera's frame is this size too unless it is given
    /// one — see [`Project::output_size`]. Layers may sit outside it — see
    /// `crate::doc::camera`.
    pub width: u32,
    pub height: u32,
    pub fps: f32,

    /// Shared, copy-on-write: cloning the project (a save, an export, a
    /// Krita send) costs a reference per cell, and only a cell edited while
    /// such a copy is alive gets duplicated — on its first write.
    pub cells: Vec<Arc<Canvas>>,
    pub layers: Vec<Layer>,
    pub frame_count: usize,

    pub current_frame: usize,
    pub current_layer: usize,

    pub loop_start: usize,
    pub loop_end: usize,

    /// Live / static camera. Used directly when `camera_keys` is empty;
    /// otherwise it is the working buffer for the current frame, mirroring how
    /// `Layer::transform` relates to `Layer::transform_keys`.
    #[serde(default)]
    pub camera: Camera,
    /// Sorted camera keyframes. Empty = static `camera`.
    #[serde(default)]
    pub camera_keys: Vec<CameraKey>,
    /// Session-only, like `Layer::lines_from`: skipped, so the `.anim` layout
    /// is what it was and a load brings back the defaults.
    #[serde(skip)]
    pub camera_opts: CameraOpts,
    /// Blank drawings made on purpose — Insert blank key, an in-between —
    /// to be drawn on: shown as drawings in the timeline, where any other
    /// blank key is a gap ([`Project::is_gap_cell`]). Session-only, so no
    /// file change: reopened, one still blank reads as a gap.
    #[serde(skip)]
    pub blank_drawings: std::collections::HashSet<CellId>,
}

/// What frames inserted on some layers show
/// ([`Project::insert_layer_frames_at`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewFrames {
    /// Holds of the drawing before them; nothing before the first drawing.
    Hold,
    /// The drawing showing just before them, keyed again on each: Duplicate.
    Repeat,
}

impl Project {
    pub fn new(width: u32, height: u32, fps: f32) -> Self {
        // Seed with one cell and one layer keyed on frame 0.
        let cells = vec![Arc::new(Canvas::new(width, height))];
        let mut layer = Layer::new("Layer 1", 1);
        layer.set_key(0, 0);
        Self {
            width,
            height,
            fps,
            cells,
            layers: vec![layer],
            frame_count: 1,
            current_frame: 0,
            current_layer: 0,
            loop_start: 0,
            loop_end: 1,
            camera: Camera::default(),
            camera_keys: Vec::new(),
            camera_opts: CameraOpts::default(),
            blank_drawings: Default::default(),
        }
    }

    /// Size of the camera's frame, and so of every exported frame: its own,
    /// or the canvas's.
    pub fn output_size(&self) -> (u32, u32) {
        self.camera_opts.size.unwrap_or((self.width, self.height))
    }

    /// The camera showing on `frame`.
    pub fn resolve_camera(&self, frame: usize) -> Camera {
        let cam = if self.camera_opts.smooth {
            Camera::resolve_at(&self.camera_keys, self.camera, frame as f32, true)
        } else {
            Camera::resolve(&self.camera_keys, self.camera, frame)
        };
        self.held_inside(cam)
    }

    /// The camera at time `t`, in frames — between two of them, when its
    /// move is stretched over loops. On a whole frame, what
    /// [`Project::resolve_camera`] gives there.
    pub fn resolve_camera_at(&self, t: f32) -> Camera {
        self.held_inside(Camera::resolve_at(
            &self.camera_keys,
            self.camera,
            t,
            self.camera_opts.smooth,
        ))
    }

    /// How many passes of the animation the camera's move lasts: more than
    /// one only when it is set to and there is a move — two keys — to stretch.
    pub fn camera_loops(&self) -> u32 {
        if self.camera_keys.len() < 2 {
            1
        } else {
            self.camera_opts.loops.max(1)
        }
    }

    /// `cam` as the camera's session options have it: held on the canvas
    /// when it is set to stay there, and otherwise just `cam`.
    pub fn held_inside(&self, cam: Camera) -> Camera {
        if !self.camera_opts.keep_inside {
            return cam;
        }
        let (ow, oh) = self.output_size();
        cam.kept_inside((self.width as f32, self.height as f32), (ow as f32, oh as f32))
    }

    /// Whether the camera as keyed shows past the canvas's edge on any
    /// frame, or at rest.
    pub fn camera_leaves_canvas(&self) -> bool {
        let canvas = (self.width as f32, self.height as f32);
        let (ow, oh) = self.output_size();
        let out = (ow as f32, oh as f32);
        let near = |a: f32, b: f32| (a - b).abs() <= 1e-3 * a.abs().max(1.0);
        std::iter::once(self.camera)
            .chain((0..self.frame_count.max(1)).map(|f| Camera::resolve(&self.camera_keys, self.camera, f)))
            .any(|c| {
                let k = c.kept_inside(canvas, out);
                !(near(c.tx, k.tx) && near(c.ty, k.ty) && near(c.zoom, k.zoom))
            })
    }

    /// Keep inside canvas on, as a project starts or opens with it — unless
    /// its camera already shows past the edge: framed that way on purpose,
    /// and holding it in would change what it exports. `false` when it was
    /// left off for that.
    pub fn keep_inside_by_default(&mut self) -> bool {
        let on = !self.camera_leaves_canvas();
        self.camera_opts.keep_inside = on;
        on
    }

    pub fn has_camera_key(&self, frame: usize) -> bool {
        self.camera_keys.iter().any(|k| k.frame == frame)
    }

    /// Insert (or replace) a camera key at `frame`, keeping keys sorted. A
    /// replaced key keeps its existing ease.
    pub fn set_camera_key(&mut self, frame: usize, camera: Camera) {
        match self.camera_keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.camera = camera,
            None => {
                self.camera_keys.push(CameraKey {
                    frame,
                    camera,
                    ease: crate::doc::camera::Ease::default(),
                });
                self.camera_keys.sort_by_key(|k| k.frame);
            }
        }
    }

    pub fn delete_camera_key(&mut self, frame: usize) {
        self.camera_keys.retain(|k| k.frame != frame);
    }

    /// Frame of the nearest camera key strictly before the current frame,
    /// like [`Project::prev_key_frame`] for drawings. Keys left past the end
    /// by a frame delete don't count: the jump couldn't land on them.
    pub fn prev_camera_key(&self) -> Option<usize> {
        let here = self.current_frame.min(self.frame_count);
        self.camera_keys.iter().rev().map(|k| k.frame).find(|&f| f < here)
    }

    /// Frame of the nearest camera key strictly after the current frame. See
    /// [`Project::prev_camera_key`].
    pub fn next_camera_key(&self) -> Option<usize> {
        self.camera_keys
            .iter()
            .map(|k| k.frame)
            .find(|&f| f > self.current_frame)
            .filter(|&f| f < self.frame_count)
    }

    /// Move the camera key on `from` to `to` — or, with `copy`, leave it and
    /// put a copy there. It keeps its ease and takes the place of any key
    /// already on `to`. `false`, with nothing changed, when there is no key on
    /// `from` or it isn't going anywhere.
    pub fn move_camera_key(&mut self, from: usize, to: usize, copy: bool) -> bool {
        if from == to {
            return false;
        }
        let Some(key) = self.camera_keys.iter().find(|k| k.frame == from).copied() else {
            return false;
        };
        self.camera_keys.retain(|k| k.frame != to && (copy || k.frame != from));
        self.camera_keys.push(CameraKey { frame: to, ..key });
        self.camera_keys.sort_by_key(|k| k.frame);
        true
    }

    pub fn cell(&self, id: CellId) -> Option<&Canvas> {
        self.cells.get(id).map(|c| &**c)
    }
    /// Cell `id` for writing. Copies it first if a project clone still
    /// shares it — see `cells`.
    pub fn cell_mut(&mut self, id: CellId) -> Option<&mut Canvas> {
        self.cells.get_mut(id).map(Arc::make_mut)
    }

    /// Drop every cell no layer shows — freed ones, and drawings that lost
    /// their last key before the file was saved — and renumber the rest in
    /// their old order. Only for a project nothing else holds cell ids into:
    /// one just opened, with no history yet. A file naming a cell it doesn't
    /// have is left as it is.
    pub fn compact_cells(&mut self) {
        let n = self.cells.len();
        let mut used = vec![false; n];
        for id in self.layers.iter().flat_map(|l| l.exposures.iter().flatten()) {
            match used.get_mut(*id) {
                Some(u) => *u = true,
                None => return,
            }
        }
        if used.iter().all(|&u| u) {
            return;
        }
        let mut renumber = vec![0; n];
        let mut kept = Vec::with_capacity(n);
        for (id, cell) in std::mem::take(&mut self.cells).into_iter().enumerate() {
            if used[id] {
                renumber[id] = kept.len();
                kept.push(cell);
            }
        }
        self.cells = kept;
        for e in self.layers.iter_mut().flat_map(|l| l.exposures.iter_mut().flatten()) {
            *e = renumber[*e];
        }
        self.blank_drawings = std::mem::take(&mut self.blank_drawings)
            .into_iter()
            .filter(|&id| used.get(id).copied().unwrap_or(false))
            .map(|id| renumber[id])
            .collect();
    }

    /// Allocates a new blank cell sized for the active layer.
    pub fn alloc_cell(&mut self) -> CellId {
        self.alloc_cell_for(self.current_layer)
    }

    /// Allocates a new blank cell sized for `layer` — layers with an expanded
    /// canvas get the bigger buffer.
    pub fn alloc_cell_for(&mut self, layer: usize) -> CellId {
        let (w, h) = match self.layers.get(layer) {
            Some(l) => l.cell_size(self.width, self.height),
            None => (self.width, self.height),
        };
        self.cells.push(Canvas::new(w, h).into());
        self.cells.len() - 1
    }

    /// Pixel size of the buffer a stroke on `(layer, frame)` will land in: the
    /// resolved cell's own size, or — when the slot has no cell yet — the size
    /// [`Project::alloc_cell_for`] is about to create.
    ///
    /// Input mapping must agree with allocation. When it didn't, the first
    /// stroke on a fresh oversized layer was mapped as if the cell were frame
    /// sized and then painted into a bigger one, landing offset by half the pad.
    pub fn draw_cell_size(&self, layer: usize, frame: usize) -> (u32, u32) {
        let Some(l) = self.layers.get(layer) else {
            return (self.width, self.height);
        };
        l.resolve(frame)
            .and_then(|id| self.cell(id))
            .map(|c| (c.width, c.height))
            .unwrap_or_else(|| l.cell_size(self.width, self.height))
    }

    /// Resolved cell id for the currently active (layer, frame).
    pub fn resolved_current(&self) -> Option<CellId> {
        self.layers
            .get(self.current_layer)
            .and_then(|l| l.resolve(self.current_frame))
    }

    /// Ensures the active (layer, frame) slot has its own cell so painting
    /// won't accidentally overwrite a held cell shared with earlier frames.
    /// Returns the CellId of the active cell.
    ///
    /// Behaviour:
    ///   * Slot already keyed → return that CellId.
    ///   * Slot holds an earlier key → return the held CellId (paint into
    ///     shared). To break the hold, callers should use `insert_key` first.
    ///   * No prior key exists at all → allocate a new cell and key it here.
    #[cfg(test)]
    pub fn ensure_active_cell(&mut self) -> CellId {
        self.ensure_cell(self.current_layer, self.current_frame)
    }

    /// [`Project::ensure_active_cell`] for layer `layer` at `frame`.
    pub fn ensure_cell(&mut self, layer: usize, frame: usize) -> CellId {
        match self.layers[layer].resolve(frame) {
            Some(id) => id,
            None => {
                let id = self.alloc_cell_for(layer);
                self.layers[layer].set_key(frame, id);
                id
            }
        }
    }

    /// The drawing showing at the active slot, deep-copied.
    ///
    /// A copy, not a `CellId`: a pasted drawing is its own, and may land on
    /// another layer, where sharing is never allowed (see
    /// [`Project::layer_cell_ids`]). Keys share a drawing only when asked to,
    /// through [`Project::set_drawing`].
    pub fn copy_active_cell(&self) -> Option<Canvas> {
        self.resolved_current().and_then(|id| self.cell(id)).cloned()
    }

    /// Take the drawing at the active slot, leaving the frame blank.
    ///
    /// The slot is keyed to a *fresh empty* cell rather than un-keyed: dropping
    /// the key would make the previous drawing hold through this frame, which
    /// looks like the cut went to the wrong frame. Neighbouring frames, other
    /// layers and `frame_count` are untouched, so the layers x frames grid stays
    /// rectangular.
    pub fn cut_active_cell(&mut self) -> Option<Canvas> {
        let taken = self.copy_active_cell()?;
        // A gap, as a delete leaves: not a blank drawing to draw on.
        let id = self.insert_blank_key_here();
        self.blank_drawings.remove(&id);
        Some(taken)
    }

    /// Key a copy of `src` at the active slot, overwriting whatever was there.
    ///
    /// A drawing pasted into a layer whose cells are a different size is
    /// re-centred rather than stretched — [`recenter`] crops or pads, so line
    /// weight never changes on a paste.
    pub fn paste_cell_here(&mut self, src: &Canvas) -> CellId {
        let (w, h) = self.draw_cell_size(self.current_layer, self.current_frame);
        let cell = if (src.width, src.height) == (w, h) {
            src.clone()
        } else {
            recenter(src, w, h)
        };
        self.cells.push(cell.into());
        let id = self.cells.len() - 1;
        let (layer, frame) = (self.current_layer, self.current_frame);
        self.layers[layer].set_key(frame, id);
        id
    }

    /// Force a new *empty* key at (current_layer, current_frame).
    /// Breaks any hold and starts with a blank cell — a blank drawing, made
    /// to be drawn on, so the timeline shows it ([`Project::blank_drawings`]).
    pub fn insert_blank_key_here(&mut self) -> CellId {
        let cur_layer = self.current_layer;
        let cur_frame = self.current_frame;
        let id = self.alloc_cell();
        self.layers[cur_layer].set_key(cur_frame, id);
        self.blank_drawings.insert(id);
        id
    }

    /// Force a new key at (current_layer, current_frame) that is a *copy* of
    /// the previously-resolved cell. Useful when you want to break a hold but
    /// keep the existing drawing as a starting point for tweaks.
    pub fn insert_duplicate_key_here(&mut self) -> CellId {
        let cur_layer = self.current_layer;
        let cur_frame = self.current_frame;
        let resolved = self.layers[cur_layer].resolve(cur_frame);
        let new_cell = match resolved {
            Some(src) => self.cells[src].clone(),
            None => {
                let (w, h) = self.layers[cur_layer].cell_size(self.width, self.height);
                Canvas::new(w, h).into()
            }
        };
        self.cells.push(new_cell);
        let id = self.cells.len() - 1;
        self.layers[cur_layer].set_key(cur_frame, id);
        id
    }

    /// Every distinct cell id this layer's exposures reference.
    ///
    /// Safe to resize in place: no cell is ever shared between two layers —
    /// every site that keys a cell allocates (or clones) a fresh one first.
    pub fn layer_cell_ids(&self, layer: usize) -> Vec<CellId> {
        let Some(l) = self.layers.get(layer) else {
            return Vec::new();
        };
        let mut ids: Vec<CellId> = l.exposures.iter().flatten().copied().collect();
        ids.sort_unstable();
        ids.dedup();
        ids
    }

    /// Grow (or shrink) this layer's drawable buffer to `new_w`×`new_h`,
    /// re-padding every cell it owns with the old pixels centered.
    ///
    /// Centering is what keeps the artwork visually still: `Transform` places a
    /// cell by its *center*, so a symmetric pad leaves the layer exactly where
    /// it was while giving strokes more room before the rasterizer clips them.
    pub fn expand_layer_canvas(&mut self, layer: usize, new_w: u32, new_h: u32) {
        let (new_w, new_h) = (new_w.max(1), new_h.max(1));
        for id in self.layer_cell_ids(layer) {
            if let Some(c) = self.cells.get_mut(id) {
                if c.width != new_w || c.height != new_h {
                    *c = recenter(c, new_w, new_h).into();
                }
            }
        }
        if let Some(l) = self.layers.get_mut(layer) {
            l.cell_w = new_w;
            l.cell_h = new_h;
        }
    }

    /// Hold the previous cell at the active slot (delete its key).
    pub fn hold_here(&mut self) {
        let cur_layer = self.current_layer;
        let cur_frame = self.current_frame;
        self.layers[cur_layer].hold(cur_frame);
    }

    // --- Timeline edits ---

    pub fn add_frame(&mut self) {
        let insert_at = (self.current_frame + 1).min(self.frame_count);
        for l in &mut self.layers {
            if insert_at >= l.exposures.len() {
                l.exposures.push(None);
            } else {
                l.exposures.insert(insert_at, None);
            }
            l.track_insert_frame(insert_at);
            l.pins_insert_frames(insert_at, 1);
        }
        self.keys_insert_frames(insert_at, 1);
        self.loop_insert_frames(insert_at, 1, true);
        self.frame_count += 1;
        self.current_frame = insert_at;
    }

    pub fn duplicate_frame(&mut self) {
        let insert_at = (self.current_frame + 1).min(self.frame_count);
        for l in &mut self.layers {
            let resolved = l.resolve(self.current_frame);
            l.exposures.insert(insert_at, resolved);
            // Same cell shows, but the user hasn't tracked the new frame.
            l.track_insert_frame(insert_at);
            l.pins_insert_frames(insert_at, 1);
        }
        self.keys_insert_frames(insert_at, 1);
        self.loop_insert_frames(insert_at, 1, true);
        self.frame_count += 1;
        self.current_frame = insert_at;
    }

    pub fn delete_frame(&mut self) {
        if self.frame_count <= 1 {
            // Clear the only frame instead of removing it.
            for l in &mut self.layers {
                if !l.exposures.is_empty() {
                    l.exposures[0] = None;
                }
                l.track_points.clear();
            }
            // Fresh blanks rather than clearing in place: an undo snapshot
            // may share these, and clearing would copy each one first.
            for c in &mut self.cells {
                *c = Arc::new(Canvas::new(c.width, c.height));
            }
            return;
        }
        let f = self.current_frame;
        for l in &mut self.layers {
            if f < l.exposures.len() {
                l.exposures.remove(f);
            }
            l.track_remove_frame(f);
            l.pins_remove_frames(f, 1);
        }
        self.keys_remove_frames(f, 1);
        self.loop_remove_frames(f, 1);
        self.frame_count -= 1;
        self.current_frame = self.current_frame.min(self.frame_count - 1);
    }

    /// Insert `n` frames before the playhead on every layer: holds of what
    /// shows before it, or blank at the start. Everything from the playhead
    /// on moves `n` later — drawings, camera and transform keys, onion pins,
    /// tracker points, the loop range — and the playhead goes with its
    /// drawing.
    pub fn insert_frames_before(&mut self, n: usize) {
        if n == 0 {
            return;
        }
        let at = self.current_frame.min(self.frame_count);
        let need = self.frame_count + n;
        for l in &mut self.layers {
            layer_insert_at(l, at, n);
            // A layer short of the timeline is padded to it, as
            // `settle_length` does.
            while l.exposures.len() < need {
                l.exposures.push(None);
                l.track_insert_frame(l.exposures.len() - 1);
            }
        }
        self.keys_insert_frames(at, n);
        self.loop_insert_frames(at, n, false);
        self.frame_count = need;
        self.current_frame = at + n;
    }

    /// Keep camera keys and every layer's transform keys on their frames
    /// after `n` frames are inserted at `at` on every layer.
    fn keys_insert_frames(&mut self, at: usize, n: usize) {
        for k in &mut self.camera_keys {
            if k.frame >= at {
                k.frame += n;
            }
        }
        for l in &mut self.layers {
            l.transform_keys_insert_frames(at, n);
        }
    }

    /// The same after `[at, at + n)` is removed from every layer. A key on
    /// a removed frame goes with it.
    fn keys_remove_frames(&mut self, at: usize, n: usize) {
        self.camera_keys.retain(|k| !(at..at + n).contains(&k.frame));
        for k in &mut self.camera_keys {
            if k.frame >= at + n {
                k.frame -= n;
            }
        }
        for l in &mut self.layers {
            l.transform_keys_remove_frames(at, n);
        }
    }

    /// Whether the loop range is the whole timeline, as it is until one is
    /// set.
    pub fn whole_loop(&self) -> bool {
        self.loop_start == 0 && self.loop_end >= self.frame_count
    }

    /// Loop frames `start..end`, cut to the timeline. With nothing left of
    /// them, the whole timeline.
    pub fn set_loop(&mut self, start: usize, end: usize) {
        let end = end.min(self.frame_count);
        (self.loop_start, self.loop_end) = if start < end { (start, end) } else { (0, self.frame_count) };
    }

    /// Keep the loop range on its drawings as `n` frames go in at `at` on
    /// every layer, before the timeline grows by them: a whole-timeline loop
    /// stays whole. Frames put in right after the range's last one fall
    /// outside it, unless they `carry_on` that frame's drawing.
    fn loop_insert_frames(&mut self, at: usize, n: usize, carry_on: bool) {
        if self.whole_loop() {
            self.loop_end = self.frame_count + n;
            return;
        }
        if self.loop_start >= at {
            self.loop_start += n;
        }
        if self.loop_end > at || (carry_on && self.loop_end == at) {
            self.loop_end += n;
        }
    }

    /// The same before `[at, at + n)` goes from every layer: what is left of
    /// the range, or the whole timeline when nothing is.
    fn loop_remove_frames(&mut self, at: usize, n: usize) {
        let left = self.frame_count - n;
        let slid = |f: usize| if f >= at + n { f - n } else { f.min(at) };
        let (start, end) = (slid(self.loop_start), slid(self.loop_end.min(self.frame_count)));
        (self.loop_start, self.loop_end) =
            if self.whole_loop() || start >= end { (0, left) } else { (start, end) };
    }

    pub fn goto(&mut self, frame: usize) {
        if self.frame_count > 0 {
            self.current_frame = frame.min(self.frame_count - 1);
        }
    }

    /// Move `delta` frames. With `wrap` the timeline is a ring, as it has
    /// always been; without it the ends are walls, so holding a step key or
    /// spinning the wheel past the last drawing stays there instead of
    /// reappearing at the top of the scene.
    pub fn step(&mut self, delta: isize, wrap: bool) {
        if self.frame_count == 0 {
            return;
        }
        let n = self.frame_count as isize;
        let raw = self.current_frame as isize + delta;
        let next = if wrap {
            raw.rem_euclid(n)
        } else {
            raw.clamp(0, n - 1)
        };
        self.current_frame = next as usize;
    }

    /// The base layer `li` is clipped to: the nearest layer below it that is
    /// not clipped itself. `None` when `li` isn't clipped, or nothing under it
    /// can be a base — a clipped bottom layer shows as if it weren't.
    ///
    /// Groups keep their own: a layer in a group clips to one below it in
    /// the same group (the bottom one of a group clips to nothing), and a
    /// layer outside groups looks past a group's layers to its header — a
    /// whole group can be a base.
    pub fn clip_base(&self, li: usize) -> Option<usize> {
        let layer = self.layers.get(li)?;
        if !layer.clip || layer.is_group() {
            return None;
        }
        if layer.in_group {
            let start = self.group_of(li).map_or(li, |g| self.children(g).start);
            return (start..li).rev().find(|&j| !self.layers[j].clip);
        }
        (0..li)
            .rev()
            .filter(|&j| !self.layers[j].in_group)
            .find(|&j| !self.layers[j].clip)
    }

    /// The layer whose drawings `li`'s key jumps also stop at — its
    /// `keys_from` link, resolved. `None` when unset, dangling (the target was
    /// deleted), pointing at itself or at a group header.
    pub fn key_link(&self, li: usize) -> Option<usize> {
        let uid = self.layers.get(li)?.keys_from?;
        let at = self.layers.iter().position(|l| l.uid == uid)?;
        (at != li && !self.layers[at].is_group()).then_some(at)
    }

    /// Whether a key jump on layer `li` stops at frame `f`: a drawing of its
    /// own starts there, or one of its linked layer's does. A cleanup layer
    /// linked to its rough steps through the rough's timing before it has a
    /// drawing of its own, and through any inbetween it adds after.
    pub fn jumps_at(&self, li: usize, f: usize) -> bool {
        self.is_drawing_key(li, f) || self.key_link(li).is_some_and(|s| self.is_drawing_key(s, f))
    }

    /// Whether cell `id` has nothing painted on it. A missing cell counts as
    /// blank. Reads the pixels unless the cell is packed to nothing, as a
    /// fresh one is.
    pub fn cell_blank(&self, id: CellId) -> bool {
        self.cell(id).map_or(true, Canvas::is_blank)
    }

    /// Whether cell `id`, keyed somewhere, makes a gap there: blank, and not
    /// a blank drawing made on purpose ([`Project::blank_drawings`]).
    pub fn is_gap_cell(&self, id: CellId) -> bool {
        !self.blank_drawings.contains(&id) && self.cell_blank(id)
    }

    /// Whether `layer` has a key on `frame` that shows nothing: a gap. A gap
    /// is a blank cell keyed there — what a delete leaves — and it is empty
    /// space in the timeline: it only stops the drawing before it.
    pub fn is_gap_key(&self, layer: usize, frame: usize) -> bool {
        self.layers
            .get(layer)
            .and_then(|l| l.exposures.get(frame).copied().flatten())
            .is_some_and(|id| self.is_gap_cell(id))
    }

    /// Whether `layer` has a key on `frame` that shows a drawing: a key, and
    /// not a gap. Key jumps stop only at these — a blank drawing made on
    /// purpose among them.
    pub fn is_drawing_key(&self, layer: usize, frame: usize) -> bool {
        self.layers
            .get(layer)
            .and_then(|l| l.exposures.get(frame).copied().flatten())
            .is_some_and(|id| !self.is_gap_cell(id))
    }

    /// Link layer `li`'s key jumps to the nearest drawing layer under it in
    /// the stack, or unlink it when that is already its link. `false` when
    /// there is nothing to link: `li` is a header, or nothing draws below it.
    pub fn toggle_key_link_below(&mut self, li: usize) -> bool {
        if self.layers.get(li).map_or(true, Layer::is_group) {
            return false;
        }
        let Some(below) = (0..li).rev().find(|&j| !self.layers[j].is_group()) else {
            return false;
        };
        let linked = self.key_link(li) == Some(below);
        let uid = self.layers[below].uid;
        self.layers[li].keys_from = (!linked).then_some(uid);
        true
    }

    /// Add a layer directly above `of` for redrawing it clean: named after
    /// it, its key jumps linked to it, and active. `None` for a header.
    pub fn add_cleanup_layer(&mut self, of: usize) -> Option<usize> {
        let rough = self.layers.get(of).filter(|l| !l.is_group())?;
        let (name, uid) = (format!("{} clean", rough.name), rough.uid);
        self.current_layer = of;
        let at = self.add_layer_above_active();
        self.layers[at].name = name;
        self.layers[at].keys_from = Some(uid);
        Some(at)
    }

    /// Frame of the nearest drawing key on the active layer strictly *before*
    /// the current frame, or `None` when there is none. Keys of the layer it
    /// is linked to count too — see [`Project::jumps_at`].
    ///
    /// Holds are skipped: on a scene animated on 2s or 3s most frames repeat an
    /// earlier drawing, so stepping by one lands on the same picture. This is
    /// what the timeline's jump-to-key buttons navigate by. `None` is the
    /// clamp — the caller greys its button out rather than wrapping.
    pub fn prev_key_frame(&self) -> Option<usize> {
        let li = self.current_layer;
        self.layers.get(li)?;
        (0..self.current_frame.min(self.frame_count))
            .rev()
            .find(|&f| self.jumps_at(li, f))
    }

    /// Frame of the nearest drawing key on the active layer strictly *after*
    /// the current frame, or `None` when there is none. See
    /// [`Project::prev_key_frame`].
    pub fn next_key_frame(&self) -> Option<usize> {
        let li = self.current_layer;
        self.layers.get(li)?;
        (self.current_frame.saturating_add(1)..self.frame_count).find(|&f| self.jumps_at(li, f))
    }

    // --- Layer edits ---

    /// Keep `lines_from` links valid after a layer is inserted at `at`:
    /// everything from `at` up shifted one slot higher.
    pub(crate) fn relink_after_insert(&mut self, at: usize) {
        for layer in &mut self.layers {
            if let Some(src) = layer.lines_from {
                if src >= at {
                    layer.lines_from = Some(src + 1);
                }
            }
        }
    }

    /// Keep `lines_from` links valid after the layer at `at` is removed:
    /// links to it are dropped, links above it shift one slot lower.
    pub fn relink_after_remove(&mut self, at: usize) {
        for layer in &mut self.layers {
            match layer.lines_from {
                Some(src) if src == at => layer.lines_from = None,
                Some(src) if src > at => layer.lines_from = Some(src - 1),
                _ => {}
            }
        }
    }

    /// Keep `lines_from` links valid after the layers were reordered, with
    /// `to_new(old)` giving each layer's new index.
    pub(crate) fn relink(&mut self, to_new: impl Fn(usize) -> usize) {
        for layer in &mut self.layers {
            if let Some(src) = layer.lines_from {
                layer.lines_from = Some(to_new(src));
            }
        }
    }

    pub fn add_layer(&mut self) {
        let name = format!("Layer {}", self.layers.len() + 1);
        let layer = Layer::new(name, self.frame_count);
        self.layers.push(layer);
        self.current_layer = self.layers.len() - 1;
    }

    /// Insert a fresh, full-length layer directly *above* the active layer
    /// and select it — where a new layer is wanted while drawing, rather than
    /// at the top of the stack. Returns the new layer's index.
    pub fn add_layer_above_active(&mut self) -> usize {
        let idx = (self.current_layer + 1).min(self.layers.len());
        let name = format!("Layer {}", self.layers.len() + 1);
        let mut layer = Layer::new(name, self.frame_count);
        // Over a group's layer, it joins the group; over a header, it sits
        // above the whole group.
        layer.in_group = self.layers.get(self.current_layer).is_some_and(|l| l.in_group);
        self.layers.insert(idx, layer);
        self.relink_after_insert(idx);
        self.current_layer = idx;
        idx
    }

    /// Copy layer `li` to just above it, as the active layer, named
    /// "… copy". Its drawings are copied, since a drawing is never shared
    /// between layers, but share pixels until one is drawn on; keys that
    /// share a drawing on `li` share one copy. Returns the copy's index.
    pub fn duplicate_layer(&mut self, li: usize) -> usize {
        let mut layer = self.layers[li].clone();
        layer.uid = crate::doc::layer::next_uid();
        layer.name = format!("{} copy", layer.name);
        let mut copies: std::collections::HashMap<CellId, CellId> = std::collections::HashMap::new();
        for e in layer.exposures.iter_mut().flatten() {
            let old = *e;
            *e = match copies.get(&old) {
                Some(&new) => new,
                None => {
                    let new = self.copy_cell(old);
                    copies.insert(old, new);
                    new
                }
            };
        }
        let idx = li + 1;
        self.layers.insert(idx, layer);
        self.relink_after_insert(idx);
        self.current_layer = idx;
        idx
    }

    /// Move layer `from` so it ends up at index `to`, the others closing up
    /// behind it, and select it. Out-of-range indices are a no-op.
    #[cfg(test)]
    pub fn move_layer(&mut self, from: usize, to: usize) {
        let n = self.layers.len();
        if from >= n || to >= n || from == to {
            return;
        }
        let layer = self.layers.remove(from);
        self.layers.insert(to, layer);
        self.relink(|i| {
            if i == from {
                to
            } else {
                // Close the gap it left, then open the one it lands in.
                let i = if i > from { i - 1 } else { i };
                if i >= to {
                    i + 1
                } else {
                    i
                }
            }
        });
        self.current_layer = to;
    }

    /// Grow the timeline to at least `n` frames, padding every layer with holds
    /// so all layers stay the same length. No-op if already long enough.
    pub fn ensure_frame_count(&mut self, n: usize) {
        if n > self.frame_count {
            if self.whole_loop() {
                self.loop_end = n;
            }
            let extra = n - self.frame_count;
            for layer in &mut self.layers {
                for _ in 0..extra {
                    layer.exposures.push(None);
                    layer.track_insert_frame(layer.exposures.len() - 1);
                }
            }
            self.frame_count = n;
        }
    }

    /// Insert a fresh, full-length layer directly *below* the active layer
    /// (lower index). The previously-active layer stays selected (its index
    /// shifts up by one). Returns the new layer's index.
    pub fn add_layer_below_active(&mut self, name: impl Into<String>) -> usize {
        let idx = self.current_layer.min(self.layers.len());
        let mut layer = Layer::new(name, self.frame_count);
        // Under a group's layer, or under a header, it is in the group.
        layer.in_group = self
            .layers
            .get(self.current_layer)
            .is_some_and(|l| l.in_group || l.is_group());
        self.layers.insert(idx, layer);
        self.relink_after_insert(idx);
        self.current_layer = idx + 1;
        idx
    }

    /// Insert a fresh, full-length layer at the very bottom of the stack
    /// (index 0, drawn behind everything) — a background. The previously-active
    /// layer stays selected (its index shifts up by one). Returns the new
    /// layer's index, always 0.
    pub fn add_background_layer(&mut self, name: impl Into<String>) -> usize {
        let layer = Layer::new(name, self.frame_count);
        self.layers.insert(0, layer);
        self.relink_after_insert(0);
        self.current_layer += 1;
        0
    }

    #[cfg(test)]
    pub fn delete_layer(&mut self) {
        if self.layers.len() <= 1 {
            return;
        }
        let i = self.current_layer;
        self.layers.remove(i);
        self.relink_after_remove(i);
        self.current_layer = self.current_layer.min(self.layers.len() - 1);
    }

    // --- Drawing blocks (the timeline tracks) ---
    //
    // Everything here only ever *allocates* cells — clones, blanks — and never
    // writes an existing cell's pixels, so the `TimelineState` snapshot that
    // `structural_edit` takes is a complete undo. Same contract as
    // `paste_cell_here`.
    //
    // One rule for the timeline's length, the same as every frame command's
    // (`Project::insert_layer_frames_at`): frames a layer gains grow the
    // timeline by as many, so no layer's last drawing is cut short, and the
    // other layers hold their last drawing through the new end; frames it
    // loses keep the length, its last drawing holding longer. A layer's gain
    // is its net change — a move along one layer gains nothing — and with
    // several layers the timeline grows by the largest. Moves are magnetic —
    // see [`ripple_move`]: nothing is overwritten, and nothing is left behind.

    /// The drawing showing on `frame` and the frames it holds for. `None` before
    /// the layer's first key, where nothing shows.
    pub fn block_at(&self, layer: usize, frame: usize) -> Option<Block> {
        let l = self.layers.get(layer)?;
        let f = frame.min(self.frame_count.checked_sub(1)?);
        let start = (0..=f).rev().find(|&i| l.is_key(i))?;
        let next = (start + 1..self.frame_count).find(|&i| l.is_key(i));
        Some(Block {
            layer,
            start,
            len: next.map(|n| n - start),
        })
    }

    /// Every drawing on `layer`, in timeline order.
    pub fn blocks(&self, layer: usize) -> Vec<Block> {
        let Some(l) = self.layers.get(layer) else {
            return Vec::new();
        };
        let keys: Vec<usize> = (0..self.frame_count).filter(|&f| l.is_key(f)).collect();
        keys.iter()
            .enumerate()
            .map(|(i, &start)| Block {
                layer,
                start,
                len: keys.get(i + 1).map(|&n| n - start),
            })
            .collect()
    }

    /// Grow the timeline to `need` frames, padding every layer shorter than
    /// that with holds. Unlike [`Project::ensure_frame_count`] it leaves a
    /// layer that a ripple already lengthened alone.
    fn settle_length(&mut self, need: usize) {
        if need <= self.frame_count {
            return;
        }
        for l in &mut self.layers {
            while l.exposures.len() < need {
                l.exposures.push(None);
                l.track_insert_frame(l.exposures.len() - 1);
            }
        }
        if self.whole_loop() {
            self.loop_end = need;
        }
        self.frame_count = need;
    }

    /// Insert `n` frames at `at` on `layers` only — what showed from `at` on
    /// slides `n` frames later on each, its transform keys with it — and grow
    /// the timeline by `n`, so nothing is pushed off its end and no layer's
    /// last drawing is cut short. Other layers keep their frames and hold
    /// their last drawing through the new end. The camera and the grids are
    /// the whole scene's and stay put; [`Project::insert_frames_before`] and
    /// [`Project::add_frame`] move them, for an insert on every layer.
    ///
    /// `fill` says what the new frames show (see [`NewFrames`]). Group rows
    /// are skipped. The playhead is left where it is, for the caller to place.
    pub fn insert_layer_frames_at(&mut self, layers: &[usize], at: usize, n: usize, fill: NewFrames) {
        if n == 0 {
            return;
        }
        let at = at.min(self.frame_count);
        let mut any = false;
        for &i in layers {
            let Some(l) = self.layers.get_mut(i).filter(|l| !l.is_group()) else {
                continue;
            };
            let shown = match fill {
                NewFrames::Hold => None,
                NewFrames::Repeat => at.checked_sub(1).and_then(|f| l.resolve(f)),
            };
            layer_insert_at(l, at, n);
            if shown.is_some() {
                l.exposures[at..at + n].iter_mut().for_each(|e| *e = shown);
            }
            l.transform_keys_insert_frames(at, n);
            any = true;
        }
        if any {
            self.grow_by(n);
        }
    }

    /// Lengthen the timeline by `n`, every layer shorter than that holding
    /// its last drawing to the new end. A loop over the whole timeline stays
    /// whole; a shorter one stays where it was.
    pub(crate) fn grow_by(&mut self, n: usize) {
        let need = self.frame_count + n;
        let whole_loop = self.whole_loop();
        for l in &mut self.layers {
            while l.exposures.len() < need {
                l.exposures.push(None);
                l.track_insert_frame(l.exposures.len() - 1);
            }
        }
        self.frame_count = need;
        if whole_loop {
            self.loop_end = need;
        }
    }

    /// Remove `n` frames starting at `at` from `layers` only — see
    /// [`Project::remove_layer_frames`]. Time goes, never a drawing as such:
    /// later drawings slide up, and the timeline keeps its length.
    ///
    /// Inside a layer's last drawing — on it or in its hold — that drawing
    /// ends `n` frames sooner, with a gap after it. Its hold runs open to the
    /// timeline's end, so the frames would otherwise only refill and the
    /// delete change nothing anyone sees. Taking all of it leaves the drawing
    /// before ending where it began. Before the last drawing, the last one
    /// slides up and holds longer, as ever.
    pub fn remove_layer_frames_at(&mut self, layers: &[usize], at: usize, n: usize) {
        for &i in layers {
            let Some(l) = self.layers.get(i).filter(|l| !l.is_group()) else {
                continue;
            };
            let len = l.exposures.len();
            let in_open_last = l
                .exposures
                .iter()
                .rposition(Option::is_some)
                .is_some_and(|k| k <= at && !self.is_gap_key(i, k));
            let removed = (at + n).min(len).saturating_sub(at);
            self.remove_layer_frames(i, at, n);
            if in_open_last && removed > 0 {
                self.empty_frames(i, len - removed..len);
            }
            self.tidy_gaps(i);
        }
    }

    /// Make `range` of `layer` show nothing — a gap — and move nothing else.
    /// Its end should be a key or the layer's end: what showed from there on
    /// is left as it was.
    ///
    /// Emptiness is never doubled up: right after other empty frames (or at
    /// the layer's start) the range simply joins them, and a gap right after
    /// it joins it. Otherwise it gets a fresh blank of its own, never one
    /// shared with another gap — painting into a shared blank would paint
    /// every place it shows.
    pub fn empty_frames(&mut self, layer: usize, range: std::ops::Range<usize>) {
        let Some(l) = self.layers.get(layer).filter(|l| !l.is_group()) else {
            return;
        };
        let end = range.end.min(l.exposures.len());
        let start = range.start;
        if start >= end {
            return;
        }
        let after_empty = start == 0 || l.resolve(start - 1).map_or(true, |id| self.is_gap_cell(id));
        let blank = (!after_empty).then(|| self.alloc_cell_for(layer));
        let l = &mut self.layers[layer];
        l.exposures[start..end].iter_mut().for_each(|e| *e = None);
        l.exposures[start] = blank;
        self.tidy_gaps(layer);
    }

    /// Empty the drawing showing on `frame` of `layer` from `frame` to the
    /// end of its hold — the whole drawing when `frame` is its key. See
    /// [`Project::empty_frames`].
    pub fn empty_from(&mut self, layer: usize, frame: usize) {
        if let Some(b) = self.block_at(layer, frame) {
            let end = b.span(self.frame_count).end;
            self.empty_frames(layer, frame.max(b.start)..end);
        }
    }

    /// Cut the frames at the timeline's end where nothing shows on any layer
    /// and no camera or transform key sits — but never below one frame.
    /// Returns how many frames went.
    ///
    /// The perspective grids' keys don't hold the end: the longest layer
    /// does. Keys past it stay where they are, for when the timeline grows
    /// back.
    ///
    /// A layer reaches the end when its last drawing holds open to it, so
    /// nothing is cut then; it stops sooner only on a gap, or with no key at
    /// all. A blank drawing made on purpose is a drawing here too. For after
    /// an edit that can shorten what shows — a move, delete, retime — so the
    /// length follows the drawings; never after an add, which would grow the
    /// end only to lose it again.
    pub fn trim_empty_end(&mut self) -> usize {
        let fc = self.frame_count;
        let mut end = 1;
        for (i, l) in self.layers.iter().enumerate() {
            let reach = match l.exposures.iter().take(fc).rposition(Option::is_some) {
                None => 0,
                Some(f) if self.is_gap_key(i, f) => f,
                Some(_) => fc,
            };
            let keyed = l.transform_keys.iter().filter(|k| k.frame < fc).map(|k| k.frame + 1).max();
            end = end.max(reach).max(keyed.unwrap_or(0));
        }
        let cam = self.camera_keys.iter().filter(|k| k.frame < fc).map(|k| k.frame + 1).max();
        end = end.max(cam.unwrap_or(0));
        if end >= fc {
            return 0;
        }
        for l in &mut self.layers {
            l.exposures.truncate(end);
            l.track_points.truncate(end);
            l.pins_remove_frames(end, fc - end);
        }
        // A loop over the whole timeline stays whole; a shorter one keeps
        // what is left of it, or the whole when nothing is.
        if self.loop_start == 0 && self.loop_end >= fc {
            self.loop_end = end;
        } else {
            self.loop_end = self.loop_end.min(end);
            if self.loop_start >= self.loop_end {
                (self.loop_start, self.loop_end) = (0, end);
            }
        }
        self.frame_count = end;
        self.current_frame = self.current_frame.min(end - 1);
        fc - end
    }

    /// Merge emptiness on `layer`: a gap key with nothing showing before it —
    /// at the layer's start, or right after another gap — is dropped, its
    /// frames joining the empty ones before. Nothing that shows changes.
    pub fn tidy_gaps(&mut self, layer: usize) {
        let Some(l) = self.layers.get(layer) else {
            return;
        };
        let mut after_empty = true;
        let mut drop = Vec::new();
        for (f, e) in l.exposures.iter().enumerate() {
            if let Some(id) = *e {
                let gap = self.is_gap_cell(id);
                if gap && after_empty {
                    drop.push(f);
                }
                after_empty = gap;
            }
        }
        let l = &mut self.layers[layer];
        for f in drop {
            l.exposures[f] = None;
        }
    }

    /// A new blank drawing on each of `layers`, in the middle of the gap
    /// between the drawing showing on `frame` there (A) and the next one (B),
    /// for drawing the in-between over onion skin. Returns `(layer, frame)`
    /// for each drawing made.
    ///
    /// The middle rounds down: A on 1 and B on 6 (5 frames apart) puts it on
    /// 3, A keeping 1–2 and the new drawing 3–5. Nothing moves when there is
    /// room. When A and B sit on neighbouring frames there is none, so A
    /// holds one frame longer first — B and everything after it on that layer
    /// slide a frame later — and the new drawing takes that frame. Frames
    /// added that way grow the timeline, by one however many layers slid, as
    /// every frame insert on some layers does
    /// ([`Project::insert_layer_frames_at`]).
    ///
    /// A layer is skipped, unchanged, when it is a group's row, or `frame` is
    /// before its first drawing or on its last: there is no B to go between.
    pub fn insert_inbetweens(&mut self, layers: &[usize], frame: usize) -> Vec<(usize, usize)> {
        let mut made = Vec::new();
        let mut slid = false;
        for &i in layers {
            if self.layers.get(i).map_or(true, Layer::is_group) {
                continue;
            }
            let Some(a) = self.block_at(i, frame) else {
                continue;
            };
            let Some(gap) = a.len else {
                continue;
            };
            let at = if gap >= 2 {
                a.start + gap / 2
            } else {
                let l = &mut self.layers[i];
                layer_insert_at(l, a.start + 1, 1);
                l.transform_keys_insert_frames(a.start + 1, 1);
                slid = true;
                a.start + 1
            };
            made.push((i, at));
        }
        if slid {
            self.grow_by(1);
        }
        for &(i, at) in &made {
            let id = self.alloc_cell_for(i);
            self.layers[i].set_key(at, id);
            self.blank_drawings.insert(id);
        }
        made
    }

    /// Remove `n` frames from one layer starting at `at`; later drawings slide
    /// up and the layer's last drawing holds longer to fill the end. Whatever
    /// was showing right after the removed frames still shows there. The
    /// layer's transform keys move with its drawings; one on a removed frame
    /// goes with it.
    pub fn remove_layer_frames(&mut self, layer: usize, at: usize, n: usize) {
        if let Some(l) = self.layers.get_mut(layer) {
            layer_remove(l, at, n);
            l.transform_keys_remove_frames(at, n);
        }
    }

    /// Hold `b` for `new_len` frames (at least one), sliding later drawings.
    pub fn retime_block(&mut self, b: Block, new_len: usize) {
        let Some(l) = self.layers.get(b.layer) else {
            return;
        };
        let (w, h) = l.cell_size(self.width, self.height);
        let fc = self.frame_count;
        let gap_after = b.len.is_some_and(|n| self.is_gap_key(b.layer, b.start + n));
        let cells = &mut self.cells;
        layer_retime(&mut self.layers[b.layer], fc, b, new_len, gap_after, || {
            cells.push(Canvas::new(w, h).into());
            cells.len() - 1
        });
        self.tidy_gaps(b.layer);
        let need = self.layers[b.layer].exposures.len();
        self.settle_length(need);
    }

    /// Give every drawing keyed at `starts` (layer, frame) a hold of `n`
    /// frames. Returns where those drawings start afterwards.
    ///
    /// Left to right with a running shift: retiming a drawing moves every
    /// later one on its layer, so each start is re-found at its shifted spot.
    ///
    /// The timeline follows each layer's *net* change: lengthening one
    /// drawing and shortening another by as much leaves it as it was, and it
    /// grows by the largest gain of any layer. Mid-way a layer is left as
    /// long as its edits made it, so nothing is cut against the end before
    /// the sum is known; then it is fitted once.
    pub fn set_timing(&mut self, starts: &[(usize, usize)], n: usize) -> Vec<(usize, usize)> {
        let n = n.max(1);
        let fc = self.frame_count;
        let mut need = fc;
        let mut out = Vec::new();
        for layer in distinct_layers(starts) {
            let Some(l) = self.layers.get(layer) else {
                continue;
            };
            let (w, h) = l.cell_size(self.width, self.height);
            let mut frames: Vec<usize> = starts
                .iter()
                .filter(|s| s.0 == layer)
                .map(|s| s.1)
                .collect();
            frames.sort_unstable();
            let mut shift: isize = 0;
            for f in frames {
                let at = (f as isize + shift).max(0) as usize;
                let len = self.layers[layer].exposures.len();
                let Some(b) = block_keyed_on(&self.layers[layer], layer, len, at) else {
                    continue;
                };
                let gap_after = b.len.is_some_and(|n| self.is_gap_key(layer, b.start + n));
                let l = &mut self.layers[layer];
                let cells = &mut self.cells;
                shift += layer_retime(l, len, b, n, gap_after, || {
                    cells.push(Canvas::new(w, h).into());
                    cells.len() - 1
                });
                out.push((layer, at));
            }
            need = need.max(layer_fit(&mut self.layers[layer], fc + shift.max(0) as usize));
            self.tidy_gaps(layer);
        }
        self.settle_length(need);
        out
    }

    /// Reverse: each run of selected drawings plays backwards — in reverse
    /// order, each keeping its own length. Nothing else moves.
    pub fn reverse_runs(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)> {
        self.rework_runs(starts, |run| run.iter().rev().map(|&(id, n)| (id, n, false)).collect())
    }

    /// Swing: each run plays forward, then back to where it started —
    /// `A B C D` becomes `A B C D C B A`. Only the turn (`D`) is not played
    /// twice. The way back ends on the first drawing, so layers swung
    /// together come back in step even when their first drawings hold for
    /// different lengths. The drawings on the way back are copies, each
    /// keeping its hold.
    pub fn swing_runs(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)> {
        self.rework_runs(starts, |run| {
            let mut out: Vec<_> = run.iter().map(|&(id, n)| (id, n, false)).collect();
            if let Some((_, back)) = run.split_last() {
                out.extend(back.iter().rev().map(|&(id, n)| (id, n, true)));
            }
            out
        })
    }

    /// Repeat: each run `times` times over in all, back to back; the
    /// repeats are copies.
    pub fn repeat_runs(&mut self, starts: &[(usize, usize)], times: usize) -> Vec<(usize, usize)> {
        self.rework_runs(starts, |run| {
            (0..times.max(1))
                .flat_map(|k| run.iter().map(move |&(id, n)| (id, n, k > 0)))
                .collect()
        })
    }

    /// Time-stretch: each run's drawings share out the length `target` gives
    /// for it (asked with the run's current length), in proportion to how
    /// long each held — see [`stretch_lengths`]. Never shorter than a frame
    /// per drawing.
    pub fn stretch_runs(&mut self, starts: &[(usize, usize)], target: impl Fn(usize) -> usize) -> Vec<(usize, usize)> {
        self.rework_runs(starts, |run| {
            let lens: Vec<usize> = run.iter().map(|&(_, n)| n).collect();
            let total = lens.iter().sum();
            let new = stretch_lengths(&lens, target(total));
            run.iter().zip(new).map(|(&(id, _), n)| (id, n, false)).collect()
        })
    }

    /// The selected drawings at `starts` (layer, key frame), taken a run at a
    /// time — drawings that follow each other on one layer with nothing
    /// unselected between — and laid out again as `plan` says: drawing,
    /// frames to hold, and whether it has to be a copy. Returns where every
    /// drawing of the new runs starts, to select.
    ///
    /// The timeline follows the rule every frame edit does: a layer's net
    /// gain grows it (the largest gain, across layers), a loss keeps the
    /// length, the last drawing holding on. Later drawings and the layer's
    /// transform keys slide by what the run gained or lost. A run that held
    /// to the end and now ends sooner is stopped with a blank, as a
    /// shortened last drawing is. Copies share pixels until one is drawn on.
    fn rework_runs(
        &mut self,
        starts: &[(usize, usize)],
        mut plan: impl FnMut(&[(CellId, usize)]) -> Vec<(CellId, usize, bool)>,
    ) -> Vec<(usize, usize)> {
        let fc = self.frame_count;
        let mut need = fc;
        let mut out = Vec::new();
        for layer in distinct_layers(starts) {
            let Some(l) = self.layers.get(layer).filter(|l| !l.is_group()) else {
                continue;
            };
            let runs = runs_of(l, layer, starts);
            let mut shift: isize = 0;
            for run in runs {
                let len_now = self.layers[layer].exposures.len();
                let first = (run[0].start as isize + shift) as usize;
                let held: Vec<(CellId, usize)> = run
                    .iter()
                    .filter_map(|b| {
                        let s = (b.start as isize + shift) as usize;
                        let id = self.layers[layer].exposures[s]?;
                        Some((id, b.len.unwrap_or(len_now - s)))
                    })
                    .collect();
                let open = run.last().is_some_and(|b| b.len.is_none());
                let old: usize = held.iter().map(|&(_, n)| n).sum();
                let seq: Vec<(CellId, usize)> = plan(&held)
                    .into_iter()
                    .map(|(id, n, copy)| (if copy { self.copy_cell(id) } else { id }, n.max(1)))
                    .collect();
                let new: usize = seq.iter().map(|&(_, n)| n).sum();
                let stop = (open && new < old).then(|| self.alloc_cell_for(layer));
                let l = &mut self.layers[layer];
                if new > old {
                    layer_insert_at(l, first + old, new - old);
                    l.transform_keys_insert_frames(first + old, new - old);
                } else if new < old {
                    layer_remove(l, first + new, old - new);
                    l.transform_keys_remove_frames(first + new, old - new);
                }
                let mut pos = first;
                for &(id, n) in &seq {
                    l.exposures[pos] = Some(id);
                    l.exposures[pos + 1..pos + n].iter_mut().for_each(|e| *e = None);
                    out.push((layer, pos));
                    pos += n;
                }
                if let Some(blank) = stop {
                    l.exposures[pos] = Some(blank);
                }
                shift += new as isize - old as isize;
            }
            need = need.max(layer_fit(&mut self.layers[layer], fc + shift.max(0) as usize));
        }
        self.settle_length(need);
        out
    }

    /// A new cell id with `id`'s pixels — shared until one of them is drawn
    /// on, as `insert_duplicate_key_here` does.
    fn copy_cell(&mut self, id: CellId) -> CellId {
        let c = self.cells[id].clone();
        self.cells.push(c);
        let copy = self.cells.len() - 1;
        if self.blank_drawings.contains(&id) {
            self.blank_drawings.insert(copy);
        }
        copy
    }

    /// Show drawing `id` from `frame` on layer `layer`: the key there points
    /// at it, or a new key there does. The drawing is shared, not copied —
    /// drawing on it changes every key that shows it. Only one of the
    /// layer's own drawings: a drawing is never shared between layers.
    /// Returns whether anything changed.
    pub fn set_drawing(&mut self, layer: usize, frame: usize, id: CellId) -> bool {
        if !self.layer_cell_ids(layer).contains(&id) {
            return false;
        }
        let Some(e) = self.layers[layer].exposures.get_mut(frame) else {
            return false;
        };
        if *e == Some(id) {
            return false;
        }
        *e = Some(id);
        true
    }

    /// How many keys on layer `layer` show drawing `id`.
    pub fn keys_showing(&self, layer: usize, id: CellId) -> usize {
        self.layers.get(layer).map_or(0, |l| l.exposures.iter().filter(|e| **e == Some(id)).count())
    }

    /// Give each drawing keyed at `starts` a drawing of its own where it
    /// shares one with another key: a copy, sharing pixels until drawn on.
    /// Of keys sharing a drawing that are all picked, the last keeps the
    /// original. Returns the keys, which stay where they are.
    pub fn unlink_keys(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)> {
        let mut keys: Vec<(usize, usize)> = starts
            .iter()
            .copied()
            .filter(|&(l, f)| self.layers.get(l).is_some_and(|l| l.is_key(f)))
            .collect();
        keys.sort_unstable();
        keys.dedup();
        for &(l, f) in &keys {
            let Some(id) = self.layers[l].exposures[f] else {
                continue;
            };
            if self.keys_showing(l, id) > 1 {
                let copy = self.copy_cell(id);
                self.layers[l].exposures[f] = Some(copy);
            }
        }
        keys
    }

    /// Delete the drawings keyed at `starts`, leaving their frames empty — a
    /// gap, where nothing shows — and moving nothing else. Gaps that end up
    /// side by side become one ([`Project::empty_frames`]).
    pub fn clear_blocks(&mut self, starts: &[(usize, usize)]) {
        let fc = self.frame_count;
        for layer in distinct_layers(starts) {
            // Every span first: emptying one can merge away the key of a
            // gap after it, and its frames would then be found as part of it.
            let spans: Vec<std::ops::Range<usize>> = starts
                .iter()
                .filter(|s| s.0 == layer)
                .filter_map(|&(_, f)| self.block_at(layer, f).filter(|b| b.start == f))
                .map(|b| b.span(fc))
                .collect();
            for span in spans {
                self.empty_frames(layer, span);
            }
        }
    }

    /// Delete the drawings keyed at `starts` and close the gap: later
    /// drawings on each layer slide up, and its last drawing holds longer.
    pub fn close_blocks(&mut self, starts: &[(usize, usize)]) {
        for layer in distinct_layers(starts) {
            let mut frames: Vec<usize> = starts
                .iter()
                .filter(|s| s.0 == layer)
                .map(|s| s.1)
                .collect();
            // Rightmost first, so the starts still to come stay where they were.
            frames.sort_unstable_by(|a, b| b.cmp(a));
            frames.dedup();
            for f in frames {
                // Re-found each time rather than taken up front: closing the
                // drawing after this one can leave this one the layer's last,
                // holding to the end, and its old length would then cut it
                // short and re-key what was left.
                let Some(b) = self.block_at(layer, f).filter(|b| b.start == f) else {
                    continue;
                };
                let span = b.span(self.frame_count);
                self.remove_layer_frames(layer, span.start, span.len());
            }
            // Gaps on either side of what was closed now touch.
            self.tidy_gaps(layer);
        }
    }

    /// Whether a drag from `src` to `dst` may land. Nothing ever edits a
    /// locked or reference layer, and only a move edits its source.
    pub fn drop_allowed(&self, src: usize, dst: usize, copy: bool) -> bool {
        let editable = |i: usize| self.paintable(i);
        editable(dst) && (copy || editable(src))
    }

    /// The blocks keyed exactly at `starts`, skipping any that are not keys.
    pub fn blocks_keyed_at(&self, starts: &[(usize, usize)]) -> Vec<Block> {
        starts
            .iter()
            .filter_map(|&(l, f)| self.block_at(l, f).filter(|b| b.start == f))
            .collect()
    }

    /// Whether [`Project::move_blocks`] would do anything: the drag goes
    /// somewhere, every layer it touches is on the sheet and may be edited
    /// ([`Project::drop_allowed`]), and each layer's drawings land within the
    /// timeline or just past its end, which appends them.
    pub fn can_move_blocks(&self, starts: &[(usize, usize)], dl: isize, df: isize, copy: bool) -> bool {
        if !copy && dl == 0 && df == 0 {
            return false;
        }
        let blocks = self.blocks_keyed_at(starts);
        if blocks.is_empty() {
            return false;
        }
        let n_layers = self.layers.len() as isize;
        let fc = self.frame_count as isize;
        let keyed: Vec<(usize, usize)> = blocks.iter().map(|b| (b.layer, b.start)).collect();
        distinct_layers(&keyed).into_iter().all(|layer| {
            let first = keyed.iter().filter(|k| k.0 == layer).map(|k| k.1).min().unwrap_or(0);
            let tl = layer as isize + dl;
            let at = first as isize + df;
            (0..n_layers).contains(&tl)
                && (0..=fc).contains(&at)
                && self.drop_allowed(layer, tl as usize, copy)
        })
    }

    /// Move (or copy) every drawing keyed at `starts` by `dl` layers, the
    /// first of each layer's landing on its old start + `df`. See
    /// [`ripple_move`] for the rules. Returns where they landed, or `None`,
    /// with nothing changed, when [`Project::can_move_blocks`] says no.
    pub fn move_blocks(
        &mut self,
        starts: &[(usize, usize)],
        dl: isize,
        df: isize,
        copy: bool,
    ) -> Option<Vec<(usize, usize)>> {
        if !self.can_move_blocks(starts, dl, df, copy) {
            return None;
        }
        let sizes: Vec<(u32, u32)> = self
            .layers
            .iter()
            .map(|l| l.cell_size(self.width, self.height))
            .collect();
        let fc = self.frame_count;
        let cells = &mut self.cells;
        let marked = &self.blank_drawings;
        // Copies of a blank drawing made on purpose are ones too.
        let mut copied_marks = Vec::new();
        let (need, landed) = ripple_move(&mut self.layers, fc, starts, dl, df, copy, |req| match req {
            CellReq::Blank { layer } => {
                let (w, h) = sizes[layer];
                cells.push(Canvas::new(w, h).into());
                cells.len() - 1
            }
            CellReq::Moved { id, src, dst, must_clone } => {
                let (w, h) = sizes[dst];
                let fits = (cells[id].width, cells[id].height) == (w, h);
                if !must_clone && (src == dst || fits) {
                    // Handed over: the source no longer shows it.
                    id
                } else {
                    // Cells are never shared between layers, and a copy is its
                    // own buffer. Recentred rather than stretched to fit.
                    let c = if fits {
                        cells[id].clone()
                    } else {
                        recenter(&cells[id], w, h).into()
                    };
                    cells.push(c);
                    if marked.contains(&id) {
                        copied_marks.push(cells.len() - 1);
                    }
                    cells.len() - 1
                }
            }
        });
        self.blank_drawings.extend(copied_marks);
        self.settle_length(need);
        for layer in 0..self.layers.len() {
            self.tidy_gaps(layer);
        }
        Some(landed)
    }
}

/// What [`ripple_move`] needs a cell for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellReq {
    /// A fresh blank for `layer`, to stop a drawing that landed where nothing
    /// was showing — otherwise it would hold on to the end.
    Blank { layer: usize },
    /// Drawing `id`, from layer `src`, landing on layer `dst`. `must_clone`
    /// when it has to be a buffer of its own: a copy, or a move to another
    /// layer while the source still shows it somewhere else.
    Moved {
        id: CellId,
        src: usize,
        dst: usize,
        must_clone: bool,
    },
}

/// The drawing keyed exactly on `start`, and its hold.
fn block_keyed_on(l: &Layer, layer: usize, fc: usize, start: usize) -> Option<Block> {
    if start >= fc || !l.is_key(start) {
        return None;
    }
    let next = (start + 1..fc).find(|&i| l.is_key(i));
    Some(Block {
        layer,
        start,
        len: next.map(|n| n - start),
    })
}

/// Move (or, with `copy`, copy) the drawings keyed at `starts` — magnetic,
/// so nothing is ever overwritten or left behind:
///
/// - Each layer's selected drawings are pulled out, and unless copying, the
///   gaps close: later drawings slide up and the last one holds longer.
/// - They land on layer + `dl` back to back, in their order, the first one
///   exactly on its old start + `df`, each keeping its length. Everything
///   from there on slides right, and the timeline grows when a key — or the
///   moved drawings themselves — would go past its end.
/// - Landing inside another drawing's hold splits it: it holds up to the drop
///   frame and picks up again after them. Landing where nothing showed stops
///   the last of them with a blank. The layer's last drawing only picks up
///   again inside the timeline: its hold is filler to the end, not a timing.
///
/// All removals happen before any landing, since a rectangle moved up a layer
/// makes a layer both a source and a target. Pure over `layers`: the timeline
/// previews it on a copy, with `cell` handing back placeholders. Returns the
/// timeline length needed and where each drawing landed.
pub fn ripple_move(
    layers: &mut [Layer],
    fc: usize,
    starts: &[(usize, usize)],
    dl: isize,
    df: isize,
    copy: bool,
    mut cell: impl FnMut(CellReq) -> CellId,
) -> (usize, Vec<(usize, usize)>) {
    struct Pick {
        src: usize,
        first: usize,
        spans: Vec<Range<usize>>,
        ids: Vec<CellId>,
    }
    let mut picks = Vec::new();
    for layer in distinct_layers(starts) {
        let Some(l) = layers.get(layer) else {
            continue;
        };
        let mut blocks: Vec<Block> = starts
            .iter()
            .filter(|s| s.0 == layer)
            .filter_map(|&(_, f)| block_keyed_on(l, layer, fc, f))
            .collect();
        blocks.sort_by_key(|b| b.start);
        blocks.dedup();
        let Some(first) = blocks.first().map(|b| b.start) else {
            continue;
        };
        picks.push(Pick {
            src: layer,
            first,
            spans: blocks.iter().map(|b| b.span(fc)).collect(),
            ids: blocks.iter().filter_map(|b| l.exposures[b.start]).collect(),
        });
    }

    // Each layer's net change in frames, and how far what landed on it
    // reaches: what it has to be fitted to at the end.
    let mut gain = vec![0isize; layers.len()];
    let mut reach = vec![0usize; layers.len()];
    if !copy {
        for p in &picks {
            // Rightmost first, so the spans still to come stay where they were.
            for s in p.spans.iter().rev() {
                layer_remove(&mut layers[p.src], s.start, s.len());
            }
            gain[p.src] -= p.spans.iter().map(|s| s.len() as isize).sum::<isize>();
        }
    }

    let mut landed = Vec::new();
    for p in &picks {
        let dst = p.src as isize + dl;
        if dst < 0 || dst as usize >= layers.len() {
            continue;
        }
        let dst = dst as usize;
        let ids: Vec<CellId> = p
            .ids
            .iter()
            .map(|&id| {
                let still_shown = layers[p.src].exposures.contains(&Some(id));
                cell(CellReq::Moved {
                    id,
                    src: p.src,
                    dst,
                    must_clone: copy || (dst != p.src && still_shown),
                })
            })
            .collect();

        let l = &mut layers[dst];
        let at = ((p.first as isize + df).max(0) as usize).min(l.exposures.len());
        let key_at = l.is_key(at);
        let showing = (at < l.exposures.len()).then(|| l.resolve(at)).flatten();
        // No key after the drop point: what shows there is the layer's last
        // drawing (or nothing), whose hold is only filler to the end. It
        // picks up again only inside the length the layer ends up with —
        // the timeline plus what the layer gained — never past it: a move
        // along one layer gains nothing, and must not grow the timeline.
        let open = !(at + 1..l.exposures.len()).any(|f| l.is_key(f));
        let total: usize = p.spans.iter().map(|s| s.len()).sum();
        gain[dst] += total as isize;
        let end = fc + gain[dst].max(0) as usize;
        layer_insert_at(l, at, total);
        let mut pos = at;
        for (s, &id) in p.spans.iter().zip(&ids) {
            l.exposures[pos] = Some(id);
            landed.push((dst, pos));
            pos += s.len();
        }
        if pos < l.exposures.len() && l.exposures[pos].is_none() && (!open || pos < end) {
            match showing {
                // Landed inside a hold: that drawing picks up again.
                Some(y) if !key_at => l.exposures[pos] = Some(y),
                Some(_) => {}
                // Nothing showed here: stop the last of them.
                None => l.exposures[pos] = Some(cell(CellReq::Blank { layer: dst })),
            }
        }
        // Whatever moved keeps every frame it had, even landing last.
        reach[dst] = reach[dst].max(at + total);
    }
    // The timeline rule ([`Project::set_timing`] has it too): each layer
    // grows the timeline by its net gain, never less than what landed needs.
    let mut need = fc;
    for (i, l) in layers.iter_mut().enumerate() {
        if gain[i] != 0 || reach[i] > 0 || picks.iter().any(|p| p.src == i) {
            need = need.max(layer_fit(l, (fc + gain[i].max(0) as usize).max(reach[i])));
        }
    }
    (need, landed)
}

/// A drawing and the frames it holds for, on one layer: the key at `start`
/// through to the next key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub layer: usize,
    pub start: usize,
    /// Frames held. `None` for the layer's last drawing, which holds to the
    /// end of the timeline however long that is.
    pub len: Option<usize>,
}

impl Block {
    /// Frames the block covers on a timeline `frame_count` long.
    pub fn span(&self, frame_count: usize) -> Range<usize> {
        self.start..self.len.map_or(frame_count, |n| self.start + n)
    }
}

/// The selected drawings of `layer` (its frames in `starts`), grouped into
/// runs: drawings that follow one another with no unselected drawing between.
fn runs_of(l: &Layer, layer: usize, starts: &[(usize, usize)]) -> Vec<Vec<Block>> {
    let len = l.exposures.len();
    let mut blocks: Vec<Block> = starts
        .iter()
        .filter(|s| s.0 == layer)
        .filter_map(|&(_, f)| block_keyed_on(l, layer, len, f))
        .collect();
    blocks.sort_by_key(|b| b.start);
    blocks.dedup();
    let mut runs: Vec<Vec<Block>> = Vec::new();
    for b in blocks {
        match runs.last_mut() {
            Some(run) if run.last().and_then(|p| p.len.map(|n| p.start + n)) == Some(b.start) => run.push(b),
            _ => runs.push(vec![b]),
        }
    }
    runs
}

/// Share `target` frames out among drawings that held `lens` frames, in
/// proportion, each at least one — so a run on twos stretched by half goes
/// onto threes. Rounding goes to the largest remainders first, the earlier
/// drawing winning a tie, and the lengths always add up to `target` (or to
/// one frame each, when `target` is fewer than the drawings).
pub fn stretch_lengths(lens: &[usize], target: usize) -> Vec<usize> {
    let n = lens.len();
    let total: usize = lens.iter().sum();
    if n == 0 || total == 0 {
        return lens.to_vec();
    }
    let target = target.max(n);
    let mut out: Vec<usize> = lens.iter().map(|&l| (l * target / total).max(1)).collect();
    let mut sum: usize = out.iter().sum();
    let mut by_remainder: Vec<usize> = (0..n).collect();
    by_remainder.sort_by_key(|&i| std::cmp::Reverse(lens[i] * target % total));
    for &i in by_remainder.iter().cycle() {
        if sum >= target {
            break;
        }
        out[i] += 1;
        sum += 1;
    }
    while sum > target {
        // The longest that can spare a frame; the later one on a tie.
        let Some(i) = (0..n).filter(|&i| out[i] > 1).max_by_key(|&i| (out[i], i)) else {
            break;
        };
        out[i] -= 1;
        sum -= 1;
    }
    out
}

/// Each layer named in `starts`, once, in order.
fn distinct_layers(starts: &[(usize, usize)]) -> Vec<usize> {
    let mut layers: Vec<usize> = starts.iter().map(|s| s.0).collect();
    layers.sort_unstable();
    layers.dedup();
    layers
}

/// Insert `n` holds right after `after` on one layer, `track_points` kept in
/// step. The layer can come out longer than the timeline; [`layer_fit`]
/// settles it.
pub fn layer_insert(l: &mut Layer, after: usize, n: usize) {
    layer_insert_at(l, after + 1, n);
}

/// Insert `n` holds at frame `at` on one layer, before whatever is there —
/// [`layer_insert`] can't reach frame 0.
pub fn layer_insert_at(l: &mut Layer, at: usize, n: usize) {
    let at = at.min(l.exposures.len());
    l.exposures.splice(at..at, std::iter::repeat(None).take(n));
    for _ in 0..n {
        l.track_insert_frame(at);
    }
    l.pins_insert_frames(at, n);
}

/// Remove `[at, at + n)` from one layer and pad its end with holds. When the
/// cut took the key of a drawing that carries on past it, that drawing is
/// re-keyed at `at`, so the frame after the cut shows what it showed before.
pub fn layer_remove(l: &mut Layer, at: usize, n: usize) {
    let len = l.exposures.len();
    let end = (at + n).min(len);
    if at >= end {
        return;
    }
    let last_key = l.exposures[at..end].iter().rev().find_map(|e| *e);
    l.exposures.drain(at..end);
    l.exposures.resize(len, None);
    for _ in at..end {
        l.track_remove_frame(at);
        l.track_insert_frame(l.track_points.len());
    }
    l.pins_remove_frames(at, end - at);
    if end < len {
        if let Some(k) = last_key {
            if l.exposures[at].is_none() {
                l.exposures[at] = Some(k);
            }
        }
    }
}

/// Trim or pad a layer to the timeline — or past it, when a key was pushed
/// beyond the end. Returns the length the timeline has to become.
pub fn layer_fit(l: &mut Layer, min_len: usize) -> usize {
    let need = l
        .exposures
        .iter()
        .rposition(Option::is_some)
        .map_or(0, |i| i + 1)
        .max(min_len);
    l.exposures.resize(need, None);
    if !l.track_points.is_empty() {
        l.track_points.resize(need, TrackSample::default());
    }
    need
}

/// [`Project::retime_block`] on one layer `frame_count` long, with `blank`
/// supplying a fresh blank cell when a last drawing is cut short. Public so
/// the timeline can preview a retime on a copy of the layer, handing it a
/// placeholder id, and show exactly what the edit is about to do.
///
/// Later drawings slide, and the layer's transform keys with them. Returns
/// the frames the layer gained (negative: lost); it is left that much longer
/// when it gained, and as long as it was when it lost — the timeline rule.
///
/// `gap_after` says the key right after `b` is a gap (see
/// [`Project::is_gap_key`]). Then the edge moves into the gap and back out
/// of it, and nothing slides: the gap is empty space, used up before any
/// later drawing is pushed, and given back when `b` gets shorter.
pub fn layer_retime(
    l: &mut Layer,
    frame_count: usize,
    b: Block,
    new_len: usize,
    gap_after: bool,
    blank: impl FnOnce() -> CellId,
) -> isize {
    let new_len = new_len.max(1);
    let old = b.len.unwrap_or(frame_count.saturating_sub(b.start));
    if let (Some(old), true) = (b.len, gap_after) {
        return retime_into_gap(l, frame_count, b.start, old, new_len);
    }
    match b.len {
        Some(old) if new_len > old => {
            layer_insert(l, b.start + old - 1, new_len - old);
            l.transform_keys_insert_frames(b.start + old, new_len - old);
        }
        Some(old) if new_len < old => {
            layer_remove(l, b.start + new_len, old - new_len);
            l.transform_keys_remove_frames(b.start + new_len, old - new_len);
        }
        Some(_) => {}
        // A last drawing stops only if something follows it.
        None if new_len < old => l.exposures[b.start + new_len] = Some(blank()),
        None => {}
    }
    let gain = new_len as isize - old as isize;
    layer_fit(l, frame_count + gain.max(0) as usize);
    gain
}

/// [`layer_retime`] for a drawing on `start`, `old` frames long, with a gap
/// keyed right after it.
fn retime_into_gap(l: &mut Layer, frame_count: usize, start: usize, old: usize, new_len: usize) -> isize {
    let len = l.exposures.len();
    let gap_at = start + old;
    let gap = l.exposures[gap_at];
    let gap_end = (gap_at + 1..len).find(|&i| l.is_key(i)).unwrap_or(len);
    let to = start + new_len;
    l.exposures[gap_at] = None;
    let gain = if to < gap_end {
        // The gap starts later, or sooner, and keeps its end.
        l.exposures[to] = gap;
        0
    } else {
        // Used up. Past it, what follows slides, as without a gap; at the
        // layer's end the drawing simply holds on.
        let more = to - gap_end;
        if more > 0 && gap_end < len {
            layer_insert_at(l, gap_end, more);
            l.transform_keys_insert_frames(gap_end, more);
        }
        more as isize
    };
    layer_fit(l, frame_count + gain as usize);
    gain
}

/// Copy `src` into a fresh `new_w`×`new_h` buffer with the old content
/// centered. Content that no longer fits (a shrink) is cropped.
pub fn recenter(src: &Canvas, new_w: u32, new_h: u32) -> Canvas {
    src.recentered(new_w, new_h)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clone_shares_cells_until_one_is_written() {
        let mut p = Project::new(4, 4, 12.0);
        let snapshot = p.clone();
        assert!(Arc::ptr_eq(&p.cells[0], &snapshot.cells[0]), "a save's copy costs nothing");
        p.cell_mut(0).unwrap().pixels_mut()[3] = 255;
        assert_eq!(snapshot.cells[0].pixels()[3], 0, "the snapshot keeps what it saw");
        assert_eq!(p.cells[0].pixels()[3], 255);
    }

    #[test]
    fn a_duplicated_key_shares_its_drawing_until_drawn_on() {
        let mut p = Project::new(4, 4, 12.0);
        p.add_frame();
        p.goto(1);
        let dup = p.insert_duplicate_key_here();
        assert!(Arc::ptr_eq(&p.cells[0], &p.cells[dup]));
        p.cell_mut(dup).unwrap().pixels_mut()[3] = 255;
        assert_eq!(p.cells[0].pixels()[3], 0, "the original is untouched");
    }

    #[test]
    fn compacting_drops_unshown_cells_and_renumbers_the_rest() {
        let mut p = Project::new(4, 4, 12.0);
        p.add_frame();
        let mark = |n: u8| {
            let mut c = Canvas::new(4, 4);
            c.pixels_mut()[0] = n;
            Arc::new(c)
        };
        p.cells.push(mark(1)); // 1: shown nowhere
        p.cells.push(mark(2)); // 2: keyed on frame 1
        p.cells.push(Arc::new(Canvas::tombstone())); // 3: freed
        p.layers[0].set_key(1, 2);
        p.compact_cells();
        assert_eq!(p.cells.len(), 2);
        assert_eq!(p.layers[0].exposures, vec![Some(0), Some(1)]);
        assert_eq!(p.cells[1].pixels()[0], 2, "the drawing came along");
        // A file naming a cell it hasn't got is left alone.
        p.layers[0].set_key(1, 9);
        p.compact_cells();
        assert_eq!(p.layers[0].exposures, vec![Some(0), Some(9)]);
    }

    #[test]
    fn step_wraps_at_both_ends_when_looping() {
        let mut p = Project::new(64, 64, 12.0);
        while p.frame_count < 4 {
            p.add_frame();
        }
        p.goto(3);
        p.step(1, true);
        assert_eq!(p.current_frame, 0, "past the end comes back to the start");
        p.step(-1, true);
        assert_eq!(p.current_frame, 3, "and back the other way");
    }

    #[test]
    fn step_clamps_at_both_ends_when_not_looping() {
        let mut p = Project::new(64, 64, 12.0);
        while p.frame_count < 4 {
            p.add_frame();
        }
        p.goto(3);
        p.step(1, false);
        assert_eq!(p.current_frame, 3, "the last frame is a wall");
        p.goto(0);
        p.step(-5, false);
        assert_eq!(p.current_frame, 0, "so is the first, however big the step");
    }

    #[test]
    fn a_camera_key_moves_with_its_ease_and_takes_the_place_of_one_it_lands_on() {
        use crate::doc::camera::{CameraKey, Ease};
        let mut p = Project::new(8, 8, 12.0);
        p.ensure_frame_count(12);
        let key = |frame, tx, ease| CameraKey {
            frame,
            camera: Camera {
                tx,
                ..Default::default()
            },
            ease,
        };
        p.camera_keys = vec![key(2, 20.0, Ease::In), key(6, 60.0, Ease::Out), key(9, 90.0, Ease::Both)];
        let frames = |p: &Project| p.camera_keys.iter().map(|k| (k.frame, k.camera.tx)).collect::<Vec<_>>();

        // Past another key: the keys stay in frame order.
        assert!(p.move_camera_key(2, 8, false));
        assert_eq!(frames(&p), [(6, 60.0), (8, 20.0), (9, 90.0)]);
        assert_eq!(p.camera_keys[1].ease, Ease::In, "its ease came along");

        // Onto another key: it takes its place.
        assert!(p.move_camera_key(8, 9, false));
        assert_eq!(frames(&p), [(6, 60.0), (9, 20.0)]);

        // A copy leaves the original.
        assert!(p.move_camera_key(6, 1, true));
        assert_eq!(frames(&p), [(1, 60.0), (6, 60.0), (9, 20.0)]);
        assert_eq!(p.camera_keys[0].ease, Ease::Out);

        // Nothing to move, or nowhere to go.
        let before = frames(&p);
        assert!(!p.move_camera_key(4, 5, false));
        assert!(!p.move_camera_key(6, 6, false));
        assert_eq!(frames(&p), before);
    }

    /// The smooth path is an option of the session: off, every frame is what
    /// the keys have always given; on, the frames between three keys curve.
    #[test]
    fn the_smooth_path_is_only_taken_when_asked_for() {
        use crate::doc::camera::{CameraKey, Ease};
        let mut p = Project::new(400, 200, 12.0);
        p.ensure_frame_count(21);
        let key = |frame, tx, ty| CameraKey {
            frame,
            camera: Camera {
                tx,
                ty,
                ..Default::default()
            },
            ease: Ease::Linear,
        };
        p.camera_keys = vec![key(0, 0.0, 0.0), key(10, 100.0, 0.0), key(20, 100.0, 100.0)];
        let straight: Vec<Camera> = (0..21).map(|f| p.resolve_camera(f)).collect();
        for (f, cam) in straight.iter().enumerate() {
            assert_eq!(*cam, Camera::resolve(&p.camera_keys, p.camera, f));
        }
        p.camera_opts.smooth = true;
        assert_eq!(p.resolve_camera(10), straight[10], "keys are where they were");
        assert_ne!(p.resolve_camera(5), straight[5]);
        assert!(p.resolve_camera(5).ty < 0.0, "swinging wide of the corner");
    }

    /// With the camera held on the canvas, a key that left it — and every
    /// frame tweened towards one — comes back inside; with it off, they are
    /// exactly what the keys say.
    #[test]
    fn a_held_camera_stays_on_the_canvas_on_every_frame() {
        use crate::doc::camera::{CameraKey, Ease};
        let mut p = Project::new(400, 200, 12.0);
        p.ensure_frame_count(11);
        p.camera_opts.size = Some((100, 50));
        let key = |frame, tx| CameraKey {
            frame,
            camera: Camera {
                tx,
                ..Default::default()
            },
            ease: Ease::Linear,
        };
        p.camera_keys = vec![key(0, 0.0), key(10, 300.0)];
        assert_eq!(p.resolve_camera(10).tx, 300.0);
        assert_eq!(p.resolve_camera(5).tx, 150.0);
        p.camera_opts.keep_inside = true;
        assert_eq!(p.resolve_camera(10).tx, 150.0, "half the canvas less half the frame");
        assert_eq!(p.resolve_camera(8).tx, 150.0);
        assert_eq!(p.resolve_camera(2).tx, 60.0, "frames already inside are as keyed");
    }

    /// Keep inside canvas starts on for a camera that stays on the canvas,
    /// and off for one keyed past its edge — on a key, or only between two.
    #[test]
    fn keep_inside_starts_on_unless_the_camera_already_leaves_the_canvas() {
        use crate::doc::camera::{CameraKey, Ease};
        let mut p = Project::new(400, 200, 12.0);
        assert!(p.keep_inside_by_default(), "a fresh camera fills the canvas exactly");
        assert!(p.camera_opts.keep_inside);

        p.ensure_frame_count(11);
        let key = |frame, tx, zoom| CameraKey {
            frame,
            camera: Camera {
                tx,
                zoom,
                ..Default::default()
            },
            ease: Ease::Linear,
        };
        // Zoomed in 2×, the frame has 100 px of room each way.
        p.camera_keys = vec![key(0, -100.0, 2.0), key(10, 100.0, 2.0)];
        assert!(p.keep_inside_by_default(), "keyed right up to both edges");
        p.camera_keys[1].camera.tx = 101.0;
        assert!(!p.keep_inside_by_default(), "a key past the edge");
        assert!(!p.camera_opts.keep_inside);
        // Both keys inside, but zoomed out on the way between them.
        p.camera_keys = vec![key(0, 0.0, 2.0), key(5, 0.0, 0.5), key(10, 0.0, 2.0)];
        assert!(!p.keep_inside_by_default(), "zoomed out past the canvas on frame 5");
        p.camera_keys.clear();
        p.camera = Camera { zoom: 0.9, ..Default::default() };
        assert!(!p.keep_inside_by_default(), "the camera at rest");
    }

    /// A symmetric grow leaves the old pixels centered, which is what keeps a
    /// layer visually still (its transform is defined about the cell center).
    #[test]
    fn recenter_grows_symmetrically() {
        let mut src = Canvas::new(2, 2);
        src.pixels_mut().copy_from_slice(&[
            1, 1, 1, 255, 2, 2, 2, 255, // row 0
            3, 3, 3, 255, 4, 4, 4, 255, // row 1
        ]);
        let out = recenter(&src, 4, 4);
        let at = |x: usize, y: usize| out.pixels()[(y * 4 + x) * 4];
        assert_eq!((at(1, 1), at(2, 1), at(1, 2), at(2, 2)), (1, 2, 3, 4));
        assert_eq!(at(0, 0), 0, "pad is transparent");
        assert_eq!(out.pixels().len(), 4 * 4 * 4);
    }

    fn names(p: &Project) -> Vec<&str> {
        p.layers.iter().map(|l| l.name.as_str()).collect()
    }

    /// Three layers named A (bottom), B, C (top); C's fills read B's lines.
    fn abc() -> Project {
        let mut p = Project::new(8, 8, 12.0);
        for (l, name) in p.layers.iter_mut().zip(["A"]) {
            l.name = name.into();
        }
        for name in ["B", "C"] {
            p.add_layer();
            p.layers[p.current_layer].name = name.into();
        }
        p.layers[2].lines_from = Some(1);
        p.layers[0].lines_from = Some(2);
        p
    }

    #[test]
    fn a_new_layer_goes_just_above_the_selected_one() {
        let mut p = abc();
        p.current_layer = 0;
        let i = p.add_layer_above_active();
        assert_eq!(i, 1);
        assert_eq!(p.current_layer, 1);
        assert_eq!(names(&p)[0], "A");
        assert_eq!(names(&p)[2..], ["B", "C"]);
        // Links follow the layers they point at.
        assert_eq!(p.layers[3].lines_from, Some(2), "C still reads B");
        assert_eq!(p.layers[0].lines_from, Some(3), "A still reads C");
        // Selected at the top, it lands on top.
        p.current_layer = 3;
        assert_eq!(p.add_layer_above_active(), 4);
    }

    #[test]
    fn moving_a_layer_closes_up_behind_it_and_keeps_links() {
        let mut p = abc();
        p.move_layer(0, 2);
        assert_eq!(names(&p), ["B", "C", "A"]);
        assert_eq!(p.current_layer, 2, "the moved layer is selected");
        assert_eq!(p.layers[1].lines_from, Some(0), "C still reads B");
        assert_eq!(p.layers[2].lines_from, Some(1), "A still reads C");

        p.move_layer(1, 0);
        assert_eq!(names(&p), ["C", "B", "A"]);
        assert_eq!(p.layers[0].lines_from, Some(1));
        assert_eq!(p.layers[2].lines_from, Some(0));

        // Nowhere to go: nothing changes.
        p.move_layer(1, 1);
        p.move_layer(0, 9);
        assert_eq!(names(&p), ["C", "B", "A"]);
    }

    /// Input mapping sizes an unkeyed slot by the layer's own cell size, not
    /// the frame size — otherwise the first stroke on a fresh oversized layer
    /// is mapped for one buffer and painted into a bigger one.
    #[test]
    fn draw_cell_size_matches_what_alloc_will_create() {
        let mut p = Project::new(100, 50, 12.0);
        p.add_layer();
        let li = p.current_layer;
        p.expand_layer_canvas(li, 400, 50);
        // Nothing drawn yet: no cell exists on this slot.
        assert!(p.layers[li].resolve(p.current_frame).is_none());
        assert_eq!(p.draw_cell_size(li, p.current_frame), (400, 50));

        // Once the cell exists, its real size wins.
        let id = p.ensure_active_cell();
        assert_eq!((p.cells[id].width, p.cells[id].height), (400, 50));
        assert_eq!(p.draw_cell_size(li, p.current_frame), (400, 50));

        // A layer with no override still reports the frame size.
        assert_eq!(p.draw_cell_size(0, 0), (100, 50));
    }

    /// Shrinking crops around the center rather than panicking on the copy.
    #[test]
    fn recenter_shrinks_by_cropping() {
        let mut src = Canvas::new(4, 4);
        for (i, px) in src.pixels_mut().chunks_mut(4).enumerate() {
            px[0] = i as u8;
            px[3] = 255;
        }
        let out = recenter(&src, 2, 2);
        // The 2x2 block starting at (1,1) of the source survives.
        assert_eq!(out.pixels()[0], 5);
        assert_eq!(out.pixels()[4], 6);
    }

    /// New cells on an expanded layer come out at the layer's size, not the
    /// project's — otherwise the next key would silently shrink back.
    #[test]
    fn expanded_layer_allocates_bigger_cells() {
        let mut p = Project::new(8, 6, 12.0);
        p.add_frame();
        p.expand_layer_canvas(0, 16, 12);
        assert_eq!(p.cells[0].width, 16);
        let id = p.insert_blank_key_here();
        assert_eq!((p.cells[id].width, p.cells[id].height), (16, 12));
    }

    /// Cut must not shorten this layer or touch any other: every layer's
    /// `exposures` stays `frame_count` long, which the whole timeline assumes.
    #[test]
    fn cut_blanks_the_slot_without_disturbing_the_grid() {
        let mut p = Project::new(4, 4, 12.0);
        p.add_layer();
        p.ensure_frame_count(3);
        p.current_layer = 0;
        p.current_frame = 1;
        p.insert_blank_key_here();
        let id = p.resolved_current().unwrap();
        p.cell_mut(id).unwrap().pixels_mut()[0] = 200;

        let taken = p.cut_active_cell().expect("something to cut");
        assert_eq!(taken.pixels()[0], 200);
        assert_eq!(p.frame_count, 3);
        for l in &p.layers {
            assert_eq!(l.exposures.len(), 3);
        }
        // The slot is blank, not holding the previous drawing.
        let now = p.resolved_current().unwrap();
        assert!(p.cells[now].pixels().iter().all(|&b| b == 0));
    }

    #[test]
    fn pasted_drawings_are_independent_copies() {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(3);
        p.current_frame = 0;
        let src = p.insert_blank_key_here();
        p.cell_mut(src).unwrap().pixels_mut()[0] = 111;

        let copied = p.copy_active_cell().unwrap();
        p.current_frame = 2;
        let pasted = p.paste_cell_here(&copied);
        assert_eq!(p.cells[pasted].pixels()[0], 111);

        // Editing the paste must not reach back to the original.
        p.cell_mut(pasted).unwrap().pixels_mut()[0] = 222;
        assert_eq!(p.cells[src].pixels()[0], 111);
    }

    #[test]
    fn pasting_into_a_differently_sized_layer_recentres() {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(2);
        p.expand_layer_canvas(0, 8, 8);
        let mut src = Canvas::new(4, 4);
        src.pixels_mut()[0] = 90; // top-left of the small drawing
        let id = p.paste_cell_here(&src);
        assert_eq!((p.cells[id].width, p.cells[id].height), (8, 8));
        // Centred: the old origin lands at (2,2) in the bigger buffer.
        let at = ((2 * 8 + 2) * 4) as usize;
        assert_eq!(p.cells[id].pixels()[at], 90);
    }

    /// Keys on 0 / 4 / 8 of an 11-frame layer — the shape the jump buttons
    /// navigate.
    fn keyed_on_fours() -> Project {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(11);
        for f in [0, 4, 8] {
            p.current_frame = f;
            let id = p.insert_blank_key_here();
            drawn_on(&mut p, id);
        }
        p
    }

    /// Put a mark on cell `id`, so it is a drawing and not a gap.
    fn drawn_on(p: &mut Project, id: CellId) {
        p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
    }

    /// The point of the feature: from a held frame the jump reaches the
    /// bracketing drawings, not the neighbouring repeats.
    #[test]
    fn key_jump_skips_holds() {
        let mut p = keyed_on_fours();
        p.current_frame = 6;
        assert_eq!(p.prev_key_frame(), Some(4));
        assert_eq!(p.next_key_frame(), Some(8));
    }

    /// Strictly before / after: sitting on a key must still move off it,
    /// otherwise the button would be a no-op wherever it matters most.
    #[test]
    fn key_jump_is_strict_about_the_current_frame() {
        let mut p = keyed_on_fours();
        p.current_frame = 4;
        assert_eq!(p.prev_key_frame(), Some(0));
        assert_eq!(p.next_key_frame(), Some(8));
    }

    /// Clamping, not wrapping — `None` is what greys the button out.
    #[test]
    fn key_jump_clamps_at_both_ends() {
        let mut p = keyed_on_fours();
        p.current_frame = 0;
        assert_eq!(p.prev_key_frame(), None, "nothing before the first key");
        p.current_frame = 8;
        assert_eq!(p.next_key_frame(), None, "nothing after the last key");
        p.current_frame = 10;
        assert_eq!(p.next_key_frame(), None, "past the last key either");
        assert_eq!(p.prev_key_frame(), Some(8));
    }

    /// Camera keys on 2 and 7 of a 10-frame timeline, plus one left past the
    /// end the way a frame delete leaves it.
    fn camera_keyed() -> Project {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(10);
        for f in [2, 7, 14] {
            p.set_camera_key(f, crate::doc::camera::Camera::default());
        }
        p
    }

    #[test]
    fn camera_key_jump_is_strict_and_clamps() {
        let mut p = camera_keyed();
        p.current_frame = 5;
        assert_eq!((p.prev_camera_key(), p.next_camera_key()), (Some(2), Some(7)));
        p.current_frame = 2;
        assert_eq!((p.prev_camera_key(), p.next_camera_key()), (None, Some(7)), "moves off a key");
        p.current_frame = 0;
        assert_eq!(p.prev_camera_key(), None);
    }

    /// A key past the last frame isn't somewhere the jump can land, so the
    /// button greys out instead of doing nothing.
    #[test]
    fn camera_key_jump_ignores_keys_past_the_end() {
        let mut p = camera_keyed();
        p.current_frame = 7;
        assert_eq!(p.next_camera_key(), None);
        p.current_frame = 9;
        assert_eq!(p.prev_camera_key(), Some(7));
    }

    /// The jump reads the *active* layer only. A fresh `Project` keys its
    /// first layer on frame 0, so this needs a second, untouched one.
    #[test]
    fn key_jump_on_an_untouched_layer_finds_nothing() {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(5);
        p.add_layer();
        assert_eq!(p.current_layer, 1);
        p.current_frame = 2;
        assert_eq!(p.prev_key_frame(), None);
        assert_eq!(p.next_key_frame(), None);
        // …while layer 0 still has its seed key, once drawn on: a blank
        // one is a gap, and the jumps pass over gaps.
        p.current_layer = 0;
        assert_eq!(p.prev_key_frame(), None);
        let seed = p.layers[0].exposures[0].unwrap();
        drawn_on(&mut p, seed);
        assert_eq!(p.prev_key_frame(), Some(0));
    }

    /// The cleanup case: a layer linked to the rough under it stops at the
    /// rough's drawings and at its own, and nowhere else.
    #[test]
    fn a_linked_layer_jumps_through_its_own_and_the_linked_drawings() {
        let mut p = keyed_on_fours();
        p.add_layer();
        assert_eq!(p.current_layer, 1);
        p.current_frame = 2;
        assert_eq!(p.next_key_frame(), None, "unlinked, the clean layer has nothing");
        p.layers[1].keys_from = Some(p.layers[0].uid);
        assert_eq!(p.key_link(1), Some(0));
        assert_eq!(p.next_key_frame(), Some(4), "the rough's drawing");
        assert_eq!(p.prev_key_frame(), Some(0));
        // An inbetween the cleanup adds that the rough lacks counts too —
        // even before anything is drawn on it: a blank key made on purpose is
        // a drawing, not a gap.
        p.current_frame = 6;
        p.insert_blank_key_here();
        p.current_frame = 4;
        assert_eq!(p.next_key_frame(), Some(6));
        p.current_frame = 8;
        assert_eq!(p.prev_key_frame(), Some(6));
        // The rough's own jumps are untouched by the link pointing at it.
        p.current_layer = 0;
        p.current_frame = 4;
        assert_eq!(p.next_key_frame(), Some(8));
    }

    /// A link that can't resolve is no link: its target deleted, itself, or
    /// a group header.
    #[test]
    fn a_broken_key_link_is_ignored() {
        let mut p = keyed_on_fours();
        p.add_layer();
        p.current_frame = 2;
        p.layers[1].keys_from = Some(u64::MAX);
        assert_eq!(p.key_link(1), None, "dangling");
        assert_eq!(p.next_key_frame(), None);
        p.layers[1].keys_from = Some(p.layers[1].uid);
        assert_eq!(p.key_link(1), None, "itself");
        p.layers[1].keys_from = Some(p.layers[0].uid);
        p.layers[0].kind = crate::doc::layer::LayerKind::Group;
        assert_eq!(p.key_link(1), None, "a header");
    }

    // --- Drawing blocks ---

    /// Key a fresh drawing on (`layer`, `f`) whose first byte is `mark`, so a
    /// test can tell which drawing shows where after it has moved.
    fn key(p: &mut Project, layer: usize, f: usize, mark: u8) -> CellId {
        let id = p.alloc_cell_for(layer);
        let px = p.cell_mut(id).unwrap().pixels_mut();
        // Coverage too: a cell with no alpha is blank, which shows as a gap.
        px[0] = mark;
        px[3] = 255;
        p.layers[layer].set_key(f, id);
        id
    }

    /// One layer, `frames` long, with a drawing keyed on each of `keys`,
    /// marked with its key frame + 1.
    fn sheet(frames: usize, keys: &[usize]) -> Project {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(frames);
        p.layers[0].exposures = vec![None; frames];
        for &f in keys {
            key(&mut p, 0, f, f as u8 + 1);
        }
        p
    }

    fn key_frames(p: &Project, layer: usize) -> Vec<usize> {
        (0..p.frame_count).filter(|&f| p.layers[layer].is_key(f)).collect()
    }

    /// The mark of the drawing showing on every frame; 0 for nothing or blank.
    fn row(p: &Project, layer: usize) -> Vec<u8> {
        (0..p.frame_count)
            .map(|f| p.layers[layer].resolve(f).map_or(0, |id| p.cells[id].pixels()[0]))
            .collect()
    }

    /// What the whole timeline assumes: every layer exactly as long as the
    /// timeline, and no cell shown on two layers.
    fn assert_sound(p: &Project) {
        for l in &p.layers {
            assert_eq!(l.exposures.len(), p.frame_count, "layer {} length", l.name);
        }
        let mut owner = std::collections::HashMap::new();
        for li in 0..p.layers.len() {
            for id in p.layer_cell_ids(li) {
                if let Some(prev) = owner.insert(id, li) {
                    assert_eq!(prev, li, "cell {id} is on two layers");
                }
            }
        }
    }

    #[test]
    fn a_block_is_a_key_and_its_hold() {
        let p = sheet(8, &[2, 5]);
        assert_eq!(p.block_at(0, 1), None, "nothing shows before the first key");
        let held = Block { layer: 0, start: 2, len: Some(3) };
        assert_eq!(p.block_at(0, 2), Some(held));
        assert_eq!(p.block_at(0, 4), Some(held), "a held frame belongs to its key");
        let last = Block { layer: 0, start: 5, len: None };
        assert_eq!(p.block_at(0, 7), Some(last), "the last drawing is open-ended");
        assert_eq!(p.blocks(0), vec![held, last]);
    }

    /// Frames added on some layers grow the timeline by as many, so no
    /// layer's last drawing is cut short; the others hold to the new end.
    #[test]
    fn inserting_frames_slides_only_that_layer() {
        let mut p = sheet(10, &[0, 2, 5]);
        p.add_layer();
        key(&mut p, 1, 3, 50);
        p.insert_layer_frames_at(&[0], 4, 2, NewFrames::Hold);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 7]);
        assert_eq!(key_frames(&p, 1), vec![3], "other layers never move");
        assert_eq!(p.frame_count, 12);
        assert_sound(&p);
    }

    #[test]
    fn a_key_pushed_off_the_end_grows_every_layer() {
        let mut p = sheet(6, &[0, 5]);
        p.add_layer();
        p.insert_layer_frames_at(&[0], 1, 3, NewFrames::Hold);
        assert_eq!(key_frames(&p, 0), vec![0, 8]);
        assert_eq!(p.frame_count, 9);
        assert_sound(&p);
    }

    #[test]
    fn removing_frames_keeps_what_showed_after_the_cut() {
        let mut p = sheet(10, &[0, 4]);
        p.layers[0].track_points = (0..10)
            .map(|f| TrackSample {
                a: Some([f as f32, 0.0]),
                b: None,
            })
            .collect();
        // Takes the head of the drawing keyed on 4, which carries on past it.
        p.remove_layer_frames(0, 3, 3);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 5, 5, 5, 5, 5, 5, 5]);
        assert_eq!(p.layers[0].track_points.len(), 10);
        assert_eq!(p.layers[0].track_points[3].a, Some([6.0, 0.0]));
        assert_sound(&p);
    }

    /// Lengthening grows the timeline by as much, so the last drawing keeps
    /// its frames; shortening keeps the length, the last drawing holding on.
    #[test]
    fn retiming_a_drawing_slides_the_ones_after_it() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.retime_block(p.block_at(0, 2).unwrap(), 4);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 6]);
        assert_eq!(p.frame_count, 12);
        p.retime_block(p.block_at(0, 2).unwrap(), 1);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 3]);
        assert_eq!(p.frame_count, 12);
        assert_sound(&p);
    }

    #[test]
    fn retiming_moves_the_layers_transform_keys_with_its_drawings() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.layers[0].set_transform_key(4, Default::default());
        p.retime_block(p.block_at(0, 2).unwrap(), 4);
        assert_eq!(p.layers[0].transform_keys[0].frame, 6);
        p.retime_block(p.block_at(0, 2).unwrap(), 1);
        assert_eq!(p.layers[0].transform_keys[0].frame, 3);
    }

    /// Timing follows each layer's net change: one drawing longer and one
    /// shorter by as much leaves the length; across layers the largest gain
    /// counts, once.
    #[test]
    fn set_timing_grows_by_the_largest_net_gain() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.add_layer();
        for f in [0, 2, 4] {
            key(&mut p, 1, f, 50 + f as u8);
        }
        p.set_timing(&[(0, 0), (0, 2), (1, 0)], 3);
        // Layer 0 gained 2, layer 1 gained 1: the timeline grows by 2.
        assert_eq!(p.frame_count, 12);
        assert_eq!(key_frames(&p, 0), vec![0, 3, 6]);
        assert_eq!(key_frames(&p, 1), vec![0, 3, 5]);
        assert_sound(&p);

        let mut p = sheet(10, &[0, 2, 4]);
        p.set_timing(&[(0, 0)], 3);
        p.set_timing(&[(0, 3)], 1);
        assert_eq!(p.frame_count, 11, "each Timing is its own edit");
        // 1 frame → 2, then 3 frames → 2.
        let mut p = sheet(10, &[0, 1, 4]);
        p.set_timing(&[(0, 0), (0, 1)], 2);
        assert_eq!(p.frame_count, 10, "one longer, one shorter: no change");
        assert_eq!(key_frames(&p, 0), vec![0, 2, 4]);
    }

    #[test]
    fn retiming_the_last_drawing_stops_it_or_grows_the_timeline() {
        let mut p = sheet(10, &[0, 6]);
        p.retime_block(p.block_at(0, 6).unwrap(), 2);
        assert_eq!(row(&p, 0)[6..], [7, 7, 0, 0], "a blank stops it after two");
        assert_eq!(p.frame_count, 10);

        let mut p = sheet(10, &[0, 6]);
        p.add_layer();
        p.retime_block(p.block_at(0, 6).unwrap(), 6);
        assert_eq!(p.frame_count, 12);
        assert_eq!(row(&p, 0)[6..], [7; 6]);
        assert_sound(&p);
    }

    #[test]
    fn set_timing_puts_a_run_on_twos() {
        let mut p = sheet(6, &[0, 1, 2, 3]);
        let out = p.set_timing(&[(0, 0), (0, 1), (0, 2)], 2);
        assert_eq!(out, vec![(0, 0), (0, 2), (0, 4)]);
        // The unselected drawing after the run slides along behind it.
        assert_eq!(key_frames(&p, 0), vec![0, 2, 4, 6]);
        assert_eq!(row(&p, 0)[..6], [1, 1, 2, 2, 3, 3]);
        assert_sound(&p);
    }

    // --- Range operations ---

    #[test]
    fn reverse_plays_a_run_backwards_each_drawing_keeping_its_length() {
        // 1 holds two, 3 one, 4 three; 7 is the last.
        let mut p = sheet(10, &[0, 2, 3, 6]);
        let out = p.reverse_runs(&[(0, 0), (0, 2), (0, 3)]);
        assert_eq!(row(&p, 0), vec![4, 4, 4, 3, 1, 1, 7, 7, 7, 7]);
        assert_eq!(out, vec![(0, 0), (0, 3), (0, 4)], "the reversed run is what gets selected");
        assert_eq!(p.frame_count, 10);
        assert_sound(&p);
    }

    #[test]
    fn swing_goes_back_to_the_first_drawing() {
        let mut p = sheet(10, &[0, 1, 2, 3]);
        let (a, b) = (p.layers[0].exposures[0].unwrap(), p.layers[0].exposures[1].unwrap());
        let out = p.swing_runs(&[(0, 0), (0, 1), (0, 2)]);
        // A B C, then B A on the way back; D slides along and keeps its 7.
        assert_eq!(row(&p, 0), vec![1, 2, 3, 2, 1, 4, 4, 4, 4, 4, 4, 4]);
        assert_eq!(p.frame_count, 12);
        assert_eq!(out, vec![(0, 0), (0, 1), (0, 2), (0, 3), (0, 4)]);
        let back = p.layers[0].exposures[3].unwrap();
        assert_ne!(back, b, "the way back is a copy");
        assert!(Arc::ptr_eq(&p.cells[back], &p.cells[b]), "sharing pixels until drawn on");
        let home = p.layers[0].exposures[4].unwrap();
        assert_ne!(home, a, "the first drawing comes back as a copy too");
        assert!(Arc::ptr_eq(&p.cells[home], &p.cells[a]));
        assert_sound(&p);

        // Two drawings: A B A.
        let mut p = sheet(6, &[0, 1, 2]);
        p.swing_runs(&[(0, 0), (0, 1)]);
        assert_eq!(row(&p, 0), vec![1, 2, 1, 3, 3, 3, 3]);

        // One drawing has nowhere to go.
        let mut p = sheet(6, &[0, 1, 2]);
        p.swing_runs(&[(0, 1)]);
        assert_eq!(key_frames(&p, 0), vec![0, 1, 2]);
        assert_eq!(p.frame_count, 6);
    }

    #[test]
    fn layers_swung_together_come_back_in_step() {
        // Layer 0's first drawing holds 4; layer 1 draws on twos underneath
        // it. Both runs end on frame 6, a two-frame drawing each.
        let mut p = sheet(6, &[0, 4]);
        p.layers.push(Layer::new("L1", 6));
        p.layers[1].exposures.iter_mut().for_each(|e| *e = None);
        for f in [0, 2, 4] {
            let id = p.alloc_cell_for(1);
            p.layers[1].exposures[f] = Some(id);
        }
        p.swing_runs(&[(0, 0), (0, 4), (1, 0), (1, 2), (1, 4)]);
        // Way back on both: everything but the turn, holds kept — four
        // frames each, so both end together and the long first drawing
        // covers the frames it covered going forward.
        assert_eq!(p.frame_count, 10);
        assert_eq!(key_frames(&p, 0), vec![0, 4, 6]);
        assert_eq!(key_frames(&p, 1), vec![0, 2, 4, 6, 8]);
        assert_eq!(row(&p, 0)[6..], [1, 1, 1, 1]);
        assert_sound(&p);
    }

    #[test]
    fn repeat_lays_the_run_down_again_as_copies() {
        let mut p = sheet(8, &[0, 2, 4]);
        let out = p.repeat_runs(&[(0, 0), (0, 2)], 3);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 4, 6, 8, 10, 12]);
        assert_eq!(row(&p, 0)[..12], [1, 1, 3, 3, 1, 1, 3, 3, 1, 1, 3, 3]);
        assert_eq!(p.frame_count, 16, "eight frames gained; the last drawing keeps its four");
        assert_eq!(out.len(), 6);
        let ids: std::collections::HashSet<_> = out.iter().map(|&(_, f)| p.layers[0].exposures[f]).collect();
        assert_eq!(ids.len(), 6, "every repeat is its own drawing");
        assert_sound(&p);
    }

    #[test]
    fn stretch_shares_the_new_length_out_in_proportion() {
        // On twos, stretched by half: threes. The last drawing keeps its three.
        let mut p = sheet(9, &[0, 2, 4, 6]);
        let out = p.stretch_runs(&[(0, 0), (0, 2), (0, 4)], |now| now * 3 / 2);
        assert_eq!(key_frames(&p, 0), vec![0, 3, 6, 9]);
        assert_eq!(out, vec![(0, 0), (0, 3), (0, 6)]);
        assert_eq!(p.frame_count, 12);
        // Squeezed to ones: the length stays and the last drawing holds on.
        p.stretch_runs(&[(0, 0), (0, 3), (0, 6)], |_| 3);
        assert_eq!(key_frames(&p, 0), vec![0, 1, 2, 3]);
        assert_eq!(p.frame_count, 12);
        assert_sound(&p);
    }

    #[test]
    fn a_shortened_run_that_held_to_the_end_is_stopped() {
        let mut p = sheet(10, &[0, 4]);
        p.stretch_runs(&[(0, 0), (0, 4)], |_| 5);
        assert_eq!(row(&p, 0), vec![1, 1, 5, 5, 5, 0, 0, 0, 0, 0], "a blank stops it, as a retime does");
        assert_eq!(p.frame_count, 10);
        assert_sound(&p);
    }

    #[test]
    fn a_gap_in_the_selection_splits_it_into_runs() {
        let mut p = sheet(10, &[0, 1, 2, 3, 4]);
        // 1 2 | 4 5, with 3 unselected between: each pair reversed on its own.
        p.reverse_runs(&[(0, 0), (0, 1), (0, 3), (0, 4)]);
        assert_eq!(row(&p, 0), vec![2, 1, 3, 5, 5, 5, 5, 5, 5, 4]);
        assert_eq!(p.frame_count, 10);
        assert_sound(&p);
    }

    #[test]
    fn range_ops_follow_the_timeline_rule_across_layers() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.add_layer();
        for f in [0, 1, 5] {
            key(&mut p, 1, f, 50 + f as u8);
        }
        p.layers[0].set_transform_key(4, Default::default());
        p.layers[1].set_transform_key(5, Default::default());
        // Layer 0 gains 4 (two drawings of two), layer 1 gains 1: grows by 4.
        p.repeat_runs(&[(0, 0), (0, 2), (1, 0)], 2);
        assert_eq!(p.frame_count, 14);
        assert_eq!(p.layers[0].transform_keys[0].frame, 8, "keys after the run slide with it");
        assert_eq!(p.layers[1].transform_keys[0].frame, 6);
        assert_eq!(key_frames(&p, 1), vec![0, 1, 2, 6]);
        assert_sound(&p);
    }

    #[test]
    fn stretch_lengths_add_up_and_keep_a_frame_each() {
        assert_eq!(stretch_lengths(&[2, 2, 2], 9), vec![3, 3, 3]);
        assert_eq!(stretch_lengths(&[1, 1, 1, 1], 8), vec![2, 2, 2, 2]);
        assert_eq!(stretch_lengths(&[2, 1], 4), vec![3, 1], "the larger remainder gets the frame");
        assert_eq!(stretch_lengths(&[5, 1], 3), vec![2, 1], "never below one frame");
        assert_eq!(stretch_lengths(&[3, 3, 3], 2), vec![1, 1, 1], "fewer frames than drawings: ones");
        for (lens, t) in [(vec![7, 1, 4], 20), (vec![1, 9], 5), (vec![3], 11)] {
            let out = stretch_lengths(&lens, t);
            assert_eq!(out.iter().sum::<usize>(), t.max(lens.len()), "{lens:?} -> {t}");
            assert!(out.iter().all(|&n| n >= 1));
        }
    }

    // --- Drawing substitution ---

    #[test]
    fn a_key_can_show_another_of_its_layers_drawings() {
        let mut p = sheet(8, &[0, 2, 4]);
        let a = p.layers[0].exposures[0].unwrap();
        assert!(p.set_drawing(0, 4, a), "the key on 4 now shows the first drawing");
        assert_eq!(p.layers[0].exposures[4], Some(a));
        assert_eq!(p.keys_showing(0, a), 2);
        assert!(!p.set_drawing(0, 4, a), "already showing it");
        // A held frame takes a key of its own.
        assert!(p.set_drawing(0, 3, a));
        assert_eq!(key_frames(&p, 0), vec![0, 2, 3, 4]);
        assert_eq!(p.frame_count, 8, "nothing moves");
        assert_sound(&p);
    }

    #[test]
    fn a_drawing_is_never_shared_with_another_layer() {
        let mut p = sheet(4, &[0]);
        p.add_layer();
        key(&mut p, 1, 0, 9);
        let other = p.layers[1].exposures[0].unwrap();
        assert!(!p.set_drawing(0, 0, other));
        assert!(!p.set_drawing(0, 99, p.layers[0].exposures[0].unwrap()), "past the end");
    }

    #[test]
    fn unlinking_gives_each_picked_key_its_own_drawing() {
        let mut p = sheet(9, &[0, 3, 6]);
        let a = p.layers[0].exposures[0].unwrap();
        p.set_drawing(0, 3, a);
        p.set_drawing(0, 6, a);
        // Picked alone, the key on 3 takes a copy; 0 and 6 go on sharing.
        let out = p.unlink_keys(&[(0, 3)]);
        assert_eq!(out, vec![(0, 3)]);
        let b = p.layers[0].exposures[3].unwrap();
        assert_ne!(b, a);
        assert!(Arc::ptr_eq(&p.cells[a], &p.cells[b]), "sharing pixels until drawn on");
        assert_eq!(p.keys_showing(0, a), 2);
        // Both picked: one copy, the last keeps the original.
        p.unlink_keys(&[(0, 0), (0, 6)]);
        assert_ne!(p.layers[0].exposures[0], Some(a));
        assert_eq!(p.layers[0].exposures[6], Some(a));
        // A drawing on one key only is left as it is.
        let len = p.cells.len();
        p.unlink_keys(&[(0, 6), (0, 1)]);
        assert_eq!(p.cells.len(), len, "nothing to copy; 1 is a hold");
        assert_sound(&p);
    }

    #[test]
    fn clearing_leaves_empty_frames_and_moves_nothing() {
        let mut p = sheet(10, &[0, 2, 4, 6, 8]);
        p.clear_blocks(&[(0, 2), (0, 4), (0, 8)]);
        // 2 and 4 touch, so they become one gap; 8 gets its own.
        assert_eq!(key_frames(&p, 0), vec![0, 2, 6, 8]);
        assert!(p.is_gap_key(0, 2) && p.is_gap_key(0, 8));
        assert_eq!(row(&p, 0), vec![1, 1, 0, 0, 0, 0, 7, 7, 0, 0]);
        assert_ne!(
            p.layers[0].exposures[2], p.layers[0].exposures[8],
            "painting one gap must not paint the other"
        );
        assert_sound(&p);
    }

    /// Emptiness never doubles up: a gap next to a gap is one gap, and
    /// nothing at a layer's start needs a key to say so.
    #[test]
    fn gaps_merge_with_the_emptiness_around_them() {
        let mut p = sheet(10, &[0, 2, 4, 6, 8]);
        p.clear_blocks(&[(0, 4)]);
        p.clear_blocks(&[(0, 2)]);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 6, 8], "4 joined the gap before it");
        p.clear_blocks(&[(0, 6)]);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 8], "6 joined it too");
        assert_eq!(row(&p, 0), vec![1, 1, 0, 0, 0, 0, 0, 0, 9, 9]);
        // The first drawing goes: the layer simply starts later.
        p.clear_blocks(&[(0, 0)]);
        assert_eq!(key_frames(&p, 0), vec![8]);
        assert_eq!(p.block_at(0, 3), None, "nothing before the first drawing");
        // The last one too: nothing left at all.
        p.clear_blocks(&[(0, 8)]);
        assert_eq!(key_frames(&p, 0), Vec::<usize>::new());
        assert_eq!(row(&p, 0), vec![0; 10]);
        assert_sound(&p);
    }

    #[test]
    fn deleting_the_last_drawing_empties_to_the_end() {
        let mut p = sheet(10, &[0, 4]);
        p.clear_blocks(&[(0, 4)]);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 0, 0, 0, 0, 0, 0]);
        assert_eq!(p.frame_count, 10, "the timeline keeps its length");
        assert_sound(&p);
    }

    /// From a held frame: the drawing keeps what came before it.
    #[test]
    fn emptying_from_a_held_frame_keeps_the_frames_before() {
        let mut p = sheet(10, &[0, 3, 6]);
        p.empty_from(0, 4);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 4, 0, 0, 7, 7, 7, 7]);
        // On the drawing's own frame, all of it.
        let mut p = sheet(10, &[0, 3, 6]);
        p.empty_from(0, 3);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 0, 0, 0, 7, 7, 7, 7]);
        // The last drawing's open hold, from a held frame.
        let mut p = sheet(10, &[0, 3]);
        p.empty_from(0, 5);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 4, 4, 0, 0, 0, 0, 0]);
        assert_sound(&p);
    }

    #[test]
    fn closing_between_two_gaps_leaves_one() {
        let mut p = sheet(10, &[0, 2, 4, 6, 8]);
        p.clear_blocks(&[(0, 2), (0, 6)]);
        p.close_blocks(&[(0, 4)]);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 6], "the gaps touch, and are one");
        assert_eq!(row(&p, 0), vec![1, 1, 0, 0, 0, 0, 9, 9, 9, 9]);
        assert_sound(&p);
    }

    /// A drawing's edge moves into a gap and back out of it; the drawings
    /// after the gap stay put until it is used up.
    #[test]
    fn retiming_into_a_gap_uses_it_up_first() {
        // 1 on 0-1, a gap on 2-5, 7 on 6-9.
        let gapped = || {
            let mut p = sheet(10, &[0, 2, 6]);
            p.clear_blocks(&[(0, 2)]);
            p
        };
        let a = |p: &Project| p.block_at(0, 0).unwrap();
        let mut p = gapped();
        p.retime_block(a(&p), 4);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 0, 0, 7, 7, 7, 7], "into the gap; 7 stays");
        p.retime_block(a(&p), 6);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 1, 1, 7, 7, 7, 7], "the gap all used");
        assert_eq!(key_frames(&p, 0), vec![0, 6]);
        let mut p = gapped();
        p.retime_block(a(&p), 8);
        assert_eq!(row(&p, 0)[..8], [1; 8], "past the gap, what follows slides");
        assert_eq!(p.frame_count, 12, "and the timeline grows by what it slid");
        assert_eq!(row(&p, 0)[8..], [7; 4]);
        // Shorter: the gap gets the frames back, 7 still stays.
        let mut p = gapped();
        p.retime_block(a(&p), 1);
        assert_eq!(row(&p, 0), vec![1, 0, 0, 0, 0, 0, 7, 7, 7, 7]);
        assert_eq!(p.frame_count, 10);
        // A gap that runs to the end: the drawing can take all of it.
        let mut p = sheet(10, &[0, 2]);
        p.clear_blocks(&[(0, 2)]);
        p.retime_block(a(&p), 5);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 1, 0, 0, 0, 0, 0]);
        p.retime_block(a(&p), 10);
        assert_eq!(row(&p, 0), vec![1; 10]);
        assert_eq!(p.frame_count, 10);
        assert_sound(&p);
    }

    #[test]
    fn set_timing_uses_a_gap_up_first_too() {
        let mut p = sheet(10, &[0, 2, 6]);
        p.clear_blocks(&[(0, 2)]);
        p.set_timing(&[(0, 0)], 3);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 0, 0, 0, 7, 7, 7, 7]);
        assert_eq!(p.frame_count, 10);
        assert_sound(&p);
    }

    /// Insert blank key makes a blank drawing to draw on, not a gap: key
    /// jumps stop at it and emptying beside it leaves it alone, through a
    /// compaction too. A cut, like a delete, leaves a gap.
    #[test]
    fn a_blank_key_made_on_purpose_is_a_drawing_not_a_gap() {
        let mut p = sheet(10, &[0, 6]);
        p.goto(3);
        let id = p.insert_blank_key_here();
        assert!(!p.is_gap_key(0, 3) && p.is_drawing_key(0, 3));
        p.goto(0);
        assert_eq!(p.next_key_frame(), Some(3));
        p.clear_blocks(&[(0, 0)]);
        assert_eq!(key_frames(&p, 0), vec![3, 6], "the blank key stayed");
        assert_eq!(p.layers[0].exposures[3], Some(id));
        p.compact_cells();
        let id = p.layers[0].exposures[3].unwrap();
        assert!(p.blank_drawings.contains(&id) && !p.is_gap_key(0, 3), "renumbered, still marked");
        p.goto(6);
        p.cut_active_cell();
        assert!(p.is_gap_key(0, 6), "a cut leaves a gap");
    }

    /// A loop over part of the timeline stays on its drawings through every
    /// frame edit; one over all of it stays whole.
    #[test]
    fn frame_edits_keep_the_loop_on_its_drawings() {
        let looped = |a: usize, b: usize, at: usize| {
            let mut p = sheet(10, &[0, 3, 6]);
            p.set_loop(a, b);
            p.goto(at);
            p
        };
        let range = |p: &Project| (p.loop_start, p.loop_end);

        let mut p = looped(3, 6, 1);
        p.add_frame();
        assert_eq!(range(&p), (4, 7), "added before it");
        let mut p = looped(3, 6, 5);
        p.add_frame();
        assert_eq!(range(&p), (3, 7), "its last drawing holds longer, and still loops");
        let mut p = looped(3, 6, 4);
        p.duplicate_frame();
        assert_eq!(range(&p), (3, 7));
        let mut p = looped(3, 6, 6);
        p.duplicate_frame();
        assert_eq!(range(&p), (3, 6), "added after it");

        let mut p = looped(3, 6, 0);
        p.delete_frame();
        assert_eq!(range(&p), (2, 5));
        let mut p = looped(3, 6, 5);
        p.delete_frame();
        assert_eq!(range(&p), (3, 5));
        let mut p = looped(3, 4, 3);
        p.delete_frame();
        assert_eq!(range(&p), (0, 9), "none of it left: the whole timeline");

        let mut p = looped(3, 6, 0);
        p.ensure_frame_count(20);
        assert_eq!(range(&p), (3, 6), "grown at the end");
        let mut p = looped(0, 10, 4);
        p.add_frame();
        p.duplicate_frame();
        p.delete_frame();
        p.ensure_frame_count(20);
        assert_eq!(range(&p), (0, 20), "whole stays whole");
        assert!(p.whole_loop());
    }

    /// The empty end goes: down to where the furthest layer stops showing
    /// anything, with the loop following a whole-timeline loop.
    #[test]
    fn trimming_cuts_the_empty_end_to_the_furthest_layer() {
        let mut p = sheet(12, &[0, 3, 6]);
        p.layers.push(Layer::new("L2", 12));
        key(&mut p, 1, 0, 50);
        p.clear_blocks(&[(0, 6)]);
        // L2's only drawing holds open: it reaches the end, nothing goes.
        assert_eq!(p.trim_empty_end(), 0);
        p.clear_blocks(&[(1, 0)]);
        assert_eq!(p.trim_empty_end(), 6, "layer 1 stops at 6, layer 2 shows nothing");
        assert_eq!(p.frame_count, 6);
        assert_eq!(p.loop_end, 6);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 4, 4, 4], "its last drawing now holds to the end");
        assert_sound(&p);
    }

    /// Keys past the drawings keep their frames: the camera's and a layer's
    /// transform keys.
    #[test]
    fn trimming_stops_at_keys_and_never_empties_the_timeline() {
        let mut p = sheet(12, &[0, 3]);
        p.clear_blocks(&[(0, 3)]);
        p.set_camera_key(7, crate::doc::camera::Camera::default());
        assert_eq!(p.trim_empty_end(), 4);
        assert_eq!(p.frame_count, 8);
        p.layers[0].set_transform_key(9, crate::doc::transform::Transform::default());
        assert_eq!(p.trim_empty_end(), 0, "a key on 9 is past the end already, 8 is kept");
        p.camera_keys.clear();
        assert_eq!(p.trim_empty_end(), 5, "down to the drawings");
        // Nothing shows anywhere: one frame stays.
        let mut p = sheet(6, &[0]);
        p.clear_blocks(&[(0, 0)]);
        p.trim_empty_end();
        assert_eq!(p.frame_count, 1);
        assert_sound(&p);
        // A blank drawing made on purpose is something to keep.
        let mut p = sheet(10, &[0]);
        p.goto(6);
        p.insert_blank_key_here();
        assert_eq!(p.trim_empty_end(), 0);
    }

    #[test]
    fn key_jumps_pass_over_gaps() {
        let mut p = sheet(10, &[0, 2, 4, 6]);
        p.clear_blocks(&[(0, 4)]);
        p.goto(2);
        assert_eq!(p.next_key_frame(), Some(6), "not the gap on 4");
        p.goto(6);
        assert_eq!(p.prev_key_frame(), Some(2));
    }

    #[test]
    fn closing_the_gap_slides_later_drawings_up() {
        let mut p = sheet(10, &[0, 2, 4, 7]);
        p.close_blocks(&[(0, 2)]);
        assert_eq!(key_frames(&p, 0), vec![0, 2, 5]);
        p.close_blocks(&[(0, 5)]);
        assert_eq!(row(&p, 0)[5..], [5; 5], "the one before holds to the end");
        assert_sound(&p);

        // Closing the last drawing makes the one before it the last; it must
        // still go, not come back holding over the gap.
        let mut p = sheet(10, &[0, 2, 4, 7]);
        p.close_blocks(&[(0, 4), (0, 7)]);
        assert_eq!(row(&p, 0), vec![1, 1, 3, 3, 3, 3, 3, 3, 3, 3]);
        assert_sound(&p);
    }

    /// Move (or copy) the drawing keyed on `from` so it starts on
    /// (`to_layer`, `to_frame`).
    fn mv(p: &mut Project, from: (usize, usize), to: (usize, usize), copy: bool) -> Option<Vec<(usize, usize)>> {
        let dl = to.0 as isize - from.0 as isize;
        let df = to.1 as isize - from.1 as isize;
        p.move_blocks(&[from], dl, df, copy)
    }

    #[test]
    fn moving_within_a_layer_closes_the_gap_and_leaves_no_blank() {
        let mut p = sheet(10, &[0, 2, 4]);
        assert_eq!(mv(&mut p, (0, 2), (0, 3), false), Some(vec![(0, 3)]));
        // 3 starts where it was dropped; 5 closed up behind it and picks up
        // again after it.
        assert_eq!(row(&p, 0), vec![1, 1, 5, 3, 3, 5, 5, 5, 5, 5]);
        assert!(!row(&p, 0).contains(&0), "no blank left anywhere");
        assert_sound(&p);
        assert_eq!(mv(&mut p, (0, 3), (0, 3), false), None, "onto itself is no edit");
    }

    #[test]
    fn dragging_onto_the_next_drawing_swaps_them() {
        let mut p = sheet(6, &[0, 1, 2]);
        mv(&mut p, (0, 0), (0, 1), false).unwrap();
        assert_eq!(row(&p, 0), vec![2, 1, 3, 3, 3, 3]);
        mv(&mut p, (0, 2), (0, 0), false).unwrap();
        // The last drawing moves with the four frames it showed for.
        assert_eq!(row(&p, 0), vec![3, 3, 3, 3, 2, 1], "and back to the front");
        assert_sound(&p);
    }

    #[test]
    fn landing_in_a_hold_splits_it() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.add_layer();
        let bg = key(&mut p, 1, 0, 100);
        mv(&mut p, (0, 2), (1, 5), true).unwrap();
        // The layer gained two frames, so the timeline grows by two and the
        // drawing it split keeps all ten of its frames.
        assert_eq!(row(&p, 1), vec![100, 100, 100, 100, 100, 3, 3, 100, 100, 100, 100, 100]);
        assert_eq!(p.layers[1].exposures[7], Some(bg), "the same drawing picks up again");
        // A copy is its own buffer, and the source is untouched.
        let landed = p.layers[1].exposures[5].unwrap();
        p.cell_mut(landed).unwrap().pixels_mut()[0] = 9;
        assert_eq!(row(&p, 0), vec![1, 1, 3, 3, 5, 5, 5, 5, 5, 5, 5, 5]);
        assert_sound(&p);
    }

    #[test]
    fn a_drawing_moved_into_an_earlier_hold_splits_it() {
        let mut p = sheet(10, &[0, 8]);
        mv(&mut p, (0, 8), (0, 3), false).unwrap();
        // 1 holds to 3, 9 plays its two frames, 1 picks up for the rest of
        // its hold: nothing lost, nothing longer.
        assert_eq!(row(&p, 0), vec![1, 1, 1, 9, 9, 1, 1, 1, 1, 1]);
        assert_sound(&p);
    }

    #[test]
    fn moving_to_an_empty_layer_hands_the_buffer_over_and_stops_it() {
        let mut p = sheet(10, &[0, 2, 4]);
        p.add_layer();
        let moved = p.layers[0].exposures[2];
        mv(&mut p, (0, 2), (1, 5), false).unwrap();
        // Two frames gained on layer 1 grow the timeline by two; layer 0's
        // loss keeps its length, its last drawing holding on.
        assert_eq!(row(&p, 1), vec![0, 0, 0, 0, 0, 3, 3, 0, 0, 0, 0, 0]);
        assert_eq!(p.layers[1].exposures[5], moved, "no copy when nothing else shows it");
        assert!(p.layers[1].is_key(7), "a blank stops it holding to the end");
        assert_eq!(row(&p, 0), vec![1, 1, 5, 5, 5, 5, 5, 5, 5, 5, 5, 5], "the source closed up");
        assert_sound(&p);
    }

    #[test]
    fn a_cross_layer_move_copies_when_it_has_to() {
        // Still shown elsewhere on its own layer (as `duplicate_frame` does).
        let mut p = sheet(6, &[0, 2]);
        let first = p.layers[0].exposures[0].unwrap();
        p.layers[0].set_key(4, first);
        p.add_layer();
        mv(&mut p, (0, 0), (1, 0), false).unwrap();
        assert_ne!(p.layers[1].exposures[0], Some(first));
        assert_sound(&p);

        // A different cell size: recentred, not stretched.
        let mut p = sheet(6, &[0]);
        p.add_layer();
        p.expand_layer_canvas(1, 8, 8);
        mv(&mut p, (0, 0), (1, 0), false).unwrap();
        let id = p.layers[1].exposures[0].unwrap();
        assert_eq!((p.cells[id].width, p.cells[id].height), (8, 8));
        assert_sound(&p);
    }

    #[test]
    fn a_last_drawing_moved_to_another_layer_keeps_its_length() {
        let mut p = sheet(8, &[0, 2, 5]);
        p.add_layer();
        key(&mut p, 1, 0, 50);
        mv(&mut p, (0, 5), (1, 0), false).unwrap();
        // Three frames gained: the timeline grows by three, and 50 keeps all
        // eight of its frames behind the drawing that landed in front of it.
        assert_eq!(row(&p, 1), vec![6, 6, 6, 50, 50, 50, 50, 50, 50, 50, 50]);
        assert_eq!(row(&p, 0), vec![1, 1, 3, 3, 3, 3, 3, 3, 3, 3, 3], "3 holds on to the end");
        assert_sound(&p);
    }

    #[test]
    fn a_last_drawing_moved_left_splits_the_hold_it_lands_in() {
        let mut p = sheet(8, &[0, 2, 5]);
        mv(&mut p, (0, 5), (0, 3), false).unwrap();
        assert_eq!(row(&p, 0), vec![1, 1, 3, 6, 6, 6, 3, 3]);
        assert_sound(&p);
    }

    /// Dropping into the last drawing's hold near the end: that hold is only
    /// filler to the end, so it doesn't pick up again past it.
    #[test]
    fn the_last_drawings_hold_does_not_pick_up_past_the_end() {
        let mut p = sheet(3, &[0, 1, 2]);
        mv(&mut p, (0, 0), (0, 2), false).unwrap();
        assert_eq!(row(&p, 0), vec![2, 3, 1]);
        assert_eq!(p.frame_count, 3, "nothing pushed past the end");
        assert_sound(&p);
    }

    #[test]
    fn moving_a_run_lands_it_back_to_back_in_either_direction() {
        let mut p = sheet(10, &[0, 4, 6, 8]);
        let out = p.move_blocks(&[(0, 4), (0, 6)], 0, 2, false).unwrap();
        assert_eq!(out, vec![(0, 6), (0, 8)]);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 9, 9, 5, 5, 7, 7], "9 is no longer lost");
        assert_sound(&p);

        let mut p = sheet(10, &[0, 4, 6, 8]);
        p.move_blocks(&[(0, 4), (0, 6)], 0, -2, false).unwrap();
        assert_eq!(row(&p, 0), vec![1, 1, 5, 5, 7, 7, 1, 1, 9, 9]);
        assert_sound(&p);
    }

    #[test]
    fn scattered_drawings_land_together_in_order() {
        let mut p = sheet(10, &[0, 2, 4, 6]);
        // 1 and 5, with 3 between them, dropped from 1's start + 6.
        let out = p.move_blocks(&[(0, 0), (0, 4)], 0, 6, false).unwrap();
        assert_eq!(out, vec![(0, 6), (0, 8)]);
        assert_eq!(row(&p, 0), vec![3, 3, 7, 7, 7, 7, 1, 1, 5, 5]);
        assert_sound(&p);
    }

    /// The reported bug: with a drawing on the last step, copying and moving
    /// drawings in front of it erased it instead of pushing it along.
    #[test]
    fn a_drawing_on_the_last_step_is_pushed_along_never_erased() {
        let mut p = sheet(24, &[0, 10, 23]);
        let marks = |p: &Project| {
            let mut m: Vec<u8> = row(p, 0);
            m.dedup();
            m
        };
        // Ctrl-copy the first drawing into the middle one's hold.
        mv(&mut p, (0, 0), (0, 20), true).unwrap();
        assert_eq!(marks(&p), vec![1, 11, 1, 11, 24], "every drawing still there");
        assert_eq!(p.frame_count, 34, "the timeline grew by the copy's ten frames");
        assert!(p.layers[0].is_key(33), "the last drawing was pushed, not cut");
        assert_sound(&p);

        // Now drag the middle drawing right up against it.
        let mut p = sheet(24, &[0, 10, 23]);
        mv(&mut p, (0, 10), (0, 22), false).unwrap();
        let r = row(&p, 0);
        assert_eq!(r.iter().filter(|&&m| m == 11).count(), 13, "the moved drawing keeps its length");
        assert!(r.contains(&24), "the last drawing survives");
        assert_eq!(p.frame_count, 35, "the timeline grew to fit it");
        assert_sound(&p);
    }

    #[test]
    fn dropping_just_past_the_end_appends() {
        let mut p = sheet(6, &[0, 2, 4]);
        mv(&mut p, (0, 0), (0, 6), true).unwrap();
        assert_eq!(p.frame_count, 8);
        assert_eq!(row(&p, 0), vec![1, 1, 3, 3, 5, 5, 1, 1]);
        assert_sound(&p);
    }

    #[test]
    fn moving_a_rectangle_down_a_layer_moves_the_lower_row_first() {
        let mut p = sheet(6, &[0]);
        p.add_layer();
        p.add_layer();
        key(&mut p, 1, 0, 20);
        let out = p.move_blocks(&[(0, 0), (1, 0)], 1, 0, false).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(row(&p, 2)[0], 20, "layer 1's drawing went up first");
        assert_eq!(row(&p, 1)[0], 1, "then layer 0's took its place");
        assert_sound(&p);
        assert!(
            p.move_blocks(&[(2, 0)], 1, 0, false).is_none(),
            "off the top of the sheet"
        );
    }

    #[test]
    fn locked_layers_are_never_edited_by_a_drag() {
        let mut p = sheet(4, &[0]);
        p.add_layer();
        p.layers[1].locked = true;
        assert!(!p.drop_allowed(0, 1, true));
        assert!(p.drop_allowed(1, 0, true), "copying out of a locked layer is fine");
        assert!(!p.drop_allowed(1, 0, false), "moving out of it is not");
    }

    // --- Onion pins ---

    fn pin_frames(p: &Project, layer: usize) -> Vec<usize> {
        p.layers[layer].onion_pins.iter().map(|p| p.frame).collect()
    }

    fn pinned(frames: usize, keys: &[usize], pins: &[usize]) -> Project {
        let mut p = sheet(frames, keys);
        p.layers[0].onion_pins = pins
            .iter()
            .map(|&frame| crate::timeline::onion::OnionPin {
                frame,
                tint: [0, 255, 0],
                visible: true,
                opacity: 0.75,
            })
            .collect();
        p
    }

    #[test]
    fn pins_follow_their_drawings_through_frame_inserts() {
        let mut p = pinned(10, &[0, 4, 8], &[0, 4, 8]);
        p.current_frame = 3;
        p.add_frame(); // inserts at 4
        assert_eq!(pin_frames(&p, 0), vec![0, 5, 9]);
        p.current_frame = 5;
        p.duplicate_frame(); // inserts at 6
        assert_eq!(pin_frames(&p, 0), vec![0, 5, 10]);
        p.insert_layer_frames_at(&[0], 1, 2, NewFrames::Hold);
        assert_eq!(pin_frames(&p, 0), vec![0, 7, 12]);
        // Every pin still shows the drawing it was put on.
        let marks: Vec<u8> = pin_frames(&p, 0).iter().map(|&f| row(&p, 0)[f]).collect();
        assert_eq!(marks, vec![1, 5, 9]);
    }

    #[test]
    fn a_pin_on_a_removed_frame_goes_with_it() {
        let mut p = pinned(10, &[0, 4, 8], &[0, 4, 8]);
        p.current_frame = 4;
        p.delete_frame();
        assert_eq!(pin_frames(&p, 0), vec![0, 7]);
        p.remove_layer_frames(0, 1, 2);
        assert_eq!(pin_frames(&p, 0), vec![0, 5]);
    }

    fn cam_key(frame: usize) -> CameraKey {
        CameraKey {
            frame,
            camera: Camera::default(),
            ease: crate::doc::camera::Ease::Linear,
        }
    }

    fn cam_frames(p: &Project) -> Vec<usize> {
        p.camera_keys.iter().map(|k| k.frame).collect()
    }

    /// Frames inserted before the first one go in on every layer, blank:
    /// every drawing slides, every key with it, and the playhead stays on
    /// the drawing it was on.
    #[test]
    fn inserting_before_the_first_frame_slides_every_layer_and_key() {
        let mut p = pinned(6, &[0, 3], &[3]);
        p.add_layer();
        key(&mut p, 1, 0, 50);
        key(&mut p, 1, 4, 54);
        p.camera_keys = vec![cam_key(0), cam_key(5)];
        p.layers[1].set_transform_key(2, crate::doc::transform::Transform::default());
        (p.loop_start, p.loop_end) = (0, 6);
        p.current_frame = 0;
        p.insert_frames_before(2);
        assert_eq!(p.frame_count, 8);
        assert_eq!(row(&p, 0), vec![0, 0, 1, 1, 1, 4, 4, 4]);
        assert_eq!(row(&p, 1), vec![0, 0, 50, 50, 50, 50, 54, 54]);
        assert_eq!(pin_frames(&p, 0), vec![5]);
        assert_eq!(cam_frames(&p), vec![2, 7]);
        assert_eq!(p.layers[1].transform_keys[0].frame, 4);
        assert_eq!(p.current_frame, 2, "on the drawing it was on");
        assert_eq!((p.loop_start, p.loop_end), (0, 8), "a loop over everything stays so");
        assert_sound(&p);
    }

    /// Mid-timeline, what showed before the playhead holds over the new
    /// frames, and a shorter loop stays on its drawings.
    #[test]
    fn inserting_before_mid_timeline_holds_what_showed_before() {
        let mut p = sheet(6, &[0, 3]);
        (p.loop_start, p.loop_end) = (3, 5);
        p.current_frame = 3;
        p.insert_frames_before(2);
        assert_eq!(row(&p, 0), vec![1, 1, 1, 1, 1, 4, 4, 4]);
        assert_eq!(p.current_frame, 5);
        assert_eq!((p.loop_start, p.loop_end), (5, 7));
        assert_sound(&p);
    }

    /// Adding, duplicating and deleting frames on every layer move the
    /// camera's and the layers' transform keys with the drawings; a key on
    /// a deleted frame goes with it.
    #[test]
    fn frame_ops_move_camera_and_transform_keys_too() {
        let mut p = sheet(10, &[0]);
        p.camera_keys = vec![cam_key(0), cam_key(4), cam_key(8)];
        p.layers[0].set_transform_key(4, crate::doc::transform::Transform::default());
        p.current_frame = 3;
        p.add_frame(); // inserts at 4
        assert_eq!(cam_frames(&p), vec![0, 5, 9]);
        assert_eq!(p.layers[0].transform_keys[0].frame, 5);
        p.current_frame = 5;
        p.duplicate_frame(); // inserts at 6
        assert_eq!(cam_frames(&p), vec![0, 5, 10]);
        p.current_frame = 5;
        p.delete_frame();
        assert_eq!(cam_frames(&p), vec![0, 9]);
        assert!(p.layers[0].transform_keys.is_empty());
    }

    #[test]
    fn padding_the_timeline_leaves_pins_alone() {
        let mut p = pinned(4, &[0, 2], &[0, 2]);
        p.ensure_frame_count(9);
        assert_eq!(pin_frames(&p, 0), vec![0, 2]);
    }
}

#[cfg(test)]
mod inbetween_tests {
    use super::*;
    use crate::doc::transform::Transform;

    /// `layers` layers over `frames` frames, each keyed on `keys`.
    fn keyed(layers: usize, frames: usize, keys: &[usize]) -> Project {
        let mut p = Project::new(16, 16, 24.0);
        p.ensure_frame_count(frames);
        p.layers[0].exposures.iter_mut().for_each(|e| *e = None);
        for i in 0..layers {
            if i > 0 {
                p.layers.push(Layer::new(format!("L{i}"), frames));
            }
            for &f in keys {
                let id = p.alloc_cell_for(i);
                // Something on it: a blank drawing would be a gap.
                p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
                p.layers[i].set_key(f, id);
            }
        }
        p
    }

    fn keys(p: &Project, layer: usize) -> Vec<usize> {
        (0..p.frame_count).filter(|&f| p.layers[layer].is_key(f)).collect()
    }

    #[test]
    fn the_in_between_goes_in_the_middle_of_the_gap() {
        // Frames 1 and 6 in the UI: the new drawing on 3, nothing moves.
        let mut p = keyed(1, 8, &[0, 5]);
        let b = p.layers[0].exposures[5];
        assert_eq!(p.insert_inbetweens(&[0], 0), [(0, 2)]);
        assert_eq!(keys(&p, 0), [0, 2, 5]);
        assert_eq!(p.layers[0].exposures[5], b, "B moved");
        assert_eq!(p.frame_count, 8);
        let new = p.layers[0].exposures[2].unwrap();
        assert!(p.cell(new).unwrap().is_blank());
        assert!(!p.is_gap_key(0, 2), "a drawing to draw on, not a gap");
    }

    #[test]
    fn from_inside_a_hold_it_still_goes_between_its_drawing_and_the_next() {
        let mut p = keyed(1, 10, &[0, 8]);
        assert_eq!(p.insert_inbetweens(&[0], 6), [(0, 4)]);
        // Then the next halving, between the first and the new one.
        assert_eq!(p.insert_inbetweens(&[0], 0), [(0, 2)]);
        assert_eq!(keys(&p, 0), [0, 2, 4, 8]);
    }

    #[test]
    fn on_twos_it_takes_the_frame_between() {
        let mut p = keyed(1, 6, &[0, 2, 4]);
        assert_eq!(p.insert_inbetweens(&[0], 0), [(0, 1)]);
        assert_eq!(keys(&p, 0), [0, 1, 2, 4]);
    }

    #[test]
    fn neighbouring_drawings_make_room_by_sliding() {
        let mut p = keyed(1, 3, &[0, 1, 2]);
        let (b, c) = (p.layers[0].exposures[1], p.layers[0].exposures[2]);
        assert_eq!(p.insert_inbetweens(&[0], 0), [(0, 1)]);
        assert_eq!(keys(&p, 0), [0, 1, 2, 3]);
        assert_eq!((p.layers[0].exposures[2], p.layers[0].exposures[3]), (b, c));
        assert_eq!(p.frame_count, 4, "a frame added grows the timeline");
    }

    #[test]
    fn nothing_to_go_between_changes_nothing() {
        let mut p = keyed(1, 6, &[2, 4]);
        assert!(p.insert_inbetweens(&[0], 0).is_empty(), "before the first drawing");
        assert!(p.insert_inbetweens(&[0], 5).is_empty(), "on the last drawing");
        assert_eq!(keys(&p, 0), [2, 4]);
        assert_eq!(p.frame_count, 6);
        p.layers.push(Layer::group("G", 6));
        assert!(p.insert_inbetweens(&[1], 2).is_empty(), "a group row");
    }

    #[test]
    fn inserting_before_on_some_layers_leaves_the_rest() {
        let mut p = keyed(2, 8, &[0, 4]);
        p.layers[0].set_transform_key(4, Transform::default());
        p.layers[1].set_transform_key(4, Transform::default());
        p.set_camera_key(4, Default::default());
        p.insert_layer_frames_at(&[0], 2, 2, NewFrames::Hold);
        assert_eq!(keys(&p, 0), [0, 6]);
        assert_eq!(keys(&p, 1), [0, 4], "an unpicked layer moved");
        assert_eq!(p.layers[0].transform_keys[0].frame, 6, "the layer transform key stayed behind");
        assert_eq!(p.layers[1].transform_keys[0].frame, 4);
        assert_eq!(p.camera_keys[0].frame, 4, "the camera belongs to the scene, not the layer");
        assert_eq!(p.frame_count, 10, "frames added grow the timeline");
        assert!(p.layers.iter().all(|l| l.exposures.len() == 10), "a layer was left short");
        // A holds through the new frames.
        assert_eq!(p.block_at(0, 2).map(|b| b.start), Some(0));
    }

    #[test]
    fn inserting_before_frame_one_leaves_blank_frames() {
        let mut p = keyed(2, 6, &[0, 3]);
        p.insert_layer_frames_at(&[1], 0, 2, NewFrames::Hold);
        assert_eq!(keys(&p, 1), [2, 5]);
        assert!(p.block_at(1, 0).is_none(), "nothing shows before the first drawing");
    }

    #[test]
    fn a_duplicate_shows_the_drawing_before_it_again() {
        let mut p = keyed(2, 8, &[0, 4]);
        let a = p.layers[0].exposures[0];
        p.insert_layer_frames_at(&[0], 1, 2, NewFrames::Repeat);
        assert_eq!(&p.layers[0].exposures[1..3], &[a, a]);
        assert_eq!(keys(&p, 0), [0, 1, 2, 6]);
        assert_eq!(p.frame_count, 10);
    }

    #[test]
    fn removing_frames_on_some_layers_keeps_the_length_and_moves_their_keys() {
        let mut p = keyed(2, 8, &[0, 4, 6]);
        p.layers[0].set_transform_key(6, Transform::default());
        p.layers[0].set_transform_key(2, Transform::default());
        p.remove_layer_frames_at(&[0], 2, 2);
        assert_eq!(keys(&p, 0), [0, 2, 4]);
        assert_eq!(keys(&p, 1), [0, 4, 6], "an unpicked layer moved");
        let frames: Vec<usize> = p.layers[0].transform_keys.iter().map(|k| k.frame).collect();
        assert_eq!(frames, [4], "the key on a removed frame went with it; the later one slid");
        assert_eq!(p.frame_count, 8);
    }

    /// A delete inside a layer's last drawing takes time from it: it ends
    /// that much sooner, a gap after it, rather than refilling to the end.
    /// Mid-shot, the last drawing slides up and holds longer, as before.
    #[test]
    fn deleting_from_a_layer_s_last_drawing_shortens_it() {
        let mut p = keyed(2, 12, &[0, 2, 4]);
        p.remove_layer_frames_at(&[0], 4, 2);
        assert_eq!(keys(&p, 0), [0, 2, 4, 10], "on its key: 2 frames shorter");
        assert!(p.is_gap_key(0, 10));
        assert_eq!(keys(&p, 1), [0, 2, 4], "an unpicked layer kept it");
        assert_eq!(p.frame_count, 12);
        // Inside its hold: the same.
        let mut p = keyed(1, 12, &[0, 4]);
        p.remove_layer_frames_at(&[0], 6, 2);
        assert_eq!(keys(&p, 0), [0, 4, 10]);
        // All of it: the drawing before ends where it began.
        let mut p = keyed(1, 12, &[0, 2, 10]);
        p.remove_layer_frames_at(&[0], 10, 2);
        assert_eq!(keys(&p, 0), [0, 2, 10]);
        assert!(p.is_gap_key(0, 10) && !p.is_gap_key(0, 2));
        // The only drawing: shorter, not gone.
        let mut p = keyed(1, 6, &[0]);
        p.remove_layer_frames_at(&[0], 0, 2);
        assert_eq!(keys(&p, 0), [0, 4]);
        // Inside a gap that ends the layer: just fewer empty frames.
        p.remove_layer_frames_at(&[0], 4, 1);
        assert_eq!(keys(&p, 0), [0, 4]);
        // Mid-shot, the drawing at the playhead keeps what is left of it and
        // the last one holds on to the end.
        let mut p = keyed(1, 12, &[0, 2, 4]);
        p.remove_layer_frames_at(&[0], 2, 1);
        assert_eq!(keys(&p, 0), [0, 2, 3]);
    }

    #[test]
    fn in_betweens_on_several_layers_grow_the_timeline_once() {
        // Layer 0 has a gap; layer 1 has neighbours that must slide.
        let mut p = keyed(1, 6, &[0, 4]);
        p.layers.push(Layer::new("L1", 6));
        for f in [0, 1] {
            let id = p.alloc_cell_for(1);
            p.layers[1].set_key(f, id);
        }
        assert_eq!(p.insert_inbetweens(&[0, 1], 0), [(0, 2), (1, 1)]);
        assert_eq!(keys(&p, 0), [0, 2, 4]);
        assert_eq!(keys(&p, 1), [0, 1, 2]);
        assert_eq!(p.frame_count, 7);
    }
}

/// Range ops on a real project, checked slot by slot: every layer's
/// drawings, holds, copies and length against what the op should make. Not
/// run by default; nothing is saved:
/// `ANIM_PROBE=path/to.anim cargo test probe_range_ops -- --ignored --nocapture`
/// `ANIM_CUT=n` keeps only the first n frames first (to undo an op already
/// in the file); `ANIM_PICK=n` selects only the drawings keyed before n.
#[cfg(test)]
mod range_probe {
    use super::*;

    /// Each drawing on the layer in order: (cell, frames it shows).
    fn seq(p: &Project, l: usize) -> Vec<(CellId, usize)> {
        let mut out: Vec<(CellId, usize)> = Vec::new();
        for e in &p.layers[l].exposures {
            match e {
                Some(id) => out.push((*id, 1)),
                None => {
                    if let Some(last) = out.last_mut() {
                        last.1 += 1
                    }
                }
            }
        }
        out
    }

    const BLANK: usize = usize::MAX;

    /// Which of `base`'s drawings on layer `l` has `id`'s pixels (by index), or BLANK.
    fn canon(base: &Project, p: &Project, l: usize, id: CellId) -> usize {
        let px = p.cells[id].pixels();
        if p.cells[id].is_blank() {
            return BLANK;
        }
        seq(base, l).iter().position(|&(b, _)| base.cells[b].pixels() == px).unwrap_or(BLANK - 1)
    }

    fn fmt(s: &[(usize, usize)]) -> String {
        s.iter()
            .map(|&(c, n)| match c {
                BLANK => format!("_x{n}"),
                c if c == BLANK - 1 => format!("?x{n}"),
                c => format!("{}x{n}", (b'A' + c as u8) as char),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Run `op` on the drawings keyed before `pick` and check every layer
    /// against `plan` (drawing index, hold, copy?) for its picked run.
    fn check(
        name: &str,
        base: &Project,
        pick: usize,
        plan: impl Fn(&[(usize, usize)]) -> Vec<(usize, usize, bool)>,
        op: impl FnOnce(&mut Project, &[(usize, usize)]) -> Vec<(usize, usize)>,
    ) -> bool {
        let mut p = base.clone();
        let starts: Vec<(usize, usize)> = (0..p.layers.len())
            .flat_map(|l| (0..pick.min(p.frame_count)).filter(move |&f| base.layers[l].is_key(f)).map(move |f| (l, f)))
            .collect();
        let out = op(&mut p, &starts);
        let fc0 = base.frame_count;
        let mut exp_all = Vec::new();
        for l in 0..base.layers.len() {
            let orig: Vec<(usize, usize)> = seq(base, l).iter().enumerate().map(|(k, &(_, n))| (k, n)).collect();
            // The picked drawings are the ones keyed before `pick`; the rest slide along behind.
            let mut at = 0;
            let cut = orig
                .iter()
                .take_while(|x| {
                    let k = at < pick;
                    at += x.1;
                    k
                })
                .count();
            let mut e: Vec<(usize, usize, bool)> = plan(&orig[..cut]);
            e.extend(orig[cut..].iter().map(|&(c, n)| (c, n, false)));
            exp_all.push((orig, e, cut));
        }
        let fc = exp_all.iter().map(|(_, e, _)| e.iter().map(|x| x.1.max(1)).sum::<usize>()).max().unwrap().max(fc0);
        let mut ok = p.frame_count == fc;
        eprintln!("== {name}: frames {fc0} -> {} (expected {fc}), {} selected after", p.frame_count, out.len());
        for (l, (orig, e, cut)) in exp_all.into_iter().enumerate() {
            let old: usize = orig.iter().map(|x| x.1).sum();
            let mut want: Vec<(usize, usize)> = e.iter().map(|&(c, n, _)| (c, n.max(1))).collect();
            let new: usize = want.iter().map(|x| x.1).sum();
            // A shortened run that held to the end is stopped with a blank;
            // otherwise the layer's last drawing holds on.
            if new < old && cut == orig.len() {
                want.push((BLANK, fc - new));
            } else {
                want.last_mut().unwrap().1 += fc - new;
            }
            let got_ids = seq(&p, l);
            // Copies: the drawings marked copy are new cells, the rest are the originals.
            let base_ids: Vec<CellId> = seq(base, l).iter().map(|x| x.0).collect();
            let copies_ok = e.iter().zip(&got_ids).all(|(&(c, _, copy), &(id, _))| (id == base_ids[c]) != copy);
            let len_ok = p.layers[l].exposures.len() == p.frame_count;
            // Slot by slot: same hold, and the pixels of the drawing the op should put there.
            let slots_ok = got_ids.len() == want.len()
                && got_ids.iter().zip(&want).all(|(&(id, n), &(c, wn))| {
                    n == wn
                        && if c == BLANK {
                            p.cells[id].is_blank()
                        } else {
                            p.cells[id].pixels() == base.cells[base_ids[c]].pixels()
                        }
                });
            let got: Vec<(usize, usize)> = got_ids
                .iter()
                .map(|&(id, n)| (base_ids.iter().position(|&b| b == id).unwrap_or_else(|| canon(base, &p, l, id)), n))
                .collect();
            let good = slots_ok && copies_ok && len_ok;
            ok &= good;
            eprintln!(
                "  L{l} {} {}\n      got  {}{}",
                if good { "ok " } else { "BAD" },
                fmt(&orig),
                fmt(&got),
                if good { String::new() } else { format!("\n      want {}  copies_ok={copies_ok} len_ok={len_ok}", fmt(&want)) }
            );
        }
        ok
    }

    #[test]
    #[ignore]
    fn probe_range_ops() {
        let src = std::env::var("ANIM_PROBE").expect("ANIM_PROBE=<path to a .anim>");
        let file = crate::io::project_file::load_from(std::path::Path::new(&src)).unwrap();
        for (i, l) in file.layers.iter().enumerate() {
            eprintln!("L{i} {:?} transform keys {}", l.name, l.transform_keys.len());
        }
        let pick: usize = std::env::var("ANIM_PICK").ok().and_then(|s| s.parse().ok()).unwrap_or(usize::MAX);
        let cut: usize = std::env::var("ANIM_CUT").ok().and_then(|s| s.parse().ok()).unwrap_or(file.frame_count);
        let mut base = file.clone();
        for l in &mut base.layers {
            l.exposures.truncate(cut);
        }
        base.frame_count = cut;
        let mut all = true;
        all &= check("Swing", &base, pick, |r| {
            let mut o: Vec<_> = r.iter().map(|&(c, n)| (c, n, false)).collect();
            if let Some((_, back)) = r.split_last() {
                o.extend(back.iter().rev().map(|&(c, n)| (c, n, true)));
            }
            o
        }, |p, s| p.swing_runs(s));
        all &= check("Reverse", &base, pick, |r| r.iter().rev().map(|&(c, n)| (c, n, false)).collect(), |p, s| p.reverse_runs(s));
        all &= check("Repeat x3", &base, pick, |r| (0..3).flat_map(|k| r.iter().map(move |&(c, n)| (c, n, k > 0))).collect(), |p, s| p.repeat_runs(s, 3));
        for (label, num, den) in [("Stretch *1.5", 3usize, 2usize), ("Stretch /2", 1, 2), ("Stretch *2", 2, 1)] {
            let t = move |len: usize| (len * num + den / 2) / den;
            all &= check(label, &base, pick, move |r| {
                let lens: Vec<usize> = r.iter().map(|x| x.1).collect();
                let new = stretch_lengths(&lens, t(lens.iter().sum()));
                r.iter().zip(new).map(|(&(c, _), n)| (c, n, false)).collect()
            }, move |p, s| p.stretch_runs(s, t));
        }
        assert!(all, "a range op came out wrong");
    }
}
