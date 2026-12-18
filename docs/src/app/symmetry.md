# `src/app/symmetry.rs` — symmetry drawing and Symmetrize

> **Source:** [src/app/symmetry.rs](../../../src/app/symmetry.rs) · **Module:** `crate::app::symmetry` · **Size:** 839 lines · Line links as of commit `119096d`

## What this file is for

The app side of **symmetry**: the switches (mirror left ↔ right, mirror top ↕ bottom,
radial copies), the axis and its two on-canvas handles, and **Symmetrize**, which mirrors one
side of the axis onto the other in a drawing that already exists.

The maths lives in [tools/symmetry.rs](../tools/symmetry.md): it turns the switches into a list
of document-space maps, one per copy. This file brings those maps into the active cell's pixels
([`AppState::cell_copies`](#appstatecell_copies)), which is what `pointer_down` hands the stroke
builder, the Shape tool, the bucket and the lasso fill; Liquify asks for them in the pixels of the drawing
it is warping ([`AppState::copies_at`](#appstatecopies_at)). All of it is **session only**: nothing is
saved in the `.anim` or in prefs, and moving the axis is not an undo step. A new or opened document
starts with everything off and the axis on the canvas centre (only the radial count is kept).

Symmetrize works on the drawing on show on each picked layer, like Flip, and on whatever *Apply to* adds
(see [app/reach.rs](reach.md)). It never auto-keys: a fresh blank drawing
would have nothing to mirror. With a selection it writes only inside it. An upright or level axis
is snapped onto the pixel grid so whole pixels are copied; a turned one is resampled bilinearly.
One undo step.

## Types

### `enum SymGrab`
[src/app/symmetry.rs:28](../../../src/app/symmetry.rs#L28)

Which handle on the axis a press took.

| Variant | Meaning |
|---|---|
| `Move` | The centre dot: slides the axis. |
| `Turn` | The ring further along: turns it about the centre. |

### `struct SymDrag`
[src/app/symmetry.rs:37](../../../src/app/symmetry.rs#L37)

A drag on one of the axis's handles, and the axis as it was at the press.

| Field | Type | Meaning |
|---|---|---|
| `grab` | `SymGrab` | Which handle the press took. |
| `start` | `[f32; 2]` | Where the press landed, in document space. |
| `centre` | `(f32, f32)` | The axis centre at the press. |
| `angle` | `f32` | The axis turn at the press, radians. |

### `enum SymmetrizeDir`
[src/app/symmetry.rs:46](../../../src/app/symmetry.rs#L46)

Which side of the axis Symmetrize copies, and onto which.

| Variant | Meaning |
|---|---|
| `LeftToRight` | Copy the left of the axis over the right. |
| `RightToLeft` | Copy the right over the left. |
| `TopToBottom` | Copy the top over the bottom. |
| `BottomToTop` | Copy the bottom over the top. |

### `const SymmetrizeDir::ALL`
[src/app/symmetry.rs:54](../../../src/app/symmetry.rs#L54)

```rust
pub const ALL: [SymmetrizeDir; 4] = [
    SymmetrizeDir::LeftToRight,
    SymmetrizeDir::RightToLeft,
    SymmetrizeDir::TopToBottom,
    SymmetrizeDir::BottomToTop,
];
```

The four directions in the order the Symmetrize window lays its buttons out, two to a row.

### `const TURN_STEP`
[src/app/symmetry.rs:73](../../../src/app/symmetry.rs#L73)

```rust
const TURN_STEP: f32 = PI / 12.0;
```

Turning steps while Shift holds a turn of the axis.

## `impl SymmetrizeDir`

### `SymmetrizeDir::sides`
[src/app/symmetry.rs:62](../../../src/app/symmetry.rs#L62)

```rust
pub fn sides(self) -> (&'static str, &'static str)
```

The side copied from and the side written over.

## `impl AppState`

### `AppState::symmetry_shown`
[src/app/symmetry.rs:78](../../../src/app/symmetry.rs#L78)

```rust
pub fn symmetry_shown(&self) -> bool
```

Whether the axis shows, with its handles: while anything makes copies, or the Symmetrize window is open to place it.

### `AppState::symmetry_canvas`
[src/app/symmetry.rs:83](../../../src/app/symmetry.rs#L83)

```rust
pub fn symmetry_canvas(&self) -> (f32, f32)
```

The document size the axis is centred on by default.

### `AppState::symmetry_centre`
[src/app/symmetry.rs:88](../../../src/app/symmetry.rs#L88)

```rust
pub fn symmetry_centre(&self) -> (f32, f32)
```

Where the axes cross, in document space.

### `AppState::cell_copies`
[src/app/symmetry.rs:94](../../../src/app/symmetry.rs#L94)

```rust
pub fn cell_copies(&self) -> Vec<Affine>
```

The copies a stroke on the active cell paints now, in its pixels. Empty with symmetry off.

### `AppState::copies_at`
[src/app/symmetry.rs:100](../../../src/app/symmetry.rs#L100)

```rust
pub(super) fn copies_at(&self, at: &Placement) -> Vec<Affine>
```

The copies a stroke on a drawing placed `at` makes now, in that drawing's pixels.

### `AppState::symmetry_points`
[src/app/symmetry.rs:110](../../../src/app/symmetry.rs#L110)

```rust
pub fn symmetry_points(&self, p: (f32, f32)) -> Vec<(f32, f32)>
```

The copies of a document point, the point itself left out.

### `AppState::toggle_mirror_left_right`
[src/app/symmetry.rs:114](../../../src/app/symmetry.rs#L114)

```rust
pub fn toggle_mirror_left_right(&mut self)
```

Turn mirroring across the upright axis on or off (`Alt+F`).

### `AppState::toggle_mirror_top_bottom`
[src/app/symmetry.rs:118](../../../src/app/symmetry.rs#L118)

```rust
pub fn toggle_mirror_top_bottom(&mut self)
```

Turn mirroring across the level axis on or off (`Shift+Alt+F`).

### `AppState::toggle_radial`
[src/app/symmetry.rs:122](../../../src/app/symmetry.rs#L122)

```rust
pub fn toggle_radial(&mut self)
```

Turn radial copies on or off; the slice count stays as it was.

### `AppState::set_radial`
[src/app/symmetry.rs:127](../../../src/app/symmetry.rs#L127)

```rust
pub fn set_radial(&mut self, n: u8)
```

Set the radial slice count, held to the menu's range.

### `AppState::reset_symmetry_axis`
[src/app/symmetry.rs:132](../../../src/app/symmetry.rs#L132)

```rust
pub fn reset_symmetry_axis(&mut self)
```

The axis back on the canvas's centre, upright.

### `AppState::sym_down`
[src/app/symmetry.rs:137](../../../src/app/symmetry.rs#L137)

```rust
pub fn sym_down(&mut self, grab: SymGrab, doc: [f32; 2])
```

A press on the axis's handle `grab`, at document point `doc`.

### `AppState::sym_drag_to`
[src/app/symmetry.rs:149](../../../src/app/symmetry.rs#L149)

```rust
pub fn sym_drag_to(&mut self, doc: [f32; 2])
```

The handle in hand is at document point `doc` now. The centre slides with the pointer; the ring turns the axis by the angle the pointer has swept about the centre, in 15° steps while Shift holds it.

### `AppState::sym_up`
[src/app/symmetry.rs:172](../../../src/app/symmetry.rs#L172)

```rust
pub fn sym_up(&mut self)
```

The handle drag is over. The axis stays where it was left; nothing is recorded for undo.

### `AppState::symmetrize`
[src/app/symmetry.rs:183](../../../src/app/symmetry.rs#L183)

```rust
pub fn symmetrize(&mut self, dir: SymmetrizeDir) -> bool
```

Mirror one side of the axis onto the other in the active layer's current drawing: the side written over is cleared and takes the mirror image of the other. With a selection only what it covers is written. One undo step; `false` when nothing changed.

Not a new drawing on a held frame, as a stroke would make (that would mirror nothing): the drawing on show, like Flip.

### `AppState::symmetrize_drawing`
[src/app/symmetry.rs:196](../../../src/app/symmetry.rs#L196)

```rust
fn symmetrize_drawing(&mut self, dir: SymmetrizeDir, t: &Target) -> Option<undo::Command>
```

`AppState::symmetrize` on one drawing: its undo patch, if anything in it changed.

## Free functions

### `doc_to_cell_map`
[src/app/symmetry.rs:244](../../../src/app/symmetry.rs#L244)

```rust
fn doc_to_cell_map(at: &Placement) -> Affine
```

Document space to the active cell's pixels, as a map.

### `fill_all`
[src/app/symmetry.rs:254](../../../src/app/symmetry.rs#L254)

```rust
pub(super) fn fill_all(
    main: &mut FillSession,
    copies: &mut [FillSession],
    canvas: &mut Canvas,
    pre: &[u8],
    gap: u8,
    expand: u8,
) -> Vec<DirtyRect>
```

A bucket press and its symmetry copies, painted again for `gap` and `expand`: every press's last fill put back first, then each painted in turn, so one press putting back its box never wipes another's paint. A copy landing in a region an earlier press already fills is left out: filling it twice would lay a see-through fill on twice. Returns what changed, press by press.

### `symmetrize_cell`
[src/app/symmetry.rs:287](../../../src/app/symmetry.rs#L287)

```rust
fn symmetrize_cell(
    canvas: &mut Canvas,
    pre: &[u8],
    m: Affine,
    c: (f32, f32),
    n: (f32, f32),
    clip: Option<&Mask>,
) -> Option<DirtyRect>
```

Write over every pixel of `canvas` on the side of the line through `c` that normal `n` points at with the pixel the reflection `m` brings it from, read from `pre` (the canvas as it was). Pixels on the line and behind it stay. With `clip`, only what it covers, by how much. Returns the box of what changed.

### `sample`
[src/app/symmetry.rs:349](../../../src/app/symmetry.rs#L349)

```rust
fn sample(pre: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4]
```

The straight-alpha pixel of `pre` at pixel coordinates `(x, y)`: that pixel itself when the point is one's centre, else the four round it mixed by area, through premultiplied alpha so a clear neighbour lends no colour. Off the cell is clear.

### `mix`
[src/app/symmetry.rs:382](../../../src/app/symmetry.rs#L382)

```rust
fn mix(old: [u8; 4], new: [u8; 4], cov: u8) -> [u8; 4]
```

`old` moved toward `new` by `cov`/255, through premultiplied alpha.

### `unpremul`
[src/app/symmetry.rs:396](../../../src/app/symmetry.rs#L396)

```rust
fn unpremul(acc: [f32; 4]) -> [u8; 4]
```

Premultiplied sums (colour × alpha, alpha) back to straight RGBA8.

## Tests

### `mod tests`

Run with `cargo test app::symmetry::tests` · 19 tests

| Test | What it checks |
|---|---|
| [`a_stroke_paints_its_mirror_image_across_the_canvas_centre`](../../../src/app/symmetry.rs#L467) | A stroke paints its mirror image across the canvas centre. |
| [`a_symmetric_stroke_is_one_undo_step_of_two_small_patches`](../../../src/app/symmetry.rs#L480) | A symmetric stroke is one undo step of two small patches. |
| [`undo_and_redo_send_every_copy_back_to_the_screen`](../../../src/app/symmetry.rs#L515) | Undo and redo send every copy back to the screen. |
| [`four_way_strokes_land_in_every_quarter`](../../../src/app/symmetry.rs#L535) | Four way strokes land in every quarter. |
| [`off_paints_the_stroke_alone`](../../../src/app/symmetry.rs#L546) | Off paints the stroke alone. |
| [`a_moved_and_turned_axis_moves_the_copies`](../../../src/app/symmetry.rs#L554) | A moved and turned axis moves the copies. |
| [`a_new_document_turns_symmetry_off`](../../../src/app/symmetry.rs#L574) | A new document turns symmetry off. |
| [`a_flat_end_cut_leaves_no_notch_in_a_copy_running_through_it`](../../../src/app/symmetry.rs#L597) | A flat end cut leaves no notch in a copy running through it. |
| [`a_krita_brush_paints_its_copies_too`](../../../src/app/symmetry.rs#L640) | A krita brush paints its copies too. |
| [`a_shape_paints_its_copies`](../../../src/app/symmetry.rs#L658) | A shape paints its copies. |
| [`a_fill_fills_each_side_of_a_wall_and_one_region_once`](../../../src/app/symmetry.rs#L674) | A fill fills each side of a wall and one region once. |
| [`a_lasso_fill_fills_its_copies`](../../../src/app/symmetry.rs#L699) | A lasso fill fills its copies. |
| [`far_apart_regions_wait_to_go_up_one_by_one`](../../../src/app/symmetry.rs#L720) | Far apart regions wait to go up one by one. |
| [`symmetrize_left_to_right_replaces_the_right_side_exactly`](../../../src/app/symmetry.rs#L737) | Symmetrize left to right replaces the right side exactly. |
| [`symmetrize_right_to_left_and_top_to_bottom_go_the_way_they_say`](../../../src/app/symmetry.rs#L756) | Symmetrize right to left and top to bottom go the way they say. |
| [`symmetrize_holds_to_the_selection`](../../../src/app/symmetry.rs#L772) | Symmetrize holds to the selection. |
| [`symmetrize_takes_every_picked_layer_and_picked_drawing_in_one_undo`](../../../src/app/symmetry.rs#L787) | Symmetrize takes every picked layer and picked drawing in one undo. |
| [`symmetrize_on_no_drawing_does_nothing`](../../../src/app/symmetry.rs#L823) | Symmetrize on no drawing does nothing. |
| [`a_turned_axis_symmetrizes_through_its_own_line`](../../../src/app/symmetry.rs#L830) | A turned axis symmetrizes through its own line. |

**Test helpers** (used only by the tests above):

- [`sized`](../../../src/app/symmetry.rs#L413) — Sized.
- [`state`](../../../src/app/symmetry.rs#L421) — State.
- [`px`](../../../src/app/symmetry.rs#L425) — Px.
- [`paint`](../../../src/app/symmetry.rs#L433) — Paint.
- [`stroke`](../../../src/app/symmetry.rs#L448) — A plain round stroke from `from` to `to`. No grain or noise: those are anchored to the paper, so a copy is meant to differ there.
- [`alpha_at`](../../../src/app/symmetry.rs#L462) — Alpha at.
- [`queued`](../../../src/app/symmetry.rs#L498) — Every box of cell `id` waiting to go up to the GPU.
- [`goes_up`](../../../src/app/symmetry.rs#L510) — Goes up.
- [`ink`](../../../src/app/symmetry.rs#L586) — Total alpha over `x0..x1, y0..y1`.
- [`stroke_flat`](../../../src/app/symmetry.rs#L629) — Stroke flat.

**Test-only types and constants:** [`RED`](../../../src/app/symmetry.rs#L411)
