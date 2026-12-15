# `src/blender_link.rs` — the small server the Blender add-on connects to

> **Source:** [src/blender_link.rs](../../src/blender_link.rs) · **Module:** `crate::blender_link` · **Size:** 712 lines · Line links as of commit `82d81b9`

## What this file is for

This file is the network half of **File ▸ Blender**. Animator listens on a port of this
computer only (`127.0.0.1`, port 47811 unless Settings ▸ Blender says otherwise). The
**Animator Link** add-on in Blender (`blender-addon/animator_link.py`, which File ▸ Blender ▸
Save Blender add-on… writes out) connects to it whenever both apps are open, and keeps the
connection open.

Windows reserves blocks of ports at boot, a different set after each restart, and binding one
fails with os error 10013. So when the port in Settings is refused for any reason except
another Animator holding it, Animator listens on any free port instead
([`Link::start_or_any`](#linkstart_or_any)). Either way it writes the port it got to
`blender-link-port` in its config folder (`%APPDATA%\animator-app` on Windows), and the add-on
reads that file before every connection attempt — so the two never need a port typed to match.

Animator gives the orders, Blender answers:

* **Camera** — "the scene camera on these frames": Blender sends each frame's camera matrices
  (see [camera.rs](blender_link/camera.md)).
* **Grab** — "the camera's view on these frames": Blender draws each frame off-screen the way
  its 3D Viewport shades it and sends the raw pixels.
* **Cancel** — stop a grab part way.

Every message, both ways, is a 4-byte length, a small JSON header, then a payload (only
grabbed frames have one: raw RGBA bytes, rows bottom-up as the GPU reads them). Like a
`fetch` body after a JSON envelope.

Three threads do the work so the app's frame loop never waits on the network: one accepts
connections, one per connection reads, one per connection writes. The reader does the heavy
part of a frame — flipping its rows, hashing it, packing it into a [`Canvas`](doc/canvas.md) —
and hands the app finished [`Event`](#enum-event)s through a channel, then wakes the frame
loop. The **newest Blender to connect wins**: an older connection is closed and anything it
still sends is ignored, so a Blender restarted after a crash simply takes over.

Nothing here touches the project; [app/blender.rs](app/blender.md) turns the events into
layers and grids.

## Types

### `const PROTO`
[src/blender_link.rs:56](../../src/blender_link.rs#L56)

```rust
pub const PROTO: u32 = 2;
```

The protocol both sides speak. Each says which in its hello; a Blender speaking another is shown as needing the add-on saved and installed again.

### `const DEFAULT_PORT`
[src/blender_link.rs:59](../../src/blender_link.rs#L59)

```rust
pub const DEFAULT_PORT: u16 = 47_811;
```

Where Animator listens unless Settings says otherwise.

### `const PORT_FILE`
[src/blender_link.rs:64](../../src/blender_link.rs#L64)

```rust
pub const PORT_FILE: &str = "blender-link-port";
```

The file in Animator's config folder that holds the port it listens on. The add-on reads it before each try, so it finds Animator on whatever port it got.

### `const ADDON_SOURCE`
[src/blender_link.rs:67](../../src/blender_link.rs#L67)

```rust
pub const ADDON_SOURCE: &str = include_str!("../blender-addon/animator_link.py");
```

The add-on, as File ▸ Blender ▸ Save Blender add-on… writes it.

### `const ADDON_FILE`
[src/blender_link.rs:68](../../src/blender_link.rs#L68)

```rust
pub const ADDON_FILE: &str = "animator_link.py";
```

The file name Save Blender add-on… offers.

### `const MAX_HEADER`
[src/blender_link.rs:72](../../src/blender_link.rs#L72)

```rust
const MAX_HEADER: usize = 16 << 20;
```

Longest header either side accepts. A camera answer for a few thousand frames is well under it.

### `const MAX_SIDE`
[src/blender_link.rs:75](../../src/blender_link.rs#L75)

```rust
pub const MAX_SIDE: u32 = 16_384;
```

Widest and tallest frame Blender may send.

### `type Wake`
[src/blender_link.rs:78](../../src/blender_link.rs#L78)

```rust
pub type Wake = Arc<dyn Fn() + Send + Sync>;
```

Called after each event is queued, so the app's frame loop wakes for it.

### `enum Request`
[src/blender_link.rs:85](../../src/blender_link.rs#L85)

What Animator asks Blender. Frames are Animator's, counted from 0; the add-on maps each to its own scene's frame by time (`fps` is Animator's), so the two line up whatever either's frame rate.

| Variant | Meaning |
|---|---|
| `Hello { proto: u32 }` | Sent first on every connection: the protocol Animator speaks. |
| `Camera { id: u64, fps: f64, frames: Vec<usize> }` | The scene camera on each frame, its projection for the camera frame's own shape (sent back as `shape`). |
| `Grab { id: u64, fps: f64, frames: Vec<usize>, w: u32, h: u32 }` | The camera's view on each frame as the 3D Viewport shows it — its shading, and its overlays when they're on — at the camera frame's own shape, as large as fits in `w`×`h`: never cut, so it may come back narrower or shorter. |
| `Cancel { id: u64 }` | Stop request `id`. Whatever it sent already is dropped here. |

### `enum Wire`
[src/blender_link.rs:102](../../src/blender_link.rs#L102)

What Blender sends, as it arrives on the wire.

| Variant | Meaning |
|---|---|
| `Hello { proto: u32, #[serde(default)] blender: String, #[serde(default)] file: String, }` | Blender's hello: its protocol, version and open file. |
| `File { #[serde(default)] file: String, }` | Blender opened or saved another `.blend`. |
| `Camera { id, frames }` | The answer to a Camera request: each frame's matrices, the 3D cursor, and the camera frame's shape the projections are for. |
| `Frame { id: u64, i: usize, w: u32, h: u32, }` | One grabbed frame; its `w * h * 4` bytes of pixels follow the header. |
| `Done { id: u64, }` | A grab has sent every frame. |
| `Error { #[serde(default)] id: Option<u64>, msg: String, }` | Blender couldn't answer request `id` (or any, without one), and says why. |

### `enum Event`
[src/blender_link.rs:145](../../src/blender_link.rs#L145)

What the app hears from the link.

| Variant | Meaning |
|---|---|
| `Connected { blender: String, file: String, proto: u32 }` | A Blender connected and said hello. |
| `File(String)` | Blender opened or saved another `.blend`. |
| `Disconnected` | The linked Blender went away. |
| `Camera { id: u64, still: bool, frames: Vec<CamFrame>, cursor: [f64; 3], shape: [f64; 2] }` | Blender's camera on the frames asked for (only the first, when `still`), its 3D cursor, and the camera frame's shape (resolution times pixel aspect) the projections are for. |
| `Frame { id: u64, i: usize, canvas: Canvas, hash: u64 }` | One grabbed frame, upright and packed, and a hash of its pixels so repeats can share a cell. |
| `Done { id: u64 }` | Request `id` has sent everything it will. |
| `Error { id: Option<u64>, msg: String }` | Blender couldn't answer; `msg` is shown to the user as it is. |

### `struct Current`
[src/blender_link.rs:264](../../src/blender_link.rs#L264)

The connection in use: which one it is, the queue its writer drains, and a handle to close it by.

| Field | Type | Meaning |
|---|---|---|
| `gen` | `u64` | Which connection this is; events carry it. |
| `out` | `Sender<Vec<u8>>` | Queue to the connection's writer thread. |
| `stream` | `TcpStream` | A handle to shut the connection with. |

### `struct Link`
[src/blender_link.rs:271](../../src/blender_link.rs#L271)

The listening server and the Blender connected to it, if one is.

| Field | Type | Meaning |
|---|---|---|
| `port` | `u16` | The port listened on. |
| `stop` | `Arc<AtomicBool>` | Tells the listener thread to finish. |
| `gen` | `Arc<AtomicU64>` | The newest connection's number. Events from an older one are dropped. |
| `current` | `Arc<Mutex<Option<Current>>>` | The linked Blender's connection, shared with the threads. |
| `rx` | `Receiver<(u64, Event)>` | Events from every connection, tagged with which. |
| `listener` | `Option<thread::JoinHandle<()>>` | The listener thread, waited for on drop so the port is free again. |

## Free functions

### `encode`
[src/blender_link.rs:164](../../src/blender_link.rs#L164)

```rust
pub fn encode(header: &impl Serialize, payload: &[u8]) -> io::Result<Vec<u8>>
```

One message, ready to write: length, header, payload.

### `read_message`
[src/blender_link.rs:179](../../src/blender_link.rs#L179)

```rust
fn read_message(r: &mut impl Read) -> io::Result<Option<(serde_json::Value, Vec<u8>)>>
```

The next message on `r`: its header and payload. `None` when the other side closed cleanly between messages.

### `bad`
[src/blender_link.rs:203](../../src/blender_link.rs#L203)

```rust
fn bad(what: String) -> io::Error
```

An `InvalidData` I/O error naming what Blender sent that it shouldn't have; the connection is dropped on it.

### `decode`
[src/blender_link.rs:209](../../src/blender_link.rs#L209)

```rust
fn decode(v: serde_json::Value, payload: Vec<u8>) -> io::Result<Option<Event>>
```

Turn one message into an event. A frame is flipped upright, hashed and packed here, off the app's thread.

### `frame_canvas`
[src/blender_link.rs:238](../../src/blender_link.rs#L238)

```rust
pub fn frame_canvas(w: u32, h: u32, mut px: Vec<u8>) -> (Canvas, u64)
```

A bottom-up RGBA8 frame as an upright, packed cell, and the hash of its pixels.

### `flip_rows`
[src/blender_link.rs:251](../../src/blender_link.rs#L251)

```rust
fn flip_rows(px: &mut [u8], stride: usize)
```

Reverse the order of `px`'s rows, in place.

## `impl Link`

### `Link::start`
[src/blender_link.rs:284](../../src/blender_link.rs#L284)

```rust
pub fn start(port: u16, wake: Wake) -> io::Result<Link>
```

Listen on `127.0.0.1:port` (0: any free port). Fails when the port is taken — another Animator has the link.

### `Link::start_or_any`
[src/blender_link.rs:304](../../src/blender_link.rs#L304)

```rust
pub fn start_or_any(port: u16, wake: Wake) -> io::Result<Link>
```

Listen on `port`, or on any free port when Windows won't allow that one: it reserves blocks of ports, different ones after each restart. Fails when `port` is taken (another Animator has the link) or when no port can be listened on.

### `Link::port`
[src/blender_link.rs:309](../../src/blender_link.rs#L309)

```rust
pub fn port(&self) -> u16
```

The port actually listened on.

### `Link::send`
[src/blender_link.rs:314](../../src/blender_link.rs#L314)

```rust
pub fn send(&self, req: &Request) -> bool
```

Send `req` to the linked Blender. False when none is linked.

### `Link::poll`
[src/blender_link.rs:324](../../src/blender_link.rs#L324)

```rust
pub fn poll(&self) -> Vec<Event>
```

Everything that arrived since the last call, from the current connection only.

## `impl Drop for Link`

### `Link::drop`
[src/blender_link.rs:334](../../src/blender_link.rs#L334)

```rust
fn drop(&mut self)
```

Stop listening and close the connection. The accept loop is woken by a connection of our own, which it sees the stop flag on and drops; it is waited for, so the port is free again once this returns.

## Free functions

### `or_any_port`
[src/blender_link.rs:348](../../src/blender_link.rs#L348)

```rust
fn or_any_port<T>(port: u16, mut start: impl FnMut(u16) -> io::Result<T>) -> io::Result<T>
```

`start(port)`, or `start(0)` (any free port) when `port` fails for any reason but being taken.

### `port_file`
[src/blender_link.rs:360](../../src/blender_link.rs#L360)

```rust
pub fn port_file() -> Option<PathBuf>
```

Where the port listened on is written for the add-on (`PORT_FILE`). `None` under test, which never touches the user's config.

### `write_port`
[src/blender_link.rs:368](../../src/blender_link.rs#L368)

```rust
pub fn write_port(path: &Path, port: u16) -> io::Result<()>
```

Write `port` to `path` as the add-on reads it: the number, nothing else.

### `accept_loop`
[src/blender_link.rs:375](../../src/blender_link.rs#L375)

```rust
fn accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
    current: Arc<Mutex<Option<Current>>>,
    tx: Sender<(u64, Event)>,
    wake: Wake,
)
```

The listener thread: takes each new connection as the linked Blender until [`Link`](#struct-link) is dropped, which wakes it with a connection of its own.

### `take_connection`
[src/blender_link.rs:396](../../src/blender_link.rs#L396)

```rust
fn take_connection(
    stream: TcpStream,
    gen: &Arc<AtomicU64>,
    current: &Arc<Mutex<Option<Current>>>,
    tx: &Sender<(u64, Event)>,
    wake: &Wake,
) -> io::Result<()>
```

Make `stream` the linked Blender: close the one before it, start its reader and writer, and say hello.

### `write_loop`
[src/blender_link.rs:430](../../src/blender_link.rs#L430)

```rust
fn write_loop(mut stream: TcpStream, rx: Receiver<Vec<u8>>)
```

A connection's writer thread: writes each queued message in order, and ends when the connection is replaced or closes.

### `read_loop`
[src/blender_link.rs:438](../../src/blender_link.rs#L438)

```rust
fn read_loop(
    stream: TcpStream,
    g: u64,
    tx: Sender<(u64, Event)>,
    wake: Wake,
    current: Arc<Mutex<Option<Current>>>,
)
```

A connection's reader thread: reads and [decodes](#decode) messages into events until the connection closes or sends something bad, then reports `Disconnected` and lets go of the connection if it is still the current one.

## Tests

### `mod tests`

Run with `cargo test blender_link::tests` · 13 tests

| Test | What it checks |
|---|---|
| [`flip_rows_reverses_rows_only`](../../src/blender_link.rs#L522) | Flip rows reverses rows only. |
| [`a_frame_comes_upright_and_equal_frames_hash_equal`](../../src/blender_link.rs#L534) | A frame comes upright and equal frames hash equal. |
| [`requests_carry_their_type_and_no_payload`](../../src/blender_link.rs#L549) | Requests carry their type and no payload. |
| [`hello_camera_frame_and_done_reach_the_app`](../../src/blender_link.rs#L560) | Hello camera frame and done reach the app. |
| [`requests_reach_blender`](../../src/blender_link.rs#L589) | Requests reach blender. |
| [`the_newest_blender_wins_and_the_old_ones_events_are_dropped`](../../src/blender_link.rs#L607) | The newest blender wins and the old ones events are dropped. |
| [`a_blender_leaving_is_heard`](../../src/blender_link.rs#L628) | A blender leaving is heard. |
| [`a_bad_frame_closes_the_connection`](../../src/blender_link.rs#L641) | A bad frame closes the connection. |
| [`unknown_messages_are_skipped`](../../src/blender_link.rs#L653) | Unknown messages are skipped. |
| [`a_taken_port_fails_to_start`](../../src/blender_link.rs#L664) | A taken port fails to start. |
| [`a_refused_port_falls_back_to_a_free_one`](../../src/blender_link.rs#L673) | The report: Windows had reserved the port (os error 10013), so the link never started. Now it listens on a free one; a port another Animator holds still fails. |
| [`the_port_file_holds_just_the_number`](../../src/blender_link.rs#L691) | The port file holds just the number. |
| [`dropping_the_link_frees_the_port_at_once`](../../src/blender_link.rs#L703) | Dropping the link frees the port at once. |

**Test helpers** (used only by the tests above):

- [`connect`](../../src/blender_link.rs#L490) — Connect.
- [`send`](../../src/blender_link.rs#L496) — Send.
- [`read`](../../src/blender_link.rs#L500) — Read.
- [`quiet`](../../src/blender_link.rs#L505) — Quiet.
- [`wait_for`](../../src/blender_link.rs#L510) — Poll until `want` events have come in, or fail after a few seconds.

**Test-only types and constants:** [`FakeBlender`](../../src/blender_link.rs#L485)
