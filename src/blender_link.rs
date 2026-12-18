//! Link with Blender: a small server that the Animator add-on for Blender
//! connects to.
//!
//! Animator listens on a loopback port; the add-on (`blender-addon/
//! animator_link.py`, written out by File ▸ Blender ▸ Save Blender add-on…)
//! connects to it and keeps the connection open. The port is the one in
//! Settings, or any free one when Windows has reserved that (it reserves
//! blocks of ports, different ones after each restart); Animator writes the
//! port it got to [`PORT_FILE`] in its config folder, and the add-on reads it
//! before each try. Animator gives the orders —
//! "the camera on these frames", "grab the camera view on these frames" — and
//! Blender answers. The newest Blender to connect is the one linked: an older
//! connection is closed, so a Blender restarted after a crash simply takes
//! over.
//!
//! # Wire format
//!
//! Every message, both ways, is
//!
//! ```text
//! u32 little-endian: header length | header: UTF-8 JSON object | payload
//! ```
//!
//! The header's `"type"` names the message and `"bytes"` (0 when missing)
//! how long the payload after it is. Only grabbed frames carry one: raw RGBA8,
//! `w * h * 4` bytes, rows **bottom-up** as the GPU reads them back. They are
//! flipped here, on the connection's reader thread, along with everything
//! else a frame needs before it can be a cell — so the app's frame loop only
//! ever receives finished [`Canvas`]es.
//!
//! Nothing here touches the project: [`Link`] hands [`Event`]s to the app,
//! which turns them into layers and grids (`crate::app::blender`).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread;

use serde::{Deserialize, Serialize};

use crate::doc::canvas::Canvas;

pub mod camera;
#[cfg(test)]
pub(crate) mod live_tests;
pub mod solve;

pub use camera::CamFrame;

/// The protocol both sides speak. Each says which in its hello; a Blender
/// speaking another is shown as needing the add-on saved and installed again.
pub const PROTO: u32 = 2;

/// What an add-on must say it can do before it is sent
/// [`Request::SetCamera`]. Said apart from [`PROTO`], so an add-on from before
/// it goes on doing everything it could.
pub const CAN_SET_CAMERA: &str = "set_camera";

/// Where Animator listens unless Settings says otherwise.
pub const DEFAULT_PORT: u16 = 47_811;

/// The file in Animator's config folder that holds the port it listens on.
/// The add-on reads it before each try, so it finds Animator on whatever
/// port it got.
pub const PORT_FILE: &str = "blender-link-port";

/// The add-on, as File ▸ Blender ▸ Save Blender add-on… writes it.
pub const ADDON_SOURCE: &str = include_str!("../blender-addon/animator_link.py");
pub const ADDON_FILE: &str = "animator_link.py";

/// Longest header either side accepts. A camera answer for a few thousand
/// frames is well under it.
const MAX_HEADER: usize = 16 << 20;

/// Widest and tallest frame Blender may send.
pub const MAX_SIDE: u32 = 16_384;

/// Called after each event is queued, so the app's frame loop wakes for it.
pub type Wake = Arc<dyn Fn() + Send + Sync>;

/// What Animator asks Blender. Frames are Animator's, counted from 0; the
/// add-on maps each to its own scene's frame by time (`fps` is Animator's),
/// so the two line up whatever either's frame rate.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Request {
    Hello { proto: u32 },
    /// The scene camera on each frame, its projection for the camera
    /// frame's own shape (sent back as `shape`).
    Camera { id: u64, fps: f64, frames: Vec<usize> },
    /// The camera's view on each frame as the 3D Viewport shows it — its
    /// shading, and its overlays when they're on: the camera frame's own
    /// shape, as large as fits in
    /// `w`×`h` — never cut, so a frame may come back narrower or shorter.
    Grab { id: u64, fps: f64, frames: Vec<usize>, w: u32, h: u32 },
    /// Put the add-on's own camera where `frames` has it, keyed on each when
    /// there is more than one, and look through it. `w`×`h` is the frame it
    /// is for, whose shape the scene's render takes.
    SetCamera { id: u64, fps: f64, w: u32, h: u32, frames: Vec<solve::BlenderCamera> },
    /// Stop request `id`. Whatever it sent already is dropped here.
    Cancel { id: u64 },
}

