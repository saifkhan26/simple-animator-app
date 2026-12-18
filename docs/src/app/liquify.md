# `src/app/liquify.rs` — a Liquify session on AppState

> **Source:** [src/app/liquify.rs](../../../src/app/liquify.rs) · **Module:** `crate::app::liquify` · **Size:** 1087 lines · Line links as of commit `119096d`

## What this file is for

**Liquify** lets you push a drawing's pixels around with the pen, like Photoshop's Liquify filter — to
nudge a proportion or bend a line without redrawing. This file runs a *session* of it on `AppState`; the
maths (the warp field and resampling) lives in [tools/liquify.rs](../tools/liquify.md).

How a session works:
1. On the first pen-down the drawing as it is becomes the **original** (the stroke snapshot), kept for the
   whole session, and a **warp field** is created: a grid where each point says how far that spot has been
   pushed.
2. Each pen movement applies **dabs** that change the field under the brush.
3. Once per frame, the area the dabs reached is **re-sampled from the original** through the field. Always
   sampling from the original (never from an already-warped image) is why going back and forth doesn't blur
   the lines.
4. Ctrl+Z takes back the last stroke (from per-tile backups of the field); Enter, or changing tool, frame
   or layer, **commits** the warp as one undo step; Esc cancels it.

**More than one drawing.** With several layers picked, the drawing on show on each of them follows live as
a [`Follower`](#struct-follower): resampled from its own original through the same field, with its own
layer's alpha lock. A layer placed differently has each pixel sent into the pen's drawing and back
([`carry`](#carry)), so the push looks the same on screen. The rest of what *Apply to* takes in (see
[app/reach.rs](reach.md)) is warped when the session lands. All of it is one undo step.

**Symmetry.** Each dab goes down with its symmetry copies, in one go, so a push across the axis stays a
mirror image of itself. What each copy changed is kept apart ([`Pending`](#struct-pending)): two copies can
be a canvas apart, and one box round both would redo everything between them.

## How it connects

- **Used by:** [app.rs](../app.md) (pointer handlers route Liquify presses here, `update` calls
  `sync_liquify`, `undo` calls `liquify_step_back`, `land_float` calls `commit_liquify`),
  [ui/shell.rs](../ui/shell.md) (Liquify options, mesh display, calls `flush_liquify` once a frame).
- **Uses:** [tools/liquify.rs](../tools/liquify.md) (`LiquifyField`, dabs, resampling),
  [tools/select_mask.rs](../tools/select_mask.md) (`Mask` for the selection edge),
  [undo.rs](../undo.md), [doc/clip.rs](../doc/clip.md) `Placement`.

## Rust concepts in this file

**Type alias for a tuple.** `type TileAt = (usize, usize);` names a (column, row) pair. More:
[Structs](../../rust-primer.md#structs)

**Destructuring in parameters.** `fn save(&mut self, field: &LiquifyField, (i0, i1, j0, j1): (usize, usize, usize, usize))`
unpacks a 4-tuple argument right in the signature, like JS `function f({a, b})`.

**Bit shifts for sizes.** `256 << 20` is 256 × 2²⁰ = 256 MiB.

## Types

### `const BACKUP_BYTES`
[src/app/liquify.rs:41](../../../src/app/liquify.rs#L41)

```rust
const BACKUP_BYTES: usize = 256 << 20;
```

What the per-stroke copies of the field, kept for Ctrl+Z, may take between them; the oldest go first.

### `const TILE`
[src/app/liquify.rs:45](../../../src/app/liquify.rs#L45)

```rust
const TILE: usize = 32;
```

Grid points per side of one tile of the warp field (32 points = 128 pixels): the unit a stroke backup
saves.

### `type TileAt`
[src/app/liquify.rs:48](../../../src/app/liquify.rs#L48)

```rust
type TileAt = (usize, usize);
```

A tile's (column, row) among the field's tiles.

### `struct StrokeBackup`
[src/app/liquify.rs:54](../../../src/app/liquify.rs#L54)

The field as it was before one stroke, kept only where the stroke wrote: each tile it reached, saved the first time a dab did. A copy of the whole field at every pen-down was 16 MB on an 8K drawing.

| Field | Type | Meaning |
|---|---|---|
| `tiles` | `Vec<(TileAt, Vec<[f32; 2]>)>` | Each tile kept, and the values its points had. |
| `saved` | `std::collections::HashSet<TileAt>` | Which tiles have already been saved for this stroke (saved only the first time a dab touches them). |

### `struct Pending`
[src/app/liquify.rs:99](../../../src/app/liquify.rs#L99)

What one brush — the pen's, or a symmetry copy of it — has changed the field under since the drawings were last resampled.

| Field | Type | Meaning |
|---|---|---|
| `rect` | `Option<DirtyRect>` | The pixels under the grid points it wrote. |
| `dabs` | `Vec<(f32, f32)>` | Where its dabs landed. |

### `struct Follower`
[src/app/liquify.rs:106](../../../src/app/liquify.rs#L106)

Another picked layer's drawing, warped live along with the one in hand.

| Field | Type | Meaning |
|---|---|---|
| `cell` | `CellId` | The drawing. |
| `pre` | `Vec<u8>` | Its pixels as the session found them. |
| `placement` | `Placement` | Where it sits in the document. |
| `clip` | `Option<Arc<Mask>>` | The selection as this drawing sees it. |
| `alpha_lock` | `bool` | Whether its own layer is alpha-locked. |
| `touched` | `Option<DirtyRect>` | Its pixels the warp has written since the session began. |

### `struct LiquifySession`
[src/app/liquify.rs:119](../../../src/app/liquify.rs#L119)

A warp under way: painted on one drawing, and followed by the one on show on each other layer picked.

| Field | Type | Meaning |
|---|---|---|
| `cell` | `CellId` | The drawing the pen is on: the active layer's, or with nothing there to warp (a group, a locked layer) another picked layer's. |
| `field` | `LiquifyField` | The warp field: how far each grid point has been pushed. |
| `edge` | `Vec<f32>` | How far each grid point may move — the selection's soft edge. |
| `edge_width` | `f32` | The edge falloff `edge` was built for, to rebuild it when it changes. |
| `clip` | `Option<Arc<Mask>>` | The selection as this drawing sees it; `None` warps the whole drawing. |
| `alpha_lock` | `bool` | Whether the layer is alpha-locked (the warp then keeps the drawing's original coverage). |
| `placement` | `Placement` | Where the drawing sits in the document: what carries the pen to it, and the warp from it to the others. |
| `followers` | `Vec<Follower>` | The other picked layers' drawings. |
| `touched` | `Option<DirtyRect>` | Pixels of `cell` the field has changed under since the session began. |
| `last` | `Option<(f32, f32)>` | Where the last dab landed, while the pen is down. |
| `aim` | `Option<((f32, f32), f32)>` | Where the pen has got to since, and its pressure there: dabbed toward once a frame (see `AppState::flush_liquify`). |
| `pending` | `Vec<Pending>` | What each copy of the brush changed since the last resample, the pen's own first. |
| `backups` | `Vec<StrokeBackup>` | The field before each stroke, newest last: what Ctrl+Z goes back to. |

### `struct Warped`
[src/app/liquify.rs:176](../../../src/app/liquify.rs#L176)

How a drawing takes a warp: where it sits, and what holds it back.

| Field | Type | Meaning |
|---|---|---|
| `at` | `&'a Placement` | Where the drawing sits. |
| `clip` | `Option<&'a Mask>` | The selection in its pixels. |
| `alpha_lock` | `bool` | Keep its coverage, move only its colour. |

## `impl StrokeBackup`

### `StrokeBackup::save`
[src/app/liquify.rs:63](../../../src/app/liquify.rs#L63)

```rust
fn save(&mut self, field: &LiquifyField, (i0, i1, j0, j1): (usize, usize, usize, usize))
```

Before a dab writes to grid points `(i0..=i1, j0..=j1)`, saves each tile there that isn't saved yet — so
undoing a stroke only needs the tiles it touched, not a copy of the whole field (16 MB on an 8K drawing).

### `StrokeBackup::restore`
[src/app/liquify.rs:81](../../../src/app/liquify.rs#L81)

```rust
fn restore(&self, field: &mut LiquifyField)
```

Copies every saved tile back into the field (undoing one stroke).

### `StrokeBackup::bytes`
[src/app/liquify.rs:91](../../../src/app/liquify.rs#L91)

```rust
fn bytes(&self) -> usize
```

Memory used by this backup.

## `impl LiquifySession`

### `LiquifySession::cells`
[src/app/liquify.rs:152](../../../src/app/liquify.rs#L152)

```rust
fn cells(&self) -> Vec<CellId>
```

The drawings it shows on, the pen's first.

## Free functions

### `inside`
[src/app/liquify.rs:158](../../../src/app/liquify.rs#L158)

```rust
fn inside(r: DirtyRect, cw: u32, ch: u32) -> Option<DirtyRect>
```

`r` kept inside a `cw`×`ch` cell, or `None` where they don't meet.

### `carry`
[src/app/liquify.rs:170](../../../src/app/liquify.rs#L170)

```rust
fn carry(p: (f32, f32), from: &Placement, to: &Placement) -> (f32, f32)
```

`p`, in the pixels of the drawing placed `from`, in those of the one placed `to`.

### `warp_cell`
[src/app/liquify.rs:188](../../../src/app/liquify.rs#L188)

```rust
fn warp_cell(
    c: &mut Canvas,
    pre: &[u8],
    to: &Warped,
    (field, p0): (&LiquifyField, &Placement),
    work: &[Pending],
    reach: Option<f32>,
) -> Vec<DirtyRect>
```

Resample what `work` changed of a drawing from `pre`, its pixels as the warp found it. The field is that of the drawing placed at `p0`, read as a warp of the document: a drawing placed the same way takes it as it is, and any other has each pixel sent into that drawing's space, warped there, and sent back. With `reach`, only what `work`'s dabs reached (see `resample_field`). Returns the boxes written.

## `impl AppState`

### `AppState::liquify_targets`
[src/app/liquify.rs:248](../../../src/app/liquify.rs#L248)

```rust
pub(super) fn liquify_targets(&self) -> Vec<Target>
```

The drawings a warp started now shows on: the one on this frame on each layer picked that shows and may be edited, the pen's first.

### `AppState::liquify_is_here`
[src/app/liquify.rs:263](../../../src/app/liquify.rs#L263)

```rust
fn liquify_is_here(&self) -> bool
```

Whether the warp in hand is still the one of the drawings on show.

### `AppState::liquify_point`
[src/app/liquify.rs:272](../../../src/app/liquify.rs#L272)

```rust
fn liquify_point(&self, s: &PointerSample) -> (f32, f32)
```

A pen position, given in the active layer's pixels, in those of the drawing in hand: the same, unless another picked layer's leads.

### `AppState::liquify_radius`
[src/app/liquify.rs:281](../../../src/app/liquify.rs#L281)

```rust
fn liquify_radius(&self) -> f32
```

The brush's radius in the pixels of the drawing in hand.

### `AppState::liquify_down`
[src/app/liquify.rs:292](../../../src/app/liquify.rs#L292)

```rust
pub(super) fn liquify_down(&mut self, s: PointerSample)
```

Pen down with Liquify: continues this drawing's warp session or starts one (needs an existing drawing on
an editable layer).

### `AppState::liquify_move`
[src/app/liquify.rs:329](../../../src/app/liquify.rs#L329)

```rust
pub(super) fn liquify_move(&mut self, s: PointerSample)
```

Pen moved: a Push notes where the pen is and dabs toward it once per frame (`flush_liquify`); a Smooth dabs
at every sample.

### `AppState::liquify_up`
[src/app/liquify.rs:344](../../../src/app/liquify.rs#L344)

```rust
pub(super) fn liquify_up(&mut self)
```

Pen up: catches the warp up with the pen and forgets the last dab position.

### `AppState::flush_liquify`
[src/app/liquify.rs:358](../../../src/app/liquify.rs#L358)

```rust
pub fn flush_liquify(&mut self)
```

Once per frame: dabs from where the last dab landed to where the pen is now, then resamples what all of
those dabs changed. Batching per frame instead of per pen sample is what keeps a big brush fast.

### `AppState::start_liquify`
[src/app/liquify.rs:375](../../../src/app/liquify.rs#L375)

```rust
fn start_liquify(&mut self) -> bool
```

Starts a session on the current drawing: takes the original-pixels snapshot (usually prepared already
while the pen rested, by `warm_pre`), builds a warp field covering the selection's box (plus a margin) so a
small selection on a huge drawing stays cheap, and the selection's soft edge. Returns `false` if there's
nothing to warp.

### `AppState::liquify_dab`
[src/app/liquify.rs:452](../../../src/app/liquify.rs#L452)

```rust
fn liquify_dab(&mut self, from: (f32, f32), to: (f32, f32), pressure: f32)
```

Dabs from `from` to `to`, spaced a quarter of the brush apart — close enough that a push never carries a
point past the next dab, which stops the warp folding over itself. Backs up tiles before writing.

### `AppState::liquify_render`
[src/app/liquify.rs:511](../../../src/app/liquify.rs#L511)

```rust
fn liquify_render(&mut self, work: &[Pending], reach: Option<f32>)
```

Resamples rectangle `rect` of the drawing from the original through the warp field — all of it, or only
what the given dabs reached — and marks it dirty for texture upload.

### `AppState::commit_liquify`
[src/app/liquify.rs:548](../../../src/app/liquify.rs#L548)

```rust
pub fn commit_liquify(&mut self)
```

Lands the warp as one undo step: the drawing in hand, its followers, and every other drawing *Apply to*
takes in ([`AppState::liquify_onto`](#appstateliquify_onto)).

### `AppState::liquify_onto`
[src/app/liquify.rs:576](../../../src/app/liquify.rs#L576)

```rust
fn liquify_onto(&mut self, l: &LiquifySession, touched: DirtyRect, t: &Target) -> Option<undo::Command>
```

The same warp on another drawing, `t`, as it lands: its undo patch.

### `AppState::cancel_liquify`
[src/app/liquify.rs:600](../../../src/app/liquify.rs#L600)

```rust
pub fn cancel_liquify(&mut self) -> bool
```

Esc: restores the drawing as the session found it and forgets the warp. `true` if there was a session.

### `AppState::put_back`
[src/app/liquify.rs:619](../../../src/app/liquify.rs#L619)

```rust
fn put_back(&mut self, id: CellId, pre: &[u8], r: DirtyRect)
```

Box `r` of cell `id` as `pre`, the whole cell's pixels, has it.

### `AppState::liquify_step_back`
[src/app/liquify.rs:638](../../../src/app/liquify.rs#L638)

```rust
pub(super) fn liquify_step_back(&mut self) -> bool
```

Ctrl+Z during a session: undoes the last stroke, or with none left, the whole session.

### `AppState::sync_liquify`
[src/app/liquify.rs:661](../../../src/app/liquify.rs#L661)

```rust
pub(super) fn sync_liquify(&mut self)
```

Per frame: commits the warp once its drawing is no longer the one in hand (another frame/layer/tool).

## Tests

### `mod tests`

Run with `cargo test app::liquify::tests` · 18 tests

| Test | What it checks |
|---|---|
| [`a_liquify_session_commits_as_one_undo_step`](../../../src/app/liquify.rs#L731) | A liquify session commits as one undo step. |
| [`ctrl_z_restores_the_field_exactly_from_its_tiles`](../../../src/app/liquify.rs#L755) | Ctrl+Z puts the field back exactly as it was before each stroke, from the tiles the stroke kept — at the drawing's edge too, where the tiles are cut short. |
| [`esc_restores_exactly`](../../../src/app/liquify.rs#L770) | Esc restores exactly. |
| [`switching_tool_or_frame_commits`](../../../src/app/liquify.rs#L783) | Switching tool or frame commits. |
| [`ctrl_z_steps_back_one_stroke_in_the_session`](../../../src/app/liquify.rs#L808) | Ctrl z steps back one stroke in the session. |
| [`all_frames_lands_the_warp_on_every_drawing`](../../../src/app/liquify.rs#L830) | With "All frames" on, every drawing of the layer takes the same warp, in one undo step — including one drawn on a bigger canvas, where the same place in the document is elsewhere in the cell. |
| [`a_push_takes_every_picked_layer_along_live`](../../../src/app/liquify.rs#L868) | A push takes every picked layer along live. |
| [`esc_and_ctrl_z_put_the_picked_layers_back_too`](../../../src/app/liquify.rs#L887) | Esc and ctrl z put the picked layers back too. |
| [`a_moved_layer_follows_the_same_on_screen`](../../../src/app/liquify.rs#L902) | The layer below is drawn moved 15 pixels right, so its dot sits 15 further left in its own pixels to show in the same place. |
| [`a_locked_or_hidden_layer_stays_out_and_an_alpha_lock_is_its_own`](../../../src/app/liquify.rs#L915) | A locked or hidden layer stays out and an alpha lock is its own. |
| [`a_picked_group_warps_its_layers`](../../../src/app/liquify.rs#L935) | A picked group has no drawing of its own: its layers warp. |
| [`changing_which_layers_are_picked_lands_the_warp`](../../../src/app/liquify.rs#L949) | Changing which layers are picked lands the warp. |
| [`picked_drawings_take_the_warp_and_the_rest_dont`](../../../src/app/liquify.rs#L963) | Four drawings with the same dot. The warp lands on the one it was painted on and the ones picked, and on no other — though what ends it is a click in the Timeline, which changes both the picks and the frame. |
| [`a_push_follows_symmetry`](../../../src/app/liquify.rs#L999) | Mirrored left to right, a push on one side makes the mirror image on the other, and one across the axis stays the mirror image of itself. |
| [`a_float_is_landed_before_liquify`](../../../src/app/liquify.rs#L1033) | A float is landed before liquify. |
| [`a_locked_or_reference_layer_is_refused`](../../../src/app/liquify.rs#L1049) | A locked or reference layer is refused. |
| [`nothing_to_warp_on_an_empty_frame`](../../../src/app/liquify.rs#L1062) | Nothing to warp on an empty frame. |
| [`tool_adjust_sets_liquify_size_and_strength`](../../../src/app/liquify.rs#L1073) | Tool adjust sets liquify size and strength. |

**Test helpers** (used only by the tests above):

- [`dot`](../../../src/app/liquify.rs#L682) — Paint an 8×8 dot with its corner at `(x, y)` in `cell`, outside the history.
- [`centre`](../../../src/app/liquify.rs#L693) — Alpha-weighted centre of `cell`'s pixels.
- [`pixels`](../../../src/app/liquify.rs#L705) — Pixels.
- [`liquify`](../../../src/app/liquify.rs#L710) — A drawing with a dot at (100, 100), Liquify up with a big brush.
- [`push`](../../../src/app/liquify.rs#L721) — A push from `(x, y)` by `dx` to the right, in a few moves.
- [`two_layers`](../../../src/app/liquify.rs#L858) — A second layer over the first, active, with a dot of its own at `(x, 100)`; both picked. The drawings, bottom first.

**Test-only types and constants:** [`RED`](../../../src/app/liquify.rs#L678)
