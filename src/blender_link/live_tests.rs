//! The link against a real Blender: a throwaway one started with
//! `--factory-startup`, the add-on loaded from `blender-addon/`, on a scene
//! the test builds (a cube on a floor, the camera tracking it while it
//! moves). Nothing of the user's is opened or written.
//!
//! Ignored unless asked for, and skipped without `ANIMATOR_TEST_BLENDER`
//! (the path to `blender.exe`):
//!
//! ```text
//! ANIMATOR_TEST_BLENDER="C:/Program Files/Blender Foundation/Blender 5.3/blender.exe" \
//!   cargo test --bin animator-app live_ -- --ignored --nocapture --test-threads=1
//! ```
//!
//! With `ANIMATOR_TEST_OUT` set to a folder, each run also writes PNGs of
//! what came back, with the floor grid drawn over the frame it was taken on.

use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::camera::{self, CamFrame};
use super::{Event, Link, Request, PROTO};
use crate::doc::canvas::Canvas;

/// The scene, built before the add-on is registered.
const SCENE: &str = r#"
import bpy, os, sys
scene = bpy.context.scene
scene.render.fps = 24
cam = scene.camera
cube = bpy.data.objects["Cube"]
if not os.environ.get("ANIMATOR_TEST_STILL"):
    tr = cam.constraints.new('TRACK_TO')
    tr.target = cube
    cam.location = (7.36, -6.93, 4.96)
    cam.keyframe_insert("location", frame=1)
    cam.location = (3.0, -9.0, 1.2)
    cam.keyframe_insert("location", frame=48)
scene.frame_start, scene.frame_end = 1, 48
camview = os.environ.get("ANIMATOR_TEST_CAMVIEW")
overlays = os.environ.get("ANIMATOR_TEST_OVERLAYS", "1") == "1"
for area in bpy.context.window_manager.windows[0].screen.areas:
    if area.type == 'VIEW_3D':
        area.spaces.active.overlay.show_overlays = overlays
        if camview:
            area.spaces.active.region_3d.view_perspective = 'CAMERA'
res = os.environ.get("ANIMATOR_TEST_RES")
if res:
    scene.render.resolution_x, scene.render.resolution_y = map(int, res.split("x"))
scene.frame_set(1)
bpy.ops.mesh.primitive_plane_add(size=20, location=(0, 0, -1))
scene.cursor.location = (0.0, 0.0, -1.0)
shading = os.environ.get("ANIMATOR_TEST_SHADING", "SOLID")
engine = os.environ.get("ANIMATOR_TEST_ENGINE")
if engine:
    scene.render.engine = engine
for area in bpy.context.window_manager.windows[0].screen.areas:
    if area.type == 'VIEW_3D':
        area.spaces.active.shading.type = shading
sys.path.insert(0, os.environ["ANIMATOR_TEST_ADDON_DIR"])
import animator_link
animator_link.register()
"#;

pub(crate) struct Blender {
    child: Child,
}

