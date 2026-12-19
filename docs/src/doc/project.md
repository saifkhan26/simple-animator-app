# `src/doc/project.rs` — the animation document (Project)

> **Source:** [src/doc/project.rs](../../../src/doc/project.rs) · **Module:** `crate::doc::project` · **Size:** 3871 lines · Line links as of commit `a106d60`

## What this file is for

`Project` is **the animation document** — everything that gets saved in a `.anim` file: canvas size,
frame rate, every drawing's pixels, the layers and which drawing each shows on each frame, the playhead,
the loop range and the camera. Almost every edit you make in the app is a method call on `Project`.

### The data model in one picture

```text
Project
├── width × height, fps
├── cells: Vec<Arc<Canvas>>        ← the "pool" of drawings; a CellId is an index into this
│      [0] Canvas (pixels)  [1] Canvas  [2] Canvas  …
├── layers: Vec<Layer>             ← bottom to top
│      Layer "Ink":   exposures [Some(0), None, Some(2), None]   → frames show 0,0,2,2
│      Layer "Color": exposures [Some(1), None, None,    None]   → frames show 1,1,1,1
├── frame_count = 4, current_frame, current_layer
├── loop_start .. loop_end         ← playback range
└── camera (+ camera_keys)          ← what the export frame sees
```

- **Cells** are the drawings (pixel buffers). They live in one flat pool so layers can refer to them by
  number. A cell is never shared between two layers or two separate keys; holds are what make a drawing
  show on several frames.
- **Exposures** say which cell each layer shows on each frame (`Some` = key, `None` = hold) — see
  [doc/layer.rs](layer.md).
- Cells are wrapped in `Arc` (a shared pointer) so **cloning the whole project is cheap**: a save or
  export copies pointers, not pixels. The first write to a cell that is still shared makes a private copy
  (`Arc::make_mut`, called by `cell_mut`) — "copy-on-write".

The file also contains the **timeline editing** used by the timeline tracks: "blocks" (a drawing plus
the frames it holds for), retiming, clearing, closing gaps, and dragging drawings between layers
(`ripple_move`, which never overwrites anything — later drawings slide out of the way).

## How it connects

- **Used by:** almost everything — [app.rs](../app.md) (`AppState::project`), [ui/shell.rs](../ui/shell.md),
  [ui/tracks.rs](../ui/tracks.md) (blocks, retime, move), [undo.rs](../undo.md) (snapshots),
  [io/project_file.rs](../io/project_file.md) (save/load), [io/composite.rs](../io/composite.md) and every
  exporter, [io/kra/mod.rs](../io/kra/mod.md), [krita_link.rs](../krita_link.md),
  [timeline/playback.rs](../timeline/playback.md).
- **Uses:** [doc/layer.rs](layer.md), [doc/canvas.rs](canvas.md), [doc/camera.rs](camera.md),
  [doc/transform.rs](transform.md), [doc/groups.rs](groups.md) and [doc/clip.rs](clip.md) (which add more
  `impl Project` methods in their own files).

## Rust concepts in this file

