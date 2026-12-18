//! The Blender link on the app's side: listening for the add-on, the File ▸
//! Blender actions, and what their answers do to the project.
//!
//! Each action does one job:
//!
//! * **Get perspective from camera** asks for the scene camera on every
//!   frame and lays a floor grid from it — the grid marked
//!   [`PerspectiveGrid::from_blender`], made the first time and updated after
//!   (one undo step then). It is keyed on every frame when the camera moves.
//! * **Camera view to background** grabs the camera's view on the current
//!   frame and puts it in place of the drawing that frame shows on the
//!   [`LAYER_NAME`] layer — made at the bottom of the stack, as a reference
//!   layer, the first time.
//! * **Camera frames to background…** grabs a range of frames onto that
//!   layer, every frame or on twos or threes, full or half size, to the end
//!   of the timeline or to any frame past it — the timeline grows to fit, in
//!   the same undo step. Frames that come back the same share one drawing;
//!   repeats in a row are held.
//!
//! * **Grab again** repeats the last of those two, without the dialog.
//! * **Send perspective to Blender** goes the other way: the camera the
//!   active grid needs ([`crate::blender_link::solve`]), seen through
//!   Animator's, as a camera of the add-on's own in Blender's scene.
//!
//! The frame's place is where the camera frame is when the action is
//! chosen. Blender's camera keeps its own shape: a grab is drawn as large as
//! fits in the camera frame (or half of it) and sits centred in it, so a
//! portrait Blender camera in a landscape frame comes in whole, with empty
//! sides; the grid is fitted the same way. Nothing about the link is saved
//! in the `.anim`: the layer is found again by its name and the grid by its
//! mark.
//!
//! A child of `app` so it can work on `AppState`'s private state directly.

use std::sync::Arc;

use super::AppState;
use crate::blender_link::{self as link, camera, solve, CamFrame, Event, Link, Request, PROTO};
use crate::doc::camera::{Camera, Ease};
use crate::doc::canvas::Canvas;
use crate::doc::layer::CellId;
use crate::doc::project::Project;
use crate::doc::transform::Transform;
use crate::input::shortcuts::Action;
use crate::tools::perspective::{self, ExtraVp, Follow, GridKey, GridKind, GridPose, PerspectiveGrid, P};

/// The layer grabs land on, found again by its name — rename it and the next
/// grab makes a new one.
pub const LAYER_NAME: &str = "Blender camera";

/// A Blender grid's colour, so it reads apart from hand-made ones.
const GRID_COLOR: [u8; 3] = [240, 140, 40];

/// Last frame Camera frames to background… can be set to grab to.
pub const MAX_GRAB_FRAME: usize = 99_999;

/// The link's state on the app's side. Session-only, but for the two
/// settings, which live in the workspace preferences.
pub struct BlenderState {
    /// Listen for Blender at all (Settings ▸ Blender).
    pub listen: bool,
    pub port: u16,
    link: Option<Link>,
    /// Why listening failed: most likely another Animator has the port.
    listen_error: Option<String>,
    peer: Option<Peer>,
    job: Option<Job>,
    next_id: u64,
    /// Camera frames to background…: open, with what it is set to.
    pub dialog: Option<GrabDialog>,
    /// How it was last set, to open with next time this session.
    last_dialog: Option<GrabDialog>,
    /// What was grabbed last, for Grab again. The open project's.
    pub last_grab: Option<LastGrab>,
    /// How big one cell of a grid sent to Blender is there, in its units.
    pub cell_size: f64,
    /// Wakes the frame loop when the link hears something. `None` in tests,
    /// which never listen.
    wake: Option<link::Wake>,
}

/// The Blender at the other end.
pub struct Peer {
    pub blender: String,
    pub file: String,
    pub proto: u32,
    /// What its add-on can do besides the protocol's first requests.
    pub can: Vec<String>,
}

/// What Grab again grabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LastGrab {
    Frame(usize),
    Range(GrabDialog),
}

/// Camera frames to background…, as set. Frames are the timeline's, from 0.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GrabDialog {
    pub from: usize,
    /// Grab to the timeline's last frame, whatever `to` says.
    pub to_end: bool,
    /// Last frame to grab, when not `to_end`: past the timeline's end, the
    /// timeline grows to it.
    pub to: usize,
    /// 1, 2 or 3: every frame, on twos, on threes.
    pub every: usize,
    pub half: bool,
}

/// How the link stands, for the File ▸ Blender menu and Settings.
pub enum Status<'a> {
    Off,
    /// The port couldn't be listened on.
    Failed(&'a str),
    Waiting(u16),
    Linked(&'a Peer),
    /// A Blender whose add-on speaks another protocol.
    Outdated(&'a Peer),
}

enum JobKind {
    /// `reference`: the frame the floor is chosen on. `cam`: where the
    /// camera frame was when asked.
    Perspective { reference: usize, cam: Camera },
    Grab { at: Placement, size: (u32, u32), full: (u32, u32), cam: Camera },
    /// The lens sent, in mm, for the message once it is there.
    Send { lens: f64 },
}

struct Job {
    id: u64,
    kind: JobKind,
    /// Frames asked for.
    total: usize,
    got: Vec<(usize, Canvas, u64)>,
}

/// Where a grab's frames go on the layer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    /// One frame, replacing the drawing it shows (`from`), rather than a
    /// range.
    pub single: bool,
    pub from: usize,
    pub to: usize,
}

impl BlenderState {
    pub fn new(listen: bool, port: u16) -> Self {
        Self {
            listen,
            port: if port == 0 { link::DEFAULT_PORT } else { port },
            link: None,
            listen_error: None,
            peer: None,
            job: None,
            next_id: 1,
            dialog: None,
            last_dialog: None,
            last_grab: None,
            cell_size: 1.0,
            wake: None,
        }
    }

    pub fn status(&self) -> Status<'_> {
        if let Some(e) = &self.listen_error {
            return Status::Failed(e);
        }
        let Some(l) = &self.link else {
            return Status::Off;
        };
        match &self.peer {
            Some(p) if p.proto != PROTO => Status::Outdated(p),
            Some(p) => Status::Linked(p),
            None => Status::Waiting(l.port()),
        }
    }

    /// Whether the actions can ask Blender anything now.
    pub fn ready(&self) -> bool {
        matches!(self.status(), Status::Linked(_)) && self.job.is_none()
    }

    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// The port being listened on, if any.
    #[cfg(test)]
    pub fn listening_port(&self) -> Option<u16> {
        self.link.as_ref().map(Link::port)
    }

    /// Linked to a Blender that isn't there, for pictures of the UI.
    #[cfg(test)]
    pub fn fake_peer(&mut self, blender: &str, file: &str) {
        if self.link.is_none() {
            self.link = Link::start(0, Arc::new(|| {})).ok();
        }
        let can = vec![link::CAN_SET_CAMERA.to_string()];
        self.peer = Some(Peer { blender: blender.into(), file: file.into(), proto: PROTO, can });
    }

    /// What a running request has got to: its label, and how far along
    /// (`None` while there is nothing to count).
    pub fn progress(&self) -> Option<(String, Option<f32>)> {
        let j = self.job.as_ref()?;
        Some(match &j.kind {
            JobKind::Perspective { .. } => ("Reading Blender's camera…".to_string(), None),
            JobKind::Send { .. } => ("Sending the perspective to Blender…".to_string(), None),
            JobKind::Grab { .. } if j.total == 1 => ("Grabbing Blender's camera view…".to_string(), None),
            JobKind::Grab { .. } => (
                format!("Grabbing from Blender  {} / {}", j.got.len(), j.total),
                Some(j.got.len() as f32 / j.total.max(1) as f32),
            ),
        })
    }

    /// What Grab again would grab, in words.
    pub fn grab_again_text(&self) -> String {
        match self.last_grab {
            None => "this frame".into(),
            Some(LastGrab::Frame(f)) => format!("frame {f}"),
            Some(LastGrab::Range(d)) => {
                let to = if d.to_end { "the end".to_string() } else { d.to.to_string() };
                let every = if d.every > 1 { format!(", on {}s", d.every) } else { String::new() };
                format!("frames {} to {to}{every}", d.from)
            }
        }
    }

    /// Keep the dialog's settings for the next time it opens.
    pub fn remember_dialog(&mut self, d: GrabDialog) {
        self.last_dialog = Some(d);
    }

    fn next_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}

