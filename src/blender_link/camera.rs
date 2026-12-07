//! Blender's camera, turned into a floor grid.
//!
//! Blender sends, for each frame, the camera's world matrix, its view matrix
//! and the projection it draws the grabbed frames with — the very matrices
//! `GPUOffScreen.draw_view3d` is handed, so a grid built from them lines up
//! with the grabbed background to the pixel.
//!
//! The floor is the world's XY plane at the 3D cursor's height. A square of
//! it, laid square to the world's X and Y and cut into one-unit cells, is
//! chosen once, on the frame the request was made from, and then seen through
//! the camera on every frame: so the tiles stay put on the ground as the
//! camera moves, which is what a moving camera's grid has to do. Its corners
//! are ordered for the app's grids — far edge first, TL TR BR BL.
//!
//! All the matrices are row-major, the way Blender's `Matrix` reads row by
//! row.

use serde::{Deserialize, Serialize};

pub type M4 = [f64; 16];

/// One frame's camera, as Blender sends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CamFrame {
    /// Animator's frame, counted from 0.
    pub i: usize,
    pub world: M4,
    pub view: M4,
    pub proj: M4,
}

/// Where the frame's corners are: (0, 0) the top-left, (1, 1) the
/// bottom-right — down, like the canvas, not up like Blender's.
pub type Uv = [f64; 2];

fn mul(m: &M4, v: [f64; 4]) -> [f64; 4] {
    std::array::from_fn(|r| m[r * 4] * v[0] + m[r * 4 + 1] * v[1] + m[r * 4 + 2] * v[2] + m[r * 4 + 3] * v[3])
}

fn norm3(v: [f64; 3]) -> [f64; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if l < 1e-12 {
        v
    } else {
        [v[0] / l, v[1] / l, v[2] / l]
    }
}

/// How far off-frame, in half-frames, a vanishing point is still placed
/// where it is. Past it, it is pulled in along the same way: far enough for
/// lines to it to read as parallel, near enough for `f32`.
const FAR: f64 = 1e4;

fn ndc_to_uv(x: f64, y: f64) -> Uv {
    [(x + 1.0) * 0.5, (1.0 - y) * 0.5]
}

impl CamFrame {
    pub fn position(&self) -> [f64; 3] {
        [self.world[3], self.world[7], self.world[11]]
    }

    /// The way the camera looks: down its own −Z.
    pub fn forward(&self) -> [f64; 3] {
        norm3([-self.world[2], -self.world[6], -self.world[10]])
    }

    /// An orthographic camera, whose lines never converge.
    pub fn ortho(&self) -> bool {
        self.proj[15].abs() > 0.5
    }

    /// How far the camera looks above (+) or below (−) level, in degrees.
    pub fn pitch(&self) -> f64 {
        self.forward()[2].clamp(-1.0, 1.0).asin().to_degrees()
    }

    fn clip(&self, p: [f64; 4]) -> [f64; 4] {
        mul(&self.proj, mul(&self.view, p))
    }

    /// How far in front of the camera world point `p` is.
    pub fn depth(&self, p: [f64; 3]) -> f64 {
        -mul(&self.view, [p[0], p[1], p[2], 1.0])[2]
    }

    /// Where world point `p` shows in the frame, or `None` behind the camera.
    pub fn to_frame(&self, p: [f64; 3]) -> Option<Uv> {
        let c = self.clip([p[0], p[1], p[2], 1.0]);
        if c[3] <= 1e-9 {
            return None;
        }
        Some(ndc_to_uv(c[0] / c[3], c[1] / c[3]))
    }

    /// Where lines running in world direction `d` meet in the frame — far
    /// off along them when they stay parallel. `None` for lines that show
    /// as points (`d` straight along an orthographic camera's view).
    pub fn vanishing(&self, d: [f64; 3]) -> Option<Uv> {
        let c = self.clip([d[0], d[1], d[2], 0.0]);
        let r = (c[0] * c[0] + c[1] * c[1]).sqrt();
        if c[3].abs() * FAR > r && c[3].abs() > 1e-12 {
            return Some(ndc_to_uv(c[0] / c[3], c[1] / c[3]));
        }
        if r < 1e-12 {
            return None;
        }
        Some(ndc_to_uv(c[0] / r * FAR, c[1] / r * FAR))
    }
}

