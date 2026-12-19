# `src/blender_link/solve.rs` — a floor grid turned into the camera that sees it so

> **Source:** [src/blender_link/solve.rs](../../../src/blender_link/solve.rs) · **Module:** `crate::blender_link::solve` · **Size:** 415 lines · Line links as of commit `a106d60`

## What this file is for

The maths behind **File ▸ Blender ▸ Send perspective to Blender**. It is [camera.rs](camera.md) the other way
round: that file takes Blender's camera and works out where a floor grid shows; this one takes a grid — four
corners in the picture — and works out which camera would show a floor there.

What can be known depends on the grid's vanishing points, the points its lines run to:

| the grid has | the camera is | the lens |
|---|---|---|
| two points, verticals upright | level, pointing at the canvas's middle across; the horizon's height is *lens shift* | `f² = −ax·bx`, from how far each point is either side of the middle |
| one point | level, facing the floor square on, pointing at that point | can't be told from the corners, so cells are taken to be square |
| a third point for the verticals | tilted, pointing at the orthocentre of the three points | `f² = −(a−p)·(b−p)` |

Some grids have no camera: parallel lines (nothing meets), and two points on the same side of the middle (no
lens does that). Those come back as [`NoCamera`](#enum-nocamera), whose message the user sees.

**Lens shift** is moving the lens sideways or up without turning the camera, as architects do to keep walls
upright. It matters twice here: a level camera gets its horizon off the middle by it, and a pan of Animator's
own camera over a drawn background is one too ([`Shot::framed`](#shotframed)) — the viewpoint doesn't move, the
frame does.

## How it connects

- **Used by:** [app/blender.rs](../app/blender.md) (`blender_cameras`), and
  [blender_link.rs](../blender_link.md) for what `Request::SetCamera` carries.
- **Uses:** [blender_link/camera.rs](camera.md) for the matrix type.
- **Checked against Blender:** `live_a_sent_camera_sees_the_grid` in
  [live_tests.rs](live_tests.md) sends a camera to a real Blender and compares what it projects.

## Types

### `type V3`
[src/blender_link/solve.rs:31](../../../src/blender_link/solve.rs#L31)

```rust
type V3 = [f64; 3];
```

A 3D vector: x, y, z.

### `type M3`
[src/blender_link/solve.rs:33](../../../src/blender_link/solve.rs#L33)

```rust
type M3 = [V3; 3];
```

Three columns.

### `const SENSOR`
[src/blender_link/solve.rs:36](../../../src/blender_link/solve.rs#L36)

```rust
pub const SENSOR: f64 = 36.0;
```

Blender's sensor width, in mm: its default, and what `lens` is against.

### `enum NoCamera`
[src/blender_link/solve.rs:40](../../../src/blender_link/solve.rs#L40)

Why a grid has no camera.

| Variant | Meaning |
|---|---|
| `Parallel` | Rows and columns both stay parallel. |
| `SameSide` | The vanishing points sit where no lens could put them. |
| `Broken` | The corners don't make a rectangle seen from anywhere. |

### `struct Shot`
[src/blender_link/solve.rs:69](../../../src/blender_link/solve.rs#L69)

The camera a picture needs, against the floor it shows: its origin at the grid's bottom-left corner, one cell across for a unit, x along the rows, y up the columns, z up.

| Field | Type | Meaning |
|---|---|---|
| `f` | `f64` | Focal length, in canvas pixels. |
| `centre` | `[f64; 2]` | Where the lens points, in pixels from the picture's middle. |
| `rot` | `M3` | The floor's axes in the camera's. |
| `at` | `V3` | The floor's origin in the camera's axes. |
| `depth` | `f64` | How deep a cell is against its width. |

### `struct BlenderCamera`
[src/blender_link/solve.rs:84](../../../src/blender_link/solve.rs#L84)

A camera as Blender's takes it.

| Field | Type | Meaning |
|---|---|---|
| `i` | `usize` | Animator's frame, counted from 0. |
| `world` | `M4` | Camera to world, row-major, the world's origin at the 3D cursor. |
| `lens` | `f64` | In mm, on a sensor `SENSOR` wide, fitted across. |
| `shift` | `[f64; 2]` | In frame widths. |

### `const FAR`
[src/blender_link/solve.rs:147](../../../src/blender_link/solve.rs#L147)

```rust
const FAR: f64 = 1e4;
```

How far off, in canvas widths, a vanishing point stops being one.

## `impl NoCamera`

### `NoCamera::message`
[src/blender_link/solve.rs:50](../../../src/blender_link/solve.rs#L50)

```rust
pub fn message(self) -> &'static str
```

The reason in words, for the message on screen, with what to change.

## `impl BlenderCamera`

### `BlenderCamera::same_view`
[src/blender_link/solve.rs:97](../../../src/blender_link/solve.rs#L97)

```rust
pub fn same_view(&self, o: &Self) -> bool
```

The same view, to within what a single-precision grid wobbles by.

## Free functions

### `dot`
[src/blender_link/solve.rs:105](../../../src/blender_link/solve.rs#L105)

```rust
fn dot(a: V3, b: V3) -> f64
```

Dot product: how far two vectors point the same way.

### `cross`
[src/blender_link/solve.rs:109](../../../src/blender_link/solve.rs#L109)

```rust
fn cross(a: V3, b: V3) -> V3
```

Cross product: the vector square to both.

### `scaled`
[src/blender_link/solve.rs:113](../../../src/blender_link/solve.rs#L113)

```rust
fn scaled(a: V3, k: f64) -> V3
```

`a` made `k` times as long.

### `turned`
[src/blender_link/solve.rs:118](../../../src/blender_link/solve.rs#L118)

```rust
fn turned(v: V3, a: f64) -> V3
```

`v` turned by `a` in the picture's plane.

### `square_to_quad`
[src/blender_link/solve.rs:125](../../../src/blender_link/solve.rs#L125)

```rust
fn square_to_quad(c: [[f64; 2]; 4]) -> Option<M3>
```

The map from the unit square to the quad `c` (TL TR BR BL; the square's origin at BL, x to BR, y to TL), as columns.

### `solve`
[src/blender_link/solve.rs:152](../../../src/blender_link/solve.rs#L152)

```rust
pub fn solve(
    corners: [[f64; 2]; 4],
    cols: u32,
    rows: u32,
    third: Option<[f64; 2]>,
    width: f64,
) -> Result<Shot, NoCamera>
```

The camera that sees a grid of `cols`×`rows` cells with its corners at `corners` (TL TR BR BL) on a canvas `width` across, its verticals running to `third` when they lean.

### `orthocentre`
[src/blender_link/solve.rs:227](../../../src/blender_link/solve.rs#L227)

```rust
fn orthocentre(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]>
```

Where the heights of triangle `a b c` cross.

## `impl Shot`

### `Shot::rolled`
[src/blender_link/solve.rs:237](../../../src/blender_link/solve.rs#L237)

```rust
fn rolled(self, a: f64) -> Self
```

The same shot with the picture turned by `a`.

### `Shot::framed`
[src/blender_link/solve.rs:250](../../../src/blender_link/solve.rs#L250)

```rust
pub fn framed(self, off: [f64; 2], rot: f64, scale: f64) -> Self
```

The shot through Animator's camera frame: one centred `off` pixels from the canvas's middle, turned by `rot`, showing `scale` canvas pixels for each of its own.

### `Shot::shows`
[src/blender_link/solve.rs:260](../../../src/blender_link/solve.rs#L260)

```rust
pub fn shows(&self, u: f64, v: f64) -> [f64; 2]
```

Where floor point (`u`, `v`), in cells from the bottom-left corner, shows, in pixels from the picture's middle.

### `Shot::blender`
[src/blender_link/solve.rs:269](../../../src/blender_link/solve.rs#L269)

```rust
pub fn blender(&self, i: usize, width: f64, corner: V3, unit: f64) -> BlenderCamera
```

As Blender's camera on frame `i`, for a frame `width` pixels across. `corner` is where the grid's bottom-left corner goes in the world, and `unit` how big a cell is there.

## Tests

### `mod tests`

Run with `cargo test blender_link::solve::tests` · 7 tests

| Test | What it checks |
|---|---|
| [`a_level_two_point_camera_comes_back_exactly`](../../../src/blender_link/solve.rs#L325) | A level two point camera comes back exactly. |
| [`a_rolled_camera_and_long_cells_come_back`](../../../src/blender_link/solve.rs#L339) | Rolled, and with cells deeper than they are wide: still found, and the cells' shape with it. |
| [`a_tilted_camera_is_found_from_its_third_point`](../../../src/blender_link/solve.rs#L352) | A tilted camera is found from its third point. |
| [`a_one_point_grid_takes_its_cells_as_square`](../../../src/blender_link/solve.rs#L362) | A one point grid takes its cells as square. |
| [`grids_no_lens_sees_say_so`](../../../src/blender_link/solve.rs#L369) | Grids no lens sees say so. |
| [`a_framed_shot_shows_the_floor_through_animators_camera`](../../../src/blender_link/solve.rs#L383) | Animator's camera over it: a point of the floor lands in the frame where the camera's own arithmetic puts it. |
| [`blenders_camera_sees_the_corners_where_the_grid_has_them`](../../../src/blender_link/solve.rs#L397) | Through Blender's own arithmetic — matrix, lens and shift into a projection — the floor's corners land back on the grid's. |

**Test helpers** (used only by the tests above):

- [`corners`](../../../src/blender_link/solve.rs#L298) — The corners of `shot`'s grid, TL TR BR BL.
- [`near`](../../../src/blender_link/solve.rs#L302) — Near.
- [`shot`](../../../src/blender_link/solve.rs#L307) — A camera at `pitch` below level, turned `yaw` from the floor's x.
- [`vanishing`](../../../src/blender_link/solve.rs#L319) — Where the floor's `dir` (0 along the rows, 1 up the columns, 2 up) runs to.

**Test-only types and constants:** [`W`](../../../src/blender_link/solve.rs#L295)