impl AppState {
    /// Listen for Blender, as Settings has it. Called once the window is
    /// up: the link wakes the frame loop through `ctx`.
    pub fn start_blender_link(&mut self, ctx: &egui::Context) {
        let ctx = ctx.clone();
        self.blender.wake = Some(Arc::new(move || ctx.request_repaint()));
        self.restart_blender_link();
    }

    /// Stop listening and start again with the current settings. A request
    /// in flight is dropped.
    pub fn restart_blender_link(&mut self) {
        let b = &mut self.blender;
        b.link = None;
        b.peer = None;
        b.listen_error = None;
        let dropped = b.job.take().is_some();
        if let (true, Some(wake)) = (b.listen, b.wake.clone()) {
            match Link::start_or_any(b.port, wake) {
                Ok(l) => {
                    if let Some(path) = link::port_file() {
                        if let Err(e) = link::write_port(&path, l.port()) {
                            log::warn!("Blender link: can't write {}: {e}", path.display());
                        }
                    }
                    b.link = Some(l);
                }
                Err(e) => {
                    log::warn!("Blender link: can't listen on port {}: {e}", b.port);
                    b.listen_error = Some(if e.kind() == std::io::ErrorKind::AddrInUse {
                        format!("Port {} is taken — another Animator has the Blender link", b.port)
                    } else {
                        format!("Can't listen on port {}: {e}", b.port)
                    });
                }
            }
        }
        if dropped {
            self.krita_notice("The Blender link restarted: the request in progress stopped.", true);
        }
    }

    /// Whether a File ▸ Blender action can go ahead; says why not if it
    /// can't.
    fn blender_can_ask(&mut self) -> bool {
        let why = match self.blender.status() {
            Status::Linked(_) if self.blender.job.is_some() => "Blender is still busy with the last request.",
            Status::Linked(_) => return true,
            Status::Outdated(_) => {
                "The add-on in Blender is out of date: File › Blender › Save Blender add-on…, then \
                 install it in Blender again."
            }
            Status::Waiting(_) => {
                "No Blender is linked. Open Blender with the Animator Link add-on enabled \
                 (File › Blender › Save Blender add-on… to get it)."
            }
            Status::Off => "The Blender link is off: turn it on in Settings › Blender.",
            Status::Failed(_) => "The Blender link isn't listening: see Settings › Blender.",
        };
        self.krita_notice(why, true);
        false
    }

    fn blender_send(&mut self, req: Request) -> bool {
        let sent = self.blender.link.as_ref().is_some_and(|l| l.send(&req));
        if !sent {
            self.blender.job = None;
            self.krita_notice("Couldn't reach Blender.", true);
        }
        sent
    }

    /// The File ▸ Blender actions, from a key or a pie. Unlike the menu,
    /// which greys them out, a key pressed with no Blender ready says why.
    pub(super) fn dispatch_blender(&mut self, a: Action) {
        match a {
            Action::BlenderPerspective => self.blender_get_perspective(),
            Action::BlenderFrameToBackground => self.blender_grab_frame(),
            Action::BlenderGrabAgain => self.blender_grab_again(),
            Action::BlenderSendPerspective => self.blender_send_perspective(),
            Action::BlenderFramesToBackground => {
                if self.blender_can_ask() {
                    self.open_blender_grab_dialog();
                }
            }
            _ => {}
        }
    }

    /// File ▸ Blender ▸ Get perspective from camera.
    pub fn blender_get_perspective(&mut self) {
        if !self.blender_can_ask() {
            return;
        }
        let frames: Vec<usize> = (0..self.project.frame_count.max(1)).collect();
        let reference = self.project.current_frame;
        let cam = self.display_camera(reference);
        let id = self.blender.next_id();
        self.blender.job = Some(Job {
            id,
            kind: JobKind::Perspective { reference, cam },
            total: frames.len(),
            got: Vec::new(),
        });
        let fps = self.project.fps as f64;
        self.blender_send(Request::Camera { id, fps, frames });
    }

    /// File ▸ Blender ▸ Camera view to background.
    pub fn blender_grab_frame(&mut self) {
        self.blender_grab_one(self.project.current_frame);
    }

    fn blender_grab_one(&mut self, f: usize) {
        self.blender.last_grab = Some(LastGrab::Frame(f));
        self.blender_grab(Placement { single: true, from: f, to: f }, vec![f], false);
    }

    /// File ▸ Blender ▸ Grab again: the last grab once more, on the frames it
    /// was of rather than the playhead's — for bringing in what changed in
    /// Blender since. The current frame before there has been one.
    pub fn blender_grab_again(&mut self) {
        match self.blender.last_grab {
            Some(LastGrab::Range(d)) => self.blender_grab_range(d),
            Some(LastGrab::Frame(f)) => self.blender_grab_one(f.min(self.project.frame_count.saturating_sub(1))),
            None => self.blender_grab_frame(),
        }
    }