/// Why no floor could be laid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FloorError {
    /// The camera sits at the floor's height: the floor shows edge-on.
    Level,
    /// Not even a small square of floor is in front of the camera.
    Behind,
}

impl FloorError {
    pub fn message(self) -> &'static str {
        match self {
            FloorError::Level => {
                "Blender's camera sits at the floor's height, so the floor shows edge-on. \
                 The floor is taken at the 3D cursor's height: move the cursor down to the ground."
            }
            FloorError::Behind => "No floor is in front of Blender's camera on this frame.",
        }
    }
}

/// The square of floor the grid is drawn on.
#[derive(Clone, Debug, PartialEq)]
pub struct Floor {
    /// World corners, TL TR BR BL as the reference frame sees them: far edge
    /// first, left to right.
    pub corners: [[f64; 3]; 4],
    /// Cells along each side: one world unit each where the square allows.
    pub cells: u32,
    /// Frames (Animator's) the square goes behind the camera on, even at its
    /// smallest. They get no key.
    pub lost: Vec<usize>,
}

/// Largest and smallest a floor square may be, in world units.
const SIDE_MAX: f64 = 24.0;
const SIDE_MIN: f64 = 1.0;

/// A corner closer than this to the camera's plane counts as behind it: its
/// place on screen would race off to infinity.
const NEAR: f64 = 1e-2;

fn visible(f: &CamFrame, corners: &[[f64; 3]; 4]) -> bool {
    corners.iter().all(|&c| f.depth(c) > NEAR && f.to_frame(c).is_some())
}

/// The floor at height `ground` that `reference` looks at, seen on every one
/// of `frames` too where it can be.
///
/// Its middle is where the camera's line of sight meets the floor — or, when
/// that is past the horizon or far off, a point ahead of the camera a few
/// camera heights out. Its side is three quarters of its distance from the
/// camera, in whole units, and its edges fall on whole units. A square some
/// frame sees behind the camera is halved until every frame sees it, or it
/// reaches one unit and those frames are left out.
pub fn floor(reference: &CamFrame, ground: f64, frames: &[CamFrame]) -> Result<Floor, FloorError> {
    let pos = reference.position();
    let fwd = reference.forward();
    let h = pos[2] - ground;
    if h.abs() < 1e-3 {
        return Err(FloorError::Level);
    }
    let flat = {
        let l = (fwd[0] * fwd[0] + fwd[1] * fwd[1]).sqrt();
        (l > 1e-6).then(|| [fwd[0] / l, fwd[1] / l])
    };
    let reach = 8.0 * h.abs();
    let ahead = |d: f64| match flat {
        Some(f) => [pos[0] + f[0] * d, pos[1] + f[1] * d],
        None => [pos[0], pos[1]],
    };
    let centre = if fwd[2] * h < 0.0 {
        let t = -h / fwd[2];
        let hit = [pos[0] + fwd[0] * t, pos[1] + fwd[1] * t];
        let d = ((hit[0] - pos[0]).powi(2) + (hit[1] - pos[1]).powi(2)).sqrt();
        if d <= reach {
            hit
        } else {
            ahead(reach)
        }
    } else {
        ahead(3.0 * h.abs())
    };
    let dist = ((centre[0] - pos[0]).powi(2) + (centre[1] - pos[1]).powi(2) + h * h).sqrt();
    let mut side = (dist * 0.75).round().clamp(2.0, SIDE_MAX);
    loop {
        // Edges on whole units, so the cells are the ones Blender's own
        // floor grid draws.
        let snap = |c: f64| if side as i64 % 2 == 0 { c.round() } else { c.floor() + 0.5 };
        let (cx, cy, r) = (snap(centre[0]), snap(centre[1]), side * 0.5);
        let sq = [
            [cx - r, cy - r, ground],
            [cx + r, cy - r, ground],
            [cx + r, cy + r, ground],
            [cx - r, cy + r, ground],
        ];
        let seen = visible(reference, &sq);
        let lost: Vec<usize> = frames.iter().filter(|f| !visible(f, &sq)).map(|f| f.i).collect();
        if seen && lost.is_empty() || side <= SIDE_MIN {
            if !seen {
                return Err(FloorError::Behind);
            }
            return Ok(Floor {
                corners: ordered(reference, sq),
                cells: (side.round() as u32).max(2),
                lost,
            });
        }
        side = (side * 0.5).floor().max(SIDE_MIN);
    }
}

