# `src/tools/select_mask.rs` — the selection mask in document space

> **Source:** [src/tools/select_mask.rs](../../../src/tools/select_mask.rs) · **Module:** `crate::tools::select_mask` · **Size:** 1940 lines · Line links as of commit `b8a0c14`

## What this file is for

`SelectionMask` is **the selection itself**: per-pixel coverage (0 = not selected, 255 = fully selected, in
between = soft/feathered) in **document space**. It belongs to the canvas, not to a drawing, so it survives
changing frame or layer; each layer sees it through its own transform (`to_cell`). Every paint edit is clipped
to it.

Storage: a bounding box with one byte per pixel, plus an `outside` value (0 or 255) for every pixel outside the
box. So "Select All" is free (an empty box with `outside = 255`), and an inverted selection is cheap.

This file also has the selection operations: combining a new shape with the old one (**Replace / Add / Subtract /
Intersect**), rectangle and ellipse paths, invert, grow, shrink, feather, the marching-ants outline, and a
run-length packed form for the undo history.

```text
combine, per pixel (a = old, b = new, 0–255):
  Add       = max(a, b)          Subtract  = a × (255 − b) / 255
  Intersect = a × b / 255        Replace   = b
```

## How it connects

- **Used by:** [app/select.rs](../app/select.md) (`AppState::sel_mask`), [app.rs](../app.md),
  [undo.rs](../undo.md) (`PackedMask` in `Command::Selection`), [ui/shell.rs](../ui/shell.md) (outline drawing),
  [tools/selection.rs](selection.md).
- **Uses:** [tools/lasso.rs](lasso.md) (`coverage_rect`, `Mask`), [doc/transform.rs](../doc/transform.md),
  [tools/scan.rs](scan.md).

## Rust concepts in this file

**Consuming methods returning `Option<Self>`.** `normalize(self) -> Option<Self>` takes the mask by value and
returns a trimmed one, or `None` if nothing is selected — the type says "a selection may vanish".

**Algorithms you may know from graphics:** marching squares (outline), Ramer–Douglas–Peucker (simplifying the
outline), exact Euclidean distance transform (grow/shrink), repeated box blur ≈ gaussian (feather).

## Types