    /// File ▸ Blender ▸ Send perspective to Blender: the active grid as a
    /// camera there. A grid or a camera here that moves sends one for every
    /// frame.
    pub fn blender_send_perspective(&mut self) {
        if !self.blender_can_ask() {
            return;
        }
        let can = |p: &Peer| p.can.iter().any(|c| c == link::CAN_SET_CAMERA);
        if !self.blender.peer.as_ref().is_some_and(can) {
            self.krita_notice(
                "The add-on in Blender is from before this: File › Blender › Save Blender add-on…, \
                 then install it in Blender again.",
                true,
            );
            return;
        }
        let frames = match self.blender_cameras() {
            Ok(f) => f,
            Err(why) => {
                self.krita_notice(why, true);
                return;
            }
        };
        let id = self.blender.next_id();
        let here = self.project.current_frame;
        let lens = frames.iter().find(|c| c.i == here).or(frames.first()).map_or(0.0, |c| c.lens);
        self.blender.job = Some(Job { id, kind: JobKind::Send { lens }, total: frames.len(), got: Vec::new() });
        let fps = self.project.fps as f64;
        let (w, h) = self.project.output_size();
        self.blender_send(Request::SetCamera { id, fps, w, h, frames });
    }

    /// The camera Blender needs to see the active grid as Animator's camera
    /// shows it: one for the current frame, or for every frame when the grid
    /// or the camera moves. The grid's middle goes at Blender's 3D cursor,
    /// on a whole cell so its lines fall on Blender's. Why not, when there
    /// is none.
    fn blender_cameras(&self) -> Result<Vec<solve::BlenderCamera>, String> {
        // A wall's camera is its floor's.
        let mut grid = self.perspective.active_grid();
        while let Some(w) = grid.and_then(|g| g.wall) {
            grid = self.perspective.index_of(w.parent).and_then(|i| self.perspective.grids.get(i));
        }
        let Some(grid) = grid else {
            return Err("There is no perspective grid to send: add one with the Perspective tool first.".into());
        };
        if grid.kind != GridKind::Perspective {
            return Err(format!(
                "Only a perspective grid can be sent to Blender, and the active guide is {}. Pick one in the \
                 guides list.",
                grid.kind.label().to_lowercase()
            ));
        }
        let here = self.project.current_frame;
        let (w, h) = (f64::from(self.project.width), f64::from(self.project.height));
        let frame_w = f64::from(self.project.output_size().0);
        let shot = |f: usize| -> Result<solve::Shot, solve::NoCamera> {
            let mut g = grid.clone();
            if f != here {
                g.set_pose(&grid.resolve(f));
            }
            let space = self.grid_space(&g, f);
            let from_middle = |p: P| [f64::from(p[0]) - w / 2.0, f64::from(p[1]) - h / 2.0];
            let leans = g.extra_vps.iter().position(|v| !v.on_horizon);
            let third = leans.and_then(|i| g.extra_doc(&space).get(i).copied()).map(from_middle);
            let s = solve::solve(g.doc_corners(&space).map(from_middle), g.cols, g.rows, third, w)?;
            let cam = self.display_camera(f);
            let off = [f64::from(cam.tx), f64::from(cam.ty)];
            Ok(s.framed(off, f64::from(cam.rot), 1.0 / f64::from(cam.zoom).max(1e-6)))
        };
        let now = shot(here).map_err(|e| e.message().to_string())?;
        let unit = self.blender.cell_size;
        let middle = |n: u32| f64::from(n / 2);
        let corner = [-middle(grid.cols) * unit, -middle(grid.rows) * now.depth * unit, 0.0];
        let frames: Vec<solve::BlenderCamera> = (0..self.project.frame_count.max(1))
            .filter_map(|f| shot(f).ok().map(|s| s.blender(f, frame_w, corner, unit)))
            .collect();
        let still = frames.windows(2).all(|p| p[0].same_view(&p[1]));
        if still {
            return Ok(vec![now.blender(here, frame_w, corner, unit)]);
        }
        Ok(frames)
    }

    /// Camera frames to background…: open its dialog over the whole
    /// timeline, or as it was last set.
    pub fn open_blender_grab_dialog(&mut self) {
        let last = self.project.frame_count.saturating_sub(1);
        let d = self
            .blender
            .last_dialog
            .unwrap_or(GrabDialog { from: 0, to_end: true, to: last, every: 1, half: false });
        self.blender.dialog = Some(d.settled(last));
    }

    /// The dialog's Grab.
    pub fn blender_grab_range(&mut self, d: GrabDialog) {
        self.blender.last_grab = Some(LastGrab::Range(d));
        let last = self.project.frame_count.saturating_sub(1);
        let (from, to) = d.settled(last).frames(last);
        let frames: Vec<usize> = (from..=to).step_by(d.every.clamp(1, 3)).collect();
        self.blender_grab(Placement { single: false, from, to }, frames, d.half);
    }

    fn blender_grab(&mut self, at: Placement, frames: Vec<usize>, half: bool) {
        if !self.blender_can_ask() {
            return;
        }
        let full = self.project.output_size();
        let size = grab_size(full, half, self.max_tex);
        let cam = self.display_camera(self.project.current_frame);
        let id = self.blender.next_id();
        self.blender.job = Some(Job {
            id,
            kind: JobKind::Grab { at, size, full, cam },
            total: frames.len(),
            got: Vec::new(),
        });
        let fps = self.project.fps as f64;
        self.blender_send(Request::Grab { id, fps, frames, w: size.0, h: size.1 });
    }

    /// Stop the request in flight. Nothing it sent is used.
    pub fn cancel_blender_job(&mut self) {
        if let Some(j) = self.blender.job.take() {
            if let Some(l) = &self.blender.link {
                l.send(&Request::Cancel { id: j.id });
            }
        }
    }