**`Arc<Canvas>` and copy-on-write.**
```rust
pub fn cell_mut(&mut self, id: CellId) -> Option<&mut Canvas> {
    self.cells.get_mut(id).map(Arc::make_mut)   // copy the canvas first if a clone still shares it
}
```
`Arc::make_mut` gives a writable reference, cloning the canvas only if another `Arc` points at it. There
is no direct JS equivalent; think of an immutable-data library (Immer) doing structural sharing for you.
More: [Smart pointers](../../rust-primer.md#smart-pointers)

**`&mut self` methods mutate in place.** `project.add_frame()` changes `project` itself; there is no
return value to reassign. More: [Impl blocks and methods](../../rust-primer.md#impl-blocks-and-methods)

**Closures passed in to supply things.** `ripple_move(…, mut cell: impl FnMut(CellReq) -> CellId)` asks
its caller for cells through a callback instead of touching `self.cells` directly — so it can work on a
plain slice of layers and be previewed on a copy. More: [Closures](../../rust-primer.md#closures)

**`Range<usize>`.** `Block::span` returns `start..end`, a value you can loop over or test with
`.contains(&f)`. More: [Strings and slices](../../rust-primer.md#strings-and-slices)

**`saturating_sub`.** `frame_count.saturating_sub(1)` is `frame_count − 1` but never below 0 (an
unsigned number can't be negative). More: [Numbers and casts](../../rust-primer.md#numbers-and-casts)

## Types

### `struct Project`
[src/doc/project.rs:17](../../../src/doc/project.rs#L17)

The whole animation document. See the picture above.

| Field | Type | Meaning |
|---|---|---|
| `width` | `u32` | Canvas size: the document rect, and the size of a layer's cells unless it has its own. The camera's frame is this size too unless it is given one — see `Project::output_size`. Layers may sit outside it — see `crate::doc::camera`. |
| `height` | `u32` | Canvas height in pixels (see `width`). |
| `fps` | `f32` | Frames per second for playback and export. |
| `cells` | `Vec<Arc<Canvas>>` | Shared, copy-on-write: cloning the project (a save, an export, a Krita send) costs a reference per cell, and only a cell edited while such a copy is alive gets duplicated — on its first write. |
| `layers` | `Vec<Layer>` | The layer stack, bottom (index 0) to top. Includes group header rows. |
| `frame_count` | `usize` | Timeline length; every layer's `exposures` has this many slots. |
| `current_frame` | `usize` | The playhead (0-based). |
| `current_layer` | `usize` | The active layer's index. |
| `loop_start` | `usize` | First frame of the playback loop. |
| `loop_end` | `usize` | One past the last frame of the playback loop. |
| `camera` | `Camera` | Live / static camera. Used directly when `camera_keys` is empty; otherwise it is the working buffer for the current frame, mirroring how `Layer::transform` relates to `Layer::transform_keys`. |
| `camera_keys` | `Vec<CameraKey>` | Sorted camera keyframes. Empty = static `camera`. |
| `camera_opts` | `CameraOpts` | Session-only, like `Layer::lines_from`: skipped, so the `.anim` layout is what it was and a load brings back the defaults. |
| `blank_drawings` | `std::collections::HashSet<CellId>` | Blank drawings made on purpose — Insert blank key, an in-between — to be drawn on: shown as drawings in the timeline, where any other blank key is a gap (`Project::is_gap_cell`). Session-only, so no file change: reopened, one still blank reads as a gap. |

### `enum NewFrames`
[src/doc/project.rs:62](../../../src/doc/project.rs#L62)

What frames inserted on some layers show (`Project::insert_layer_frames_at`).

| Variant | Meaning |
|---|---|
| `Hold` | Holds of the drawing before them; nothing before the first drawing. |
| `Repeat` | The drawing showing just before them, keyed again on each: Duplicate. |

### `enum CellReq`
[src/doc/project.rs:1649](../../../src/doc/project.rs#L1649)

What `ripple_move` needs a cell for.

| Variant | Meaning |
|---|---|
| `Blank { layer: usize }` | A fresh blank for `layer`, to stop a drawing that landed where nothing was showing — otherwise it would hold on to the end. |
| `Moved { id: CellId, src: usize, dst: usize, must_clone: bool, }` | Drawing `id`, from layer `src`, landing on layer `dst`. `must_clone` when it has to be a buffer of its own: a copy, or a move to another layer while the source still shows it somewhere else. |

### `struct Pick`
[src/doc/project.rs:1704](../../../src/doc/project.rs#L1704)

A helper struct inside `ripple_move`: the drawings picked up from one layer.

| Field | Type | Meaning |
|---|---|---|
| `src` | `usize` | The layer the picked drawings come from. |
| `first` | `usize` | The first picked drawing's start frame. |
| `spans` | `Vec<Range<usize>>` | Frame ranges of each picked drawing. |
| `ids` | `Vec<CellId>` | The drawings' cell ids. |

### `struct Block`
[src/doc/project.rs:1814](../../../src/doc/project.rs#L1814)

A drawing and the frames it holds for, on one layer: the key at `start` through to the next key.

| Field | Type | Meaning |
|---|---|---|
| `layer` | `usize` | The layer. |
| `start` | `usize` | The frame the drawing's key is on. |
| `len` | `Option<usize>` | Frames held. `None` for the layer's last drawing, which holds to the end of the timeline however long that is. |

## `impl Project`

### `Project::new`
[src/doc/project.rs:70](../../../src/doc/project.rs#L70)

```rust
pub fn new(width: u32, height: u32, fps: f32) -> Self
```

A new project of the given size and frame rate, seeded with one blank cell, one layer ("Layer 1") keyed
to it on frame 0, a one-frame timeline, a default camera.

### `Project::output_size`
[src/doc/project.rs:95](../../../src/doc/project.rs#L95)

```rust
pub fn output_size(&self) -> (u32, u32)
```

The camera frame's size — the size every exported frame has: the camera's own size if set, else the
canvas size.

### `Project::resolve_camera`
[src/doc/project.rs:100](../../../src/doc/project.rs#L100)

```rust
pub fn resolve_camera(&self, frame: usize) -> Camera
```

The camera on `frame`: the static camera when there are no keys, else interpolated between camera keys.

### `Project::resolve_camera_at`
[src/doc/project.rs:112](../../../src/doc/project.rs#L112)

```rust
pub fn resolve_camera_at(&self, t: f32) -> Camera
```

The camera at a *fractional* time `t` in frames (needed when the camera's move is stretched over several
loops and falls between frames).

### `Project::camera_loops`
[src/doc/project.rs:123](../../../src/doc/project.rs#L123)

```rust
pub fn camera_loops(&self) -> u32
```

How many passes of the animation the camera's move lasts — more than 1 only when that option is set and
there is a move (two keys) to stretch.

### `Project::held_inside`
[src/doc/project.rs:133](../../../src/doc/project.rs#L133)

```rust
pub fn held_inside(&self, cam: Camera) -> Camera
```

`cam`, pushed back inside the canvas when "keep camera inside canvas" is on.

### `Project::camera_leaves_canvas`
[src/doc/project.rs:143](../../../src/doc/project.rs#L143)

```rust
pub fn camera_leaves_canvas(&self) -> bool
```

Whether the keyed camera shows past the canvas edge on any frame (or at rest).

### `Project::keep_inside_by_default`
[src/doc/project.rs:160](../../../src/doc/project.rs#L160)

```rust
pub fn keep_inside_by_default(&mut self) -> bool
```

Turns "keep inside canvas" on for a new/opened project — unless its camera already goes past the edge on
purpose, in which case it stays off and this returns `false` (the app then shows a toast).

### `Project::has_camera_key`
[src/doc/project.rs:166](../../../src/doc/project.rs#L166)

```rust
pub fn has_camera_key(&self, frame: usize) -> bool
```

Whether there is a camera key exactly on `frame`.

### `Project::set_camera_key`
[src/doc/project.rs:172](../../../src/doc/project.rs#L172)

```rust
pub fn set_camera_key(&mut self, frame: usize, camera: Camera)
```

Adds or replaces the camera key on `frame` (keeping its easing), keeping keys sorted.

### `Project::delete_camera_key`
[src/doc/project.rs:186](../../../src/doc/project.rs#L186)

```rust
pub fn delete_camera_key(&mut self, frame: usize)
```

Removes the camera key on `frame`.

### `Project::prev_camera_key`
[src/doc/project.rs:193](../../../src/doc/project.rs#L193)

```rust
pub fn prev_camera_key(&self) -> Option<usize>
```

The frame of the nearest camera key before the current frame (keys past the end of the timeline ignored).

### `Project::next_camera_key`
[src/doc/project.rs:200](../../../src/doc/project.rs#L200)

```rust
pub fn next_camera_key(&self) -> Option<usize>
```

The frame of the nearest camera key after the current frame.

### `Project::move_camera_key`
[src/doc/project.rs:212](../../../src/doc/project.rs#L212)

```rust
pub fn move_camera_key(&mut self, from: usize, to: usize, copy: bool) -> bool
```

Moves (or with `copy`, copies) the camera key on `from` to `to`, replacing any key there. Returns
`false` and changes nothing if there's no key on `from` or `from == to`.

### `Project::cell`
[src/doc/project.rs:225](../../../src/doc/project.rs#L225)

```rust
pub fn cell(&self, id: CellId) -> Option<&Canvas>
```

Read access to drawing `id`, or `None` if the id is out of range. `.map(|c| &**c)`-style code turns the
`&Arc<Canvas>` into a plain `&Canvas`.

### `Project::cell_mut`
[src/doc/project.rs:230](../../../src/doc/project.rs#L230)

```rust
pub fn cell_mut(&mut self, id: CellId) -> Option<&mut Canvas>
```

Write access to drawing `id` — copying it first if a clone of the project (a background save, say) still
shares it.

### `Project::compact_cells`
[src/doc/project.rs:239](../../../src/doc/project.rs#L239)

```rust
pub fn compact_cells(&mut self)
```

Drops every cell no layer shows (deleted drawings, leftovers in older files) and renumbers the rest.
Only safe right after opening a file, when nothing else (no undo history, no texture cache) holds cell ids.

### `Project::alloc_cell`
[src/doc/project.rs:271](../../../src/doc/project.rs#L271)

```rust
pub fn alloc_cell(&mut self) -> CellId
```

Adds a new blank cell sized for the active layer and returns its id.

### `Project::alloc_cell_for`
[src/doc/project.rs:277](../../../src/doc/project.rs#L277)

```rust
pub fn alloc_cell_for(&mut self, layer: usize) -> CellId
```

Adds a new blank cell sized for `layer` (layers with an enlarged canvas get bigger cells).

### `Project::draw_cell_size`
[src/doc/project.rs:293](../../../src/doc/project.rs#L293)

```rust
pub fn draw_cell_size(&self, layer: usize, frame: usize) -> (u32, u32)
```

The pixel size of the buffer a stroke on `(layer, frame)` will paint into — the existing cell's, or the
size `alloc_cell_for` would create. Pen input mapping uses this, so it must agree with allocation.

### `Project::resolved_current`
[src/doc/project.rs:304](../../../src/doc/project.rs#L304)

```rust
pub fn resolved_current(&self) -> Option<CellId>
```

The drawing showing at the active layer and frame, if any.

### `Project::ensure_active_cell`
[src/doc/project.rs:320](../../../src/doc/project.rs#L320)

```rust
pub fn ensure_active_cell(&mut self) -> CellId
```

Makes sure the active slot has a drawing to paint into and returns its id: an existing key's cell, a
held cell (painting into the hold edits the shared drawing), or a newly allocated blank key if the layer
shows nothing yet.

### `Project::ensure_cell`
[src/doc/project.rs:325](../../../src/doc/project.rs#L325)

```rust
pub fn ensure_cell(&mut self, layer: usize, frame: usize) -> CellId
```

`ensure_active_cell` for any `(layer, frame)`.

### `Project::copy_active_cell`
[src/doc/project.rs:342](../../../src/doc/project.rs#L342)

```rust
pub fn copy_active_cell(&self) -> Option<Canvas>
```

A deep copy of the drawing at the active slot (for Copy drawing). A copy rather than an id, because two
slots must never share a buffer.

### `Project::cut_active_cell`
[src/doc/project.rs:353](../../../src/doc/project.rs#L353)

```rust
pub fn cut_active_cell(&mut self) -> Option<Canvas>
```

Takes the drawing at the active slot and leaves the frame **blank**: the slot is keyed to a new empty cell
rather than turned into a hold (which would make the previous drawing appear there, as if the cut hit
the wrong frame).

### `Project::paste_cell_here`
[src/doc/project.rs:366](../../../src/doc/project.rs#L366)

```rust
pub fn paste_cell_here(&mut self, src: &Canvas) -> CellId
```

Keys a copy of `src` at the active slot, replacing what was there. If the layer's cells are a different
size, the drawing is re-centred (cropped or padded) rather than stretched.

### `Project::insert_blank_key_here`
[src/doc/project.rs:383](../../../src/doc/project.rs#L383)

```rust
pub fn insert_blank_key_here(&mut self) -> CellId
```

Puts a new empty key on the active slot, breaking any hold.

### `Project::insert_duplicate_key_here`
[src/doc/project.rs:395](../../../src/doc/project.rs#L395)

```rust
pub fn insert_duplicate_key_here(&mut self) -> CellId
```

Puts a new key on the active slot that is a copy of the drawing that was showing — to break a hold but
keep the drawing as a starting point.

### `Project::layer_cell_ids`
[src/doc/project.rs:416](../../../src/doc/project.rs#L416)

```rust
pub fn layer_cell_ids(&self, layer: usize) -> Vec<CellId>
```

Every distinct cell id a layer shows.

### `Project::expand_layer_canvas`
[src/doc/project.rs:432](../../../src/doc/project.rs#L432)

```rust
pub fn expand_layer_canvas(&mut self, layer: usize, new_w: u32, new_h: u32)
```

Resizes a layer's drawing buffers to `new_w`×`new_h`, re-padding every one of its cells with the old
pixels centred. Centring keeps the artwork exactly where it was, since layers are positioned by their
centre.

### `Project::hold_here`
[src/doc/project.rs:448](../../../src/doc/project.rs#L448)

```rust
pub fn hold_here(&mut self)
```

Deletes the key on the active slot so the previous drawing holds through it.

### `Project::add_frame`
[src/doc/project.rs:456](../../../src/doc/project.rs#L456)

```rust
pub fn add_frame(&mut self)
```

Inserts one empty frame (a hold) after the current frame on every layer, shifting keys, pins and tracker
points after it, and moves the playhead onto the new frame. The loop end follows the timeline end.

### `Project::duplicate_frame`
[src/doc/project.rs:473](../../../src/doc/project.rs#L473)

```rust
pub fn duplicate_frame(&mut self)
```

Inserts a frame after the current one on every layer that shows the same drawing (each layer's resolved
cell is keyed again), and moves the playhead onto it.

### `Project::delete_frame`
[src/doc/project.rs:488](../../../src/doc/project.rs#L488)

```rust
pub fn delete_frame(&mut self)
```

Deletes the current frame on every layer (shifting later keys back). If it is the only frame, clears it
instead: every slot becomes empty and every cell is replaced by a fresh blank canvas (new `Arc`s rather
than clearing in place, so an undo snapshot sharing the old ones stays valid).

### `Project::insert_frames_before`
[src/doc/project.rs:523](../../../src/doc/project.rs#L523)

```rust
pub fn insert_frames_before(&mut self, n: usize)
```

Inserts `n` frames before the playhead on every layer (holds of what shows before, or blank at the start).
Everything from the playhead on — drawings, camera and transform keys, pins, tracker points, the loop —
moves `n` later, and the playhead moves with its drawing.

### `Project::keys_insert_frames`
[src/doc/project.rs:546](../../../src/doc/project.rs#L546)

```rust
fn keys_insert_frames(&mut self, at: usize, n: usize)
```

Shifts camera keys and every layer's transform keys after an insert of `n` frames at `at`.

### `Project::keys_remove_frames`
[src/doc/project.rs:559](../../../src/doc/project.rs#L559)

```rust
fn keys_remove_frames(&mut self, at: usize, n: usize)
```

Same after removing frames `at..at+n` (keys on removed frames are dropped).

### `Project::whole_loop`
[src/doc/project.rs:573](../../../src/doc/project.rs#L573)

```rust
pub fn whole_loop(&self) -> bool
```

Whether the loop range is the whole timeline, as it is until one is set.

### `Project::set_loop`
[src/doc/project.rs:579](../../../src/doc/project.rs#L579)

```rust
pub fn set_loop(&mut self, start: usize, end: usize)
```

Loop frames `start..end`, cut to the timeline. With nothing left of them, the whole timeline.

### `Project::loop_insert_frames`
[src/doc/project.rs:588](../../../src/doc/project.rs#L588)

```rust
fn loop_insert_frames(&mut self, at: usize, n: usize, carry_on: bool)
```

Keep the loop range on its drawings as `n` frames go in at `at` on every layer, before the timeline grows by them: a whole-timeline loop stays whole. Frames put in right after the range's last one fall outside it, unless they `carry_on` that frame's drawing.

### `Project::loop_remove_frames`
[src/doc/project.rs:603](../../../src/doc/project.rs#L603)

```rust
fn loop_remove_frames(&mut self, at: usize, n: usize)
```

The same before `[at, at + n)` goes from every layer: what is left of the range, or the whole timeline when nothing is.

### `Project::goto`
[src/doc/project.rs:611](../../../src/doc/project.rs#L611)

```rust
pub fn goto(&mut self, frame: usize)
```

Moves the playhead to `frame`, clamped to the timeline.

### `Project::step`
[src/doc/project.rs:621](../../../src/doc/project.rs#L621)

```rust
pub fn step(&mut self, delta: isize, wrap: bool)
```

Moves the playhead by `delta` frames — wrapping around with `wrap`, otherwise stopping at the ends.

### `Project::clip_base`
[src/doc/project.rs:643](../../../src/doc/project.rs#L643)

```rust
pub fn clip_base(&self, li: usize) -> Option<usize>
```

The base layer that layer `li` is clipped to: the nearest layer below that isn't clipped itself (staying
within its group). `None` if `li` isn't clipped or has no possible base.

### `Project::key_link`
[src/doc/project.rs:661](../../../src/doc/project.rs#L661)

```rust
pub fn key_link(&self, li: usize) -> Option<usize>
```

The layer `li`'s key jumps also stop at (its `keys_from` link), if it still resolves to a valid drawing
layer.

### `Project::jumps_at`
[src/doc/project.rs:671](../../../src/doc/project.rs#L671)

```rust
pub fn jumps_at(&self, li: usize, f: usize) -> bool
```

Whether a "next/previous drawing" jump on layer `li` stops at frame `f`: one of its own drawings starts
there, or one of its linked layer's does (so a cleanup layer can follow the rough's timing).

### `Project::cell_blank`
[src/doc/project.rs:678](../../../src/doc/project.rs#L678)

```rust
pub fn cell_blank(&self, id: CellId) -> bool
```

Whether cell `id` has nothing painted on it. A missing cell counts as blank. Reads the pixels unless the cell is packed to nothing, as a fresh one is.

### `Project::is_gap_cell`
[src/doc/project.rs:684](../../../src/doc/project.rs#L684)

```rust
pub fn is_gap_cell(&self, id: CellId) -> bool
```

Whether cell `id`, keyed somewhere, makes a gap there: blank, and not a blank drawing made on purpose (`Project::blank_drawings`).

### `Project::is_gap_key`
[src/doc/project.rs:691](../../../src/doc/project.rs#L691)

```rust
pub fn is_gap_key(&self, layer: usize, frame: usize) -> bool
```

Whether `layer` has a key on `frame` that shows nothing: a gap. A gap is a blank cell keyed there — what a delete leaves — and it is empty space in the timeline: it only stops the drawing before it.

### `Project::is_drawing_key`
[src/doc/project.rs:701](../../../src/doc/project.rs#L701)

```rust
pub fn is_drawing_key(&self, layer: usize, frame: usize) -> bool
```

Whether `layer` has a key on `frame` that shows a drawing: a key, and not a gap. Key jumps stop only at these — a blank drawing made on purpose among them.

### `Project::toggle_key_link_below`
[src/doc/project.rs:711](../../../src/doc/project.rs#L711)

```rust
pub fn toggle_key_link_below(&mut self, li: usize) -> bool
```

Links layer `li`'s key jumps to the nearest drawing layer below it, or unlinks if already linked there.
`false` if there's nothing to link.

### `Project::add_cleanup_layer`
[src/doc/project.rs:726](../../../src/doc/project.rs#L726)

```rust
pub fn add_cleanup_layer(&mut self, of: usize) -> Option<usize>
```

Adds a layer directly above `of` for redrawing it cleanly: named after it, key jumps linked to it, and
made active. `None` for a group header.

### `Project::prev_key_frame`
[src/doc/project.rs:744](../../../src/doc/project.rs#L744)

```rust
pub fn prev_key_frame(&self) -> Option<usize>
```

The nearest drawing key on the active layer before the current frame (holds skipped; linked layer's keys
count). Used by the "previous drawing" shortcut.

### `Project::next_key_frame`
[src/doc/project.rs:755](../../../src/doc/project.rs#L755)

```rust
pub fn next_key_frame(&self) -> Option<usize>
```

The nearest drawing key on the active layer after the current frame.

### `Project::relink_after_insert`
[src/doc/project.rs:765](../../../src/doc/project.rs#L765)

```rust
pub(crate) fn relink_after_insert(&mut self, at: usize)
```

After inserting a layer at `at`, shifts every `lines_from` link pointing at `at` or above up by one, so
links keep pointing at the same layers.

### `Project::relink_after_remove`
[src/doc/project.rs:777](../../../src/doc/project.rs#L777)

```rust
pub fn relink_after_remove(&mut self, at: usize)
```

After removing the layer at `at`, drops links to it and shifts links above it down by one.

### `Project::relink`
[src/doc/project.rs:789](../../../src/doc/project.rs#L789)

```rust
pub(crate) fn relink(&mut self, to_new: impl Fn(usize) -> usize)
```

After any reorder, remaps every `lines_from` link through `to_new(old_index)`.

### `Project::add_layer`
[src/doc/project.rs:797](../../../src/doc/project.rs#L797)

```rust
pub fn add_layer(&mut self)
```

Adds a new full-length layer named "Layer N" at the top of the stack and selects it.

### `Project::add_layer_above_active`
[src/doc/project.rs:807](../../../src/doc/project.rs#L807)

```rust
pub fn add_layer_above_active(&mut self) -> usize
```

Adds a new full-length layer directly above the active one, selects it, and returns its index.

### `Project::duplicate_layer`
[src/doc/project.rs:824](../../../src/doc/project.rs#L824)

```rust
pub fn duplicate_layer(&mut self, li: usize) -> usize
```

Copy layer `li` to just above it, as the active layer, named "… copy". Its drawings are copied, since a drawing is never shared between layers, but share pixels until one is drawn on; keys that share a drawing on `li` share one copy. Returns the copy's index.

### `Project::move_layer`
[src/doc/project.rs:850](../../../src/doc/project.rs#L850)

```rust
pub fn move_layer(&mut self, from: usize, to: usize)
```

Moves layer `from` to index `to` (the others close up), keeping links valid, and selects it.

### `Project::ensure_frame_count`
[src/doc/project.rs:875](../../../src/doc/project.rs#L875)

```rust
pub fn ensure_frame_count(&mut self, n: usize)
```

Grows the timeline to at least `n` frames, padding every layer with holds.

### `Project::add_layer_below_active`
[src/doc/project.rs:894](../../../src/doc/project.rs#L894)

```rust
pub fn add_layer_below_active(&mut self, name: impl Into<String>) -> usize
```

Adds a new layer directly below the active one; the active layer stays selected (its index shifts up).

### `Project::add_background_layer`
[src/doc/project.rs:912](../../../src/doc/project.rs#L912)

```rust
pub fn add_background_layer(&mut self, name: impl Into<String>) -> usize
```

Adds a new layer at the very bottom (index 0) — a background; the active layer stays selected.

### `Project::delete_layer`
[src/doc/project.rs:921](../../../src/doc/project.rs#L921)

```rust
pub fn delete_layer(&mut self)
```

Deletes the active layer (never the last one), fixes links, and keeps the selection in range.

### `Project::block_at`
[src/doc/project.rs:949](../../../src/doc/project.rs#L949)

```rust
pub fn block_at(&self, layer: usize, frame: usize) -> Option<Block>
```

The drawing showing on `frame` on `layer`, with the frames it holds for, as a `Block`; `None` before the
layer's first key.

### `Project::blocks`
[src/doc/project.rs:962](../../../src/doc/project.rs#L962)

```rust
pub fn blocks(&self, layer: usize) -> Vec<Block>
```

Every drawing (block) on `layer`, in timeline order.

### `Project::settle_length`
[src/doc/project.rs:980](../../../src/doc/project.rs#L980)

```rust
fn settle_length(&mut self, need: usize)
```

Grows the timeline to `need` frames, padding only layers shorter than that.

### `Project::insert_layer_frames_at`
[src/doc/project.rs:1006](../../../src/doc/project.rs#L1006)

```rust
pub fn insert_layer_frames_at(&mut self, layers: &[usize], at: usize, n: usize, fill: NewFrames)
```

Insert `n` frames at `at` on `layers` only — what showed from `at` on slides `n` frames later on each, its transform keys with it — and grow the timeline by `n`, so nothing is pushed off its end and no layer's last drawing is cut short. Other layers keep their frames and hold their last drawing through the new end. The camera and the grids are the whole scene's and stay put; `Project::insert_frames_before` and `Project::add_frame` move them, for an insert on every layer.

`fill` says what the new frames show (see `NewFrames`). Group rows are skipped. The playhead is left where it is, for the caller to place.

### `Project::grow_by`
[src/doc/project.rs:1035](../../../src/doc/project.rs#L1035)

```rust
pub(crate) fn grow_by(&mut self, n: usize)
```

Lengthen the timeline by `n`, every layer shorter than that holding its last drawing to the new end. A loop over the whole timeline stays whole; a shorter one stays where it was.

### `Project::remove_layer_frames_at`
[src/doc/project.rs:1060](../../../src/doc/project.rs#L1060)

```rust
pub fn remove_layer_frames_at(&mut self, layers: &[usize], at: usize, n: usize)
```

Remove `n` frames starting at `at` from `layers` only — see `Project::remove_layer_frames`. The timeline keeps its length.

### `Project::empty_frames`
[src/doc/project.rs:1089](../../../src/doc/project.rs#L1089)

```rust
pub fn empty_frames(&mut self, layer: usize, range: std::ops::Range<usize>)
```

Make `range` of `layer` show nothing — a gap — and move nothing else. Its end should be a key or the layer's end: what showed from there on is left as it was.

Emptiness is never doubled up: right after other empty frames (or at the layer's start) the range simply joins them, and a gap right after it joins it. Otherwise it gets a fresh blank of its own, never one shared with another gap — painting into a shared blank would paint every place it shows.

### `Project::empty_from`
[src/doc/project.rs:1109](../../../src/doc/project.rs#L1109)

```rust
pub fn empty_from(&mut self, layer: usize, frame: usize)
```

Empty the drawing showing on `frame` of `layer` from `frame` to the end of its hold — the whole drawing when `frame` is its key. See `Project::empty_frames`.

### `Project::trim_empty_end`
[src/doc/project.rs:1130](../../../src/doc/project.rs#L1130)

```rust
pub fn trim_empty_end(&mut self) -> usize
```

Cut the frames at the timeline's end where nothing shows on any layer and no camera or transform key sits — but never below one frame. Returns how many frames went.

The perspective grids' keys don't hold the end: the longest layer does. Keys past it stay where they are, for when the timeline grows back.

A layer reaches the end when its last drawing holds open to it, so nothing is cut then; it stops sooner only on a gap, or with no key at all. A blank drawing made on purpose is a drawing here too. For after an edit that can shorten what shows — a move, delete, retime — so the length follows the drawings; never after an add, which would grow the end only to lose it again.

### `Project::tidy_gaps`
[src/doc/project.rs:1170](../../../src/doc/project.rs#L1170)

```rust
pub fn tidy_gaps(&mut self, layer: usize)
```

Merge emptiness on `layer`: a gap key with nothing showing before it — at the layer's start, or right after another gap — is dropped, its frames joining the empty ones before. Nothing that shows changes.

### `Project::insert_inbetweens`
[src/doc/project.rs:1207](../../../src/doc/project.rs#L1207)

```rust
pub fn insert_inbetweens(&mut self, layers: &[usize], frame: usize) -> Vec<(usize, usize)>
```

A new blank drawing on each of `layers`, in the middle of the gap between the drawing showing on `frame` there (A) and the next one (B), for drawing the in-between over onion skin. Returns `(layer, frame)` for each drawing made.

The middle rounds down: A on 1 and B on 6 (5 frames apart) puts it on 3, A keeping 1–2 and the new drawing 3–5. Nothing moves when there is room. When A and B sit on neighbouring frames there is none, so A holds one frame longer first — B and everything after it on that layer slide a frame later — and the new drawing takes that frame. Frames added that way grow the timeline, by one however many layers slid, as every frame insert on some layers does (`Project::insert_layer_frames_at`).

A layer is skipped, unchanged, when it is a group's row, or `frame` is before its first drawing or on its last: there is no B to go between.

### `Project::remove_layer_frames`
[src/doc/project.rs:1247](../../../src/doc/project.rs#L1247)

```rust
pub fn remove_layer_frames(&mut self, layer: usize, at: usize, n: usize)
```

Removes `n` frames from one layer at `at`: later drawings slide left and the last drawing holds longer to
fill the end.

### `Project::retime_block`
[src/doc/project.rs:1255](../../../src/doc/project.rs#L1255)

```rust
pub fn retime_block(&mut self, b: Block, new_len: usize)
```

Changes how long drawing `b` holds to `new_len` frames (at least 1), sliding later drawings.

### `Project::set_timing`
[src/doc/project.rs:1283](../../../src/doc/project.rs#L1283)

```rust
pub fn set_timing(&mut self, starts: &[(usize, usize)], n: usize) -> Vec<(usize, usize)>
```

Gives every drawing keyed at `starts` a hold of `n` frames ("on twos", "on threes"…). Works left to right
with a running shift, because retiming one drawing moves every later one. Returns the new starts.

### `Project::reverse_runs`
[src/doc/project.rs:1324](../../../src/doc/project.rs#L1324)

```rust
pub fn reverse_runs(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)>
```

Reverse: each run of selected drawings plays backwards — in reverse order, each keeping its own length. Nothing else moves.

### `Project::swing_runs`
[src/doc/project.rs:1334](../../../src/doc/project.rs#L1334)

```rust
pub fn swing_runs(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)>
```

Swing: each run plays forward, then back to where it started — `A B C D` becomes `A B C D C B A`. Only the turn (`D`) is not played twice. The way back ends on the first drawing, so layers swung together come back in step even when their first drawings hold for different lengths (a layer whose first drawing holds 7 frames, swung beside layers on twos, used to run out 5 frames early and leave its last copy holding). The drawings on the way back are copies, each keeping its hold.

### `Project::repeat_runs`
[src/doc/project.rs:1346](../../../src/doc/project.rs#L1346)

```rust
pub fn repeat_runs(&mut self, starts: &[(usize, usize)], times: usize) -> Vec<(usize, usize)>
```

Repeat: each run `times` times over in all, back to back; the repeats are copies.

### `Project::stretch_runs`
[src/doc/project.rs:1358](../../../src/doc/project.rs#L1358)

```rust
pub fn stretch_runs(&mut self, starts: &[(usize, usize)], target: impl Fn(usize) -> usize) -> Vec<(usize, usize)>
```

Time-stretch: each run's drawings share out the length `target` gives for it (asked with the run's current length), in proportion to how long each held — see `stretch_lengths`. Never shorter than a frame per drawing.

### `Project::rework_runs`
[src/doc/project.rs:1379](../../../src/doc/project.rs#L1379)

```rust
fn rework_runs(
    &mut self,
    starts: &[(usize, usize)],
    mut plan: impl FnMut(&[(CellId, usize)]) -> Vec<(CellId, usize, bool)>,
) -> Vec<(usize, usize)>
```

The selected drawings at `starts` (layer, key frame), taken a run at a time — drawings that follow each other on one layer with nothing unselected between — and laid out again as `plan` says: drawing, frames to hold, and whether it has to be a copy. Returns where every drawing of the new runs starts, to select.

The timeline follows the rule every frame edit does: a layer's net gain grows it (the largest gain, across layers), a loss keeps the length, the last drawing holding on. Later drawings and the layer's transform keys slide by what the run gained or lost. A run that held to the end and now ends sooner is stopped with a blank, as a shortened last drawing is. Copies share pixels until one is drawn on.

### `Project::copy_cell`
[src/doc/project.rs:1440](../../../src/doc/project.rs#L1440)

```rust
fn copy_cell(&mut self, id: CellId) -> CellId
```

A new cell id with `id`'s pixels — shared until one of them is drawn on, as `insert_duplicate_key_here` does.

### `Project::set_drawing`
[src/doc/project.rs:1455](../../../src/doc/project.rs#L1455)

```rust
pub fn set_drawing(&mut self, layer: usize, frame: usize, id: CellId) -> bool
```

Show drawing `id` from `frame` on layer `layer`: the key there points at it, or a new key there does. The drawing is shared, not copied — drawing on it changes every key that shows it. Only one of the layer's own drawings: a drawing is never shared between layers. Returns whether anything changed.

### `Project::keys_showing`
[src/doc/project.rs:1470](../../../src/doc/project.rs#L1470)

```rust
pub fn keys_showing(&self, layer: usize, id: CellId) -> usize
```

How many keys on layer `layer` show drawing `id`.

### `Project::unlink_keys`
[src/doc/project.rs:1478](../../../src/doc/project.rs#L1478)

```rust
pub fn unlink_keys(&mut self, starts: &[(usize, usize)]) -> Vec<(usize, usize)>
```

Give each drawing keyed at `starts` a drawing of its own where it shares one with another key: a copy, sharing pixels until drawn on. Of keys sharing a drawing that are all picked, the last keeps the original. Returns the keys, which stay where they are.

### `Project::clear_blocks`
[src/doc/project.rs:1501](../../../src/doc/project.rs#L1501)

```rust
pub fn clear_blocks(&mut self, starts: &[(usize, usize)])
```

Deletes the drawings keyed at `starts`, leaving blank frames (each run of adjacent ones becomes one new
blank key); nothing else moves. Returns the blank runs' starts.

### `Project::close_blocks`
[src/doc/project.rs:1520](../../../src/doc/project.rs#L1520)

```rust
pub fn close_blocks(&mut self, starts: &[(usize, usize)])
```

Deletes the drawings keyed at `starts` and closes the gap: later drawings slide left.

### `Project::drop_allowed`
[src/doc/project.rs:1548](../../../src/doc/project.rs#L1548)

```rust
pub fn drop_allowed(&self, src: usize, dst: usize, copy: bool) -> bool
```

Whether a timeline drag from layer `src` to `dst` may land: never onto (or out of, for a move) a locked or
reference layer.

### `Project::blocks_keyed_at`
[src/doc/project.rs:1554](../../../src/doc/project.rs#L1554)

```rust
pub fn blocks_keyed_at(&self, starts: &[(usize, usize)]) -> Vec<Block>
```

The blocks whose keys are exactly at `starts`.

### `Project::can_move_blocks`
[src/doc/project.rs:1565](../../../src/doc/project.rs#L1565)

```rust
pub fn can_move_blocks(&self, starts: &[(usize, usize)], dl: isize, df: isize, copy: bool) -> bool
```

Whether `move_blocks` would do anything: the drag goes somewhere, the layers involved exist and may be
edited, and everything lands within the timeline (or just past its end, which extends it).

### `Project::move_blocks`
[src/doc/project.rs:1590](../../../src/doc/project.rs#L1590)

```rust
pub fn move_blocks(
    &mut self,
    starts: &[(usize, usize)],
    dl: isize,
    df: isize,
    copy: bool,
) -> Option<Vec<(usize, usize)>>
```

Moves (or copies) every drawing keyed at `starts` by `dl` layers and `df` frames, using `ripple_move`'s
"nothing overwritten" rules. Returns where they landed, or `None` (nothing changed) if not allowed.

## Free functions

### `block_keyed_on`
[src/doc/project.rs:1665](../../../src/doc/project.rs#L1665)

```rust
fn block_keyed_on(l: &Layer, layer: usize, fc: usize, start: usize) -> Option<Block>
```

The block keyed exactly on frame `start` of a layer, if there is one.

### `ripple_move`
[src/doc/project.rs:1695](../../../src/doc/project.rs#L1695)

```rust
pub fn ripple_move(
    layers: &mut [Layer],
    fc: usize,
    starts: &[(usize, usize)],
    dl: isize,
    df: isize,
    copy: bool,
    mut cell: impl FnMut(CellReq) -> CellId,
) -> (usize, Vec<(usize, usize)>)
```

The magnetic timeline drag. For each layer: the selected drawings are lifted out and (unless copying)
the gaps close up; they then land on layer `+dl`, back to back in their order, the first at its old start
`+df`, and the drawings already there slide right to make room. Nothing is overwritten or lost. It asks
its caller for cells through `cell` (a blank to stop a drawing that landed on empty frames, or a moved
drawing that must be cloned). Returns the timeline length needed and where the drawings landed.

**Example.**
```text
before:  A A B B C C        drag B one frame right
after:   A A A B B C C      B lands at frame 3; A holds one more frame; C slides right
```

## `impl Block`

### `Block::span`
[src/doc/project.rs:1824](../../../src/doc/project.rs#L1824)

```rust
pub fn span(&self, frame_count: usize) -> Range<usize>
```

The frame range a block covers (`start..start+len`, or to the end of the timeline for the last drawing).

## Free functions

### `runs_of`
[src/doc/project.rs:1831](../../../src/doc/project.rs#L1831)

```rust
fn runs_of(l: &Layer, layer: usize, starts: &[(usize, usize)]) -> Vec<Vec<Block>>
```

The selected drawings of `layer` (its frames in `starts`), grouped into runs: drawings that follow one another with no unselected drawing between.

### `stretch_lengths`
[src/doc/project.rs:1855](../../../src/doc/project.rs#L1855)

```rust
pub fn stretch_lengths(lens: &[usize], target: usize) -> Vec<usize>
```

Share `target` frames out among drawings that held `lens` frames, in proportion, each at least one — so a run on twos stretched by half goes onto threes. Rounding goes to the largest remainders first, the earlier drawing winning a tie, and the lengths always add up to `target` (or to one frame each, when `target` is fewer than the drawings).

### `distinct_layers`
[src/doc/project.rs:1885](../../../src/doc/project.rs#L1885)

```rust
fn distinct_layers(starts: &[(usize, usize)]) -> Vec<usize>
```

Each layer index mentioned in `starts`, once, in order.

### `layer_insert`
[src/doc/project.rs:1895](../../../src/doc/project.rs#L1895)

```rust
pub fn layer_insert(l: &mut Layer, after: usize, n: usize)
```

Inserts `n` holds after frame `after` on one layer (tracker points kept in step).

### `layer_insert_at`
[src/doc/project.rs:1901](../../../src/doc/project.rs#L1901)

```rust
pub fn layer_insert_at(l: &mut Layer, at: usize, n: usize)
```

Inserts `n` holds at frame `at` (before whatever is there) — the version that can reach frame 0.

### `layer_remove`
[src/doc/project.rs:1913](../../../src/doc/project.rs#L1913)

```rust
pub fn layer_remove(l: &mut Layer, at: usize, n: usize)
```

Removes frames `at..at+n` from one layer and pads the end with holds. If the cut removed the key of a
drawing that continues past it, that drawing is re-keyed at `at` so the next frame shows what it showed
before.

### `layer_fit`
[src/doc/project.rs:1938](../../../src/doc/project.rs#L1938)

```rust
pub fn layer_fit(l: &mut Layer, min_len: usize) -> usize
```

Trims or pads a layer to the timeline length (or longer, if a key was pushed past the end). Returns the
timeline length required.

### `layer_retime`
[src/doc/project.rs:1965](../../../src/doc/project.rs#L1965)

```rust
pub fn layer_retime(
    l: &mut Layer,
    frame_count: usize,
    b: Block,
    new_len: usize,
    gap_after: bool,
    blank: impl FnOnce() -> CellId,
) -> isize
```

`retime_block` for one layer, with `blank` supplying a fresh blank cell when a last drawing is cut short.
Public so the timeline can preview a retime on a copy of the layer.

### `retime_into_gap`
[src/doc/project.rs:1999](../../../src/doc/project.rs#L1999)

```rust
fn retime_into_gap(l: &mut Layer, frame_count: usize, start: usize, old: usize, new_len: usize) -> isize
```

`layer_retime` for a drawing on `start`, `old` frames long, with a gap keyed right after it.

### `recenter`
[src/doc/project.rs:2026](../../../src/doc/project.rs#L2026)

```rust
pub fn recenter(src: &Canvas, new_w: u32, new_h: u32) -> Canvas
```

Copies `src` into a new `new_w`×`new_h` canvas with its content centred; content that doesn't fit is
cropped.

## Tests

### `mod tests`

Run with `cargo test doc::project::tests` · 81 tests

| Test | What it checks |
|---|---|
| [`a_clone_shares_cells_until_one_is_written`](../../../src/doc/project.rs#L2035) | A clone shares cells until one is written. |
| [`a_duplicated_key_shares_its_drawing_until_drawn_on`](../../../src/doc/project.rs#L2045) | A duplicated key shares its drawing until drawn on. |
| [`compacting_drops_unshown_cells_and_renumbers_the_rest`](../../../src/doc/project.rs#L2056) | Compacting drops unshown cells and renumbers the rest. |
| [`step_wraps_at_both_ends_when_looping`](../../../src/doc/project.rs#L2079) | Step wraps at both ends when looping. |
| [`step_clamps_at_both_ends_when_not_looping`](../../../src/doc/project.rs#L2092) | Step clamps at both ends when not looping. |
| [`a_camera_key_moves_with_its_ease_and_takes_the_place_of_one_it_lands_on`](../../../src/doc/project.rs#L2106) | A camera key moves with its ease and takes the place of one it lands on. |
| [`the_smooth_path_is_only_taken_when_asked_for`](../../../src/doc/project.rs#L2145) | The smooth path is an option of the session: off, every frame is what the keys have always given; on, the frames between three keys curve. |
| [`a_held_camera_stays_on_the_canvas_on_every_frame`](../../../src/doc/project.rs#L2173) | With the camera held on the canvas, a key that left it — and every frame tweened towards one — comes back inside; with it off, they are exactly what the keys say. |
| [`keep_inside_starts_on_unless_the_camera_already_leaves_the_canvas`](../../../src/doc/project.rs#L2198) | Keep inside canvas starts on for a camera that stays on the canvas, and off for one keyed past its edge — on a key, or only between two. |
| [`recenter_grows_symmetrically`](../../../src/doc/project.rs#L2231) | A symmetric grow leaves the old pixels centered, which is what keeps a layer visually still (its transform is defined about the cell center). |
| [`a_new_layer_goes_just_above_the_selected_one`](../../../src/doc/project.rs#L2264) | A new layer goes just above the selected one. |
| [`moving_a_layer_closes_up_behind_it_and_keeps_links`](../../../src/doc/project.rs#L2281) | Moving a layer closes up behind it and keeps links. |
| [`draw_cell_size_matches_what_alloc_will_create`](../../../src/doc/project.rs#L2304) | Input mapping sizes an unkeyed slot by the layer's own cell size, not the frame size — otherwise the first stroke on a fresh oversized layer is mapped for one buffer and painted into a bigger one. |
| [`recenter_shrinks_by_cropping`](../../../src/doc/project.rs#L2324) | Shrinking crops around the center rather than panicking on the copy. |
| [`expanded_layer_allocates_bigger_cells`](../../../src/doc/project.rs#L2339) | New cells on an expanded layer come out at the layer's size, not the project's — otherwise the next key would silently shrink back. |
| [`cut_blanks_the_slot_without_disturbing_the_grid`](../../../src/doc/project.rs#L2351) | Cut must not shorten this layer or touch any other: every layer's `exposures` stays `frame_count` long, which the whole timeline assumes. |
| [`pasted_drawings_are_independent_copies`](../../../src/doc/project.rs#L2373) | Pasted drawings are independent copies. |
| [`pasting_into_a_differently_sized_layer_recentres`](../../../src/doc/project.rs#L2391) | Pasting into a differently sized layer recentres. |
| [`key_jump_skips_holds`](../../../src/doc/project.rs#L2425) | The point of the feature: from a held frame the jump reaches the bracketing drawings, not the neighbouring repeats. |
| [`key_jump_is_strict_about_the_current_frame`](../../../src/doc/project.rs#L2435) | Strictly before / after: sitting on a key must still move off it, otherwise the button would be a no-op wherever it matters most. |
| [`key_jump_clamps_at_both_ends`](../../../src/doc/project.rs#L2444) | Clamping, not wrapping — `None` is what greys the button out. |
| [`camera_key_jump_is_strict_and_clamps`](../../../src/doc/project.rs#L2467) | Camera key jump is strict and clamps. |
| [`camera_key_jump_ignores_keys_past_the_end`](../../../src/doc/project.rs#L2480) | A key past the last frame isn't somewhere the jump can land, so the button greys out instead of doing nothing. |
| [`key_jump_on_an_untouched_layer_finds_nothing`](../../../src/doc/project.rs#L2491) | The jump reads the *active* layer only. A fresh `Project` keys its first layer on frame 0, so this needs a second, untouched one. |
| [`a_linked_layer_jumps_through_its_own_and_the_linked_drawings`](../../../src/doc/project.rs#L2511) | The cleanup case: a layer linked to the rough under it stops at the rough's drawings and at its own, and nowhere else. |
| [`a_broken_key_link_is_ignored`](../../../src/doc/project.rs#L2539) | A link that can't resolve is no link: its target deleted, itself, or a group header. |
| [`a_block_is_a_key_and_its_hold`](../../../src/doc/project.rs#L2607) | A block is a key and its hold. |
| [`inserting_frames_slides_only_that_layer`](../../../src/doc/project.rs#L2621) | Frames inserted on one layer slide only its drawings; the timeline grows by as many, and the other layers hold their last drawing to the new end. |
| [`a_key_pushed_off_the_end_grows_every_layer`](../../../src/doc/project.rs#L2633) | A key pushed off the end grows every layer. |
| [`removing_frames_keeps_what_showed_after_the_cut`](../../../src/doc/project.rs#L2643) | Removing frames keeps what showed after the cut. |
| [`retiming_a_drawing_slides_the_ones_after_it`](../../../src/doc/project.rs#L2662) | Lengthening a drawing slides the later ones and grows the timeline by as much; shortening it slides them back and keeps the length. |
| [`retiming_moves_the_layers_transform_keys_with_its_drawings`](../../../src/doc/project.rs#L2674) | A retime moves the layer's transform keys along with the drawings after it, both ways. |
| [`set_timing_grows_by_the_largest_net_gain`](../../../src/doc/project.rs#L2687) | Timing follows each layer's net change: one drawing longer and one shorter by as much leaves the length; across layers the largest gain counts, once. |
| [`retiming_the_last_drawing_stops_it_or_grows_the_timeline`](../../../src/doc/project.rs#L2712) | Retiming the last drawing stops it or grows the timeline. |
| [`set_timing_puts_a_run_on_twos`](../../../src/doc/project.rs#L2727) | Set timing puts a run on twos. |
| [`reverse_plays_a_run_backwards_each_drawing_keeping_its_length`](../../../src/doc/project.rs#L2740) | Reverse plays a run backwards each drawing keeping its length. |
| [`swing_goes_back_to_the_first_drawing`](../../../src/doc/project.rs#L2751) | Swing goes back to the first drawing. |
| [`layers_swung_together_come_back_in_step`](../../../src/doc/project.rs#L2780) | Layers swung together come back in step. |
| [`repeat_lays_the_run_down_again_as_copies`](../../../src/doc/project.rs#L2802) | Repeat lays the run down again as copies. |
| [`stretch_shares_the_new_length_out_in_proportion`](../../../src/doc/project.rs#L2815) | Stretch shares the new length out in proportion. |
| [`a_shortened_run_that_held_to_the_end_is_stopped`](../../../src/doc/project.rs#L2830) | A shortened run that held to the end is stopped. |
| [`a_gap_in_the_selection_splits_it_into_runs`](../../../src/doc/project.rs#L2839) | A gap in the selection splits it into runs. |
| [`range_ops_follow_the_timeline_rule_across_layers`](../../../src/doc/project.rs#L2849) | Range ops follow the timeline rule across layers. |
| [`stretch_lengths_add_up_and_keep_a_frame_each`](../../../src/doc/project.rs#L2867) | Stretch lengths add up and keep a frame each. |
| [`a_key_can_show_another_of_its_layers_drawings`](../../../src/doc/project.rs#L2883) | A key can show another of its layers drawings. |
| [`a_drawing_is_never_shared_with_another_layer`](../../../src/doc/project.rs#L2898) | A drawing is never shared with another layer. |
| [`unlinking_gives_each_picked_key_its_own_drawing`](../../../src/doc/project.rs#L2908) | Unlinking gives each picked key its own drawing. |
| [`clearing_leaves_empty_frames_and_moves_nothing`](../../../src/doc/project.rs#L2932) | Clearing leaves empty frames and moves nothing. |
| [`gaps_merge_with_the_emptiness_around_them`](../../../src/doc/project.rs#L2949) | Emptiness never doubles up: a gap next to a gap is one gap, and nothing at a layer's start needs a key to say so. |
| [`deleting_the_last_drawing_empties_to_the_end`](../../../src/doc/project.rs#L2969) | Deleting the last drawing empties to the end. |
| [`emptying_from_a_held_frame_keeps_the_frames_before`](../../../src/doc/project.rs#L2979) | From a held frame: the drawing keeps what came before it. |
| [`closing_between_two_gaps_leaves_one`](../../../src/doc/project.rs#L2995) | Closing between two gaps leaves one. |
| [`retiming_into_a_gap_uses_it_up_first`](../../../src/doc/project.rs#L3007) | A drawing's edge moves into a gap and back out of it; the drawings after the gap stay put until it is used up. |
| [`set_timing_uses_a_gap_up_first_too`](../../../src/doc/project.rs#L3043) | Set timing uses a gap up first too. |
| [`a_blank_key_made_on_purpose_is_a_drawing_not_a_gap`](../../../src/doc/project.rs#L3056) | Insert blank key makes a blank drawing to draw on, not a gap: key jumps stop at it and emptying beside it leaves it alone, through a compaction too. A cut, like a delete, leaves a gap. |
| [`frame_edits_keep_the_loop_on_its_drawings`](../../../src/doc/project.rs#L3077) | A loop over part of the timeline stays on its drawings through every frame edit; one over all of it stays whole. |
| [`trimming_cuts_the_empty_end_to_the_furthest_layer`](../../../src/doc/project.rs#L3124) | The empty end goes: down to where the furthest layer stops showing anything, with the loop following a whole-timeline loop. |
| [`trimming_stops_at_keys_and_never_empties_the_timeline`](../../../src/doc/project.rs#L3142) | Keys past the drawings keep their frames: the camera's and a layer's transform keys. |
| [`key_jumps_pass_over_gaps`](../../../src/doc/project.rs#L3166) | Key jumps pass over gaps. |
| [`closing_the_gap_slides_later_drawings_up`](../../../src/doc/project.rs#L3176) | Closing the gap slides later drawings up. |
| [`moving_within_a_layer_closes_the_gap_and_leaves_no_blank`](../../../src/doc/project.rs#L3201) | Moving within a layer closes the gap and leaves no blank. |
| [`dragging_onto_the_next_drawing_swaps_them`](../../../src/doc/project.rs#L3213) | Dragging onto the next drawing swaps them. |
| [`landing_in_a_hold_splits_it`](../../../src/doc/project.rs#L3224) | A copy dropped into another layer's hold splits it: the held drawing picks up again after it, and the timeline grows so that drawing keeps all its frames. |
| [`a_drawing_moved_into_an_earlier_hold_splits_it`](../../../src/doc/project.rs#L3241) | A drawing moved into an earlier hold splits it. |
| [`moving_to_an_empty_layer_hands_the_buffer_over_and_stops_it`](../../../src/doc/project.rs#L3251) | Moving to an empty layer hands the buffer over and stops it with a blank; the target gained frames, so the timeline grows, and the source closes up and keeps its length. |
| [`a_cross_layer_move_copies_when_it_has_to`](../../../src/doc/project.rs#L3266) | A cross layer move copies when it has to. |
| [`a_last_drawing_moved_to_another_layer_keeps_its_length`](../../../src/doc/project.rs#L3287) | A last drawing moved to the front of another layer keeps its length, and that layer's own drawing keeps all its frames behind it as the timeline grows. |
| [`a_last_drawing_moved_left_splits_the_hold_it_lands_in`](../../../src/doc/project.rs#L3300) | A last drawing moved left splits the hold it lands in. |
| [`the_last_drawings_hold_does_not_pick_up_past_the_end`](../../../src/doc/project.rs#L3310) | A move along one layer gains nothing, so a drop into the last drawing's hold near the end doesn't pick it up again past the end, and the timeline keeps its length. |
| [`moving_a_run_lands_it_back_to_back_in_either_direction`](../../../src/doc/project.rs#L3319) | Moving a run lands it back to back in either direction. |
| [`scattered_drawings_land_together_in_order`](../../../src/doc/project.rs#L3333) | Scattered drawings land together in order. |
| [`a_drawing_on_the_last_step_is_pushed_along_never_erased`](../../../src/doc/project.rs#L3345) | The reported bug: with a drawing on the last step, copying and moving drawings in front of it erased it instead of pushing it along. |
| [`dropping_just_past_the_end_appends`](../../../src/doc/project.rs#L3370) | Dropping just past the end appends. |
| [`moving_a_rectangle_down_a_layer_moves_the_lower_row_first`](../../../src/doc/project.rs#L3379) | Moving a rectangle down a layer moves the lower row first. |
| [`locked_layers_are_never_edited_by_a_drag`](../../../src/doc/project.rs#L3396) | Locked layers are never edited by a drag. |
| [`pins_follow_their_drawings_through_frame_inserts`](../../../src/doc/project.rs#L3426) | Pins follow their drawings through frame inserts. |
| [`a_pin_on_a_removed_frame_goes_with_it`](../../../src/doc/project.rs#L3442) | A pin on a removed frame goes with it. |
| [`inserting_before_the_first_frame_slides_every_layer_and_key`](../../../src/doc/project.rs#L3467) | Frames inserted before the first one go in on every layer, blank: every drawing slides, every key with it, and the playhead stays on the drawing it was on. |
| [`inserting_before_mid_timeline_holds_what_showed_before`](../../../src/doc/project.rs#L3491) | Mid-timeline, what showed before the playhead holds over the new frames, and a shorter loop stays on its drawings. |
| [`frame_ops_move_camera_and_transform_keys_too`](../../../src/doc/project.rs#L3506) | Adding, duplicating and deleting frames on every layer move the camera's and the layers' transform keys with the drawings; a key on a deleted frame goes with it. |
| [`padding_the_timeline_leaves_pins_alone`](../../../src/doc/project.rs#L3524) | Padding the timeline leaves pins alone. |

**Test helpers** (used only by the tests above):

- [`names`](../../../src/doc/project.rs#L2244) — Names.
- [`abc`](../../../src/doc/project.rs#L2249) — Three layers named A (bottom), B, C (top); C's fills read B's lines.
- [`keyed_on_fours`](../../../src/doc/project.rs#L2406) — Keys on 0 / 4 / 8 of an 11-frame layer — the shape the jump buttons navigate.
- [`drawn_on`](../../../src/doc/project.rs#L2418) — Put a mark on cell `id`, so it is a drawing and not a gap.
- [`camera_keyed`](../../../src/doc/project.rs#L2457) — Camera keys on 2 and 7 of a 10-frame timeline, plus one left past the end the way a frame delete leaves it.
- [`key`](../../../src/doc/project.rs#L2557) — Key a fresh drawing on (`layer`, `f`) whose first byte is `mark`, so a test can tell which drawing shows where after it has moved.
- [`sheet`](../../../src/doc/project.rs#L2569) — One layer, `frames` long, with a drawing keyed on each of `keys`, marked with its key frame + 1.
- [`key_frames`](../../../src/doc/project.rs#L2579) — Key frames.
- [`row`](../../../src/doc/project.rs#L2584) — The mark of the drawing showing on every frame; 0 for nothing or blank.
- [`assert_sound`](../../../src/doc/project.rs#L2592) — What the whole timeline assumes: every layer exactly as long as the timeline, and no cell shown on two layers.
- [`mv`](../../../src/doc/project.rs#L3194) — Move (or copy) the drawing keyed on `from` so it starts on (`to_layer`, `to_frame`).
- [`pin_frames`](../../../src/doc/project.rs#L3407) — Pin frames.
- [`pinned`](../../../src/doc/project.rs#L3411) — Pinned.
- [`cam_key`](../../../src/doc/project.rs#L3451) — Cam key.
- [`cam_frames`](../../../src/doc/project.rs#L3459) — Cam frames.

### `mod inbetween_tests`

Run with `cargo test doc::project::inbetween_tests` · 11 tests

| Test | What it checks |
|---|---|
| [`the_in_between_goes_in_the_middle_of_the_gap`](../../../src/doc/project.rs#L3560) | The in between goes in the middle of the gap. |
| [`from_inside_a_hold_it_still_goes_between_its_drawing_and_the_next`](../../../src/doc/project.rs#L3574) | From inside a hold it still goes between its drawing and the next. |
| [`on_twos_it_takes_the_frame_between`](../../../src/doc/project.rs#L3583) | On twos it takes the frame between. |
| [`neighbouring_drawings_make_room_by_sliding`](../../../src/doc/project.rs#L3590) | Neighbouring drawings make room by sliding. |
| [`nothing_to_go_between_changes_nothing`](../../../src/doc/project.rs#L3600) | Nothing to go between changes nothing. |
| [`inserting_before_on_some_layers_leaves_the_rest`](../../../src/doc/project.rs#L3611) | Inserting before on some layers leaves the rest. |
| [`inserting_before_frame_one_leaves_blank_frames`](../../../src/doc/project.rs#L3629) | Inserting before frame one leaves blank frames. |
| [`a_duplicate_shows_the_drawing_before_it_again`](../../../src/doc/project.rs#L3637) | A duplicate shows the drawing before it again. |
| [`removing_frames_on_some_layers_keeps_the_length_and_moves_their_keys`](../../../src/doc/project.rs#L3647) | Removing frames on some layers keeps the length and moves their keys. |
| [`deleting_from_a_layer_s_last_drawing_shortens_it`](../../../src/doc/project.rs#L3663) | A delete inside a layer's last drawing takes time from it: it ends that much sooner, a gap after it, rather than refilling to the end. Mid-shot, the last drawing slides up and holds longer, as before. |
| [`in_betweens_on_several_layers_grow_the_timeline_once`](../../../src/doc/project.rs#L3694) | In betweens on several layers grow the timeline once. |

**Test helpers** (used only by the tests above):

- [`keyed`](../../../src/doc/project.rs#L3537) — `layers` layers over `frames` frames, each keyed on `keys`.
- [`keys`](../../../src/doc/project.rs#L3555) — Keys.

### `mod range_probe`

Run with `cargo test doc::project::range_probe` · 1 tests

| Test | What it checks |
|---|---|
| [`probe_range_ops`](../../../src/doc/project.rs#L3837) | Probe range ops. |

**Test helpers** (used only by the tests above):

- [`seq`](../../../src/doc/project.rs#L3720) — Each drawing on the layer in order: (cell, frames it shows).
- [`canon`](../../../src/doc/project.rs#L3738) — Which of `base`'s drawings on layer `l` has `id`'s pixels (by index), or BLANK.
- [`fmt`](../../../src/doc/project.rs#L3746) — Fmt.
- [`check`](../../../src/doc/project.rs#L3759) — Run `op` on the drawings keyed before `pick` and check every layer against `plan` (drawing index, hold, copy?) for its picked run.

**Test-only types and constants:** [`BLANK`](../../../src/doc/project.rs#L3735)
