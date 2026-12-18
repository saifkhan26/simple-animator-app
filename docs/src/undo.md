# `src/undo.rs` — undo and redo history

> **Source:** [src/undo.rs](../../src/undo.rs) · **Module:** `crate::undo` · **Size:** 641 lines · Line links as of commit `119096d`

## What this file is for

Every change you can undo is recorded here as a **`Command`**: a small description of what changed,
with enough "before" and "after" data to go either way. `History` keeps two stacks — undo and redo —
like a browser's back/forward history:

```text
 do A, do B, do C          undo            undo            redo
 undo: [A, B, C]      undo: [A, B]     undo: [A]       undo: [A, B]
 redo: []             redo: [C]        redo: [C, B]    redo: [C]
```

Doing something new after an undo clears the redo stack.

The trick that keeps memory small is that a paint stroke doesn't store the whole drawing: a
`PixelPatch` stores only the **dirty rectangle** the stroke touched, before and after. Structural
edits (adding frames, moving keys, adding layers) store a `TimelineState` — the layer list and
cursors, which are cheap to clone because the heavy pixel buffers are shared `Arc`s and are not part
of it. The history is capped at 80 steps and 2 GB of pixel patches, dropping the oldest first.

## How it connects

- **Used by:** [app.rs](app.md) — `AppState` owns a `History` (`history` field); every edit pushes a
  command (`self.history.push(...)`), and `AppState::undo` / `redo` call `History::undo` / `redo`,
  then refresh textures from the returned `Touched`. Also [app/select.rs](app/select.md),
  [app/liquify.rs](app/liquify.md), [app/grids.rs](app/grids.md) and others push commands.
- **Uses:** [doc/project.rs](doc/project.md) (`Project`, which commands restore),
  [doc/canvas.rs](doc/canvas.md) (`Canvas` pixels), [doc/layer.rs](doc/layer.md) (`Layer`, `CellId`),
  [doc/camera.rs](doc/camera.md), [tools/selection.rs](tools/selection.md) (`SelectionMask`,
  `PackedMask`), [tools/perspective.rs](tools/perspective.md) (`PerspectiveGrid`).
- The cell garbage collector in `AppState::collect_cells` asks `History::for_each_cell` which drawings
  the history still refers to, so it never frees one an undo could bring back.

## Rust concepts in this file