/// What Blender sends, as it arrives on the wire.
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum Wire {
    Hello {
        proto: u32,
        #[serde(default)]
        blender: String,
        #[serde(default)]
        file: String,
        /// What it can do besides the protocol's first requests.
        #[serde(default)]
        can: Vec<String>,
    },
    File {
        #[serde(default)]
        file: String,
    },
    Camera {
        id: u64,
        /// The camera can't move: nothing animates it, its lens or what it
        /// hangs from. Only the first frame asked for is sent.
        #[serde(default)]
        still: bool,
        frames: Vec<CamFrame>,
        /// The 3D cursor, where the floor is taken to be.
        #[serde(default)]
        cursor: [f64; 3],
        /// The camera frame's width and height as it renders (resolution
        /// times pixel aspect): the shape `proj` is for.
        shape: [f64; 2],
    },
    Frame {
        id: u64,
        i: usize,
        w: u32,
        h: u32,
    },
    Done {
        id: u64,
    },
    Error {
        #[serde(default)]
        id: Option<u64>,
        msg: String,
    },
}

/// What the app hears from the link.
pub enum Event {
    /// A Blender connected and said hello.
    Connected { blender: String, file: String, proto: u32, can: Vec<String> },
    /// Blender opened or saved another `.blend`.
    File(String),
    /// The linked Blender went away.
    Disconnected,
    /// The camera on the frames asked for (only the first, when `still`),
    /// the 3D cursor, and the camera frame's shape the projections are for.
    Camera { id: u64, still: bool, frames: Vec<CamFrame>, cursor: [f64; 3], shape: [f64; 2] },
    /// One grabbed frame, upright and packed, and a hash of its pixels so
    /// repeats can share a cell.
    Frame { id: u64, i: usize, canvas: Canvas, hash: u64 },
    /// Request `id` has sent everything it will.
    Done { id: u64 },
    Error { id: Option<u64>, msg: String },
}

/// One message, ready to write: length, header, payload.
pub fn encode(header: &impl Serialize, payload: &[u8]) -> io::Result<Vec<u8>> {
    let mut v = serde_json::to_value(header).map_err(io::Error::other)?;
    if let Some(o) = v.as_object_mut() {
        o.insert("bytes".into(), payload.len().into());
    }
    let head = serde_json::to_vec(&v).map_err(io::Error::other)?;
    let mut out = Vec::with_capacity(4 + head.len() + payload.len());
    out.extend_from_slice(&(head.len() as u32).to_le_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(payload);
    Ok(out)
}

/// The next message on `r`: its header and payload. `None` when the other
/// side closed cleanly between messages.
fn read_message(r: &mut impl Read) -> io::Result<Option<(serde_json::Value, Vec<u8>)>> {
    let mut len = [0u8; 4];
    match r.read_exact(&mut len) {
        Ok(()) => {}
        Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(e) => return Err(e),
    }
    let n = u32::from_le_bytes(len) as usize;
    if n == 0 || n > MAX_HEADER {
        return Err(bad(format!("a {n}-byte header")));
    }
    let mut head = vec![0u8; n];
    r.read_exact(&mut head)?;
    let v: serde_json::Value = serde_json::from_slice(&head).map_err(|e| bad(format!("header: {e}")))?;
    let bytes = v.get("bytes").and_then(|b| b.as_u64()).unwrap_or(0) as usize;
    let max = MAX_SIDE as usize * MAX_SIDE as usize * 4;
    if bytes > max {
        return Err(bad(format!("a {bytes}-byte payload")));
    }
    let mut payload = vec![0u8; bytes];
    r.read_exact(&mut payload)?;
    Ok(Some((v, payload)))
}

fn bad(what: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, format!("Blender sent {what}"))
}