    /// File ▸ Blender ▸ Save Blender add-on…
    pub fn save_blender_addon(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("Save the Blender add-on")
            .set_file_name(link::ADDON_FILE)
            .add_filter("Python", &["py"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, link::ADDON_SOURCE) {
            Ok(()) => self.krita_notice(
                format!(
                    "Saved {}. In Blender: Edit › Preferences › Add-ons, Install from Disk (in the \
                     menu at the top right), pick the file and tick \u{201c}Animator Link\u{201d}.",
                    path.display()
                ),
                false,
            ),
            Err(e) => self.krita_notice(format!("Couldn't save the add-on: {e}"), true),
        }
    }

    /// Per frame: take in what Blender sent.
    pub(super) fn poll_blender(&mut self) {
        let events = match &self.blender.link {
            Some(l) => l.poll(),
            None => return,
        };
        for ev in events {
            match ev {
                Event::Connected { blender, file, proto, can } => {
                    if proto != PROTO {
                        self.krita_notice(
                            "The Animator Link add-on in Blender is out of date: File › Blender › \
                             Save Blender add-on…, then install it in Blender again.",
                            true,
                        );
                    }
                    self.blender.peer = Some(Peer { blender, file, proto, can });
                }
                Event::File(file) => {
                    if let Some(p) = &mut self.blender.peer {
                        p.file = file;
                    }
                }
                Event::Disconnected => {
                    self.blender.peer = None;
                    if self.blender.job.take().is_some() {
                        self.krita_notice("Blender went away before it finished: nothing changed.", true);
                    }
                }
                Event::Camera { id, still, frames, cursor, shape } => {
                    if self.blender.job.as_ref().is_some_and(|j| j.id == id) {
                        if let Some(Job { kind: JobKind::Perspective { reference, cam }, .. }) = self.blender.job.take() {
                            self.apply_blender_camera(reference, cam, still, frames, cursor, shape);
                        }
                    }
                }
                Event::Frame { id, i, canvas, hash } => {
                    if let Some(j) = self.blender.job.as_mut().filter(|j| j.id == id) {
                        j.got.push((i, canvas, hash));
                    }
                }
                Event::Done { id } => {
                    if self.blender.job.as_ref().is_some_and(|j| j.id == id) {
                        if let Some(j) = self.blender.job.take() {
                            self.apply_blender_frames(j);
                        }
                    }
                }
                Event::Error { id, msg } => {
                    if id.is_none() || self.blender.job.as_ref().map(|j| j.id) == id {
                        self.blender.job = None;
                        self.krita_notice(msg, true);
                    }
                }
            }
        }
    }

    fn apply_blender_frames(&mut self, job: Job) {
        let (at, size, full, cam) = match job.kind {
            JobKind::Grab { at, size, full, cam } => (at, size, full, cam),
            JobKind::Send { lens } => {
                let keyed = if job.total > 1 { format!(", keyed on {} frames", job.total) } else { String::new() };
                self.krita_notice(
                    format!("Sent: Blender now looks through \u{201c}Animator camera\u{201d} ({lens:.0} mm{keyed})."),
                    false,
                );
                return;
            }
            JobKind::Perspective { .. } => return,
        };
        if job.got.is_empty() {
            self.krita_notice("Blender sent no frames.", true);
            return;
        }
        let mut xf = cam.as_frame_transform();
        xf.scale *= full.0 as f32 / size.0.max(1) as f32;
        let got = job.got;
        self.structural_edit(false, move |p| {
            place_frames(p, got, at, xf);
        });
    }

    /// `shape`: Blender's camera frame, which the projections are for and
    /// which is fitted inside Animator's, centred, the way grabs are.
    fn apply_blender_camera(
        &mut self,
        reference: usize,
        cam: Camera,
        still: bool,
        frames: Vec<CamFrame>,
        cursor: [f64; 3],
        shape: [f64; 2],
    ) {
        let Some(refr) = frames.iter().find(|f| f.i == reference).or(frames.first()) else {
            self.krita_notice("Blender sent no camera.", true);
            return;
        };
        let floor = match camera::floor(refr, cursor[2], &frames) {
            Ok(f) => f,
            Err(e) => {
                self.krita_notice(e.message(), true);
                return;
            }
        };
        let lean = camera::verticals_lean(&frames);
        let (ow, oh) = self.project.output_size();
        let (fw, fh) = fit_inside((ow as f32, oh as f32), shape);
        let (pw, ph) = (self.project.width as f32, self.project.height as f32);
        let xf = cam.as_frame_transform();
        // Blender's frame, centred in Animator's.
        let to_rel = |uv: camera::Uv| -> P {
            let (x, y) = xf.cell_to_doc(uv[0] as f32 * fw, uv[1] as f32 * fh, fw, fh, pw, ph);
            perspective::from_doc([x, y], pw, ph)
        };
        let existing = self.perspective.grids.iter().position(|g| g.from_blender);
        let opacity = existing
            .and_then(|i| self.perspective.grids.get(i))
            .map_or(PerspectiveGrid::default().opacity, |g| g.opacity);
        let poses: Vec<(usize, GridPose)> = frames
            .iter()
            .filter_map(|f| {
                let p = camera::pose(f, &floor)?;
                let corners = p.corners.map(to_rel);
                let extras = if lean {
                    vec![p.up.map(to_rel).unwrap_or_else(|| centroid(&corners))]
                } else {
                    Vec::new()
                };
                Some((f.i, GridPose { corners, extras, opacity }))
            })
            .collect();
        let Some(live) = poses
            .iter()
            .find(|(i, _)| *i == reference)
            .or(poses.first())
            .map(|(_, p)| p.clone())
        else {
            self.krita_notice(camera::FloorError::Behind.message(), true);
            return;
        };
        let moving = !still && poses.windows(2).any(|w| w[0].1 != w[1].1);
        let keys: Vec<GridKey> = if moving {
            poses
                .into_iter()
                .map(|(frame, pose)| GridKey { frame, pose, ease: Ease::Linear })
                .collect()
        } else {
            Vec::new()
        };
        let cells = floor.cells;
        let fit = move |g: &mut PerspectiveGrid| {
            g.kind = GridKind::Perspective;
            g.follow = Follow::Document;
            g.wall = None;
            g.rows = cells;
            g.cols = cells;
            g.corners = live.corners;
            g.extra_vps = live
                .extras
                .iter()
                .map(|&pos| ExtraVp { pos, on_horizon: false, rays: false, snap: true })
                .collect();
            g.keys = keys;
            g.from_blender = true;
        };
        match existing {
            Some(i) => {
                self.grid_edit(i, |g, _| fit(g));
                self.perspective.active = i;
            }
            None => {
                let mut g = PerspectiveGrid {
                    color: GRID_COLOR,
                    infinite: true,
                    ..PerspectiveGrid::default()
                };
                fit(&mut g);
                self.perspective.push(g);
            }
        }
        // Asked for, so shown.
        self.perspective.show = true;
        self.grid_sync_last = None;
        self.perspective.relink();
        if !floor.lost.is_empty() {
            self.krita_notice(
                format!(
                    "{} frame(s) have no grid key: the floor square goes behind Blender's camera there.",
                    floor.lost.len()
                ),
                true,
            );
        }
    }
}

impl GrabDialog {
    /// As it can be with a timeline whose last frame is `last`: a start past
    /// the end it grabs to pulled back, an end before the start pushed on.
    pub fn settled(self, last: usize) -> Self {
        let to = self.to.min(MAX_GRAB_FRAME);
        let from = self.from.min(if self.to_end { last } else { to });
        Self { from, to: to.max(from), ..self }
    }

