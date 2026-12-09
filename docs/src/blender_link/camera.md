# `src/blender_link/camera.rs` — Blender's camera turned into a floor grid

> **Source:** [src/blender_link/camera.rs](../../../src/blender_link/camera.rs) · **Module:** `crate::blender_link::camera` · **Size:** 470 lines · Line links as of commit `da44202`

## What this file is for

**File ▸ Blender ▸ Get perspective from camera** draws a perspective grid on Blender's
floor. This file is the maths for it.

Blender sends, per frame, three 4×4 matrices: where the camera is in the world (`world`),
its inverse (`view`), and the projection it draws grabbed frames with (`proj`) — the same
ones the grab uses, so the grid lines up with a grabbed background to the pixel.

The floor is the world's flat XY plane at the height of Blender's **3D cursor**. A square of
it, cut into one-unit cells (Blender's own grid squares), is chosen once on the frame the
request came from — under the camera's line of sight — and then looked at through the camera
on every frame. So the tiles stay put on the ground while the camera moves, which is what a
moving camera's grid has to do. A square some frame would see behind the camera is shrunk
until every frame sees it.

The result per frame is a [`Pose`](#struct-pose): the square's four corners in the frame,
far edge first (TL TR BR BL, as the app's grids keep them), plus where vertical lines meet
when the camera looks up or down (the third vanishing point).

## Types

### `type M4`
[src/blender_link/camera.rs:20](../../../src/blender_link/camera.rs#L20)

```rust
pub type M4 = [f64; 16];
```

A 4×4 matrix, row-major: element (row r, column c) is at `r * 4 + c`.

### `struct CamFrame`
[src/blender_link/camera.rs:24](../../../src/blender_link/camera.rs#L24)

One frame's camera, as Blender sends it.

| Field | Type | Meaning |
|---|---|---|
| `i` | `usize` | Animator's frame, counted from 0. |
| `world` | `M4` | The camera's world matrix: where it is and which way it faces. |
| `view` | `M4` | Its inverse: world to camera space. |
| `proj` | `M4` | Camera space to the GPU's clip space, for Animator's frame size. |

### `type Uv`
[src/blender_link/camera.rs:34](../../../src/blender_link/camera.rs#L34)

```rust
pub type Uv = [f64; 2];
```

Where the frame's corners are: (0, 0) the top-left, (1, 1) the bottom-right — down, like the canvas, not up like Blender's.

### `const FAR`
[src/blender_link/camera.rs:52](../../../src/blender_link/camera.rs#L52)

```rust
const FAR: f64 = 1e4;
```

How far off-frame, in half-frames, a vanishing point is still placed where it is. Past it, it is pulled in along the same way: far enough for lines to it to read as parallel, near enough for `f32`.

### `enum FloorError`
[src/blender_link/camera.rs:114](../../../src/blender_link/camera.rs#L114)

Why no floor could be laid.

| Variant | Meaning |
|---|---|
| `Level` | The camera sits at the floor's height: the floor shows edge-on. |
| `Behind` | Not even a small square of floor is in front of the camera. |

### `struct Floor`
[src/blender_link/camera.rs:135](../../../src/blender_link/camera.rs#L135)

The square of floor the grid is drawn on.

| Field | Type | Meaning |
|---|---|---|
| `corners` | `[[f64; 3]; 4]` | World corners, TL TR BR BL as the reference frame sees them: far edge first, left to right. |
| `cells` | `u32` | Cells along each side: one world unit each where the square allows. |
| `lost` | `Vec<usize>` | Frames (Animator's) the square goes behind the camera on, even at its smallest. They get no key. |

### `const SIDE_MAX`
[src/blender_link/camera.rs:147](../../../src/blender_link/camera.rs#L147)

```rust
const SIDE_MAX: f64 = 24.0;
```

Largest and smallest a floor square may be, in world units.

### `const SIDE_MIN`
[src/blender_link/camera.rs:148](../../../src/blender_link/camera.rs#L148)

```rust
const SIDE_MIN: f64 = 1.0;
```

Smallest the floor square is halved down to, in world units, before frames that still can't see it are given up on.

### `const NEAR`
[src/blender_link/camera.rs:152](../../../src/blender_link/camera.rs#L152)

```rust
const NEAR: f64 = 1e-2;
```

A corner closer than this to the camera's plane counts as behind it: its place on screen would race off to infinity.

### `struct Pose`
[src/blender_link/camera.rs:244](../../../src/blender_link/camera.rs#L244)

The floor as one frame sees it: its corners, and where verticals meet.

| Field | Type | Meaning |
|---|---|---|
| `corners` | `[Uv; 4]` | The floor square's corners in the frame, TL TR BR BL. |
| `up` | `Option<Uv>` | Where vertical lines meet in the frame (far off when they stay parallel). |

## Free functions

### `mul`
[src/blender_link/camera.rs:36](../../../src/blender_link/camera.rs#L36)

```rust
fn mul(m: &M4, v: [f64; 4]) -> [f64; 4]
```

Matrix × column vector.

### `norm3`
[src/blender_link/camera.rs:40](../../../src/blender_link/camera.rs#L40)

```rust
fn norm3(v: [f64; 3]) -> [f64; 3]
```

A 3D vector scaled to length 1 (left alone when it is nearly zero).

### `ndc_to_uv`
[src/blender_link/camera.rs:54](../../../src/blender_link/camera.rs#L54)

```rust
fn ndc_to_uv(x: f64, y: f64) -> Uv
```

From the GPU's −1…1 frame coordinates (y up) to 0…1 frame coordinates with y down, like the canvas.

## `impl CamFrame`

### `CamFrame::position`
[src/blender_link/camera.rs:59](../../../src/blender_link/camera.rs#L59)

```rust
pub fn position(&self) -> [f64; 3]
```

Where the camera is in the world: the translation column of its world matrix.

### `CamFrame::forward`
[src/blender_link/camera.rs:64](../../../src/blender_link/camera.rs#L64)

```rust
pub fn forward(&self) -> [f64; 3]
```

The way the camera looks: down its own −Z.

### `CamFrame::ortho`
[src/blender_link/camera.rs:69](../../../src/blender_link/camera.rs#L69)

```rust
pub fn ortho(&self) -> bool
```

An orthographic camera, whose lines never converge.

### `CamFrame::pitch`
[src/blender_link/camera.rs:74](../../../src/blender_link/camera.rs#L74)

```rust
pub fn pitch(&self) -> f64
```

How far the camera looks above (+) or below (−) level, in degrees.

### `CamFrame::clip`
[src/blender_link/camera.rs:78](../../../src/blender_link/camera.rs#L78)

```rust
fn clip(&self, p: [f64; 4]) -> [f64; 4]
```

A world point or direction through view and projection: the GPU's clip-space coordinates, before the divide by `w`.

### `CamFrame::depth`
[src/blender_link/camera.rs:83](../../../src/blender_link/camera.rs#L83)

```rust
pub fn depth(&self, p: [f64; 3]) -> f64
```

How far in front of the camera world point `p` is.

### `CamFrame::to_frame`
[src/blender_link/camera.rs:88](../../../src/blender_link/camera.rs#L88)

```rust
pub fn to_frame(&self, p: [f64; 3]) -> Option<Uv>
```

Where world point `p` shows in the frame, or `None` behind the camera.

### `CamFrame::vanishing`
[src/blender_link/camera.rs:99](../../../src/blender_link/camera.rs#L99)

```rust
pub fn vanishing(&self, d: [f64; 3]) -> Option<Uv>
```

Where lines running in world direction `d` meet in the frame — far off along them when they stay parallel. `None` for lines that show as points (`d` straight along an orthographic camera's view).

## `impl FloorError`

### `FloorError::message`
[src/blender_link/camera.rs:122](../../../src/blender_link/camera.rs#L122)

```rust
pub fn message(self) -> &'static str
```

What the app says when no floor can be laid: a toast saying why and what to change in Blender.

## Free functions

### `visible`
[src/blender_link/camera.rs:154](../../../src/blender_link/camera.rs#L154)

```rust
fn visible(f: &CamFrame, corners: &[[f64; 3]; 4]) -> bool
```

Whether every corner of a square is in front of the camera on frame `f`, far enough not to race off to infinity.

### `floor`
[src/blender_link/camera.rs:167](../../../src/blender_link/camera.rs#L167)

```rust
pub fn floor(reference: &CamFrame, ground: f64, frames: &[CamFrame]) -> Result<Floor, FloorError>
```

The floor at height `ground` that `reference` looks at, seen on every one of `frames` too where it can be.

Its middle is where the camera's line of sight meets the floor — or, when that is past the horizon or far off, a point ahead of the camera a few camera heights out. Its side is three quarters of its distance from the camera, in whole units, and its edges fall on whole units. A square some frame sees behind the camera is halved until every frame sees it, or it reaches one unit and those frames are left out.

### `ordered`
[src/blender_link/camera.rs:226](../../../src/blender_link/camera.rs#L226)

```rust
fn ordered(f: &CamFrame, sq: [[f64; 3]; 4]) -> [[f64; 3]; 4]
```

A square's corners, in order round it, as TL TR BR BL for `f`: the edge furthest from the camera first, its left end first.

### `pose`
[src/blender_link/camera.rs:250](../../../src/blender_link/camera.rs#L250)

```rust
pub fn pose(f: &CamFrame, floor: &Floor) -> Option<Pose>
```

`floor` through `f`'s camera, or `None` when it is behind it.

### `verticals_lean`
[src/blender_link/camera.rs:263](../../../src/blender_link/camera.rs#L263)

```rust
pub fn verticals_lean(frames: &[CamFrame]) -> bool
```

Whether verticals lean on any of `frames` — a perspective camera looking more than a degree up or down — and so want a third vanishing point.

## Tests

### `mod tests`

Run with `cargo test blender_link::camera::tests` · 10 tests

| Test | What it checks |
|---|---|
| [`projection_matches_blender`](../../../src/blender_link/camera.rs#L337) | The projection agrees with Blender's own `world_to_camera_view`, on a camera and floor square read from Blender 5.3 (rounded to four places there, so to about a thousandth here). |
| [`floor_lies_ahead_with_its_far_edge_on_top`](../../../src/blender_link/camera.rs#L360) | Floor lies ahead with its far edge on top. |
| [`verticals_meet_below_a_camera_looking_down`](../../../src/blender_link/camera.rs#L384) | Verticals meet below a camera looking down. |
| [`a_level_camera_keeps_verticals_parallel`](../../../src/blender_link/camera.rs#L394) | A level camera keeps verticals parallel. |
| [`a_turned_camera_gives_two_vanishing_points`](../../../src/blender_link/camera.rs#L406) | A turned camera gives two vanishing points. |
| [`a_camera_at_floor_height_is_refused`](../../../src/blender_link/camera.rs#L421) | A camera at floor height is refused. |
| [`the_floor_is_taken_at_the_cursors_height`](../../../src/blender_link/camera.rs#L427) | The floor is taken at the cursors height. |
| [`a_camera_looking_up_still_finds_floor_ahead`](../../../src/blender_link/camera.rs#L434) | A camera looking up still finds floor ahead. |
| [`a_camera_passing_over_the_square_shrinks_it_or_drops_frames`](../../../src/blender_link/camera.rs#L442) | A camera passing over the square shrinks it or drops frames. |
| [`an_orthographic_camera_keeps_parallels_parallel`](../../../src/blender_link/camera.rs#L458) | An orthographic camera keeps parallels parallel. |

**Test helpers** (used only by the tests above):

- [`view_of`](../../../src/blender_link/camera.rs#L272) — A rigid world matrix's inverse: the view matrix.
- [`persp`](../../../src/blender_link/camera.rs#L288) — Blender's projection for a `lens` mm lens on a 36 mm sensor fitted across the wider side of a `w`×`h` frame.
- [`ortho`](../../../src/blender_link/camera.rs#L300) — Ortho.
- [`looking`](../../../src/blender_link/camera.rs#L312) — A camera at `eye` looking at `at`, world up +Z, as Blender's Track To would aim it.
- [`close`](../../../src/blender_link/camera.rs#L329) — Close.