/// Turn one message into an event. A frame is flipped upright, hashed and
/// packed here, off the app's thread.
fn decode(v: serde_json::Value, payload: Vec<u8>) -> io::Result<Option<Event>> {
    let kind = v.get("type").and_then(|t| t.as_str()).unwrap_or("").to_string();
    let wire: Wire = match serde_json::from_value(v) {
        Ok(w) => w,
        // A message this build doesn't know: a newer add-on's. Skip it.
        Err(_) if !matches!(kind.as_str(), "hello" | "file" | "camera" | "frame" | "done" | "error") => {
            log::debug!("Blender link: skipped a {kind:?} message");
            return Ok(None);
        }
        Err(e) => return Err(bad(format!("a bad {kind:?} message: {e}"))),
    };
    Ok(Some(match wire {
        Wire::Hello { proto, blender, file, can } => Event::Connected { blender, file, proto, can },
        Wire::File { file } => Event::File(file),
        Wire::Camera { id, still, frames, cursor, shape } => Event::Camera { id, still, frames, cursor, shape },
        Wire::Frame { id, i, w, h } => {
            if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE || payload.len() != w as usize * h as usize * 4 {
                return Err(bad(format!("a {w}x{h} frame of {} bytes", payload.len())));
            }
            let (canvas, hash) = frame_canvas(w, h, payload);
            Event::Frame { id, i, canvas, hash }
        }
        Wire::Done { id } => Event::Done { id },
        Wire::Error { id, msg } => Event::Error { id, msg },
    }))
}

/// A bottom-up RGBA8 frame as an upright, packed cell, and the hash of its
/// pixels.
pub fn frame_canvas(w: u32, h: u32, mut px: Vec<u8>) -> (Canvas, u64) {
    flip_rows(&mut px, w as usize * 4);
    let mut hasher = DefaultHasher::new();
    w.hash(&mut hasher);
    h.hash(&mut hasher);
    hasher.write(&px);
    let hash = hasher.finish();
    let mut canvas = Canvas::from_pixels(w, h, px);
    canvas.pack();
    (canvas, hash)
}

/// Reverse the order of `px`'s rows, in place.
fn flip_rows(px: &mut [u8], stride: usize) {
    if stride == 0 {
        return;
    }
    let rows = px.len() / stride;
    for r in 0..rows / 2 {
        let (top, bottom) = px.split_at_mut((rows - 1 - r) * stride);
        top[r * stride..(r + 1) * stride].swap_with_slice(&mut bottom[..stride]);
    }
}

/// The connection in use: which one it is, the queue its writer drains, and
/// a handle to close it by.
struct Current {
    gen: u64,
    out: Sender<Vec<u8>>,
    stream: TcpStream,
}

/// The listening server and the Blender connected to it, if one is.
pub struct Link {
    port: u16,
    stop: Arc<AtomicBool>,
    /// The newest connection's number. Events from an older one are dropped.
    gen: Arc<AtomicU64>,
    current: Arc<Mutex<Option<Current>>>,
    rx: Receiver<(u64, Event)>,
    listener: Option<thread::JoinHandle<()>>,
}

impl Link {
    /// Listen on `127.0.0.1:port` (0: any free port). Fails when the port is
    /// taken — another Animator has the link.
    pub fn start(port: u16, wake: Wake) -> io::Result<Link> {
        let listener = TcpListener::bind(("127.0.0.1", port))?;
        let port = listener.local_addr()?.port();
        let stop = Arc::new(AtomicBool::new(false));
        let gen = Arc::new(AtomicU64::new(0));
        let current: Arc<Mutex<Option<Current>>> = Arc::new(Mutex::new(None));
        let (tx, rx) = mpsc::channel();
        let listener = {
            let (stop, gen, current) = (stop.clone(), gen.clone(), current.clone());
            thread::Builder::new()
                .name("blender-listen".into())
                .spawn(move || accept_loop(listener, stop, gen, current, tx, wake))?
        };
        Ok(Link { port, stop, gen, current, rx, listener: Some(listener) })
    }