    /// First and last frame it grabs.
    pub fn frames(&self, last: usize) -> (usize, usize) {
        let to = if self.to_end { last } else { self.to };
        (self.from.min(to), to)
    }
}

/// The size of a frame shaped `shape` (width, height) fitted inside one
/// `outer` in size: as large as fits, never cut. A shape with no size
/// fills it.
pub fn fit_inside(outer: (f32, f32), shape: [f64; 2]) -> (f32, f32) {
    let (sw, sh) = (shape[0] as f32, shape[1] as f32);
    if !(sw > 0.0 && sh > 0.0 && sw.is_finite() && sh.is_finite()) {
        return outer;
    }
    let k = (outer.0 / sw).min(outer.1 / sh);
    (sw * k, sh * k)
}

fn centroid(c: &[P; 4]) -> P {
    [(c[0][0] + c[1][0] + c[2][0] + c[3][0]) / 4.0, (c[0][1] + c[1][1] + c[2][1] + c[3][1]) / 4.0]
}

/// How big to grab a `full`-sized camera frame: as is or half, and never
/// past what a texture can hold.
pub fn grab_size(full: (u32, u32), half: bool, max_tex: u32) -> (u32, u32) {
    let s = if half { 0.5 } else { 1.0 };
    let cap = max_tex.min(link::MAX_SIDE) as f32;
    let s = (s as f32).min(cap / full.0.max(1) as f32).min(cap / full.1.max(1) as f32);
    (
        ((full.0 as f32 * s).round() as u32).clamp(1, link::MAX_SIDE),
        ((full.1 as f32 * s).round() as u32).clamp(1, link::MAX_SIDE),
    )
}

/// The [`LAYER_NAME`] layer, if there is one.
pub fn blender_layer(p: &Project) -> Option<usize> {
    p.layers
        .iter()
        .position(|l| !l.is_group() && l.name.trim().eq_ignore_ascii_case(LAYER_NAME))
}

/// Put grabbed frames on the [`LAYER_NAME`] layer — made at the bottom of
/// the stack as a reference layer if there is none — placed by `xf`.
///
/// A single frame replaces the drawing its frame shows, for as long as that
/// drawing is held; on a layer with nothing on it, it shows on every frame.
/// A range clears its frames and keys each grabbed one, holding repeats; the
/// frame after it keeps showing what it showed. A range past the timeline's
/// end grows the timeline to it, other layers holding their last drawing.
/// Equal frames share a cell. Returns the layer's index.
pub fn place_frames(p: &mut Project, mut got: Vec<(usize, Canvas, u64)>, at: Placement, xf: Transform) -> usize {
    if !at.single && at.to >= p.frame_count {
        p.grow_by(at.to + 1 - p.frame_count);
    }
    let li = match blender_layer(p) {
        Some(i) => i,
        None => {
            let i = p.add_background_layer(LAYER_NAME);
            p.layers[i].reference = true;
            i
        }
    };
    got.sort_by_key(|g| g.0);
    got.dedup_by_key(|g| g.0);
    let mut seen: Vec<(u64, CellId)> = Vec::new();
    let mut ids: Vec<(usize, CellId)> = Vec::with_capacity(got.len());
    for (i, c, h) in got {
        let same = seen
            .iter()
            .find(|(sh, id)| *sh == h && same_pixels(&p.cells[*id], &c))
            .map(|&(_, id)| id);
        let id = same.unwrap_or_else(|| {
            let id = p.cells.len();
            p.cells.push(Arc::new(c));
            seen.push((h, id));
            id
        });
        ids.push((i, id));
    }
    let l = &mut p.layers[li];
    l.transform = xf;
    l.transform_keys.clear();
    let len = l.exposures.len();
    if len == 0 || ids.is_empty() {
        return li;
    }
    let last = len - 1;
    if at.single {
        let (_, id) = ids[0];
        let f = at.from.min(last);
        match (0..=f).rev().find(|&k| l.exposures[k].is_some()) {
            Some(k) => l.exposures[k] = Some(id),
            None if l.exposures.iter().all(Option::is_none) => l.exposures[0] = Some(id),
            None => l.exposures[f] = Some(id),
        }
    } else {
        let (a, b) = (at.from.min(last), at.to.min(last));
        let after = (b < last).then(|| l.resolve(b + 1)).flatten();
        for e in &mut l.exposures[a..=b] {
            *e = None;
        }
        let mut prev = None;
        for (i, id) in ids {
            if i < a || i > b {
                continue;
            }
            if prev != Some(id) {
                l.exposures[i] = Some(id);
            }
            prev = Some(id);
        }
        if b < last && l.exposures[b + 1].is_none() {
            if let Some(c) = after {
                l.exposures[b + 1] = Some(c);
            }
        }
    }
    li
}

fn same_pixels(a: &Canvas, b: &Canvas) -> bool {
    a.width == b.width && a.height == b.height && a.pixels() == b.pixels()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blender_link::camera::tests::{looking, persp};

    fn frame(seed: u8) -> (Canvas, u64) {
        let px = vec![seed; 4 * 4 * 4];
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&px, &mut h);
        (Canvas::from_pixels(4, 4, px), std::hash::Hasher::finish(&h))
    }

    fn got(frames: &[(usize, u8)]) -> Vec<(usize, Canvas, u64)> {
        frames
            .iter()
            .map(|&(i, s)| {
                let (c, h) = frame(s);
                (i, c, h)
            })
            .collect()
    }

    fn range(from: usize, to: usize) -> Placement {
        Placement { single: false, from, to }
    }

    fn seed_at(p: &Project, li: usize, f: usize) -> Option<u8> {
        p.layers[li].resolve(f).map(|id| p.cells[id].pixels()[0])
    }

    #[test]
    fn a_first_grab_makes_a_bottom_reference_layer() {
        let mut p = Project::new(64, 36, 24.0);
        let layers = p.layers.len();
        let active = p.current_layer;
        let li = place_frames(&mut p, got(&[(0, 9)]), Placement { single: true, from: 0, to: 0 }, Transform::default());
        assert_eq!(li, 0);
        assert_eq!(p.layers.len(), layers + 1);
        assert_eq!(p.layers[0].name, LAYER_NAME);
        assert!(p.layers[0].reference);
        assert_eq!(p.current_layer, active + 1, "the same layer stays active");
    }

    #[test]
    fn one_frame_on_an_empty_layer_shows_on_every_frame() {
        let mut p = Project::new(64, 36, 24.0);
        p.frame_count = 10;
        for l in &mut p.layers {
            l.exposures.resize(10, None);
        }
        let li = place_frames(&mut p, got(&[(6, 9)]), Placement { single: true, from: 6, to: 6 }, Transform::default());
        assert!((0..10).all(|f| seed_at(&p, li, f) == Some(9)));
    }

    #[test]
    fn one_frame_replaces_the_drawing_it_shows_over_its_hold() {
        let mut p = Project::new(64, 36, 24.0);
        p.frame_count = 12;
        for l in &mut p.layers {
            l.exposures.resize(12, None);
        }
        // On fours: 1 1 1 1 2 2 2 2 3 3 3 3.
        let li = place_frames(&mut p, got(&[(0, 1), (4, 2), (8, 3)]), range(0, 11), Transform::default());
        let n = p.cells.len();
        place_frames(&mut p, got(&[(5, 7)]), Placement { single: true, from: 5, to: 5 }, Transform::default());
        let seeds: Vec<_> = (0..12).map(|f| seed_at(&p, li, f).unwrap()).collect();
        assert_eq!(seeds, [1, 1, 1, 1, 7, 7, 7, 7, 3, 3, 3, 3]);
        assert_eq!(p.cells.len(), n + 1);
    }

