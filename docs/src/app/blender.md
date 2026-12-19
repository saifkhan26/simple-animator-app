# `src/app/blender.rs` — File ▸ Blender on the app's side

> **Source:** [src/app/blender.rs](../../../src/app/blender.rs) · **Module:** `crate::app::blender` · **Size:** 1327 lines · Line links as of commit `a106d60`

## What this file is for

The app's side of **File ▸ Blender**: it starts the server from
[blender_link.rs](../blender_link.md), sends the requests, and turns Blender's answers into
project changes. Each menu action does one job:

* **Get perspective from camera** asks for the scene camera on every frame and lays a floor
  grid from it ([blender_link/camera.rs](../blender_link/camera.md)). The grid is marked
  `from_blender`; the first run adds it, later runs update it (one undo step). A moving camera
  keys it on every frame.
* **Camera view to background** grabs the camera's view on the current frame and puts it in
  place of the drawing that frame shows on the **"Blender camera"** layer — a reference layer
  at the bottom of the stack, made the first time.
* **Camera frames to background…** grabs a range (every frame, on twos or threes, full or half
  size) onto that layer, to the end of the timeline or to any frame past it — the timeline
  grows to fit, in the same undo step. Frames that come back identical share one drawing;
  repeats in a row are held.
* **Grab again** repeats the last of those two on the frames it was of, without the dialog, for
  what has changed in Blender since (`last_grab`).
* **Send perspective to Blender** goes the other way: `blender_cameras` works out the camera the
  active grid needs ([blender_link/solve.rs](../blender_link/solve.md)), lays Animator's own
  camera over it, and sends it for the add-on to put on a camera of its own. One camera when
  nothing moves, one for every frame when the grid or the camera does.