/// A square's corners, in order round it, as TL TR BR BL for `f`: the edge
/// furthest from the camera first, its left end first.
fn ordered(f: &CamFrame, sq: [[f64; 3]; 4]) -> [[f64; 3]; 4] {
    let far = (0..4)
        .max_by(|&a, &b| {
            let d = |e: usize| f.depth(sq[e]) + f.depth(sq[(e + 1) % 4]);
            d(a).total_cmp(&d(b))
        })
        .unwrap_or(0);
    let [p, q, r, s] = [sq[far], sq[(far + 1) % 4], sq[(far + 2) % 4], sq[(far + 3) % 4]];
    let u = |c: [f64; 3]| f.to_frame(c).map_or(0.0, |uv| uv[0]);
    if u(p) <= u(q) {
        [p, q, r, s]
    } else {
        [q, p, s, r]
    }
}

/// The floor as one frame sees it: its corners, and where verticals meet.
#[derive(Clone, Debug, PartialEq)]
pub struct Pose {
    pub corners: [Uv; 4],
    pub up: Option<Uv>,
}

/// `floor` through `f`'s camera, or `None` when it is behind it.
pub fn pose(f: &CamFrame, floor: &Floor) -> Option<Pose> {
    if !visible(f, &floor.corners) {
        return None;
    }
    let corners = floor.corners.map(|c| f.to_frame(c).unwrap_or([0.5, 0.5]));
    Some(Pose {
        corners,
        up: f.vanishing([0.0, 0.0, 1.0]),
    })
}