    #[test]
    fn a_range_keys_its_frames_holds_repeats_and_shares_equal_ones() {
        let mut p = Project::new(64, 36, 24.0);
        p.frame_count = 8;
        for l in &mut p.layers {
            l.exposures.resize(8, None);
        }
        let before = p.cells.len();
        let li = place_frames(
            &mut p,
            got(&[(0, 1), (1, 1), (2, 2), (3, 1), (4, 3), (5, 3), (6, 3), (7, 4)]),
            range(0, 7),
            Transform::default(),
        );
        let l = &p.layers[li];
        let keyed: Vec<usize> = (0..8).filter(|&f| l.is_key(f)).collect();
        assert_eq!(keyed, [0, 2, 3, 4, 7], "repeats in a row are held");
        assert_eq!(p.cells.len(), before + 4, "frame 3 shares frame 0's drawing");
        assert_eq!(l.resolve(3), l.resolve(0));
    }

    #[test]
    fn a_range_on_twos_holds_between_and_keeps_what_follows() {
        let mut p = Project::new(64, 36, 24.0);
        p.frame_count = 10;
        for l in &mut p.layers {
            l.exposures.resize(10, None);
        }
        let li = place_frames(&mut p, got(&[(0, 1)]), Placement { single: true, from: 0, to: 0 }, Transform::default());
        // Re-grab 2..=5 on twos: 2 and 4.
        place_frames(&mut p, got(&[(2, 5), (4, 6)]), range(2, 5), Transform::default());
        let seeds: Vec<_> = (0..10).map(|f| seed_at(&p, li, f).unwrap()).collect();
        assert_eq!(seeds, [1, 1, 5, 5, 6, 6, 1, 1, 1, 1], "frame 6 on shows what it did");
    }

    #[test]
    fn a_renamed_layer_is_left_alone() {
        let mut p = Project::new(64, 36, 24.0);
        let li = place_frames(&mut p, got(&[(0, 1)]), Placement { single: true, from: 0, to: 0 }, Transform::default());
        p.layers[li].name = "BG pass".into();
        let layers = p.layers.len();
        place_frames(&mut p, got(&[(0, 2)]), Placement { single: true, from: 0, to: 0 }, Transform::default());
        assert_eq!(p.layers.len(), layers + 1);
        assert_eq!(seed_at(&p, li + 1, 0), Some(1), "the renamed one keeps its drawing");
    }

    #[test]
    fn the_layer_sits_in_the_camera_frame() {
        let mut p = Project::new(64, 36, 24.0);
        let cam = Camera { tx: 10.0, ty: -4.0, zoom: 2.0, rot: 0.25 };
        let mut xf = cam.as_frame_transform();
        xf.scale *= 2.0; // a half-size grab
        let li = place_frames(&mut p, got(&[(0, 1)]), Placement { single: true, from: 0, to: 0 }, xf);
        let t = p.layers[li].transform;
        assert_eq!((t.tx, t.ty, t.rot), (10.0, -4.0, 0.25));
        assert!((t.scale - 1.0).abs() < 1e-6, "half size, camera pushed in twice: {}", t.scale);
    }

    #[test]
    fn grabs_are_capped_to_the_texture_limit() {
        assert_eq!(grab_size((1920, 1080), false, 8192), (1920, 1080));
        assert_eq!(grab_size((1920, 1080), true, 8192), (960, 540));
        assert_eq!(grab_size((16000, 9000), false, 8192), (8192, 4608));
    }

    /// Sent back, the grid Blender's camera gave makes that camera again:
    /// its lens, and its place over the floor.
    #[test]
    fn a_grid_from_blender_goes_back_as_the_same_camera() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        let eye = [4.0, -10.0, 5.0];
        let f = looking(0, eye, [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        s.apply_blender_camera(0, Camera::default(), true, vec![f.clone()], [0.0, 0.0, 0.0], [1920.0, 1080.0]);
        s.perspective.active = s.perspective.grids.iter().position(|g| g.from_blender).unwrap();
        let got = s.blender_cameras().expect("a camera");
        assert_eq!(got.len(), 1, "nothing moves");
        let c = got[0];
        // A grid is kept in single precision, so near, not equal.
        assert!((c.lens - 50.0).abs() < 0.05, "{}", c.lens);
        assert!(c.shift.iter().all(|v| v.abs() < 1e-3), "{:?}", c.shift);
        assert!((c.world[11] - eye[2]).abs() < 0.02, "as high over the floor: {}", c.world[11]);
        // The way it looks is kept too, up to the floor's own quarter turn.
        assert!((c.world[10] - f.world[10]).abs() < 1e-3);
    }

    /// A pan of Animator's camera over a still grid is a shifted lens on
    /// every frame, from one spot.
    #[test]
    fn a_pan_here_shifts_the_lens_there() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        s.perspective.push(PerspectiveGrid::preset(perspective::Preset::TwoPoint));
        s.perspective.active = s.perspective.grids.len() - 1;
        s.project.ensure_frame_count(5);
        // Pushed in, so there is canvas to pan over.
        let at = |tx: f32| Camera { tx, zoom: 2.0, ..Camera::default() };
        s.project.set_camera_key(0, at(0.0));
        s.project.set_camera_key(4, at(192.0));
        s.project.camera = at(0.0);
        let got = s.blender_cameras().expect("a camera");
        assert_eq!(got.iter().map(|c| c.i).collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
        let (a, b) = (got[0], got[4]);
        assert!((b.shift[0] - a.shift[0] - 0.2).abs() < 1e-6, "a fifth of the frame: {:?} {:?}", a.shift, b.shift);
        assert_eq!((a.lens, a.world), (b.lens, b.world));
    }

    #[test]
    fn what_cannot_be_sent_says_why() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        s.perspective.grids.clear();
        assert!(s.blender_cameras().unwrap_err().contains("no perspective grid"));
        s.perspective.push(PerspectiveGrid::fresh(GridKind::Isometric));
        s.perspective.active = 0;
        assert!(s.blender_cameras().unwrap_err().contains("isometric"));
        // Linked to an add-on from before: told to update it, nothing sent.
        s.blender.fake_peer("5.3.0", "a.blend");
        s.blender.peer.as_mut().unwrap().can.clear();
        s.blender_send_perspective();
        assert!(!s.blender.busy());
        assert!(s.krita_toast.as_ref().is_some_and(|t| t.0.contains("Save Blender add-on")));
    }

    #[test]
    fn grab_again_repeats_the_last_grab() {
        let mut b = BlenderState::new(false, 0);
        assert_eq!(b.grab_again_text(), "this frame");
        b.last_grab = Some(LastGrab::Frame(12));
        assert_eq!(b.grab_again_text(), "frame 12");
        let d = GrabDialog { from: 3, to_end: true, to: 9, every: 2, half: false };
        b.last_grab = Some(LastGrab::Range(d));
        assert_eq!(b.grab_again_text(), "frames 3 to the end, on 2s");
        b.last_grab = Some(LastGrab::Range(GrabDialog { to_end: false, every: 1, ..d }));
        assert_eq!(b.grab_again_text(), "frames 3 to 9");
    }