    /// Listen on `port`, or on any free port when Windows won't allow that
    /// one: it reserves blocks of ports, different ones after each restart.
    /// Fails when `port` is taken (another Animator has the link) or when no
    /// port can be listened on.
    pub fn start_or_any(port: u16, wake: Wake) -> io::Result<Link> {
        or_any_port(port, |p| Link::start(p, wake.clone()))
    }

    /// The port actually listened on.
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Send `req` to the linked Blender. False when none is linked.
    pub fn send(&self, req: &Request) -> bool {
        let Ok(bytes) = encode(req, &[]) else {
            return false;
        };
        let cur = self.current.lock().unwrap_or_else(|e| e.into_inner());
        cur.as_ref().is_some_and(|c| c.out.send(bytes).is_ok())
    }

    /// Everything that arrived since the last call, from the current
    /// connection only.
    pub fn poll(&self) -> Vec<Event> {
        let live = self.gen.load(Ordering::Acquire);
        self.rx.try_iter().filter(|(g, _)| *g == live).map(|(_, e)| e).collect()
    }
}

impl Drop for Link {
    /// Stop listening and close the connection. The accept loop is woken by
    /// a connection of our own, which it sees the stop flag on and drops; it
    /// is waited for, so the port is free again once this returns.
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        if let Some(c) = self.current.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = c.stream.shutdown(Shutdown::Both);
        }
        let woke = TcpStream::connect(("127.0.0.1", self.port)).is_ok();
        if let (true, Some(h)) = (woke, self.listener.take()) {
            let _ = h.join();
        }
    }
}

/// `start(port)`, or `start(0)` (any free port) when `port` fails for any
/// reason but being taken.
fn or_any_port<T>(port: u16, mut start: impl FnMut(u16) -> io::Result<T>) -> io::Result<T> {
    match start(port) {
        Err(e) if port != 0 && e.kind() != io::ErrorKind::AddrInUse => {
            log::warn!("Blender link: can't listen on port {port} ({e}); listening on a free one");
            start(0)
        }
        r => r,
    }
}

/// Where the port listened on is written for the add-on ([`PORT_FILE`]).
/// `None` under test, which never touches the user's config.
pub fn port_file() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    crate::input::shortcuts::config_dir().map(|d| d.join(PORT_FILE))
}

/// Write `port` to `path` as the add-on reads it: the number, nothing else.
pub fn write_port(path: &Path, port: u16) -> io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, port.to_string())
}

fn accept_loop(
    listener: TcpListener,
    stop: Arc<AtomicBool>,
    gen: Arc<AtomicU64>,
    current: Arc<Mutex<Option<Current>>>,
    tx: Sender<(u64, Event)>,
    wake: Wake,
) {
    for stream in listener.incoming() {
        if stop.load(Ordering::Acquire) {
            break;
        }
        let Ok(stream) = stream else { continue };
        if let Err(e) = take_connection(stream, &gen, &current, &tx, &wake) {
            log::warn!("Blender link: couldn't take a connection: {e}");
        }
    }
}

/// Make `stream` the linked Blender: close the one before it, start its
/// reader and writer, and say hello.
fn take_connection(
    stream: TcpStream,
    gen: &Arc<AtomicU64>,
    current: &Arc<Mutex<Option<Current>>>,
    tx: &Sender<(u64, Event)>,
    wake: &Wake,
) -> io::Result<()> {
    let _ = stream.set_nodelay(true);
    let reader = stream.try_clone()?;
    let writer = stream.try_clone()?;
    let (out, out_rx) = mpsc::channel::<Vec<u8>>();
    out.send(encode(&Request::Hello { proto: PROTO }, &[])?)
        .map_err(io::Error::other)?;
    let g = {
        let mut cur = current.lock().unwrap_or_else(|e| e.into_inner());
        // Under the lock, so no event of the new connection can be polled
        // before it counts as the live one.
        let g = gen.fetch_add(1, Ordering::AcqRel) + 1;
        if let Some(old) = cur.take() {
            let _ = old.stream.shutdown(Shutdown::Both);
        }
        *cur = Some(Current { gen: g, out, stream });
        g
    };
    thread::Builder::new()
        .name("blender-write".into())
        .spawn(move || write_loop(writer, out_rx))?;
    let (tx, wake, current) = (tx.clone(), wake.clone(), current.clone());
    thread::Builder::new()
        .name("blender-read".into())
        .spawn(move || read_loop(reader, g, tx, wake, current))?;
    Ok(())
}