### `const THRESHOLD`
[src/tools/select_mask.rs:23](../../../src/tools/select_mask.rs#L23)

```rust
pub const THRESHOLD: u8 = 128;
```

Coverage at or above this counts as "inside" for the outline and for grow.

### `enum SelOp`
[src/tools/select_mask.rs:27](../../../src/tools/select_mask.rs#L27)

How a newly drawn shape combines with the selection already there.

| Variant | Meaning |
|---|---|
| `Replace` | The new shape becomes the selection. |
| `Add` | The new shape is added to the selection. |
| `Subtract` | The new shape is removed from it. |
| `Intersect` | Only where old and new overlap stays selected. |

### `enum SelShape`
[src/tools/select_mask.rs:70](../../../src/tools/select_mask.rs#L70)

What a selection drag draws.

| Variant | Meaning |
|---|---|
| `Freehand` | The lasso: dragged freehand, or tapped out as a polygon. Prefs saved when the polygon was a shape of its own read as this. |
| `Rect` | A rectangle dragged out (Shift for square). |
| `Ellipse` | An ellipse dragged out (Shift for circle). |
| `Wand` | Magic select: a click picks the pixels joined to the one under it. Not a drag shape — see `crate::tools::wand`. |

### `struct SelectionMask`
[src/tools/select_mask.rs:99](../../../src/tools/select_mask.rs#L99)

Selection coverage in document space. See the module doc.

| Field | Type | Meaning |
|---|---|---|
| `x` | `i32` | Left of the box, in document pixels. |
| `y` | `i32` | Top of the box. |
| `w` | `u32` | Box width. |
| `h` | `u32` | Box height. |
| `cov` | `Vec<u8>` | Row-major, `w * h` bytes. |
| `outside` | `u8` | Coverage of every pixel outside the box: 0 or 255. |

### `struct PackedMask`
[src/tools/select_mask.rs:114](../../../src/tools/select_mask.rs#L114)

A selection run-length encoded for the undo history: `(value, count)` pairs.

| Field | Type | Meaning |
|---|---|---|
| `x` | `i32` | Box left. |
| `y` | `i32` | Box top. |
| `w` | `u32` | Box width. |
| `h` | `u32` | Box height. |
| `outside` | `u8` | Coverage outside the box. |
| `runs` | `Vec<(u8, u32)>` | Runs of equal coverage bytes, as `(value, length)`. |

### `const EDT_COST`
[src/tools/select_mask.rs:878](../../../src/tools/select_mask.rs#L878)

```rust
const EDT_COST: usize = 64;
```

About what a pixel of a distance transform costs, in bytes moved, for `par_rows_as`: enough that a box a few hundred pixels across already goes on several threads.

### `const BLUR_COST`
[src/tools/select_mask.rs:880](../../../src/tools/select_mask.rs#L880)

```rust
const BLUR_COST: usize = 32;
```

The same for a box blur's pixel.

### `const EDT_FAR`
[src/tools/select_mask.rs:915](../../../src/tools/select_mask.rs#L915)

```rust
const EDT_FAR: f64 = 1e12;
```

"Infinitely far" for the distance transform, kept finite so the maths stays exact.

### `struct EdtScratch`
[src/tools/select_mask.rs:919](../../../src/tools/select_mask.rs#L919)

Room for `edt_1d` on lines up to some length, so a band of rows reuses it rather than allocating for every line.

| Field | Type | Meaning |
|---|---|---|
| `line` | `Vec<f64>` | A copy of the line for `in_place`, which writes its answer over its input. |
| `out` | `Vec<f64>` | Where `of` writes its answer. |
| `v` | `Vec<usize>` | `edt_1d`'s working list: where each parabola on the lower envelope sits. |
| `z` | `Vec<f64>` | `edt_1d`'s boundaries between those parabolas, one more than the line is long. |

## `impl SelOp`

### `SelOp::label`
[src/tools/select_mask.rs:37](../../../src/tools/select_mask.rs#L37)

```rust
pub fn label(self) -> &'static str
```

The mode's display name.

### `SelOp::apply_row`
[src/tools/select_mask.rs:47](../../../src/tools/select_mask.rs#L47)

```rust
fn apply_row(self, a: &[u8], b: &[u8], out: &mut [u8])
```

`apply` along a row of bytes.

### `SelOp::apply`
[src/tools/select_mask.rs:58](../../../src/tools/select_mask.rs#L58)

```rust
fn apply(self, a: u8, b: u8) -> u8
```

Combines existing coverage `a` with new coverage `b` (see the formulas above).

## `impl SelShape`

### `SelShape::label`
[src/tools/select_mask.rs:84](../../../src/tools/select_mask.rs#L84)

```rust
pub fn label(self) -> &'static str
```

The shape's display name.

## `impl PackedMask`

### `PackedMask::unpack`
[src/tools/select_mask.rs:124](../../../src/tools/select_mask.rs#L124)

```rust
pub fn unpack(&self) -> SelectionMask
```

Expands the runs back into a full `SelectionMask`.

## Free functions

### `integer_offset`
[src/tools/select_mask.rs:145](../../../src/tools/select_mask.rs#L145)

```rust
pub fn integer_offset(xf: &Transform, cw: u32, ch: u32, pw: f32, ph: f32) -> Option<(i32, i32)>
```

If a layer transform is a plain whole-pixel move, the integer offset from cell to document coordinates — then
moving a mask between the two is a crop, not a resample. `None` otherwise.

### `rect_path`
[src/tools/select_mask.rs:159](../../../src/tools/select_mask.rs#L159)

```rust
pub fn rect_path(a: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)>
```

The four corners of a rectangle selection, snapped to whole pixels so it has hard edges.

### `ellipse_path`
[src/tools/select_mask.rs:168](../../../src/tools/select_mask.rs#L168)

```rust
pub fn ellipse_path(a: (f32, f32), b: (f32, f32)) -> Vec<(f32, f32)>
```

The ellipse inside box `a`–`b` as a polygon fine enough (sagitta ≤ 0.2 px) to look smooth.

## `impl SelectionMask`

### `SelectionMask::all`
[src/tools/select_mask.rs:191](../../../src/tools/select_mask.rs#L191)

```rust
pub fn all() -> Self
```

Everything selected (empty box, `outside = 255`).

### `SelectionMask::is_all`
[src/tools/select_mask.rs:203](../../../src/tools/select_mask.rs#L203)

```rust
pub fn is_all(&self) -> bool
```

Whether this is a normalised Select All.

### `SelectionMask::at`
[src/tools/select_mask.rs:208](../../../src/tools/select_mask.rs#L208)

```rust
pub fn at(&self, x: i32, y: i32) -> u8
```

Coverage at document pixel `(x, y)` (the `outside` value outside the box).

### `SelectionMask::row_into`
[src/tools/select_mask.rs:221](../../../src/tools/select_mask.rs#L221)

```rust
pub fn row_into(&self, x: i32, y: i32, out: &mut [u8])
```

A row of coverage into `out`, a slice at a time (faster than `at` per pixel).

### `SelectionMask::bounds`
[src/tools/select_mask.rs:237](../../../src/tools/select_mask.rs#L237)

```rust
pub fn bounds(&self) -> Option<(i32, i32, i32, i32)>
```

The box as `(x0, y0, x1, y1)`, or `None` if empty.

### `SelectionMask::normalize`
[src/tools/select_mask.rs:250](../../../src/tools/select_mask.rs#L250)

```rust
pub fn normalize(self) -> Option<Self>
```

Trims the box to the pixels that differ from `outside`; `None` when nothing is selected.

### `SelectionMask::inverted`
[src/tools/select_mask.rs:291](../../../src/tools/select_mask.rs#L291)

```rust
pub fn inverted(&self) -> Option<Self>
```

The opposite selection (255 − coverage, outside flipped); `None` if that selects nothing.

### `SelectionMask::translated`
[src/tools/select_mask.rs:301](../../../src/tools/select_mask.rs#L301)

```rust
pub fn translated(&self, dx: i32, dy: i32) -> Self
```

The mask moved by whole pixels.

### `SelectionMask::combine`
[src/tools/select_mask.rs:311](../../../src/tools/select_mask.rs#L311)

```rust
pub fn combine(a: Option<&Self>, b: &Self, op: SelOp) -> Option<Self>
```

`a` combined with `b` under `op` over the union of their boxes (`a` is `None` when nothing was selected).

### `SelectionMask::from_path`
[src/tools/select_mask.rs:353](../../../src/tools/select_mask.rs#L353)

```rust
pub fn from_path(pts: &[(f32, f32)], clip: (i32, i32, i32, i32)) -> Option<Self>
```

Rasterises a closed document-space path into a mask, clipped to `clip` (so a lasso drawn zoomed far out doesn't
allocate a gigantic buffer).

### `SelectionMask::sample`
[src/tools/select_mask.rs:368](../../../src/tools/select_mask.rs#L368)

```rust
fn sample(&self, x: f32, y: f32) -> f32
```

Bilinear coverage at a fractional document point.

### `SelectionMask::to_cell`
[src/tools/select_mask.rs:390](../../../src/tools/select_mask.rs#L390)

```rust
pub fn to_cell(&self, xf: &Transform, cw: u32, ch: u32, pw: f32, ph: f32) -> Mask
```

The mask as seen by a drawing placed by `xf`: a byte-exact crop for whole-pixel moves, otherwise each cell pixel
is mapped into document space and sampled. This is the clip a stroke on that drawing is held to.

### `SelectionMask::from_cell`
[src/tools/select_mask.rs:498](../../../src/tools/select_mask.rs#L498)

```rust
pub fn from_cell(
    x: i32,
    y: i32,
    w: u32,
    h: u32,
    cov: &[u8],
    xf: &Transform,
    cw: u32,
    ch: u32,
    pw: f32,
    ph: f32,
) -> Option<Self>
```

The reverse: a cell-space coverage box mapped back into document space (how a scaled/rotated float hands its
shape back to the selection when it lands).

### `SelectionMask::pack`
[src/tools/select_mask.rs:575](../../../src/tools/select_mask.rs#L575)

```rust
pub fn pack(&self) -> PackedMask
```

Run-length encodes the mask for the undo history.

### `SelectionMask::contours`
[src/tools/select_mask.rs:597](../../../src/tools/select_mask.rs#L597)

```rust
pub fn contours(&self) -> Vec<Vec<(f32, f32)>>
```

The marching-ants outline: closed loops along the 50% coverage level (one per boundary, so a hole gives two
loops), by marching squares with interpolated crossings, then simplified.

### `SelectionMask::grow`
[src/tools/select_mask.rs:740](../../../src/tools/select_mask.rs#L740)

```rust
pub fn grow(&self, n: u32) -> Option<Self>
```

Grows by `n` pixels with rounded corners, using an exact distance transform (cost independent of `n`).

### `SelectionMask::shrink`
[src/tools/select_mask.rs:802](../../../src/tools/select_mask.rs#L802)

```rust
pub fn shrink(&self, n: u32) -> Option<Self>
```

Shrinks by `n` pixels (grows the unselected part); `None` once nothing is left.

### `SelectionMask::feather`
[src/tools/select_mask.rs:816](../../../src/tools/select_mask.rs#L816)

```rust
pub fn feather(&self, r: u32) -> Option<Self>
```

Softens the edge over about `r` pixels with three box blurs (approximating a gaussian).

## Free functions

### `transposed`
[src/tools/select_mask.rs:885](../../../src/tools/select_mask.rs#L885)

```rust
fn transposed<T: Copy + Default + Send + Sync>(src: &[T], w: usize, h: usize) -> Vec<T>
```

`src`, `w` wide and `h` high, turned on its side: `h` wide and `w` high, row `i` of it being column `i` of `src`. Read a few columns at a time so each row of `src` is read in runs rather than a value per cache line.

### `transpose_into`
[src/tools/select_mask.rs:892](../../../src/tools/select_mask.rs#L892)

```rust
fn transpose_into<T: Copy + Send + Sync>(src: &[T], w: usize, h: usize, out: &mut [T])
```

`transposed` into `out`, which is as long as `src`.

## `impl EdtScratch`

### `EdtScratch::new`
[src/tools/select_mask.rs:927](../../../src/tools/select_mask.rs#L927)

```rust
fn new(n: usize) -> Self
```

Scratch for lines up to `n` long, every buffer allocated once (`z` one longer, since it holds the boundaries between parabolas).

### `EdtScratch::of`
[src/tools/select_mask.rs:937](../../../src/tools/select_mask.rs#L937)

```rust
fn of(&mut self, f: &[f64]) -> &[f64]
```

The squared distance transform of line `f`, as `edt_1d` takes it.

### `EdtScratch::in_place`
[src/tools/select_mask.rs:944](../../../src/tools/select_mask.rs#L944)

```rust
fn in_place(&mut self, f: &mut [f64])
```

`EdtScratch::of`, over the line itself.

## Free functions

### `edt_1d`
[src/tools/select_mask.rs:951](../../../src/tools/select_mask.rs#L951)

```rust
fn edt_1d(f: &[f64], d: &mut [f64], v: &mut [usize], z: &mut [f64])
```

One line of the distance transform: the lower envelope of parabolas `(q − p)² + f[p]`.

### `box_blur`
[src/tools/select_mask.rs:990](../../../src/tools/select_mask.rs#L990)

```rust
fn box_blur(data: &mut [f32], r: usize, tmp: &mut Vec<f32>)
```

One box-blur pass of radius `r` over a line, clamping at the ends.

### `simplify_loop`
[src/tools/select_mask.rs:1021](../../../src/tools/select_mask.rs#L1021)

```rust
fn simplify_loop(pts: &[(f32, f32)], eps: f32) -> Vec<(f32, f32)>
```

Simplifies a closed outline loop with Ramer–Douglas–Peucker (split at the first point and the farthest one).

### `rdp`
[src/tools/select_mask.rs:1051](../../../src/tools/select_mask.rs#L1051)

```rust
fn rdp(pts: &[(f32, f32)], eps: f32) -> Vec<(f32, f32)>
```

Ramer–Douglas–Peucker on an open polyline: keep the endpoints, find the point farthest from the line between
them; if it's farther than `eps`, keep it and recurse on both halves, else drop everything between.

## Tests

### `mod tests`

Run with `cargo test tools::select_mask::tests` · 22 tests

| Test | What it checks |
|---|---|
| [`banded_grow_and_feather_match_one_thread_exactly`](../../../src/tools/select_mask.rs#L1211) | Banded grow and feather match one thread exactly. |
| [`transposed_turns_rows_into_columns`](../../../src/tools/select_mask.rs#L1226) | Transposed turns rows into columns. |
| [`the_row_wise_mask_methods_match_the_per_pixel_ones`](../../../src/tools/select_mask.rs#L1634) | Every faster mask method against the per-pixel original, over random masks: the same bytes, loops and runs. |
| [`a_row_reads_what_each_pixel_reads`](../../../src/tools/select_mask.rs#L1664) | A row reads what each pixel reads. |
| [`a_path_can_sit_left_of_and_above_the_origin`](../../../src/tools/select_mask.rs#L1695) | A path can sit left of and above the origin. |
| [`rectangles_have_hard_edges`](../../../src/tools/select_mask.rs#L1704) | Rectangles have hard edges. |
| [`combine_follows_the_truth_table`](../../../src/tools/select_mask.rs#L1710) | Combine follows the truth table. |
| [`disjoint_intersect_is_nothing_and_add_to_nothing_is_the_shape`](../../../src/tools/select_mask.rs#L1727) | Disjoint intersect is nothing and add to nothing is the shape. |
| [`invert_twice_is_the_original_and_all_minus_a_rect_is_a_hole`](../../../src/tools/select_mask.rs#L1736) | Invert twice is the original and all minus a rect is a hole. |
| [`normalize_trims_the_box`](../../../src/tools/select_mask.rs#L1750) | Normalize trims the box. |
| [`pack_round_trips`](../../../src/tools/select_mask.rs#L1779) | Pack round trips. |
| [`identity_to_cell_is_a_byte_exact_crop`](../../../src/tools/select_mask.rs#L1791) | Identity to cell is a byte exact crop. |
| [`an_evenly_larger_cell_is_an_exact_translation`](../../../src/tools/select_mask.rs#L1802) | An evenly larger cell is an exact translation. |
| [`a_rotated_layer_samples_the_selection_where_it_lands`](../../../src/tools/select_mask.rs#L1814) | A rotated layer samples the selection where it lands. |
| [`select_all_covers_every_cell_pixel`](../../../src/tools/select_mask.rs#L1835) | Select all covers every cell pixel. |
| [`to_cell_then_from_cell_comes_back`](../../../src/tools/select_mask.rs#L1848) | To cell then from cell comes back. |
| [`a_rect_outlines_as_one_loop_on_its_edges`](../../../src/tools/select_mask.rs#L1868) | A rect outlines as one loop on its edges. |
| [`a_donut_outlines_as_two_loops_and_all_as_none`](../../../src/tools/select_mask.rs#L1881) | A donut outlines as two loops and all as none. |
| [`an_ellipse_path_stays_on_the_ellipse`](../../../src/tools/select_mask.rs#L1892) | An ellipse path stays on the ellipse. |
| [`grow_adds_n_on_each_side_and_rounds_the_corners`](../../../src/tools/select_mask.rs#L1903) | Grow adds n on each side and rounds the corners. |
| [`shrink_undoes_grow_on_a_convex_shape_and_too_far_is_nothing`](../../../src/tools/select_mask.rs#L1917) | Shrink undoes grow on a convex shape and too far is nothing. |
| [`feather_softens_the_edge_and_keeps_the_mass`](../../../src/tools/select_mask.rs#L1929) | Feather softens the edge and keeps the mass. |

**Test helpers** (used only by the tests above):

- [`edt_2d`](../../../src/tools/select_mask.rs#L1097) — In-place 2-D squared Euclidean distance transform (Felzenszwalb & Huttenlocher): columns then rows with `edt_1d`.
- [`grow_serial`](../../../src/tools/select_mask.rs#L1119) — Grow serial.
- [`feather_serial`](../../../src/tools/select_mask.rs#L1148) — Feather serial.
- [`oracle_masks`](../../../src/tools/select_mask.rs#L1186) — Masks to check the banded grow and feather on: hard and soft edges, holes, a Select All with a hole in it, and boxes big enough to go on several threads and small enough not to.
- [`old_normalize`](../../../src/tools/select_mask.rs#L1242) — Old normalize.
- [`old_combine`](../../../src/tools/select_mask.rs#L1281) — Old combine.
- [`old_to_cell`](../../../src/tools/select_mask.rs#L1318) — Old to cell.
- [`old_pack`](../../../src/tools/select_mask.rs#L1424) — Old pack.
- [`old_contours`](../../../src/tools/select_mask.rs#L1442) — Old contours.
- [`old_unpack`](../../../src/tools/select_mask.rs#L1569) — Old unpack.
- [`next`](../../../src/tools/select_mask.rs#L1589) — Next.
- [`below`](../../../src/tools/select_mask.rs#L1596) — Below.
- [`random_mask`](../../../src/tools/select_mask.rs#L1604) — A random mask: boxes of full, empty and in-between coverage, some with feathered or speckled edges, anywhere around the origin, with either `outside`.
- [`rect`](../../../src/tools/select_mask.rs#L1678) — Rect.
- [`count`](../../../src/tools/select_mask.rs#L1682) — Count.

**Test-only types and constants:** [`Rng`](../../../src/tools/select_mask.rs#L1586), [`HUGE`](../../../src/tools/select_mask.rs#L1676)