    /// A whole Get perspective answer, through the app: a grid made, marked,
    /// keyed when the camera moves, and updated — not added to — after.
    #[test]
    fn perspective_makes_then_updates_one_keyed_grid() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        let grids = s.perspective.grids.len();
        let proj = persp(50.0, 1920.0, 1080.0);
        let frames: Vec<CamFrame> = (0..4)
            .map(|i| looking(i, [i as f64, -10.0, 5.0], [0.0, 0.0, 0.0], proj))
            .collect();
        s.apply_blender_camera(0, Camera::default(), false, frames.clone(), [0.0, 0.0, 0.0], [1920.0, 1080.0]);
        assert_eq!(s.perspective.grids.len(), grids + 1);
        let g = s.perspective.grids.iter().find(|g| g.from_blender).unwrap();
        assert_eq!(g.keys.len(), 4, "keyed on every frame of a moving camera");
        assert_eq!(g.extra_vps.len(), 1, "a camera looking down: verticals meet");
        assert!(s.perspective.show);
        // The corners are the floor's, in the frame: far edge above near.
        assert!(g.corners[0][1] < g.corners[3][1]);
        // Again, with a still camera: same grid, no keys, one undo step.
        let undo_before = s.history.can_undo();
        s.apply_blender_camera(0, Camera::default(), true, frames[..1].to_vec(), [0.0, 0.0, 0.0], [1920.0, 1080.0]);
        assert_eq!(s.perspective.grids.len(), grids + 1);
        let g = s.perspective.grids.iter().find(|g| g.from_blender).unwrap();
        assert!(g.keys.is_empty());
        assert!(s.history.can_undo() || undo_before);
    }

    #[test]
    fn a_level_camera_gets_no_third_point() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        let f = looking(0, [0.0, -10.0, 1.6], [0.0, 0.0, 1.6], persp(35.0, 1920.0, 1080.0));
        s.apply_blender_camera(0, Camera::default(), true, vec![f], [0.0, 0.0, 0.0], [1920.0, 1080.0]);
        let g = s.perspective.grids.iter().find(|g| g.from_blender).unwrap();
        assert!(g.extra_vps.is_empty());
        assert!(g.keys.is_empty());
    }

    /// The grid's corners land where Blender's camera sees the floor's,
    /// through Animator's camera frame — here pushed in and moved over.
    #[test]
    fn grid_corners_follow_the_camera_frame() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        let f = looking(0, [0.0, -10.0, 5.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let cam = Camera { tx: 100.0, ty: 50.0, zoom: 2.0, rot: 0.0 };
        s.apply_blender_camera(0, cam, true, vec![f.clone()], [0.0, 0.0, 0.0], [1920.0, 1080.0]);
        let g = s.perspective.grids.iter().find(|g| g.from_blender).unwrap().clone();
        let fl = camera::floor(&f, 0.0, &[]).unwrap();
        let uv = camera::pose(&f, &fl).unwrap().corners[0];
        // Frame pixel → document: the frame is 1920×1080 at half scale,
        // centred 100, 50 right of and below the canvas centre.
        let doc = [960.0 + 100.0 + (uv[0] as f32 * 1920.0 - 960.0) * 0.5, 540.0 + 50.0 + (uv[1] as f32 * 1080.0 - 540.0) * 0.5];
        let rel = perspective::from_doc(doc, 1920.0, 1080.0);
        assert!((g.corners[0][0] - rel[0]).abs() < 1e-4 && (g.corners[0][1] - rel[1]).abs() < 1e-4, "{:?} vs {rel:?}", g.corners[0]);
    }
    #[test]
    fn a_frame_fits_inside_keeping_its_shape() {
        assert_eq!(fit_inside((1920.0, 1080.0), [1920.0, 1080.0]), (1920.0, 1080.0));
        assert_eq!(fit_inside((1920.0, 1080.0), [1080.0, 1920.0]), (607.5, 1080.0));
        assert_eq!(fit_inside((1080.0, 1920.0), [2000.0, 1000.0]), (1080.0, 540.0));
        assert_eq!(fit_inside((1920.0, 1080.0), [0.0, 0.0]), (1920.0, 1080.0), "no shape fills it");
    }

    /// A portrait Blender camera in a landscape frame: the grid is laid in
    /// Blender's frame, fitted centred inside Animator's — as grabs are.
    #[test]
    fn a_portrait_camera_s_grid_fits_inside_the_frame() {
        let mut s = AppState::for_test();
        s.load_project(Project::new(1920, 1080, 24.0), None);
        let f = looking(0, [0.0, -10.0, 5.0], [0.0, 0.0, 0.0], persp(50.0, 1080.0, 1920.0));
        s.apply_blender_camera(0, Camera::default(), true, vec![f.clone()], [0.0, 0.0, 0.0], [1080.0, 1920.0]);
        let g = s.perspective.grids.iter().find(|g| g.from_blender).unwrap().clone();
        let fl = camera::floor(&f, 0.0, &[]).unwrap();
        let pose = camera::pose(&f, &fl).unwrap();
        for (k, uv) in pose.corners.iter().enumerate() {
            // 607.5 wide, centred: from 656.25 to 1263.75.
            let doc = [656.25 + uv[0] as f32 * 607.5, uv[1] as f32 * 1080.0];
            let rel = perspective::from_doc(doc, 1920.0, 1080.0);
            assert!(
                (g.corners[k][0] - rel[0]).abs() < 1e-4 && (g.corners[k][1] - rel[1]).abs() < 1e-4,
                "corner {k}: {:?} vs {rel:?}",
                g.corners[k]
            );
        }
    }

    /// A grab narrower than the frame — Blender's portrait camera — sits
    /// centred in it, through the compositor's own path.
    #[test]
    fn a_narrow_grab_sits_centred_in_the_frame() {
        let mut p = Project::new(64, 36, 24.0);
        let px = vec![255u8; 8 * 36 * 4];
        let li = place_frames(
            &mut p,
            vec![(0, Canvas::from_pixels(8, 36, px), 1)],
            Placement { single: true, from: 0, to: 0 },
            Camera::default().as_frame_transform(),
        );
        // Exports leave reference layers out; this one is wanted.
        p.layers[li].reference = false;
        let flat = crate::io::composite::flatten_frame(&p, 0);
        let opaque: Vec<u32> = (0..64).filter(|&x| flat.pixels()[(18 * 64 + x as usize) * 4 + 3] > 0).collect();
        assert_eq!(opaque, (28..36).collect::<Vec<_>>());
    }

    #[test]
    fn a_range_past_the_end_grows_the_timeline() {
        let mut p = Project::new(64, 36, 24.0);
        p.ensure_frame_count(10);
        let other = p.current_layer;
        p.layers[other].set_key(9, 0);
        let li = place_frames(&mut p, got(&[(0, 1), (8, 2), (14, 3)]), range(0, 14), Transform::default());
        assert_eq!(p.frame_count, 15);
        assert!(p.layers.iter().all(|l| l.exposures.len() == 15));
        let seeds: Vec<_> = (0..15).map(|f| seed_at(&p, li, f).unwrap()).collect();
        assert_eq!(seeds, [1, 1, 1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 2, 2, 3]);
        let other = other + 1; // under the new bottom layer
        assert_eq!(p.layers[other].resolve(14), Some(0), "other layers hold their last drawing");
        assert_eq!((p.loop_start, p.loop_end), (0, 15), "a whole loop stays whole");
    }

    #[test]
    fn a_long_grab_and_its_longer_timeline_undo_together() {
        let mut s = AppState::for_test();
        let mut p = Project::new(64, 36, 24.0);
        p.ensure_frame_count(10);
        s.load_project(p, None);
        let job = Job {
            id: 1,
            kind: JobKind::Grab {
                at: range(4, 20),
                size: (4, 4),
                full: (4, 4),
                cam: Camera::default(),
            },
            total: 17,
            got: got(&[(4, 1), (12, 2), (20, 3)]),
        };
        s.apply_blender_frames(job);
        assert_eq!(s.project.frame_count, 21);
        s.undo();
        assert_eq!(s.project.frame_count, 10);
        assert!(blender_layer(&s.project).is_none());
    }

    #[test]
    fn the_dialog_grabs_to_the_end_or_to_its_frame() {
        let d = GrabDialog { from: 5, to_end: true, to: 200, every: 1, half: false };
        assert_eq!(d.settled(47).frames(47), (5, 47));
        let d = GrabDialog { to_end: false, ..d };
        assert_eq!(d.settled(47).frames(47), (5, 200), "past the end: the timeline grows");
        let d = GrabDialog { from: 90, to_end: true, to: 10, every: 1, half: false };
        assert_eq!(d.settled(47), GrabDialog { from: 47, to: 47, ..d }, "a start past the end comes back");
        let d = GrabDialog { from: 90, to_end: false, to: 10, every: 1, half: false };
        assert_eq!(d.settled(47).frames(47), (10, 10));
        let d = GrabDialog { from: 0, to_end: false, to: usize::MAX, every: 1, half: false };
        assert_eq!(d.settled(47).to, MAX_GRAB_FRAME);
    }

    /// File ▸ Blender's actions through the app against a real Blender (see
    /// `crate::blender_link::live_tests` for how to run it): a keyed grid,
    /// a grab, a range on twos at half size, and its undo. With
    /// `ANIMATOR_TEST_OUT` set, writes the layer's frame 24 with the app's
    /// own grid drawn over it, through the app's own transforms.
    #[test]
    #[ignore]
    fn live_through_the_app() {
        use crate::blender_link::live_tests::{blender_exe, launch, out_dir};
        use std::time::{Duration, Instant};
        let Some(exe) = blender_exe() else {
            eprintln!("ANIMATOR_TEST_BLENDER not set: skipped");
            return;
        };
        let mut s = AppState::for_test();
        let mut p = Project::new(1920, 1080, 24.0);
        p.frame_count = 48;
        for l in &mut p.layers {
            l.exposures.resize(48, None);
        }
        s.load_project(p, None);
        s.blender.wake = Some(Arc::new(|| {}));
        s.blender.listen = true;
        s.blender.port = 0;
        s.restart_blender_link();
        let port = s.blender.listening_port().expect("listening");
        let _blender = launch(&exe, port, &[]);
        let wait = |s: &mut AppState, secs: u64, done: &dyn Fn(&AppState) -> bool| {
            let until = Instant::now() + Duration::from_secs(secs);
            while !done(s) {
                s.poll_blender();
                assert!(Instant::now() < until, "timed out");
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        wait(&mut s, 90, &|s| s.blender.ready());

        s.project.current_frame = 10;
        s.blender_get_perspective();
        wait(&mut s, 60, &|s| !s.blender.busy());
        let g = s.perspective.grids.iter().find(|g| g.from_blender).expect("a Blender grid").clone();
        assert_eq!(g.keys.len(), 48);
        assert_eq!(g.extra_vps.len(), 1);

        s.blender_grab_frame();
        wait(&mut s, 60, &|s| !s.blender.busy());
        let li = blender_layer(&s.project).expect("the layer");
        assert!(s.project.layers[li].reference);
        assert!(s.project.layers[li].is_key(0), "an empty layer shows it everywhere");
        let single = s.project.layers[li].resolve(24);

        s.blender_grab_range(GrabDialog { from: 0, to_end: true, to: 0, every: 2, half: true });
        let t0 = Instant::now();
        wait(&mut s, 120, &|s| !s.blender.busy());
        eprintln!("24 half-size frames through the app in {:?}", t0.elapsed());
        let li = blender_layer(&s.project).unwrap();
        let l = &s.project.layers[li];
        let keyed: Vec<usize> = (0..48).filter(|&f| l.is_key(f)).collect();
        assert_eq!(keyed, (0..48).step_by(2).collect::<Vec<_>>());
        let id = l.resolve(24).unwrap();
        let cell = s.project.cells[id].clone();
        assert_eq!((cell.width, cell.height), (960, 540));
        assert!((l.transform.scale - 2.0).abs() < 1e-6);

        if let Some(dir) = out_dir() {
            // The grid on frame 24, from the app's keys, into the cell's pixels.
            let pose = perspective::resolve_keys(&g.keys, 24).unwrap();
            let (pw, ph) = (1920.0, 1080.0);
            let to_px = |n: P| {
                let d = perspective::to_doc(n, pw, ph);
                let (x, y) = l.transform.doc_to_cell(d[0], d[1], 960.0, 540.0, pw, ph);
                [x, y]
            };
            let quad = pose.corners.map(to_px);
            let mut img = image::RgbaImage::from_raw(960, 540, cell.pixels().to_vec()).unwrap();
            if let Some(plane) = perspective::Plane::new(quad) {
                for (a, b, _, _) in plane.grid_lines(g.rows, g.cols) {
                    let n = ((b[0] - a[0]).abs().max((b[1] - a[1]).abs()) as usize).max(1);
                    for k in 0..=n {
                        let t = k as f32 / n as f32;
                        let (x, y) = (a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t);
                        if x >= 0.0 && y >= 0.0 && x < 960.0 && y < 540.0 {
                            img.put_pixel(x as u32, y as u32, image::Rgba([255, 120, 20, 255]));
                        }
                    }
                }
            }
            std::fs::create_dir_all(&dir).unwrap();
            img.save(dir.join("app_frame24_grid.png")).unwrap();
        }

        // One undo takes the whole range back: frame 24 shows the single grab.
        s.undo();
        let li = blender_layer(&s.project).unwrap();
        assert_eq!(s.project.layers[li].resolve(24), single);
        assert!((s.project.layers[li].transform.scale - 1.0).abs() < 1e-6);
    }
}