/// Whether verticals lean on any of `frames` — a perspective camera looking
/// more than a degree up or down — and so want a third vanishing point.
pub fn verticals_lean(frames: &[CamFrame]) -> bool {
    frames.iter().any(|f| !f.ortho() && f.pitch().abs() > 1.0)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A rigid world matrix's inverse: the view matrix.
    pub fn view_of(world: &M4) -> M4 {
        let r = |i: usize, j: usize| world[i * 4 + j];
        let t = [world[3], world[7], world[11]];
        let mut v = [0.0; 16];
        for i in 0..3 {
            for j in 0..3 {
                v[i * 4 + j] = r(j, i);
            }
            v[i * 4 + 3] = -(r(0, i) * t[0] + r(1, i) * t[1] + r(2, i) * t[2]);
        }
        v[15] = 1.0;
        v
    }

    /// Blender's projection for a `lens` mm lens on a 36 mm sensor fitted
    /// across the wider side of a `w`×`h` frame.
    pub fn persp(lens: f64, w: f64, h: f64) -> M4 {
        let fx = 2.0 * lens / 36.0 * if w >= h { 1.0 } else { h / w };
        let fy = fx * w / h;
        let (n, f) = (0.1, 100.0);
        [
            fx, 0.0, 0.0, 0.0, //
            0.0, fy, 0.0, 0.0, //
            0.0, 0.0, -(f + n) / (f - n), -2.0 * f * n / (f - n), //
            0.0, 0.0, -1.0, 0.0,
        ]
    }

    fn ortho(scale: f64, w: f64, h: f64) -> M4 {
        let (sx, sy) = (2.0 / scale, 2.0 / scale * w / h);
        [
            sx, 0.0, 0.0, 0.0, //
            0.0, sy, 0.0, 0.0, //
            0.0, 0.0, -0.02, -1.0, //
            0.0, 0.0, 0.0, 1.0,
        ]
    }

    /// A camera at `eye` looking at `at`, world up +Z, as Blender's
    /// Track To would aim it.
    pub fn looking(i: usize, eye: [f64; 3], at: [f64; 3], proj: M4) -> CamFrame {
        let back = norm3([eye[0] - at[0], eye[1] - at[1], eye[2] - at[2]]);
        let right = norm3([-back[1], back[0], 0.0]); // up × back, up = +Z
        let up = [
            back[1] * right[2] - back[2] * right[1],
            back[2] * right[0] - back[0] * right[2],
            back[0] * right[1] - back[1] * right[0],
        ];
        let world = [
            right[0], up[0], back[0], eye[0], //
            right[1], up[1], back[1], eye[1], //
            right[2], up[2], back[2], eye[2], //
            0.0, 0.0, 0.0, 1.0,
        ];
        CamFrame { i, world, view: view_of(&world), proj }
    }

    fn close(a: Uv, b: Uv, tol: f64) -> bool {
        (a[0] - b[0]).abs() < tol && (a[1] - b[1]).abs() < tol
    }

    /// The projection agrees with Blender's own `world_to_camera_view`,
    /// on a camera and floor square read from Blender 5.3 (rounded to four
    /// places there, so to about a thousandth here).
    #[test]
    fn projection_matches_blender() {
        let world: M4 = [
            0.6855, -0.3207, 0.6536, 7.36, //
            0.7281, 0.302, -0.6154, -6.93, //
            0.0, 0.8978, 0.4405, 4.96, //
            0.0, 0.0, 0.0, 1.0,
        ];
        let f = CamFrame { i: 0, world, view: view_of(&world), proj: persp(50.0, 1920.0, 1080.0) };
        // Blender: (x, y up, depth) for the square ±2 at z = −1.
        let blender = [
            ([-2.0, -2.0, -1.0], [0.1666, 0.3196], 11.7772),
            ([2.0, -2.0, -1.0], [0.4871, -0.0775], 9.1628),
            ([2.0, 2.0, -1.0], [0.8378, 0.3013], 11.6245),
            ([-2.0, 2.0, -1.0], [0.5083, 0.5603], 14.239),
        ];
        for (p, xy, depth) in blender {
            let uv = f.to_frame(p).unwrap();
            assert!(close(uv, [xy[0], 1.0 - xy[1]], 2e-3), "{p:?}: {uv:?} vs {xy:?}");
            assert!((f.depth(p) - depth).abs() < 2e-2, "{p:?}: depth {}", f.depth(p));
        }
    }

    #[test]
    fn floor_lies_ahead_with_its_far_edge_on_top() {
        let f = looking(0, [0.0, -10.0, 5.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let fl = floor(&f, 0.0, std::slice::from_ref(&f)).unwrap();
        assert!(fl.lost.is_empty());
        let p = pose(&f, &fl).unwrap();
        let [tl, tr, br, bl] = p.corners;
        assert!(tl[1] < bl[1] && tr[1] < br[1], "far edge above the near one: {:?}", p.corners);
        assert!(tl[0] < tr[0] && bl[0] < br[0], "left before right: {:?}", p.corners);
        // Looking along +Y with no turn: the far and near edges stay level.
        assert!((tl[1] - tr[1]).abs() < 1e-9 && (bl[1] - br[1]).abs() < 1e-9);
        // Centred on where the camera looks, give or take the snap to whole
        // units: x = 0 already is one, so dead centre across.
        let mid = [(tl[0] + tr[0] + br[0] + bl[0]) / 4.0, (tl[1] + tr[1] + br[1] + bl[1]) / 4.0];
        assert!((mid[0] - 0.5).abs() < 1e-9, "{mid:?}");
        // Edges on whole units.
        for c in fl.corners {
            assert_eq!(c[0], c[0].round(), "{c:?}");
            assert_eq!(c[1], c[1].round(), "{c:?}");
        }
        // One-unit cells on a square three quarters of the distance across.
        assert_eq!(fl.cells, (125f64.sqrt() * 0.75).round() as u32);
    }

    #[test]
    fn verticals_meet_below_a_camera_looking_down() {
        let f = looking(0, [0.0, -10.0, 5.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        assert!(f.pitch() < -20.0);
        let up = f.vanishing([0.0, 0.0, 1.0]).unwrap();
        assert!(up[1] > 1.0, "below the frame: {up:?}");
        assert!((up[0] - 0.5).abs() < 1e-9);
        assert!(verticals_lean(&[f]));
    }

    #[test]
    fn a_level_camera_keeps_verticals_parallel() {
        let f = looking(0, [0.0, -10.0, 1.6], [0.0, 0.0, 1.6], persp(35.0, 1920.0, 1080.0));
        assert!(!verticals_lean(std::slice::from_ref(&f)));
        let up = f.vanishing([0.0, 0.0, 1.0]).unwrap();
        assert!(up[1] < -1000.0, "far off straight up: {up:?}");
        // The floor is still there, below eye level.
        let fl = floor(&f, 0.0, std::slice::from_ref(&f)).unwrap();
        let p = pose(&f, &fl).unwrap();
        assert!(p.corners.iter().all(|c| c[1] > 0.5), "{:?}", p.corners);
    }

    #[test]
    fn a_turned_camera_gives_two_vanishing_points() {
        let f = looking(0, [8.0, -8.0, 3.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let fl = floor(&f, 0.0, std::slice::from_ref(&f)).unwrap();
        let [tl, tr, br, bl] = pose(&f, &fl).unwrap().corners;
        // Neither pair of opposite edges stays parallel.
        let slope = |a: Uv, b: Uv| (b[1] - a[1]) / (b[0] - a[0]);
        assert!((slope(tl, tr) - slope(bl, br)).abs() > 1e-3);
        assert!((slope(tl, bl) - slope(tr, br)).abs() > 1e-3);
        // And the grid's far corner is the one furthest from the camera.
        let far = fl.corners[0];
        let depth = |c: [f64; 3]| f.depth(c);
        assert!(depth(far) >= depth(fl.corners[2]));
    }

    #[test]
    fn a_camera_at_floor_height_is_refused() {
        let f = looking(0, [0.0, -10.0, 0.0], [0.0, 0.0, 0.0005], persp(50.0, 1920.0, 1080.0));
        assert_eq!(floor(&f, 0.0, &[]), Err(FloorError::Level));
    }

    #[test]
    fn the_floor_is_taken_at_the_cursors_height() {
        let f = looking(0, [0.0, -10.0, 5.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let fl = floor(&f, -1.0, &[]).unwrap();
        assert!(fl.corners.iter().all(|c| c[2] == -1.0));
    }

    #[test]
    fn a_camera_looking_up_still_finds_floor_ahead() {
        let f = looking(0, [0.0, -10.0, 1.0], [0.0, 0.0, 6.0], persp(18.0, 1920.0, 1080.0));
        assert!(f.pitch() > 10.0);
        let fl = floor(&f, 0.0, &[]).unwrap();
        assert!(fl.corners.iter().all(|&c| f.depth(c) > 0.0));
    }

    #[test]
    fn a_camera_passing_over_the_square_shrinks_it_or_drops_frames() {
        let a = looking(0, [0.0, -10.0, 4.0], [0.0, 0.0, 0.0], persp(50.0, 1920.0, 1080.0));
        // Later the camera has flown past, looking away.
        let b = looking(1, [0.0, 6.0, 4.0], [0.0, 20.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let fl = floor(&a, 0.0, &[a.clone(), b.clone()]).unwrap();
        assert_eq!(fl.lost, vec![1], "frame 1 can't see the floor square");
        assert!(pose(&b, &fl).is_none());
        assert!(pose(&a, &fl).is_some());
        // A smaller move: halving the square is enough.
        let c = looking(2, [0.0, -2.0, 4.0], [0.0, 6.0, 0.0], persp(50.0, 1920.0, 1080.0));
        let fl = floor(&a, 0.0, &[a.clone(), c.clone()]).unwrap();
        assert!(fl.lost.is_empty(), "{:?}", fl.lost);
        assert!(pose(&c, &fl).is_some());
    }

    #[test]
    fn an_orthographic_camera_keeps_parallels_parallel() {
        let mut f = looking(0, [0.0, -10.0, 10.0], [0.0, 0.0, 0.0], ortho(12.0, 1920.0, 1080.0));
        f.proj = ortho(12.0, 1920.0, 1080.0);
        assert!(f.ortho());
        assert!(!verticals_lean(std::slice::from_ref(&f)));
        let fl = floor(&f, 0.0, &[]).unwrap();
        let [tl, tr, br, bl] = pose(&f, &fl).unwrap().corners;
        let w_far = tr[0] - tl[0];
        let w_near = br[0] - bl[0];
        assert!((w_far - w_near).abs() < 1e-9, "no foreshortening: {w_far} vs {w_near}");
    }
}
