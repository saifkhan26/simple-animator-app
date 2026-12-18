# `src/blender_link/live_tests.rs` — the link tested against a real Blender

> **Source:** [src/blender_link/live_tests.rs](../../../src/blender_link/live_tests.rs) · **Module:** `crate::blender_link::live_tests` · **Size:** 486 lines · Line links as of commit `119096d`

## What this file is for

Tests that run the link against a **real Blender**: a throwaway one started with
`--factory-startup`, so none of your Blender settings or files are read or written. A small
script builds a scene (a cube on a floor, the camera tracking it while it moves), loads the
add-on straight from `blender-addon/`, and points it at a port the test listens on.

They are `#[ignore]`d and also skip themselves unless `ANIMATOR_TEST_BLENDER` holds the path
to `blender.exe`:

```text
ANIMATOR_TEST_BLENDER="C:/Program Files/Blender Foundation/Blender 5.3/blender.exe" \
  cargo test --bin animator-app live_ -- --ignored --nocapture --test-threads=1
```

With `ANIMATOR_TEST_OUT` set to a folder they also write PNGs of the grabbed frames with the
computed floor grid drawn over them — the quickest way to see that grid and picture agree.
The scene script reads a few more variables the tests set for themselves:
`ANIMATOR_TEST_RES` (the render resolution, `1080x1920` for a portrait camera),
`ANIMATOR_TEST_OVERLAYS` (`0` turns the viewport's overlays off) and `ANIMATOR_TEST_CAMVIEW`
(the viewport looks through the camera).
[app/blender.rs](../app/blender.md) has one more live test, through the app itself.

## Types

### `const SCENE`
[src/blender_link/live_tests.rs:27](../../../src/blender_link/live_tests.rs#L27)

```rust
const SCENE: &str = r#"
import bpy, os, sys
scene = bpy.context.scene
scene.render.fps = 24
cam = scene.camera
cube = bpy.data.objects["Cube"]
// …
```

The scene, built before the add-on is registered.

### `struct Blender`
[src/blender_link/live_tests.rs:66](../../../src/blender_link/live_tests.rs#L66)

A Blender process started for a test. Dropping it kills the process, so a failed test leaves none running.

| Field | Type | Meaning |
|---|---|---|
| `child` | `Child` | The running Blender. |

### `struct Cameras`
[src/blender_link/live_tests.rs:156](../../../src/blender_link/live_tests.rs#L156)

A camera answer, taken apart.

| Field | Type | Meaning |
|---|---|---|
| `still` | `bool` | Nothing moves the camera, so one frame came back. |
| `frames` | `Vec<CamFrame>` | The camera on each frame sent. |
| `cursor` | `[f64; 3]` | Blender's 3D cursor. |
| `shape` | `[f64; 2]` | The camera frame's shape the projections are for. |

## `impl Drop for Blender`

### `Blender::drop`
[src/blender_link/live_tests.rs:71](../../../src/blender_link/live_tests.rs#L71)

```rust
fn drop(&mut self)
```

Kills the test's Blender and waits for it to go.

## Free functions

### `blender_exe`
[src/blender_link/live_tests.rs:77](../../../src/blender_link/live_tests.rs#L77)

```rust
pub(crate) fn blender_exe() -> Option<PathBuf>
```

The Blender to test with, from `ANIMATOR_TEST_BLENDER`; `None` skips the live tests.

### `out_dir`
[src/blender_link/live_tests.rs:81](../../../src/blender_link/live_tests.rs#L81)

```rust
pub(crate) fn out_dir() -> Option<PathBuf>
```

Where to write pictures of what came back, from `ANIMATOR_TEST_OUT`; `None` writes none.

### `launch`
[src/blender_link/live_tests.rs:85](../../../src/blender_link/live_tests.rs#L85)

```rust
pub(crate) fn launch(exe: &Path, port: u16, env: &[(&str, &str)]) -> Blender
```

Starts Blender with `--factory-startup` on the test scene script, the add-on pointed at `port` through `ANIMATOR_LINK_PORT`, and any extra environment (`ANIMATOR_TEST_SHADING`, `ANIMATOR_TEST_ENGINE`, `ANIMATOR_TEST_STILL`). An empty value removes the variable instead: the port-file test takes `ANIMATOR_LINK_PORT` away so the add-on has to read the file.

### `pump`
[src/blender_link/live_tests.rs:110](../../../src/blender_link/live_tests.rs#L110)

```rust
fn pump(link: &Link, secs: u64, mut on: impl FnMut(Event) -> bool)
```

Poll `link` until `done` says so, or panic after `secs`.

### `connect`
[src/blender_link/live_tests.rs:123](../../../src/blender_link/live_tests.rs#L123)

```rust
fn connect(env: &[(&str, &str)]) -> Option<(Link, Blender)>
```

Listens on a free port, starts Blender on it, and waits (up to 90 s) for its hello.

### `grab`
[src/blender_link/live_tests.rs:138](../../../src/blender_link/live_tests.rs#L138)

```rust
fn grab(link: &Link, id: u64, frames: Vec<usize>, w: u32, h: u32) -> (Vec<(usize, Canvas, u64)>, Duration)
```

Sends a Grab and collects its frames until Done; fails on an error or a missing frame. Returns how long it took.

### `cameras`
[src/blender_link/live_tests.rs:163](../../../src/blender_link/live_tests.rs#L163)

```rust
fn cameras(link: &Link, id: u64, frames: Vec<usize>) -> Cameras
```

Sends a Camera request and returns its answer: whether the camera is still, its frames, and the 3D cursor.

### `with_grid`
[src/blender_link/live_tests.rs:178](../../../src/blender_link/live_tests.rs#L178)

```rust
fn with_grid(c: &Canvas, pose: &camera::Pose, cells: u32) -> image::RgbaImage
```

`c` with the floor quad and its cells drawn over it, for looking at.

### `run`
[src/blender_link/live_tests.rs:208](../../../src/blender_link/live_tests.rs#L208)

```rust
fn run(env: &[(&str, &str)], tag: &str)
```

The shared live check, run once per shading: camera on every frame, a few grabs with a repeat, the whole shot timed, a cancel part way, and a half-size grab.

### `grab_once`
[src/blender_link/live_tests.rs:355](../../../src/blender_link/live_tests.rs#L355)

```rust
fn grab_once(env: &[(&str, &str)]) -> Option<Canvas>
```

Frame 0 grabbed small from a Blender set up by `env`.

### `diff`
[src/blender_link/live_tests.rs:361](../../../src/blender_link/live_tests.rs#L361)

```rust
fn diff(a: &Canvas, b: &Canvas) -> usize
```

How many pixels differ between two frames of the same size.

## Tests

### Tests in this file

Run with `cargo test blender_link::live_tests` · 8 tests

| Test | What it checks |
|---|---|
| [`live_solid`](../../../src/blender_link/live_tests.rs#L288) | Live solid. |
| [`live_material_preview`](../../../src/blender_link/live_tests.rs#L294) | Live material preview. |
| [`live_cycles_rendered_is_refused`](../../../src/blender_link/live_tests.rs#L300) | Live cycles rendered is refused. |
| [`live_finds_animator_through_the_port_file`](../../../src/blender_link/live_tests.rs#L323) | With no port given, the add-on finds Animator through the port file, on whatever port Animator got. Blender's config folder is a scratch one holding only that file. |
| [`live_still_camera_sends_one_frame`](../../../src/blender_link/live_tests.rs#L344) | Live still camera sends one frame. |
| [`live_overlays_follow_the_viewport`](../../../src/blender_link/live_tests.rs#L370) | The grab shows the viewport's overlays when they're on (the floor grid, the cube's selection outline, the light), none when they're off — and looking through the camera in the viewport changes nothing. |
| [`live_portrait_camera_fits_inside`](../../../src/blender_link/live_tests.rs#L402) | A portrait camera into a landscape box comes back whole: its own shape, as tall as the box, and the floor grid still on its floor. |
| [`live_a_sent_camera_sees_the_grid`](../../../src/blender_link/live_tests.rs#L431) | A camera sent to Blender sees the floor's points where the grid has them, by Blender's own projection — one still, and one panned over frames. |