The layer sits in the camera frame where it is when the action is chosen. Blender's camera
keeps its own shape: a grab is drawn as large as fits inside the camera frame and sits centred
in it, so a portrait Blender camera in a landscape frame comes in whole, with empty sides. The
grid is fitted the same way ([`fit_inside`](#fit_inside)), so the two still agree. A grab shows
Blender's viewport overlays when they're on there. Nothing about the link is saved in the `.anim`: the layer is found again by its
name and the grid by its mark. While a request runs, a strip at the bottom of the window
shows its progress with a Stop button (Esc).

## Types

### `const LAYER_NAME`
[src/app/blender.rs:49](../../../src/app/blender.rs#L49)

```rust
pub const LAYER_NAME: &str = "Blender camera";
```

The layer grabs land on, found again by its name — rename it and the next grab makes a new one.

### `const GRID_COLOR`
[src/app/blender.rs:52](../../../src/app/blender.rs#L52)

```rust
const GRID_COLOR: [u8; 3] = [240, 140, 40];
```

A Blender grid's colour, so it reads apart from hand-made ones.

### `const MAX_GRAB_FRAME`
[src/app/blender.rs:55](../../../src/app/blender.rs#L55)

```rust
pub const MAX_GRAB_FRAME: usize = 99_999;
```

Last frame Camera frames to background… can be set to grab to.

### `struct BlenderState`
[src/app/blender.rs:59](../../../src/app/blender.rs#L59)

The link's state on the app's side. Session-only, but for the two settings, which live in the workspace preferences.

| Field | Type | Meaning |
|---|---|---|
| `listen` | `bool` | Listen for Blender at all (Settings ▸ Blender). |
| `port` | `u16` | The loopback port to listen on (Settings ▸ Blender). |
| `link` | `Option<Link>` | The server, while listening. |
| `listen_error` | `Option<String>` | Why listening failed: most likely another Animator has the port. |
| `peer` | `Option<Peer>` | The linked Blender, once it said hello. |
| `job` | `Option<Job>` | The request in flight, if any. One at a time. |
| `next_id` | `u64` | Id for the next request. |
| `dialog` | `Option<GrabDialog>` | Camera frames to background…: open, with what it is set to. |
| `last_dialog` | `Option<GrabDialog>` | How it was last set, to open with next time this session. |
| `last_grab` | `Option<LastGrab>` | What was grabbed last, for Grab again. The open project's. |
| `cell_size` | `f64` | How big one cell of a grid sent to Blender is there, in its units. |
| `wake` | `Option<link::Wake>` | Wakes the frame loop when the link hears something. `None` in tests, which never listen. |

### `struct Peer`
[src/app/blender.rs:83](../../../src/app/blender.rs#L83)

The Blender at the other end.

| Field | Type | Meaning |
|---|---|---|
| `blender` | `String` | Its version, as Blender gives it (`5.3.0`). |
| `file` | `String` | The open `.blend`'s file name, or `unsaved`. |
| `proto` | `u32` | The protocol its add-on speaks; another than [`PROTO`](../blender_link.md#const-proto) means it needs reinstalling. |
| `can` | `Vec<String>` | What its add-on can do besides the protocol's first requests. |

### `enum LastGrab`
[src/app/blender.rs:93](../../../src/app/blender.rs#L93)

What Grab again grabs.

| Variant | Meaning |
|---|---|
| `Frame(usize)` | One frame, by Camera view to background. |
| `Range(GrabDialog)` | A range, as the dialog was set. |

### `struct GrabDialog`
[src/app/blender.rs:100](../../../src/app/blender.rs#L100)

Camera frames to background…, as set. Frames are the timeline's, from 0.

| Field | Type | Meaning |
|---|---|---|
| `from` | `usize` | First frame to grab. |
| `to_end` | `bool` | Grab to the timeline's last frame, whatever `to` says. |
| `to` | `usize` | Last frame to grab, when not `to_end`. Past the timeline's end, the timeline grows to it. |
| `every` | `usize` | 1, 2 or 3: every frame, on twos, on threes. |
| `half` | `bool` | Grab at half the camera frame's width and height. |

### `enum Status`
[src/app/blender.rs:113](../../../src/app/blender.rs#L113)

How the link stands, for the File ▸ Blender menu and Settings.

| Variant | Meaning |
|---|---|
| `Off` | Settings ▸ Blender has the link off. |
| `Failed(&'a str)` | The port couldn't be listened on. |
| `Waiting(u16)` | Listening on this port, no Blender yet. |
| `Linked(&'a Peer)` | A Blender is connected and speaks this protocol. |
| `Outdated(&'a Peer)` | A Blender whose add-on speaks another protocol. |

### `enum JobKind`
[src/app/blender.rs:123](../../../src/app/blender.rs#L123)

What the request in flight was for, and what its answer needs: the frame the floor is chosen on and the camera where it was (perspective), or where the frames go, at what size, under which camera (grab).

| Variant | Meaning |
|---|---|
| `Perspective { reference: usize, cam: Camera }` | `reference`: the frame the floor is chosen on. `cam`: where the camera frame was when asked. |
| `Grab { at: Placement, size: (u32, u32), full: (u32, u32), cam: Camera }` | Where the frames go, the size they are grabbed at and the camera frame's full size, and the camera they are placed under. |
| `Send { lens: f64 }` | The lens sent, in mm, for the message once it is there. |

### `struct Job`
[src/app/blender.rs:132](../../../src/app/blender.rs#L132)

The one request in flight: its id (answers to any other are ignored), what it is for, how many frames were asked for, and the frames come back so far. Nothing touches the project until it is done.

| Field | Type | Meaning |
|---|---|---|
| `id` | `u64` | The request's id; answers to any other are ignored. |
| `kind` | `JobKind` | What it is for. |
| `total` | `usize` | Frames asked for. |
| `got` | `Vec<(usize, Canvas, u64)>` | Frames come back so far: frame, cell, pixel hash. |

### `struct Placement`
[src/app/blender.rs:142](../../../src/app/blender.rs#L142)

Where a grab's frames go on the layer.

| Field | Type | Meaning |
|---|---|---|
| `single` | `bool` | One frame, replacing the drawing it shows (`from`), rather than a range. |
| `from` | `usize` | First frame (the only one, for a single grab). |
| `to` | `usize` | Last frame of a range. |

## `impl BlenderState`

### `BlenderState::new`
[src/app/blender.rs:151](../../../src/app/blender.rs#L151)

```rust
pub fn new(listen: bool, port: u16) -> Self
```

Not listening yet: [`AppState::start_blender_link`](#appstatestart_blender_link) does that once the window is up. A port of 0 (an old or missing setting) becomes the default.

### `BlenderState::status`
[src/app/blender.rs:168](../../../src/app/blender.rs#L168)

```rust
pub fn status(&self) -> Status<'_>
```

How the link stands, for the menu and Settings: off, failed to listen, waiting for a Blender, linked, or linked to an add-on of another version.

### `BlenderState::ready`
[src/app/blender.rs:183](../../../src/app/blender.rs#L183)

```rust
pub fn ready(&self) -> bool
```

Whether the actions can ask Blender anything now.

### `BlenderState::busy`
[src/app/blender.rs:187](../../../src/app/blender.rs#L187)

```rust
pub fn busy(&self) -> bool
```

Whether a request is in flight.

### `BlenderState::listening_port`
[src/app/blender.rs:193](../../../src/app/blender.rs#L193)

```rust
pub fn listening_port(&self) -> Option<u16>
```

The port being listened on, if any.

### `BlenderState::fake_peer`
[src/app/blender.rs:199](../../../src/app/blender.rs#L199)

```rust
pub fn fake_peer(&mut self, blender: &str, file: &str)
```

Linked to a Blender that isn't there, for pictures of the UI.

### `BlenderState::progress`
[src/app/blender.rs:209](../../../src/app/blender.rs#L209)

```rust
pub fn progress(&self) -> Option<(String, Option<f32>)>
```

What a running request has got to: its label, and how far along (`None` while there is nothing to count).

### `BlenderState::grab_again_text`
[src/app/blender.rs:223](../../../src/app/blender.rs#L223)

```rust
pub fn grab_again_text(&self) -> String
```

What Grab again would grab, in words.

### `BlenderState::remember_dialog`
[src/app/blender.rs:236](../../../src/app/blender.rs#L236)

```rust
pub fn remember_dialog(&mut self, d: GrabDialog)
```

Keep the dialog's settings for the next time it opens.

### `BlenderState::next_id`
[src/app/blender.rs:240](../../../src/app/blender.rs#L240)

```rust
fn next_id(&mut self) -> u64
```

A fresh request id.

## `impl AppState`

### `AppState::start_blender_link`
[src/app/blender.rs:250](../../../src/app/blender.rs#L250)

```rust
pub fn start_blender_link(&mut self, ctx: &egui::Context)
```

Listen for Blender, as Settings has it. Called once the window is up: the link wakes the frame loop through `ctx`.

### `AppState::restart_blender_link`
[src/app/blender.rs:258](../../../src/app/blender.rs#L258)

```rust
pub fn restart_blender_link(&mut self)
```

Stop listening and start again with the current settings. A request in flight is dropped.

### `AppState::blender_can_ask`
[src/app/blender.rs:291](../../../src/app/blender.rs#L291)

```rust
fn blender_can_ask(&mut self) -> bool
```

Whether a File ▸ Blender action can go ahead; says why not if it can't.

### `AppState::blender_send`
[src/app/blender.rs:310](../../../src/app/blender.rs#L310)

```rust
fn blender_send(&mut self, req: Request) -> bool
```

Sends a request to the linked Blender. If it can't go, the job is dropped and a toast says so.

### `AppState::dispatch_blender`
[src/app/blender.rs:321](../../../src/app/blender.rs#L321)

```rust
pub(super) fn dispatch_blender(&mut self, a: Action)
```

The File ▸ Blender actions, from a key or a pie. Unlike the menu, which greys them out, a key pressed with no Blender ready says why.

### `AppState::blender_get_perspective`
[src/app/blender.rs:337](../../../src/app/blender.rs#L337)

```rust
pub fn blender_get_perspective(&mut self)
```

File ▸ Blender ▸ Get perspective from camera.

### `AppState::blender_grab_frame`
[src/app/blender.rs:356](../../../src/app/blender.rs#L356)

```rust
pub fn blender_grab_frame(&mut self)
```

File ▸ Blender ▸ Camera view to background.

### `AppState::blender_grab_one`
[src/app/blender.rs:360](../../../src/app/blender.rs#L360)

```rust
fn blender_grab_one(&mut self, f: usize)
```

Grabs frame `f` onto the Blender camera layer and remembers it for **Grab again**.

### `AppState::blender_grab_again`
[src/app/blender.rs:368](../../../src/app/blender.rs#L368)

```rust
pub fn blender_grab_again(&mut self)
```

File ▸ Blender ▸ Grab again: the last grab once more, on the frames it was of rather than the playhead's — for bringing in what changed in Blender since. The current frame before there has been one.

### `AppState::blender_send_perspective`
[src/app/blender.rs:379](../../../src/app/blender.rs#L379)

```rust
pub fn blender_send_perspective(&mut self)
```

File ▸ Blender ▸ Send perspective to Blender: the active grid as a camera there. A grid or a camera here that moves sends one for every frame.

### `AppState::blender_cameras`
[src/app/blender.rs:413](../../../src/app/blender.rs#L413)

```rust
fn blender_cameras(&self) -> Result<Vec<solve::BlenderCamera>, String>
```

The camera Blender needs to see the active grid as Animator's camera shows it: one for the current frame, or for every frame when the grid or the camera moves. The grid's middle goes at Blender's 3D cursor, on a whole cell so its lines fall on Blender's. Why not, when there is none.

### `AppState::open_blender_grab_dialog`
[src/app/blender.rs:462](../../../src/app/blender.rs#L462)

```rust
pub fn open_blender_grab_dialog(&mut self)
```

Camera frames to background…: open its dialog over the whole timeline, or as it was last set.

### `AppState::blender_grab_range`
[src/app/blender.rs:472](../../../src/app/blender.rs#L472)

```rust
pub fn blender_grab_range(&mut self, d: GrabDialog)
```

The dialog's Grab.

### `AppState::blender_grab`
[src/app/blender.rs:480](../../../src/app/blender.rs#L480)

```rust
fn blender_grab(&mut self, at: Placement, frames: Vec<usize>, half: bool)
```

Starts a grab of `frames`: at the camera frame's size (or half, capped to the GPU's texture limit), placed under the camera as it is on the current frame.

### `AppState::cancel_blender_job`
[src/app/blender.rs:499](../../../src/app/blender.rs#L499)

```rust
pub fn cancel_blender_job(&mut self)
```

Stop the request in flight. Nothing it sent is used.

### `AppState::save_blender_addon`
[src/app/blender.rs:508](../../../src/app/blender.rs#L508)

```rust
pub fn save_blender_addon(&mut self)
```

File ▸ Blender ▸ Save Blender add-on…

### `AppState::poll_blender`
[src/app/blender.rs:531](../../../src/app/blender.rs#L531)

```rust
pub(super) fn poll_blender(&mut self)
```

Per frame: take in what Blender sent.

### `AppState::apply_blender_frames`
[src/app/blender.rs:588](../../../src/app/blender.rs#L588)

```rust
fn apply_blender_frames(&mut self, job: Job)
```

A finished grab: works out the layer transform that fills the camera frame (doubled for a half-size grab) and puts the frames on the layer with [`place_frames`](#place_frames), as one undo step.

### `AppState::apply_blender_camera`
[src/app/blender.rs:615](../../../src/app/blender.rs#L615)

```rust
fn apply_blender_camera(
    &mut self,
    reference: usize,
    cam: Camera,
    still: bool,
    frames: Vec<CamFrame>,
    cursor: [f64; 3],
    shape: [f64; 2],
)
```

A camera answer: lays the floor ([`camera::floor`](../blender_link/camera.md#floor)), turns each frame's pose into grid coordinates through the camera frame, and makes or updates the `from_blender` grid — keyed on every frame when the poses differ, with a third vanishing point when the camera tilts. Shows the grids, and warns about frames that couldn't see the floor.

## `impl GrabDialog`

### `GrabDialog::settled`
[src/app/blender.rs:730](../../../src/app/blender.rs#L730)

```rust
pub fn settled(self, last: usize) -> Self
```

As it can be with a timeline whose last frame is `last`: a start past the end it grabs to pulled back, an end before the start pushed on.

### `GrabDialog::frames`
[src/app/blender.rs:737](../../../src/app/blender.rs#L737)

```rust
pub fn frames(&self, last: usize) -> (usize, usize)
```

First and last frame it grabs.

## Free functions

### `fit_inside`
[src/app/blender.rs:746](../../../src/app/blender.rs#L746)

```rust
pub fn fit_inside(outer: (f32, f32), shape: [f64; 2]) -> (f32, f32)
```

The size of a frame shaped `shape` (width, height) fitted inside one `outer` in size: as large as fits, never cut. A shape with no size fills it.

### `centroid`
[src/app/blender.rs:755](../../../src/app/blender.rs#L755)

```rust
fn centroid(c: &[P; 4]) -> P
```

The middle of four points: where a missing vertical vanishing point is put rather than nowhere.

### `grab_size`
[src/app/blender.rs:761](../../../src/app/blender.rs#L761)

```rust
pub fn grab_size(full: (u32, u32), half: bool, max_tex: u32) -> (u32, u32)
```

How big to grab a `full`-sized camera frame: as is or half, and never past what a texture can hold.

### `blender_layer`
[src/app/blender.rs:772](../../../src/app/blender.rs#L772)

```rust
pub fn blender_layer(p: &Project) -> Option<usize>
```

The `LAYER_NAME` layer, if there is one.

### `place_frames`
[src/app/blender.rs:787](../../../src/app/blender.rs#L787)

```rust
pub fn place_frames(p: &mut Project, mut got: Vec<(usize, Canvas, u64)>, at: Placement, xf: Transform) -> usize
```

Put grabbed frames on the `LAYER_NAME` layer — made at the bottom of the stack as a reference layer if there is none — placed by `xf`.

A single frame replaces the drawing its frame shows, for as long as that drawing is held; on a layer with nothing on it, it shows on every frame. A range clears its frames and keys each grabbed one, holding repeats; the frame after it keeps showing what it showed. Equal frames share a cell. Returns the layer's index.

### `same_pixels`
[src/app/blender.rs:857](../../../src/app/blender.rs#L857)

```rust
fn same_pixels(a: &Canvas, b: &Canvas) -> bool
```

Whether two cells hold the same pixels: the check behind a hash match, before a frame is given an existing cell.

## Tests

### `mod tests`

Run with `cargo test app::blender::tests` · 22 tests

| Test | What it checks |
|---|---|
| [`a_first_grab_makes_a_bottom_reference_layer`](../../../src/app/blender.rs#L892) | A first grab makes a bottom reference layer. |
| [`one_frame_on_an_empty_layer_shows_on_every_frame`](../../../src/app/blender.rs#L905) | One frame on an empty layer shows on every frame. |
| [`one_frame_replaces_the_drawing_it_shows_over_its_hold`](../../../src/app/blender.rs#L916) | One frame replaces the drawing it shows over its hold. |
| [`a_range_keys_its_frames_holds_repeats_and_shares_equal_ones`](../../../src/app/blender.rs#L932) | A range keys its frames holds repeats and shares equal ones. |
| [`a_range_on_twos_holds_between_and_keeps_what_follows`](../../../src/app/blender.rs#L953) | A range on twos holds between and keeps what follows. |
| [`a_renamed_layer_is_left_alone`](../../../src/app/blender.rs#L967) | A renamed layer is left alone. |
| [`the_layer_sits_in_the_camera_frame`](../../../src/app/blender.rs#L978) | The layer sits in the camera frame. |
| [`grabs_are_capped_to_the_texture_limit`](../../../src/app/blender.rs#L990) | Grabs are capped to the texture limit. |
| [`a_grid_from_blender_goes_back_as_the_same_camera`](../../../src/app/blender.rs#L999) | Sent back, the grid Blender's camera gave makes that camera again: its lens, and its place over the floor. |
| [`a_pan_here_shifts_the_lens_there`](../../../src/app/blender.rs#L1020) | A pan of Animator's camera over a still grid is a shifted lens on every frame, from one spot. |
| [`what_cannot_be_sent_says_why`](../../../src/app/blender.rs#L1039) | What cannot be sent says why. |
| [`grab_again_repeats_the_last_grab`](../../../src/app/blender.rs#L1056) | Grab again repeats the last grab. |
| [`perspective_makes_then_updates_one_keyed_grid`](../../../src/app/blender.rs#L1071) | A whole Get perspective answer, through the app: a grid made, marked, keyed when the camera moves, and updated — not added to — after. |
| [`a_level_camera_gets_no_third_point`](../../../src/app/blender.rs#L1097) | A level camera gets no third point. |
| [`grid_corners_follow_the_camera_frame`](../../../src/app/blender.rs#L1110) | The grid's corners land where Blender's camera sees the floor's, through Animator's camera frame — here pushed in and moved over. |
| [`a_frame_fits_inside_keeping_its_shape`](../../../src/app/blender.rs#L1126) | A frame fits inside keeping its shape. |
| [`a_portrait_camera_s_grid_fits_inside_the_frame`](../../../src/app/blender.rs#L1136) | A portrait Blender camera in a landscape frame: the grid is laid in Blender's frame, fitted centred inside Animator's — as grabs are. |
| [`a_narrow_grab_sits_centred_in_the_frame`](../../../src/app/blender.rs#L1159) | A grab narrower than the frame — Blender's portrait camera — sits centred in it, through the compositor's own path. |
| [`a_range_past_the_end_grows_the_timeline`](../../../src/app/blender.rs#L1176) | A range past the end grows the timeline. |
| [`a_long_grab_and_its_longer_timeline_undo_together`](../../../src/app/blender.rs#L1192) | A long grab and its longer timeline undo together. |
| [`the_dialog_grabs_to_the_end_or_to_its_frame`](../../../src/app/blender.rs#L1216) | The dialog grabs to the end or to its frame. |
| [`live_through_the_app`](../../../src/app/blender.rs#L1236) | File ▸ Blender's actions through the app against a real Blender (see `crate::blender_link::live_tests` for how to run it): a keyed grid, a grab, a range on twos at half size, and its undo. With `ANIMATOR_TEST_OUT` set, writes the layer's frame 24 with the app's own grid drawn over it, through the app's own transforms. |

**Test helpers** (used only by the tests above):

- [`frame`](../../../src/app/blender.rs#L866) — Frame.
- [`got`](../../../src/app/blender.rs#L873) — Got.
- [`range`](../../../src/app/blender.rs#L883) — Range.
- [`seed_at`](../../../src/app/blender.rs#L887) — Seed at.