impl Drop for Blender {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub(crate) fn blender_exe() -> Option<PathBuf> {
    std::env::var_os("ANIMATOR_TEST_BLENDER").map(PathBuf::from)
}

pub(crate) fn out_dir() -> Option<PathBuf> {
    std::env::var_os("ANIMATOR_TEST_OUT").map(PathBuf::from)
}

pub(crate) fn launch(exe: &Path, port: u16, env: &[(&str, &str)]) -> Blender {
    let dir = std::env::temp_dir().join(format!("animator-blender-live-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let script = dir.join("scene.py");
    std::fs::write(&script, SCENE).unwrap();
    let addon = Path::new(env!("CARGO_MANIFEST_DIR")).join("blender-addon");
    let mut cmd = Command::new(exe);
    cmd.arg("--factory-startup")
        .arg("--python")
        .arg(&script)
        .env("ANIMATOR_LINK_PORT", port.to_string())
        .env("ANIMATOR_TEST_ADDON_DIR", &addon)
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for (k, v) in env {
        if v.is_empty() {
            cmd.env_remove(k);
        } else {
            cmd.env(k, v);
        }
    }
    Blender { child: cmd.spawn().expect("start Blender") }
}

/// Poll `link` until `done` says so, or panic after `secs`.
fn pump(link: &Link, secs: u64, mut on: impl FnMut(Event) -> bool) {
    let until = Instant::now() + Duration::from_secs(secs);
    loop {
        for e in link.poll() {
            if on(e) {
                return;
            }
        }
        assert!(Instant::now() < until, "Blender didn't answer within {secs} s");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn connect(env: &[(&str, &str)]) -> Option<(Link, Blender)> {
    let exe = blender_exe()?;
    let link = Link::start(0, Arc::new(|| {})).unwrap();
    let blender = launch(&exe, link.port(), env);
    pump(&link, 90, |e| match e {
        Event::Connected { proto, blender, .. } => {
            assert_eq!(proto, PROTO);
            eprintln!("connected: Blender {blender}");
            true
        }
        _ => false,
    });
    Some((link, blender))
}

fn grab(link: &Link, id: u64, frames: Vec<usize>, w: u32, h: u32) -> (Vec<(usize, Canvas, u64)>, Duration) {
    let n = frames.len();
    let t0 = Instant::now();
    assert!(link.send(&Request::Grab { id, fps: 24.0, frames, w, h }));
    let mut got = Vec::new();
    pump(link, 120, |e| match e {
        Event::Frame { id: i, i: f, canvas, hash } if i == id => {
            got.push((f, canvas, hash));
            false
        }
        Event::Done { id: i } if i == id => true,
        Event::Error { msg, .. } => panic!("Blender: {msg}"),
        _ => false,
    });
    assert_eq!(got.len(), n);
    (got, t0.elapsed())
}

struct Cameras {
    still: bool,
    frames: Vec<CamFrame>,
    cursor: [f64; 3],
    shape: [f64; 2],
}

fn cameras(link: &Link, id: u64, frames: Vec<usize>) -> Cameras {
    assert!(link.send(&Request::Camera { id, fps: 24.0, frames }));
    let mut out = None;
    pump(link, 60, |e| match e {
        Event::Camera { id: i, still, frames, cursor, shape } if i == id => {
            out = Some(Cameras { still, frames, cursor, shape });
            true
        }
        Event::Error { msg, .. } => panic!("Blender: {msg}"),
        _ => false,
    });
    out.unwrap()
}

/// `c` with the floor quad and its cells drawn over it, for looking at.
fn with_grid(c: &Canvas, pose: &camera::Pose, cells: u32) -> image::RgbaImage {
    let mut img = image::RgbaImage::from_raw(c.width, c.height, c.pixels().to_vec()).unwrap();
    let (w, h) = (c.width as f64, c.height as f64);
    let px = |uv: [f64; 2]| [uv[0] * w, uv[1] * h];
    let [tl, tr, br, bl] = pose.corners.map(px);
    let lerp = |a: [f64; 2], b: [f64; 2], t: f64| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
    let mut line = |a: [f64; 2], b: [f64; 2]| {
        let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()) as usize).max(1);
        for k in 0..=n {
            let p = lerp(a, b, k as f64 / n as f64);
            let (x, y) = (p[0].round() as i64, p[1].round() as i64);
            if x >= 0 && y >= 0 && (x as u32) < c.width && (y as u32) < c.height {
                img.put_pixel(x as u32, y as u32, image::Rgba([255, 120, 20, 255]));
            }
        }
    };
    line(tl, tr);
    line(tr, br);
    line(br, bl);
    line(bl, tl);
    // Cell lines, through the quad's projective map, as the app draws them.
    let quad = [tl, tr, br, bl].map(|p| [p[0] as f32, p[1] as f32]);
    if let Some(plane) = crate::tools::perspective::Plane::new(quad) {
        for (a, b, _, _) in plane.grid_lines(cells, cells) {
            line([a[0] as f64, a[1] as f64], [b[0] as f64, b[1] as f64]);
        }
    }
    img
}

fn run(env: &[(&str, &str)], tag: &str) {
    let Some((link, _blender)) = connect(env) else {
        eprintln!("ANIMATOR_TEST_BLENDER not set: skipped");
        return;
    };
    let (w, h) = (1920, 1080);

    // The camera on every frame: it moves, so all 48 come back.
    let Cameras { still, frames, cursor, shape } = cameras(&link, 1, (0..48).collect());
    assert!(!still);
    assert_eq!(shape, [1920.0, 1080.0], "Blender's default resolution");
    assert_eq!(frames.len(), 48);
    assert_eq!(cursor, [0.0, 0.0, -1.0]);
    assert_eq!(frames.iter().map(|f| f.i).collect::<Vec<_>>(), (0..48).collect::<Vec<_>>());
    let fl = camera::floor(&frames[0], cursor[2], &frames).expect("a floor");
    eprintln!("floor: {} cells, {} frames lost", fl.cells, fl.lost.len());

    // Frames 0, 24 and 47, then the same frame twice: equal hashes.
    let (got, took) = grab(&link, 2, vec![0, 24, 47, 47], w, h);
    eprintln!("{tag}: 4 frames in {took:?}");
    assert!(got.iter().all(|(_, c, _)| (c.width, c.height) == (w, h)));
    assert_ne!(got[0].2, got[1].2, "the camera moved");
    assert_eq!(got[2].2, got[3].2, "the same frame twice");
    for (_, c, _) in &got {
        let px = c.pixels();
        assert!(px.chunks_exact(4).all(|p| p[3] == 255), "opaque");
        assert!(px.chunks_exact(4).any(|p| p[..3] != px[..3]), "not one flat colour");
    }

    if let Some(dir) = out_dir() {
        std::fs::create_dir_all(&dir).unwrap();
        for (i, c, _) in &got[..3] {
            let f = frames.iter().find(|f| f.i == *i).unwrap();
            let pose = camera::pose(f, &fl).expect("floor in view");
            with_grid(c, &pose, fl.cells).save(dir.join(format!("{tag}_frame{i:02}.png"))).unwrap();
        }
    }

    // A whole shot, timed.
    let (all, took) = grab(&link, 3, (0..48).collect(), w, h);
    eprintln!(
        "{tag}: 48 frames at {w}x{h} in {took:?} ({:.1} ms a frame)",
        took.as_secs_f64() * 1000.0 / 48.0
    );
    let unique: std::collections::HashSet<u64> = all.iter().map(|g| g.2).collect();
    assert_eq!(unique.len(), 48);

    // A cancel mid-shot stops it: no done, and the link carries on.
    assert!(link.send(&Request::Grab { id: 4, fps: 24.0, frames: (0..48).collect(), w, h }));
    let mut n = 0;
    pump(&link, 60, |e| match e {
        Event::Frame { id: 4, .. } => {
            n += 1;
            if n == 2 {
                assert!(link.send(&Request::Cancel { id: 4 }));
                return true;
            }
            false
        }
        _ => false,
    });
    let until = Instant::now() + Duration::from_millis(1500);
    let mut late = 0;
    while Instant::now() < until {
        for e in link.poll() {
            match e {
                Event::Frame { id: 4, .. } => late += 1,
                Event::Done { id: 4 } => panic!("a cancelled grab finished"),
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(late <= 4, "{late} frames after the cancel");
    let (one, _) = grab(&link, 5, vec![10], 960, 540);
    assert_eq!((one[0].1.width, one[0].1.height), (960, 540));
}

#[test]
#[ignore]
fn live_solid() {
    run(&[], "solid");
}

#[test]
#[ignore]
fn live_material_preview() {
    run(&[("ANIMATOR_TEST_SHADING", "MATERIAL")], "material");
}

#[test]
#[ignore]
fn live_cycles_rendered_is_refused() {
    let Some((link, _blender)) = connect(&[("ANIMATOR_TEST_SHADING", "RENDERED"), ("ANIMATOR_TEST_ENGINE", "CYCLES")])
    else {
        return;
    };
    assert!(link.send(&Request::Grab { id: 1, fps: 24.0, frames: vec![0], w: 640, h: 360 }));
    let mut msg = String::new();
    pump(&link, 60, |e| match e {
        Event::Error { id: Some(1), msg: m } => {
            msg = m;
            true
        }
        Event::Frame { .. } | Event::Done { .. } => panic!("Cycles' Rendered view was grabbed"),
        _ => false,
    });
    assert!(msg.contains("Cycles"), "{msg}");
}

/// With no port given, the add-on finds Animator through the port file,
/// on whatever port Animator got. Blender's config folder is a scratch one
/// holding only that file.
#[test]
#[ignore]
fn live_finds_animator_through_the_port_file() {
    let Some(exe) = blender_exe() else {
        return;
    };
    let link = Link::start(0, Arc::new(|| {})).unwrap();
    let home = std::env::temp_dir().join(format!("animator-blender-home-{}", std::process::id()));
    super::write_port(&home.join("animator-app").join(super::PORT_FILE), link.port()).unwrap();
    let home_s = home.to_string_lossy().into_owned();
    let blender = launch(
        &exe,
        0,
        &[("ANIMATOR_LINK_PORT", ""), ("APPDATA", &home_s), ("XDG_CONFIG_HOME", &home_s)],
    );
    pump(&link, 90, |e| matches!(e, Event::Connected { .. }));
    eprintln!("found Animator on port {} through the file", link.port());
    drop(blender);
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
#[ignore]
fn live_still_camera_sends_one_frame() {
    let Some((link, _blender)) = connect(&[("ANIMATOR_TEST_STILL", "1")]) else {
        return;
    };
    let Cameras { still, frames, .. } = cameras(&link, 1, (3..40).collect());
    assert!(still, "nothing moves this camera");
    assert_eq!(frames.len(), 1);
    assert_eq!(frames[0].i, 3, "the first frame asked for");
}

/// Frame 0 grabbed small from a Blender set up by `env`.
fn grab_once(env: &[(&str, &str)]) -> Option<Canvas> {
    let (link, _blender) = connect(env)?;
    let (mut got, _) = grab(&link, 1, vec![0], 960, 540);
    Some(got.remove(0).1)
}

fn diff(a: &Canvas, b: &Canvas) -> usize {
    a.pixels().chunks_exact(4).zip(b.pixels().chunks_exact(4)).filter(|(p, q)| p != q).count()
}

/// The grab shows the viewport's overlays when they're on (the floor grid
/// and axes, the 3D cursor, the selection outline), none when they're off — and
/// looking through the camera in the viewport changes nothing.
#[test]
#[ignore]
fn live_overlays_follow_the_viewport() {
    let Some(on) = grab_once(&[]) else {
        return;
    };
    let off = grab_once(&[("ANIMATOR_TEST_OVERLAYS", "0")]).unwrap();
    let through = grab_once(&[("ANIMATOR_TEST_CAMVIEW", "1")]).unwrap();
    let through_off = grab_once(&[("ANIMATOR_TEST_CAMVIEW", "1"), ("ANIMATOR_TEST_OVERLAYS", "0")]).unwrap();
    let n = (on.width * on.height) as usize;
    eprintln!(
        "pixels changed by overlays: {} of {n}; on vs through the camera: {}; off vs off through: {}",
        diff(&on, &off),
        diff(&on, &through),
        diff(&off, &through_off)
    );
    if let Some(dir) = out_dir() {
        std::fs::create_dir_all(&dir).unwrap();
        for (c, name) in [(&on, "overlays_on"), (&off, "overlays_off"), (&through, "overlays_through_camera")] {
            image::RgbaImage::from_raw(c.width, c.height, c.pixels().to_vec())
                .unwrap()
                .save(dir.join(format!("{name}.png")))
                .unwrap();
        }
    }
    assert!(diff(&on, &off) > n / 200, "overlays show");
    assert_eq!(diff(&on, &through), 0, "no camera frame border from looking through it");
    assert_eq!(diff(&off, &through_off), 0, "the viewport's own view doesn't matter");
}

/// A portrait camera into a landscape box comes back whole: its own shape,
/// as tall as the box, and the floor grid still on its floor.
#[test]
#[ignore]
fn live_portrait_camera_fits_inside() {
    let Some((link, _blender)) = connect(&[("ANIMATOR_TEST_RES", "1080x1920")]) else {
        return;
    };
    let Cameras { frames, cursor, shape, .. } = cameras(&link, 1, (0..48).collect());
    assert_eq!(shape, [1080.0, 1920.0]);
    let fl = camera::floor(&frames[0], cursor[2], &frames).expect("a floor");
    let (got, _) = grab(&link, 2, vec![0, 47], 1920, 1080);
    for (_, c, _) in &got {
        // 1080 tall, 1080 * 1080 / 1920 = 607.5 wide, rounded.
        assert_eq!((c.width, c.height), (608, 1080));
        assert!(c.pixels().chunks_exact(4).all(|p| p[3] == 255), "drawn edge to edge");
    }
    let (half, _) = grab(&link, 3, vec![0], 960, 540);
    assert_eq!((half[0].1.width, half[0].1.height), (304, 540));
    if let Some(dir) = out_dir() {
        std::fs::create_dir_all(&dir).unwrap();
        for (i, c, _) in &got {
            let f = frames.iter().find(|f| f.i == *i).unwrap();
            let pose = camera::pose(f, &fl).expect("floor in view");
            with_grid(c, &pose, fl.cells).save(dir.join(format!("portrait_frame{i:02}.png"))).unwrap();
        }
    }
}

/// A camera sent to Blender sees the floor's points where the grid has them,
/// by Blender's own projection — one still, and one panned over frames.
#[test]
#[ignore]
fn live_a_sent_camera_sees_the_grid() {
    let Some((link, _blender)) = connect(&[("ANIMATOR_TEST_STILL", "1"), ("ANIMATOR_TEST_RES", "1000x1000")]) else {
        eprintln!("skipped: set ANIMATOR_TEST_BLENDER");
        return;
    };
    let (w, h) = (1920.0, 1080.0);
    // The two-point preset's shape: near corner low, both points off-canvas.
    let corners = [[-420.0, -180.0], [500.0, -230.0], [300.0, 340.0], [-700.0, 60.0]];
    let third = None;
    let shot = super::solve::solve(corners, 4, 4, third, w).expect("a camera");
    let (corner, unit) = ([-2.0, -2.0 * shot.depth, 0.0], 1.0);
    // The test scene's 3D cursor.
    let cursor = [0.0, 0.0, -1.0];
    let cameras = |pans: &[f64]| -> Vec<(super::solve::Shot, super::solve::BlenderCamera)> {
        let framed = pans.iter().map(|&p| shot.framed([p, 0.0], 0.0, 1.0));
        framed.enumerate().map(|(i, s)| (s, s.blender(i, w, corner, unit))).collect()
    };
    for (id, pans) in [(1u64, vec![0.0]), (3, vec![0.0, 60.0, 120.0])] {
        let sent = cameras(&pans);
        let frames: Vec<_> = sent.iter().map(|(_, c)| *c).collect();
        let asked = Request::SetCamera { id, fps: 24.0, w: w as u32, h: h as u32, frames };
        assert!(link.send(&asked));
        pump(&link, 20, |e| match e {
            Event::Done { id: d } => d == id,
            Event::Error { msg, .. } => panic!("{msg}"),
            _ => false,
        });
        assert!(link.send(&Request::Camera { id: id + 1, fps: 24.0, frames: (0..pans.len()).collect() }));
        let mut back = None;
        pump(&link, 20, |e| match e {
            Event::Camera { frames, shape, still, .. } => {
                back = Some((frames, shape, still));
                true
            }
            Event::Error { msg, .. } => panic!("{msg}"),
            _ => false,
        });
        let (frames, shape, still) = back.unwrap();
        assert_eq!(shape, [w, h], "the render took the frame's shape");
        assert_eq!(still, pans.len() == 1);
        assert_eq!(frames.len(), pans.len());
        for (f, (s, _)) in frames.iter().zip(&sent) {
            for (u, v) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0), (2.0, 1.0)] {
                let at = [corner[0] + u, corner[1] + v * shot.depth, 0.0];
                let p = std::array::from_fn(|k| at[k] + cursor[k]);
                let uv = f.to_frame(p).expect("in front");
                let want = s.shows(u, v);
                let got = [(uv[0] - 0.5) * w, (uv[1] - 0.5) * h];
                let off = (got[0] - want[0]).hypot(got[1] - want[1]);
                assert!(off < 0.05, "frame {}, ({u}, {v}): {got:?} for {want:?}", f.i);
            }
        }
        eprintln!("{} frame(s): within a twentieth of a pixel, lens {:.2} mm", frames.len(), sent[0].1.lens);
    }
}