fn write_loop(mut stream: TcpStream, rx: Receiver<Vec<u8>>) {
    for bytes in rx {
        if stream.write_all(&bytes).is_err() {
            break;
        }
    }
}

fn read_loop(
    stream: TcpStream,
    g: u64,
    tx: Sender<(u64, Event)>,
    wake: Wake,
    current: Arc<Mutex<Option<Current>>>,
) {
    let mut r = io::BufReader::with_capacity(1 << 16, stream);
    loop {
        match read_message(&mut r) {
            Ok(Some((v, payload))) => match decode(v, payload) {
                Ok(Some(ev)) => {
                    if tx.send((g, ev)).is_err() {
                        return;
                    }
                    wake();
                }
                Ok(None) => {}
                Err(e) => {
                    log::warn!("Blender link: {e}");
                    break;
                }
            },
            Ok(None) => break,
            Err(e) => {
                log::debug!("Blender link closed: {e}");
                break;
            }
        }
    }
    let mut cur = current.lock().unwrap_or_else(|e| e.into_inner());
    if cur.as_ref().is_some_and(|c| c.gen == g) {
        if let Some(c) = cur.take() {
            let _ = c.stream.shutdown(Shutdown::Both);
        }
    }
    drop(cur);
    let _ = tx.send((g, Event::Disconnected));
    wake();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// A Blender stand-in: a plain socket speaking the protocol.
    struct FakeBlender {
        s: TcpStream,
    }

    impl FakeBlender {
        fn connect(port: u16) -> Self {
            let s = TcpStream::connect(("127.0.0.1", port)).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            Self { s }
        }

        fn send(&mut self, header: serde_json::Value, payload: &[u8]) {
            self.s.write_all(&encode(&header, payload).unwrap()).unwrap();
        }

        fn read(&mut self) -> serde_json::Value {
            read_message(&mut self.s).unwrap().unwrap().0
        }
    }

    fn quiet() -> Wake {
        Arc::new(|| {})
    }

    /// Poll until `want` events have come in, or fail after a few seconds.
    fn wait_for(link: &Link, want: usize) -> Vec<Event> {
        let until = Instant::now() + Duration::from_secs(5);
        let mut got = Vec::new();
        while got.len() < want {
            got.extend(link.poll());
            assert!(Instant::now() < until, "only {} of {want} events came", got.len());
            thread::sleep(Duration::from_millis(5));
        }
        got
    }

    #[test]
    fn flip_rows_reverses_rows_only() {
        let mut px: Vec<u8> = (0..3 * 8).map(|v| v as u8).collect();
        flip_rows(&mut px, 8);
        assert_eq!(&px[0..8], &(16..24).collect::<Vec<u8>>()[..]);
        assert_eq!(&px[8..16], &(8..16).collect::<Vec<u8>>()[..]);
        assert_eq!(&px[16..24], &(0..8).collect::<Vec<u8>>()[..]);
        let mut even: Vec<u8> = (0..4 * 4).map(|v| v as u8).collect();
        flip_rows(&mut even, 4);
        assert_eq!(even, [12, 13, 14, 15, 8, 9, 10, 11, 4, 5, 6, 7, 0, 1, 2, 3]);
    }

    #[test]
    fn a_frame_comes_upright_and_equal_frames_hash_equal() {
        // 2×2, bottom row red, top row blue — as the GPU reads it back.
        let red = [255, 0, 0, 255];
        let blue = [0, 0, 255, 255];
        let px: Vec<u8> = [red, red, blue, blue].concat();
        let (c, h) = frame_canvas(2, 2, px.clone());
        assert_eq!(&c.pixels()[..4], &blue, "top row first");
        assert_eq!(&c.pixels()[8..12], &red);
        let (_, h2) = frame_canvas(2, 2, px);
        assert_eq!(h, h2);
        let (_, h3) = frame_canvas(2, 2, [red, red, red, blue].concat());
        assert_ne!(h, h3);
    }

    #[test]
    fn requests_carry_their_type_and_no_payload() {
        let bytes = encode(&Request::Grab { id: 7, fps: 24.0, frames: vec![0, 2], w: 4, h: 2 }, &[]).unwrap();
        let (v, payload) = read_message(&mut &bytes[..]).unwrap().unwrap();
        assert!(payload.is_empty());
        assert_eq!(v["type"], "grab");
        assert_eq!(v["id"], 7);
        assert_eq!(v["frames"], serde_json::json!([0, 2]));
        assert_eq!(v["bytes"], 0);
    }

    #[test]
    fn hello_camera_frame_and_done_reach_the_app() {
        let link = Link::start(0, quiet()).unwrap();
        let mut b = FakeBlender::connect(link.port());
        assert_eq!(b.read()["type"], "hello", "Animator says hello first");
        b.send(serde_json::json!({"type": "hello", "proto": PROTO, "blender": "5.3.0", "file": "shot.blend"}), &[]);
        let ident = [1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0];
        b.send(
            serde_json::json!({"type": "camera", "id": 3, "still": true,
                "frames": [{"i": 0, "world": ident, "view": ident, "proj": ident}], "cursor": [0.0, 0.0, 1.5], "shape": [1080.0, 1920.0]}),
            &[],
        );
        let px: Vec<u8> = (0..2 * 3 * 4).map(|v| v as u8).collect();
        b.send(serde_json::json!({"type": "frame", "id": 4, "i": 5, "w": 2, "h": 3}), &px);
        b.send(serde_json::json!({"type": "done", "id": 4}), &[]);
        let ev = wait_for(&link, 4);
        assert!(matches!(&ev[0], Event::Connected { blender, file, proto, can } if blender == "5.3.0" && file == "shot.blend" && *proto == PROTO && can.is_empty()));
        assert!(matches!(&ev[1], Event::Camera { id: 3, still: true, frames, cursor, shape } if frames.len() == 1 && cursor[2] == 1.5 && *shape == [1080.0, 1920.0]));
        match &ev[2] {
            Event::Frame { id: 4, i: 5, canvas, .. } => {
                assert_eq!((canvas.width, canvas.height), (2, 3));
                // The last row sent is the top one.
                assert_eq!(&canvas.pixels()[..8], &px[16..24]);
            }
            _ => panic!("expected a frame"),
        }
        assert!(matches!(ev[3], Event::Done { id: 4 }));
    }

    #[test]
    fn requests_reach_blender() {
        let link = Link::start(0, quiet()).unwrap();
        assert!(!link.send(&Request::Cancel { id: 1 }), "no Blender yet");
        let mut b = FakeBlender::connect(link.port());
        b.read(); // hello
        // The connection is taken on the listener thread; wait for it.
        let until = Instant::now() + Duration::from_secs(5);
        while !link.send(&Request::Camera { id: 9, fps: 25.0, frames: vec![0, 1, 2] }) {
            assert!(Instant::now() < until);
            thread::sleep(Duration::from_millis(5));
        }
        let v = b.read();
        assert_eq!(v["type"], "camera");
        assert_eq!(v["fps"], 25.0);
        assert_eq!(v["frames"], serde_json::json!([0, 1, 2]));
    }

    #[test]
    fn the_newest_blender_wins_and_the_old_ones_events_are_dropped() {
        let link = Link::start(0, quiet()).unwrap();
        let mut old = FakeBlender::connect(link.port());
        old.read();
        old.send(serde_json::json!({"type": "hello", "proto": PROTO, "blender": "old"}), &[]);
        wait_for(&link, 1);
        let mut new = FakeBlender::connect(link.port());
        new.read();
        new.send(serde_json::json!({"type": "hello", "proto": PROTO, "blender": "new"}), &[]);
        let ev = wait_for(&link, 1);
        assert!(matches!(&ev[0], Event::Connected { blender, .. } if blender == "new"));
        // The old connection was closed by Animator.
        let mut buf = [0u8; 1];
        let n = old.s.read(&mut buf).unwrap_or(0);
        assert_eq!(n, 0, "old connection closed");
        // And its going away doesn't read as the new one going.
        thread::sleep(Duration::from_millis(100));
        assert!(link.poll().iter().all(|e| !matches!(e, Event::Disconnected)));
    }

    #[test]
    fn a_blender_leaving_is_heard() {
        let link = Link::start(0, quiet()).unwrap();
        let mut b = FakeBlender::connect(link.port());
        b.read();
        b.send(serde_json::json!({"type": "hello", "proto": PROTO}), &[]);
        wait_for(&link, 1);
        drop(b);
        let ev = wait_for(&link, 1);
        assert!(matches!(ev[0], Event::Disconnected));
        assert!(!link.send(&Request::Cancel { id: 1 }));
    }

    #[test]
    fn a_bad_frame_closes_the_connection() {
        let link = Link::start(0, quiet()).unwrap();
        let mut b = FakeBlender::connect(link.port());
        b.read();
        b.send(serde_json::json!({"type": "hello", "proto": PROTO}), &[]);
        // Says 2×2 but carries 3 bytes.
        b.send(serde_json::json!({"type": "frame", "id": 1, "i": 0, "w": 2, "h": 2}), &[1, 2, 3]);
        let ev = wait_for(&link, 2);
        assert!(matches!(ev[1], Event::Disconnected));
    }

    #[test]
    fn unknown_messages_are_skipped() {
        let link = Link::start(0, quiet()).unwrap();
        let mut b = FakeBlender::connect(link.port());
        b.read();
        b.send(serde_json::json!({"type": "something_new", "x": 1}), &[9, 9]);
        b.send(serde_json::json!({"type": "done", "id": 2}), &[]);
        let ev = wait_for(&link, 1);
        assert!(matches!(ev[0], Event::Done { id: 2 }));
    }

    #[test]
    fn a_taken_port_fails_to_start() {
        let link = Link::start(0, quiet()).unwrap();
        assert!(Link::start(link.port(), quiet()).is_err());
    }

    /// The report: Windows had reserved the port (os error 10013), so the
    /// link never started. Now it listens on a free one; a port another
    /// Animator holds still fails.
    #[test]
    fn a_refused_port_falls_back_to_a_free_one() {
        let mut tried = Vec::new();
        let got = or_any_port(47_811, |p| {
            tried.push(p);
            if p == 0 {
                Ok(51_234)
            } else {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            }
        });
        assert_eq!(got.unwrap(), 51_234);
        assert_eq!(tried, [47_811, 0]);
        let held = Link::start(0, quiet()).unwrap();
        let err = Link::start_or_any(held.port(), quiet()).err().expect("taken");
        assert_eq!(err.kind(), io::ErrorKind::AddrInUse);
    }

    #[test]
    fn the_port_file_holds_just_the_number() {
        let dir = std::env::temp_dir().join(format!("animator-port-file-{}", std::process::id()));
        let path = dir.join("nested").join(PORT_FILE);
        write_port(&path, 51_234).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "51234");
        write_port(&path, 47_811).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "47811");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(port_file().is_none(), "never the user's config under test");
    }

    #[test]
    fn dropping_the_link_frees_the_port_at_once() {
        for _ in 0..20 {
            let link = Link::start(0, quiet()).unwrap();
            let port = link.port();
            drop(link);
            Link::start(port, quiet()).expect("port free straight after the drop");
        }
    }
}