**Enums carrying data = a typed command list.** Each kind of undo step is a variant with its own
fields, and one `match` in `apply` handles all of them:
```rust
match cmd {
    Command::PixelPatch { cell, x, y, w, h, before, after } => { /* copy bytes back */ }
    Command::Structural { before, after, .. } => { /* restore layers */ }
    Command::Compound(cmds) => { /* apply each, in order or reversed */ }
    // ...
}
```
In JS you'd write objects with a `type` field and a `switch (cmd.type)`; Rust's compiler checks every
variant is handled. More: [Enums and match](../rust-primer.md#enums-and-match)

**`?` on `Option` inside a method.** `let cmd = self.undo_stack.pop()?;` — `pop` returns `None` on an
empty stack, and `?` makes `undo` return `None` right there. More:
[Option and Result](../rust-primer.md#option-and-result)

**`Arc` sharing instead of copying.** `CellPixelDelta` holds `Arc<Canvas>` before/after: "pointers"
to the very canvases the project used, so keeping them costs no extra pixel memory.
More: [Smart pointers](../rust-primer.md#smart-pointers)

**`Box<T>` to keep enum variants small.** `Grid { before: Box<PerspectiveGrid>, … }` stores the big
grid on the heap so every `Command` value stays small. More: [Smart pointers](../rust-primer.md#smart-pointers)

## Types

### `const MAX_HISTORY`
[src/undo.rs:16](../../src/undo.rs#L16)

```rust
const MAX_HISTORY: usize = 80;
```

Bounded undo capacity — prevents memory blow-up on long sessions.

### `const MAX_PATCH_BYTES`
[src/undo.rs:21](../../src/undo.rs#L21)

```rust
const MAX_PATCH_BYTES: usize = 2 << 30;
```

Bytes of paint patches the undo history may hold before its oldest steps go, however few steps that leaves. A stroke across an 8K cell keeps ~70 MB of before and after, so 80 of them would be several GB.

### `enum Touched`
[src/undo.rs:24](../../src/undo.rs#L24)

What an undo/redo touched, so the caller knows what to re-upload.

| Variant | Meaning |
|---|---|
| `Cell(CellId, crate::doc::canvas::DirtyRect)` | One cell's pixels changed, inside this box. It travels with the variant rather than being read back from `Canvas::dirty`: in a `Compound` of patches on one cell (a symmetric stroke and its copies) each patch overwrites that, so only the last box would be re-uploaded. |
| `Cells(Vec<CellId>)` | These cells' pixels changed wholesale. |
| `Structure` | Only the timeline structure changed. Every pixel is where it was, so every texture is still good — on a big layer, re-uploading them all is what made undo stall. |
| `Selection(Option<SelectionMask>)` | The selection became this. |
| `Grid(Box<PerspectiveGrid>)` | A perspective grid's pose, keys or wall height went back to this. |
| `Many(Vec<Touched>)` | Several of the above, from a `Command::Compound`. |

### `struct TimelineState`
[src/undo.rs:48](../../src/undo.rs#L48)

Snapshot of the timeline structure (exposures + cursors), excluding the heavy pixel buffers. Cheap to clone, so structural edits stay undoable without blowing up history memory.

| Field | Type | Meaning |
|---|---|---|
| `layers` | `Vec<Layer>` | Every layer, including its exposures (which drawing shows on which frame), transform keys and flags — but not pixels. |
| `frame_count` | `usize` | Number of frames in the timeline. |
| `current_frame` | `usize` | The playhead. |
| `current_layer` | `usize` | The active layer. |
| `loop_start` | `usize` | First frame of the playback loop. |
| `loop_end` | `usize` | Last frame of the playback loop. |
| `camera` | `Camera` | The live camera. |
| `camera_keys` | `Vec<CameraKey>` | The camera's keyframes. |

### `struct CellPixelDelta`
[src/undo.rs:127](../../src/undo.rs#L127)

Before/after for a cell whose pixels a structural edit wiped (only the "delete the last remaining frame" path clears pixels). The buffers themselves, shared: holding them costs nothing the pool didn't hold.

| Field | Type | Meaning |
|---|---|---|
| `cell` | `CellId` | Which drawing. |
| `before` | `Arc<Canvas>` | Its canvas before the edit (shared, not copied). |
| `after` | `Arc<Canvas>` | Its canvas after the edit. |

### `enum Command`
[src/undo.rs:133](../../src/undo.rs#L133)

One undoable step. See the variants below; `Compound` groups several into one step.

| Variant | Meaning |
|---|---|
| `PixelPatch { cell, x, y, w, h, before, after }` | A paint operation on a single cell within a sub-rect. |
| `Structural { before, after, cell_pixels }` | A timeline/layer edit (add/duplicate/delete frame, insert/hold key, add/delete layer). Restores the structure wholesale; `cell_pixels` carries pixel buffers only when the edit also wiped cell contents. |
| `LayerCanvasResize { layer, before_size, after_size, before }` | A layer's drawable buffer was resized, re-padding every cell it owns. No existing command covers this — `Structural` restores layers but not `project.cells`.  Only the originals are stored — the very buffers the resize replaced, shared rather than copied — and redo re-runs the deterministic re-pad rather than keeping a second full copy of every cell. |
| `Selection { before: Option<PackedMask>, after: Option<PackedMask>, }` | The selection changed. Only the selection: the pixels it covers are untouched, so this restores no cell. |
| `Grid { before: Box<PerspectiveGrid>, after: Box<PerspectiveGrid>, }` | A perspective grid moved, or its keys changed. Grids live on the app, not in the project, so this restores nothing here: the caller puts the snapshot back by the grid's id. |
| `Compound(Vec<Command>)` | Several commands that undo and redo as one step — a float landing is its pixels *and* the selection that moved with them. Applied in order on redo, in reverse on undo. |

### `struct History`
[src/undo.rs:197](../../src/undo.rs#L197)

The undo/redo history: two stacks of `Command`s plus a revision counter. One per `AppState`.

| Field | Type | Meaning |
|---|---|---|
| `undo_stack` | `Vec<Command>` | Commands that can be undone, oldest first; the last is undone next. |
| `redo_stack` | `Vec<Command>` | Commands that were undone and can be redone; the last is redone next. |
| `revision` | `u64` | Bumped by every push, undo and redo — whatever can change which cells the history still reaches. See `History::for_each_cell`. |

## `impl TimelineState`

### `TimelineState::capture`
[src/undo.rs:60](../../src/undo.rs#L60)

```rust
pub fn capture(project: &Project) -> Self
```

Takes a snapshot of the project's timeline structure (layers, frame count, cursors, loop, camera and
camera keys) — everything except pixels. Called before and after structural edits.

### `TimelineState::restore`
[src/undo.rs:80](../../src/undo.rs#L80)

```rust
fn restore(&self, left: &Self, project: &mut Project)
```

Puts the timeline back the way this snapshot has it. `left` is the step's other end: for an undo, how the
step left things.

Only what the step **changed** goes back. Hiding or locking a layer, making it a reference, its onion and line
links, folding a group and the loop range are not undo steps, so one of them may have been set *after* the
step being undone. Writing the old layers back wholesale would flip it. So each such field is a three-way
merge:

| the step's two ends | what is kept |
|---|---|
| the same (the step didn't touch it) | the value the project has now |
| different (the step changed it) | this snapshot's value |

Layers are matched by `uid`, not position ([`Layer::keep_since`](doc/layer.md) does the fields). `lines_from`
is an index into the layer list, so it is compared and carried over by the uid of the layer it names. The loop
range goes back with a step that moved it unless it has been set since, and is cut to the timeline. A folded
group opens only if the active layer would be hidden in it.

## Free functions

### `lines_uid`
[src/undo.rs:120](../../src/undo.rs#L120)

```rust
fn lines_uid(layers: &[Layer], l: &Layer) -> Option<u64>
```

The layer whose lines bound `l`'s fills, by uid.

## `impl Command`

### `Command::patch_bytes`
[src/undo.rs:187](../../src/undo.rs#L187)

```rust
fn patch_bytes(&self) -> usize
```

How many bytes of pixel data this step holds of its own (for the 2 GB cap). Only `PixelPatch` and
`Compound` hold any; shared canvases don't count.

## `impl History`

### `History::push`
[src/undo.rs:206](../../src/undo.rs#L206)

```rust
pub fn push(&mut self, cmd: Command)
```

Records a new step (with the default 2 GB patch cap). Clears the redo stack.

### `History::push_within`
[src/undo.rs:212](../../src/undo.rs#L212)

```rust
fn push_within(&mut self, cmd: Command, max_bytes: usize)
```

`push` with an explicit byte cap: pushes `cmd`, clears the redo stack, bumps the revision, then drops
the oldest steps until at most `MAX_HISTORY` (80) remain and their patches total at most `max_bytes`.
The newest step always stays, even if it alone is over the cap.

### `History::revision`
[src/undo.rs:227](../../src/undo.rs#L227)

```rust
pub fn revision(&self) -> u64
```

A counter bumped by every push/undo/redo. Other code compares it with a stored value to know whether
the history changed (e.g. before re-running the drawing garbage collector).

### `History::patch_bytes`
[src/undo.rs:233](../../src/undo.rs#L233)

```rust
pub fn patch_bytes(&self) -> usize
```

Total bytes of pixel patches held by the undo stack.

### `History::for_each_cell`
[src/undo.rs:239](../../src/undo.rs#L239)

```rust
pub fn for_each_cell(&self, f: &mut impl FnMut(CellId))
```

Calls `f` for every drawing (cell id) any undo or redo step refers to, so those drawings are kept
alive. `f: &mut impl FnMut(CellId)` is "a callback that may modify its own captured state", e.g.
inserting into a set.

#### `History::for_each_cell::walk`
[src/undo.rs:240](../../src/undo.rs#L240)

```rust
fn walk(cmd: &Command, f: &mut impl FnMut(CellId))
```

The recursive helper: matches on a command's kind and reports its cell ids — a patch's cell, every
exposure in a structural snapshot (`iter().flatten()` skips the empty frames, which are `None`), the
resized layer's cells, or each part of a compound.

### `History::can_undo`
[src/undo.rs:263](../../src/undo.rs#L263)

```rust
pub fn can_undo(&self) -> bool
```

Whether there is anything to undo (drives the Undo button's enabled state).

### `History::can_redo`
[src/undo.rs:266](../../src/undo.rs#L266)

```rust
pub fn can_redo(&self) -> bool
```

Whether there is anything to redo.

### `History::undo_len`
[src/undo.rs:271](../../src/undo.rs#L271)

```rust
pub fn undo_len(&self) -> usize
```

Number of steps on the undo stack.

### `History::last_patch_bytes`
[src/undo.rs:277](../../src/undo.rs#L277)

```rust
pub fn last_patch_bytes(&self) -> usize
```

Pixel bytes the newest undo step holds.

### `History::undo`
[src/undo.rs:283](../../src/undo.rs#L283)

```rust
pub fn undo(&mut self, project: &mut Project) -> Option<Touched>
```

Pops the newest command, applies it *backwards* to the project (`apply(project, &cmd, false)`), moves
it to the redo stack, bumps the revision and returns what was touched — or `None` if there was
nothing to undo.

### `History::redo`
[src/undo.rs:291](../../src/undo.rs#L291)

```rust
pub fn redo(&mut self, project: &mut Project) -> Option<Touched>
```

The mirror of `undo`: pops from the redo stack, applies forwards, pushes back onto the undo stack.

## Free functions

### `apply`
[src/undo.rs:301](../../src/undo.rs#L301)

```rust
fn apply(project: &mut Project, cmd: &Command, forward: bool) -> Touched
```

Applies one command forwards (`forward = true`, redo) or backwards (undo) and returns what it touched:
- `PixelPatch` — copies the `after` (or `before`) bytes into the cell's rectangle with `blit_subrect`
  and sets the cell's dirty rect to exactly that patch → `Touched::Cell`.
- `Structural` — restores the timeline snapshot, all but what was set since ([`TimelineState::restore`](#timelinestaterestore)),
  and puts back any wiped cell canvases →
  `Touched::Structure` (no textures need re-uploading) or `Touched::Cells`.
- `LayerCanvasResize` — redo re-runs the resize; undo puts the original canvases and size back.
- `Selection` / `Grid` — returns the snapshot for the caller to install (they live on `AppState`, not
  the project).
- `Compound` — applies each part, in order for redo and in reverse for undo → `Touched::Many`.

### `blit_subrect`
[src/undo.rs:393](../../src/undo.rs#L393)

```rust
fn blit_subrect(canvas: &mut Canvas, x: u32, y: u32, w: u32, h: u32, bytes: &[u8])
```

Copies a `w`×`h` block of RGBA bytes into the canvas at `(x, y)`, one row at a time. Row `r` of the
patch goes to byte offset `((y + r) × width + x) × 4` in the canvas — the same indexing as a browser
`ImageData` buffer. `copy_from_slice` is a fast memory copy (like `TypedArray.set`).

## Tests

### `mod tests`

Run with `cargo test undo::tests` · 9 tests

| Test | What it checks |
|---|---|
| [`undo_leaves_the_layer_switches_set_since_the_step`](../../src/undo.rs#L429) | Undoing and redoing a frame edit leaves what was hidden, locked, made a reference or linked after it as it is now. |
| [`undo_takes_back_a_switch_the_step_changed`](../../src/undo.rs#L452) | A step that changed a switch itself takes it back. |
| [`a_line_link_set_since_follows_its_layer`](../../src/undo.rs#L467) | The link to a line layer is an index: it follows its layer when the undo takes one from under it, and goes when the undo takes that one. |
| [`tracker_points_set_since_the_step_stay`](../../src/undo.rs#L483) | Points tracked since a step stay, as many as there are frames. |
| [`a_loop_set_since_the_step_stays`](../../src/undo.rs#L497) | A loop set since a step stays through its undo, cut to the timeline; one the step moved goes back with it. |
| [`a_group_folded_since_opens_only_for_the_active_layer`](../../src/undo.rs#L522) | Undo leaves a fold alone, unless it would hide the layer it lands on. |
| [`the_history_keeps_its_patches_within_a_byte_cap`](../../src/undo.rs#L573) | Big patches push the oldest out before the step count would; the newest stays even when it alone is over. |
| [`a_selection_step_undoes_and_redoes`](../../src/undo.rs#L590) | A selection step undoes and redoes. |
| [`a_compound_undoes_in_reverse`](../../src/undo.rs#L604) | A compound undoes its parts last-first, so a later part that depends on an earlier one is always taken back before it. |

**Test helpers** (used only by the tests above):

- [`step`](../../src/undo.rs#L410) — Run `edit` as a structural step.
- [`two_layers`](../../src/undo.rs#L418) — Two layers, six frames.
- [`rect`](../../src/undo.rs#L539) — Rect.
- [`selection_of`](../../src/undo.rs#L550) — Selection of.
- [`patch`](../../src/undo.rs#L558) — A paint step holding `n` bytes of before and `n` of after.
