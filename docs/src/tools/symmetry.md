# `src/tools/symmetry.rs` — the maths of symmetry copies

> **Source:** [src/tools/symmetry.rs](../../../src/tools/symmetry.rs) · **Module:** `crate::tools::symmetry` · **Size:** 616 lines · Line links as of commit `249fb64`

## What this file is for

Pure geometry for symmetry drawing, with no app state. [`Symmetry`](#struct-symmetry) holds the
switches and the axis; [`Symmetry::copies`](#symmetrycopies) turns them into a list of
[`Affine`](#struct-affine) maps, every copy a stroke makes, the stroke itself left out.

The copies form a **group** (in the maths sense): rotations by `360°/n` about the centre, times
the identity and the chosen mirrors. That is why radial plus a mirror is a kaleidoscope (`2n`
copies), and why drawing over one of your own copies never makes a new one. Candidates are
generated and de-duplicated numerically, which also handles odd `n` with both mirrors (`4n`).

`Affine` is a plain 2×3 matrix with helpers to map the things a stroke is made of: spine nodes,
dabs and flat-end cut planes. Everything is in document space here; the app conjugates each map
into a cell's pixels with [`Affine::conjugate`](#affineconjugate). [`merge_rects`](#merge_rects)
keeps far-apart copies' dirty boxes separate (for uploads and undo) while joining ones that
overlap.

`sin`/`cos` are tidied so an upright or level axis maps whole pixels onto whole pixels: without
it, `sin(π) ≈ 8.7e-8` nudged a rect corner over a pixel edge.

## Types

### `const RADIAL_MIN`
[src/tools/symmetry.rs:28](../../../src/tools/symmetry.rs#L28)

```rust
pub const RADIAL_MIN: u8 = 3;
```

Fewest and most radial copies the menu offers.

### `const RADIAL_MAX`
[src/tools/symmetry.rs:29](../../../src/tools/symmetry.rs#L29)

```rust
pub const RADIAL_MAX: u8 = 12;
```

The most slices radial copies can have (see `RADIAL_MIN`).

### `struct Affine`
[src/tools/symmetry.rs:33](../../../src/tools/symmetry.rs#L33)

A plane affine map: `(x, y) -> (a·x + b·y + e, c·x + d·y + f)`.

| Field | Type | Meaning |
|---|---|---|
| `a` | `f32` | How much `x` feeds the new `x`. |
| `b` | `f32` | How much `y` feeds the new `x`. |
| `c` | `f32` | How much `x` feeds the new `y`. |
| `d` | `f32` | How much `y` feeds the new `y`. |
| `e` | `f32` | Added to the new `x`: the shift. |
| `f` | `f32` | Added to the new `y`. |

### `const Affine::IDENTITY`
[src/tools/symmetry.rs:43](../../../src/tools/symmetry.rs#L43)

```rust
pub const IDENTITY: Affine = Affine {
    a: 1.0,
    b: 0.0,
    c: 0.0,
    d: 1.0,
    e: 0.0,
// …
```

The map that leaves every point where it is: the stroke itself, map 0 in the stroke builder.

### `struct Symmetry`
[src/tools/symmetry.rs:247](../../../src/tools/symmetry.rs#L247)

The symmetry switches and axis, for this session only.

| Field | Type | Meaning |
|---|---|---|
| `left_right` | `bool` | Mirror across the upright axis. |
| `top_bottom` | `bool` | Mirror across the level axis. |
| `radial_on` | `bool` | Turned copies about the centre. |
| `radial` | `u8` | How many slices radial makes, `RADIAL_MIN..=RADIAL_MAX`. Kept when radial is off, so turning it on again brings the same count. |
| `centre` | `Option<[f32; 2]>` | Where the axes cross, in document space. `None` is the canvas's centre, whatever size the canvas is. |
| `angle` | `f32` | How far the axes are turned, radians, clockwise on the canvas. |

## `impl Affine`

### `Affine::apply`
[src/tools/symmetry.rs:54](../../../src/tools/symmetry.rs#L54)

```rust
pub fn apply(&self, p: (f32, f32)) -> (f32, f32)
```

The point `p` lands on.

### `Affine::vec`
[src/tools/symmetry.rs:63](../../../src/tools/symmetry.rs#L63)

```rust
pub fn vec(&self, v: (f32, f32)) -> (f32, f32)
```

Where a direction `v` points after the map: the linear part alone.

### `Affine::then`
[src/tools/symmetry.rs:68](../../../src/tools/symmetry.rs#L68)

```rust
pub fn then(&self, next: &Affine) -> Affine
```

`self`, then `next`.

### `Affine::det`
[src/tools/symmetry.rs:79](../../../src/tools/symmetry.rs#L79)

```rust
pub fn det(&self) -> f32
```

The determinant of the linear part: negative for a mirror image, ±1 for an isometry.

### `Affine::inverse`
[src/tools/symmetry.rs:83](../../../src/tools/symmetry.rs#L83)

```rust
pub fn inverse(&self) -> Option<Affine>
```

The map that undoes this one, or `None` when it squashes the plane flat.

### `Affine::flips`
[src/tools/symmetry.rs:100](../../../src/tools/symmetry.rs#L100)

```rust
pub fn flips(&self) -> bool
```

A mirror image rather than a turn.

### `Affine::angle`
[src/tools/symmetry.rs:105](../../../src/tools/symmetry.rs#L105)

```rust
pub fn angle(&self, r: f32) -> f32
```

The angle, radians, a direction at angle `r` points at after the map.

### `Affine::near`
[src/tools/symmetry.rs:111](../../../src/tools/symmetry.rs#L111)

```rust
pub fn near(&self, o: &Affine, eps: f32) -> bool
```

The same map, to within `eps` in every coefficient.

### `Affine::rotation`
[src/tools/symmetry.rs:121](../../../src/tools/symmetry.rs#L121)

```rust
pub fn rotation(p: (f32, f32), angle: f32) -> Affine
```

A turn by `angle` radians (clockwise on screen, y down) about `p`.

### `Affine::reflection`
[src/tools/symmetry.rs:134](../../../src/tools/symmetry.rs#L134)

```rust
pub fn reflection(p: (f32, f32), angle: f32) -> Affine
```

The reflection across the line through `p` running at `angle`.

### `Affine::from_fn`
[src/tools/symmetry.rs:149](../../../src/tools/symmetry.rs#L149)

```rust
pub fn from_fn(f: impl Fn((f32, f32)) -> (f32, f32)) -> Affine
```

The affine map `f` is, read off three points `span` apart. `span` keeps the coefficients exact for maps whose offsets are thousands of pixels: a unit step would lose them in f32 rounding.

### `Affine::conjugate`
[src/tools/symmetry.rs:167](../../../src/tools/symmetry.rs#L167)

```rust
pub fn conjugate(&self, to: &Affine) -> Option<Affine>
```

This map seen through `to`: `to⁻¹`, then `self`, then `to`. A copy made in document space, brought into a cell's pixels by the document-to-cell map `to`.

### `Affine::node`
[src/tools/symmetry.rs:172](../../../src/tools/symmetry.rs#L172)

```rust
pub fn node(&self, n: SpineNode) -> SpineNode
```

A spine node's copy. Radius and flow stay: the map is an isometry.

### `Affine::plane`
[src/tools/symmetry.rs:178](../../../src/tools/symmetry.rs#L178)

```rust
pub fn plane(&self, p: CapPlane) -> CapPlane
```

A flat end's copy: the point moves, the inward normal turns with it.

### `Affine::dab`
[src/tools/symmetry.rs:186](../../../src/tools/symmetry.rs#L186)

```rust
pub fn dab(&self, d: Dab) -> Dab
```

A stamp's copy. An ellipse is its own mirror image about its axes, so a flipped stamp is the same stamp at the mapped angle.

### `Affine::rect`
[src/tools/symmetry.rs:198](../../../src/tools/symmetry.rs#L198)

```rust
pub fn rect(&self, r: DirtyRect, w: u32, h: u32) -> Option<DirtyRect>
```

A rect's copy: the box round its mapped corners, clamped to a `w`×`h` cell. `None` when it falls off the cell.

## Free functions

### `clean_sin_cos`
[src/tools/symmetry.rs:231](../../../src/tools/symmetry.rs#L231)

```rust
fn clean_sin_cos(a: f32) -> (f32, f32)
```

`a.sin_cos()` with values a rounding error from 0 or ±1 made exact, so an upright or level axis maps whole pixels onto whole pixels.

## `impl Default for Symmetry`

### `Symmetry::default`
[src/tools/symmetry.rs:265](../../../src/tools/symmetry.rs#L265)

```rust
fn default() -> Self
```

Everything off, the axis on the canvas centre and upright, radial set to 6 slices for when it is turned on.

## `impl Symmetry`

### `Symmetry::on`
[src/tools/symmetry.rs:279](../../../src/tools/symmetry.rs#L279)

```rust
pub fn on(&self) -> bool
```

Whether any stroke makes copies now.

### `Symmetry::slices`
[src/tools/symmetry.rs:284](../../../src/tools/symmetry.rs#L284)

```rust
pub fn slices(&self) -> u8
```

The slice count radial uses, held to the menu's range.

### `Symmetry::centre_in`
[src/tools/symmetry.rs:289](../../../src/tools/symmetry.rs#L289)

```rust
pub fn centre_in(&self, canvas: (f32, f32)) -> (f32, f32)
```

Where the axes cross on a `canvas`-sized document.

### `Symmetry::reset_axis`
[src/tools/symmetry.rs:297](../../../src/tools/symmetry.rs#L297)

```rust
pub fn reset_axis(&mut self)
```

The axis back on the canvas's centre, upright.

### `Symmetry::for_new_document`
[src/tools/symmetry.rs:304](../../../src/tools/symmetry.rs#L304)

```rust
pub fn for_new_document(&self) -> Symmetry
```

What a new or opened document starts with: everything off and the axis centred, keeping only the radial count.

### `Symmetry::up_angle`
[src/tools/symmetry.rs:313](../../../src/tools/symmetry.rs#L313)

```rust
pub fn up_angle(&self) -> f32
```

The direction the upright axis runs, radians: up the canvas when not turned.

### `Symmetry::copies`
[src/tools/symmetry.rs:319](../../../src/tools/symmetry.rs#L319)

```rust
pub fn copies(&self, canvas: (f32, f32)) -> Vec<Affine>
```

Every copy a stroke makes, in document space, the stroke itself left out. Empty when symmetry is off.

### `Symmetry::mirror_lines`
[src/tools/symmetry.rs:353](../../../src/tools/symmetry.rs#L353)

```rust
pub fn mirror_lines(&self, canvas: (f32, f32)) -> Vec<f32>
```

The mirror lines to show, as angles through the centre, radians in `0..PI`: one per reflection among the copies. With radial alone there are none (see `Self::spokes`).

### `Symmetry::spokes`
[src/tools/symmetry.rs:372](../../../src/tools/symmetry.rs#L372)

```rust
pub fn spokes(&self) -> Vec<f32>
```

The slice edges radial alone shows, as angles from the centre: rays, the first up the upright axis. Empty unless radial is on with no mirror, when `Self::mirror_lines` shows the slices instead.

## Free functions

### `merge_rects`
[src/tools/symmetry.rs:384](../../../src/tools/symmetry.rs#L384)

```rust
pub fn merge_rects(rects: impl IntoIterator<Item = DirtyRect>) -> Vec<DirtyRect>
```

`rects` with every pair that overlaps, or that one box would hold with little to spare, made one: the undo record and upload of a symmetric stroke, whose copies meet near the centre and lie far apart elsewhere.

## Tests

### `mod tests`

Run with `cargo test tools::symmetry::tests` · 17 tests

| Test | What it checks |
|---|---|
| [`off_makes_no_copies`](../../../src/tools/symmetry.rs#L434) | Off makes no copies. |
| [`left_right_mirrors_across_the_upright_axis_through_the_canvas_centre`](../../../src/tools/symmetry.rs#L439) | Left right mirrors across the upright axis through the canvas centre. |
| [`top_bottom_mirrors_across_the_level_axis`](../../../src/tools/symmetry.rs#L448) | Top bottom mirrors across the level axis. |
| [`both_mirrors_make_three_copies_the_diagonal_one_too`](../../../src/tools/symmetry.rs#L456) | Both mirrors make three copies the diagonal one too. |
| [`a_moved_axis_mirrors_about_where_it_is`](../../../src/tools/symmetry.rs#L468) | A moved axis mirrors about where it is. |
| [`a_turned_axis_turns_the_mirror`](../../../src/tools/symmetry.rs#L474) | A turned axis turns the mirror. |
| [`radial_turns_copies_evenly_round_the_centre`](../../../src/tools/symmetry.rs#L481) | Radial turns copies evenly round the centre. |
| [`radial_with_a_mirror_is_a_kaleidoscope`](../../../src/tools/symmetry.rs#L492) | Radial with a mirror is a kaleidoscope. |
| [`odd_radial_with_both_mirrors_doubles_the_slices`](../../../src/tools/symmetry.rs#L502) | Odd radial with both mirrors doubles the slices. |
| [`the_copies_are_a_group`](../../../src/tools/symmetry.rs#L516) | The copies are a group. |
| [`radial_alone_shows_spokes`](../../../src/tools/symmetry.rs#L538) | Radial alone shows spokes. |
| [`a_new_document_keeps_only_the_radial_count`](../../../src/tools/symmetry.rs#L550) | A new document keeps only the radial count. |
| [`conjugating_brings_a_copy_into_a_cell`](../../../src/tools/symmetry.rs#L563) | Conjugating brings a copy into a cell. |
| [`from_fn_holds_offsets_thousands_of_pixels_out`](../../../src/tools/symmetry.rs#L580) | From fn holds offsets thousands of pixels out. |
| [`a_mirrored_dab_and_cut_turn_with_it`](../../../src/tools/symmetry.rs#L589) | A mirrored dab and cut turn with it. |
| [`rects_far_apart_stay_apart_and_touching_ones_merge`](../../../src/tools/symmetry.rs#L599) | Rects far apart stay apart and touching ones merge. |
| [`a_mapped_rect_is_clamped_to_the_cell`](../../../src/tools/symmetry.rs#L609) | A mapped rect is clamped to the cell. |

**Test helpers** (used only by the tests above):

- [`close`](../../../src/tools/symmetry.rs#L421) — Close.
- [`images`](../../../src/tools/symmetry.rs#L425) — Images.
- [`has`](../../../src/tools/symmetry.rs#L429) — Has.

**Test-only types and constants:** [`CANVAS`](../../../src/tools/symmetry.rs#L419)
