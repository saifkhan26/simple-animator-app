//! A floor grid, turned into the camera that sees it so: the way back from
//! [`super::camera`], for File ▸ Blender ▸ Send perspective to Blender.
//!
//! A grid is four corners of a flat rectangle as they show in the picture.
//! What camera they need follows from the two points its rows and columns run
//! to, and, when the grid has one off its horizon, the point its verticals
//! run to:
//!
//! * **Two points, verticals upright.** The camera is level, and the horizon
//!   sits off the picture's middle by the lens's shift, the way an
//!   architect's lens does it. Nothing in the picture says where across it
//!   the lens points, so it points at the middle. The lens is
//!   `f² = −ax·bx`, from how far each point is either side of that.
//! * **One point.** Level again, facing the floor square on, so the lens
//!   points at that one point. How wide it is can't be told from the corners
//!   alone: the cells are taken to be square.
//! * **Three points.** The camera is tilted, and the lens points at the
//!   orthocentre of the three points' triangle.
//!
//! Points on the same side of the middle need no real camera, and neither do
//! rows and columns that both stay parallel: those are said, not guessed at.
//!
//! Picture coordinates here are pixels from the canvas's middle, x right and
//! y down; the camera's own axes are the same two and z into the picture.
//! Everything is worked out on the canvas, and Animator's camera laid over
//! the result after ([`Shot::framed`]): a pan across a drawn background is a
//! shifted lens in Blender, not a turned camera.

use super::camera::M4;

type V3 = [f64; 3];
/// Three columns.
type M3 = [V3; 3];

/// Blender's sensor width, in mm: its default, and what `lens` is against.
pub const SENSOR: f64 = 36.0;

/// Why a grid has no camera.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoCamera {
    /// Rows and columns both stay parallel.
    Parallel,
    /// The vanishing points sit where no lens could put them.
    SameSide,
    /// The corners don't make a rectangle seen from anywhere.
    Broken,
}

impl NoCamera {
    pub fn message(self) -> &'static str {
        match self {
            NoCamera::Parallel => {
                "This grid's lines never meet, so it has no perspective to send. Drag a corner \
                 until they run to a vanishing point."
            }
            NoCamera::SameSide => {
                "No lens sees this grid: both its vanishing points are on the same side of the \
                 canvas's middle. Move one across to the other side."
            }
            NoCamera::Broken => "This grid's corners don't make a floor a camera could see.",
        }
    }
}

/// The camera a picture needs, against the floor it shows: its origin at the
/// grid's bottom-left corner, one cell across for a unit, x along the rows,
/// y up the columns, z up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    /// Focal length, in canvas pixels.
    f: f64,
    /// Where the lens points, in pixels from the picture's middle.
    centre: [f64; 2],
    /// The floor's axes in the camera's.
    rot: M3,
    /// The floor's origin in the camera's axes.
    at: V3,
    /// How deep a cell is against its width.
    pub depth: f64,
}

/// A camera as Blender's takes it.
#[derive(Clone, Copy, Debug, PartialEq, serde::Serialize)]
pub struct BlenderCamera {
    /// Animator's frame, counted from 0.
    pub i: usize,
    /// Camera to world, row-major, the world's origin at the 3D cursor.
    pub world: M4,
    /// In mm, on a sensor [`SENSOR`] wide, fitted across.
    pub lens: f64,
    /// In frame widths.
    pub shift: [f64; 2],
}

impl BlenderCamera {
    /// The same view, to within what a single-precision grid wobbles by.
    pub fn same_view(&self, o: &Self) -> bool {
        let near = |a: f64, b: f64| (a - b).abs() <= 1e-5 * a.abs().max(b.abs()).max(1.0);
        near(self.lens, o.lens)
            && self.shift.iter().zip(&o.shift).all(|(a, b)| near(*a, *b))
            && self.world.iter().zip(&o.world).all(|(a, b)| near(*a, *b))
    }
}

fn dot(a: V3, b: V3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: V3, b: V3) -> V3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

fn scaled(a: V3, k: f64) -> V3 {
    a.map(|v| v * k)
}

/// `v` turned by `a` in the picture's plane.
fn turned(v: V3, a: f64) -> V3 {
    let (s, c) = a.sin_cos();
    [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]]
}

/// The map from the unit square to the quad `c` (TL TR BR BL; the square's
/// origin at BL, x to BR, y to TL), as columns.
fn square_to_quad(c: [[f64; 2]; 4]) -> Option<M3> {
    let [tl, tr, br, bl] = c;
    let (d1, d2) = ([br[0] - tr[0], br[1] - tr[1]], [tl[0] - tr[0], tl[1] - tr[1]]);
    let s = [bl[0] - br[0] + tr[0] - tl[0], bl[1] - br[1] + tr[1] - tl[1]];
    let det = d1[0] * d2[1] - d2[0] * d1[1];
    if det.abs() < 1e-9 {
        return None;
    }
    let g = (s[0] * d2[1] - d2[0] * s[1]) / det;
    let h = (d1[0] * s[1] - s[0] * d1[1]) / det;
    // Every corner in front, or the quad crosses its own horizon.
    if [1.0 + g, 1.0 + h, 1.0 + g + h].iter().any(|w| *w <= 1e-9) {
        return None;
    }
    Some([
        [br[0] - bl[0] + g * br[0], br[1] - bl[1] + g * br[1], g],
        [tl[0] - bl[0] + h * tl[0], tl[1] - bl[1] + h * tl[1], h],
        [bl[0], bl[1], 1.0],
    ])
}

/// How far off, in canvas widths, a vanishing point stops being one.
const FAR: f64 = 1e4;

/// The camera that sees a grid of `cols`×`rows` cells with its corners at
/// `corners` (TL TR BR BL) on a canvas `width` across, its verticals running
/// to `third` when they lean.
pub fn solve(
    corners: [[f64; 2]; 4],
    cols: u32,
    rows: u32,
    third: Option<[f64; 2]>,
    width: f64,
) -> Result<Shot, NoCamera> {
    let h = square_to_quad(corners).ok_or(NoCamera::Broken)?;
    let (cols, rows) = (f64::from(cols.max(1)), f64::from(rows.max(1)));
    let (a, b) = (scaled(h[0], 1.0 / cols), scaled(h[1], 1.0 / rows));
    let far = |v: V3| v[2].abs() * FAR * width < v[0].hypot(v[1]);
    if far(a) && far(b) {
        return Err(NoCamera::Parallel);
    }
    // Turned level first: the roll comes back on at the end.
    let hz = cross(a, b);
    let mut roll = (-hz[0]).atan2(hz[1]);
    if roll.abs() > std::f64::consts::FRAC_PI_2 {
        roll -= std::f64::consts::PI * roll.signum();
    }
    let level = |v: V3| turned(v, -roll);
    let (a, b, t) = (level(a), level(b), level(h[2]));
    let point = |v: V3| [v[0] / v[2], v[1] / v[2]];
    let third = third.map(|p| level([p[0], p[1], 1.0])).map(|v| [v[0], v[1]]);

    let (f2, centre) = match (far(a), far(b), third) {
        (false, false, None) => {
            let (va, vb) = (point(a), point(b));
            (-va[0] * vb[0], [0.0, va[1]])
        }
        (false, false, Some(v)) => {
            let (va, vb) = (point(a), point(b));
            let c = orthocentre(va, vb, v).ok_or(NoCamera::Broken)?;
            (-((va[0] - c[0]) * (vb[0] - c[0]) + (va[1] - c[1]) * (vb[1] - c[1])), c)
        }
        (a_far, _, third) => {
            let (near, off) = if a_far { (b, a) } else { (a, b) };
            let v = point(near);
            match third {
                None => ((off[0].hypot(off[1]) / near[2]).powi(2), v),
                // The lens points somewhere on the line between the two; the
                // place on it nearest the middle is the plainest guess.
                Some(u) => {
                    let d = [u[0] - v[0], u[1] - v[1]];
                    let k = -(v[0] * d[0] + v[1] * d[1]) / (d[0] * d[0] + d[1] * d[1]).max(1e-12);
                    let c = [v[0] + d[0] * k, v[1] + d[1] * k];
                    (-((v[0] - c[0]) * (u[0] - c[0]) + (v[1] - c[1]) * (u[1] - c[1])), c)
                }
            }
        }
    };
    if !(f2 > 1e-6 && f2.is_finite()) {
        return Err(NoCamera::SameSide);
    }
    let f = f2.sqrt();
    // Out of pixels, into the camera's axes.
    let ray = |v: V3| [(v[0] - centre[0] * v[2]) / f, (v[1] - centre[1] * v[2]) / f, v[2]];
    let (mut m1, mut m2, mut m3) = (ray(a), ray(b), ray(t));
    if m1[2] * cols / 2.0 + m2[2] * rows / 2.0 + m3[2] < 0.0 {
        (m1, m2, m3) = (scaled(m1, -1.0), scaled(m2, -1.0), scaled(m3, -1.0));
    }
    let (s1, s2) = (dot(m1, m1).sqrt(), dot(m2, m2).sqrt());
    if !(s1 > 1e-12 && s2 > 1e-12) {
        return Err(NoCamera::Broken);
    }
    let x = scaled(m1, 1.0 / s1);
    let y = scaled(m2, 1.0 / s2);
    // Square to the first, for the cases that don't come out so by themselves.
    let y: V3 = std::array::from_fn(|k| y[k] - x[k] * dot(x, y));
    let y = scaled(y, 1.0 / dot(y, y).sqrt().max(1e-12));
    let shot = Shot { f, centre, rot: [x, y, cross(x, y)], at: scaled(m3, 1.0 / s1), depth: s2 / s1 };
    Ok(shot.rolled(roll))
}

/// Where the heights of triangle `a b c` cross.
fn orthocentre(a: [f64; 2], b: [f64; 2], c: [f64; 2]) -> Option<[f64; 2]> {
    let (u, v) = ([b[0] - a[0], b[1] - a[1]], [c[0] - a[0], c[1] - a[1]]);
    let (p, q) = (u[0] * c[0] + u[1] * c[1], v[0] * b[0] + v[1] * b[1]);
    let det = u[0] * v[1] - u[1] * v[0];
    let size = u[0].hypot(u[1]) * v[0].hypot(v[1]);
    (det.abs() > size * 1e-9).then(|| [(p * v[1] - q * u[1]) / det, (u[0] * q - v[0] * p) / det])
}

impl Shot {
    /// The same shot with the picture turned by `a`.
    fn rolled(self, a: f64) -> Self {
        let c = turned([self.centre[0], self.centre[1], 0.0], a);
        Self {
            centre: [c[0], c[1]],
            rot: self.rot.map(|v| turned(v, a)),
            at: turned(self.at, a),
            ..self
        }
    }

    /// The shot through Animator's camera frame: one centred `off` pixels
    /// from the canvas's middle, turned by `rot`, showing `scale` canvas
    /// pixels for each of its own.
    pub fn framed(self, off: [f64; 2], rot: f64, scale: f64) -> Self {
        let scale = scale.max(1e-9);
        let moved = Self { centre: [self.centre[0] - off[0], self.centre[1] - off[1]], ..self };
        let r = moved.rolled(-rot);
        Self { f: r.f / scale, centre: r.centre.map(|v| v / scale), ..r }
    }

    /// Where floor point (`u`, `v`), in cells from the bottom-left corner,
    /// shows, in pixels from the picture's middle.
    #[cfg(test)]
    pub fn shows(&self, u: f64, v: f64) -> [f64; 2] {
        let p: V3 =
            std::array::from_fn(|k| self.rot[0][k] * u + self.rot[1][k] * v * self.depth + self.at[k]);
        [self.f * p[0] / p[2] + self.centre[0], self.f * p[1] / p[2] + self.centre[1]]
    }

    /// As Blender's camera on frame `i`, for a frame `width` pixels across.
    /// `corner` is where the grid's bottom-left corner goes in the world,
    /// and `unit` how big a cell is there.
    pub fn blender(&self, i: usize, width: f64, corner: V3, unit: f64) -> BlenderCamera {
        // The camera in the floor's axes: the rotation turned back.
        let pos: V3 = std::array::from_fn(|k| corner[k] - unit * dot(self.rot[k], self.at));
        // Blender's camera has y up and looks down −z.
        let flip = [1.0, -1.0, -1.0];
        let mut world = [0.0; 16];
        for r in 0..3 {
            for c in 0..3 {
                world[r * 4 + c] = self.rot[r][c] * flip[c];
            }
            world[r * 4 + 3] = pos[r];
        }
        world[15] = 1.0;
        BlenderCamera {
            i,
            world,
            lens: SENSOR * self.f / width,
            shift: [-self.centre[0] / width, self.centre[1] / width],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f64 = 1920.0;

    /// The corners of `shot`'s grid, TL TR BR BL.
    fn corners(shot: &Shot, cols: f64, rows: f64) -> [[f64; 2]; 4] {
        [[0.0, rows], [cols, rows], [cols, 0.0], [0.0, 0.0]].map(|[u, v]| shot.shows(u, v))
    }

    fn near(a: [f64; 2], b: [f64; 2], within: f64) -> bool {
        (a[0] - b[0]).hypot(a[1] - b[1]) < within
    }

    /// A camera at `pitch` below level, turned `yaw` from the floor's x.
    fn shot(f: f64, centre: [f64; 2], yaw: f64, pitch: f64, at: V3) -> Shot {
        let tilt = |v: V3| {
            let (s, c) = pitch.sin_cos();
            [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c]
        };
        let (s, c) = yaw.sin_cos();
        let (x, y) = (tilt([c, 0.0, -s]), tilt([s, 0.0, c]));
        Shot { f, centre, rot: [x, y, cross(x, y)], at: tilt(at), depth: 1.0 }
    }

    /// Where the floor's `dir` (0 along the rows, 1 up the columns, 2 up)
    /// runs to.
    fn vanishing(s: &Shot, dir: usize) -> [f64; 2] {
        let d = s.rot[dir];
        [s.f * d[0] / d[2] + s.centre[0], s.f * d[1] / d[2] + s.centre[1]]
    }

    #[test]
    fn a_level_two_point_camera_comes_back_exactly() {
        for (k, yaw) in [0.3, 0.8, 1.2].into_iter().enumerate() {
            let want = shot(1400.0, [0.0, -120.0], yaw, 0.0, [-1.0, 2.5, 9.0]);
            let got = solve(corners(&want, 4.0, 4.0), 4, 4, None, W).expect("solved");
            assert!((got.f - want.f).abs() < 1e-6, "lens {k}: {} vs {}", got.f, want.f);
            assert!(near(got.centre, want.centre, 1e-6), "{:?}", got.centre);
            assert!((got.depth - 1.0).abs() < 1e-9);
            assert!(dot(got.rot[2], want.rot[2]) > 1.0 - 1e-9, "up is up");
        }
    }

    /// Rolled, and with cells deeper than they are wide: still found, and
    /// the cells' shape with it.
    #[test]
    fn a_rolled_camera_and_long_cells_come_back() {
        let mut want = shot(1100.0, [0.0, 60.0], 0.7, 0.0, [0.5, 3.0, 10.0]);
        want.depth = 2.0;
        let want = want.rolled(0.2);
        let got = solve(corners(&want, 3.0, 2.0), 3, 2, None, W).expect("solved");
        assert!((got.f - want.f).abs() < 1e-6 && (got.depth - 2.0).abs() < 1e-9, "{got:?}");
        assert!(near(got.centre, want.centre, 1e-6));
        for (u, v) in [(0.0, 0.0), (3.0, 2.0), (1.5, 7.0)] {
            assert!(near(got.shows(u, v), want.shows(u, v), 1e-6));
        }
    }

    #[test]
    fn a_tilted_camera_is_found_from_its_third_point() {
        let want = shot(1300.0, [40.0, -25.0], 0.6, -0.5, [-1.5, 2.0, 11.0]);
        let third = vanishing(&want, 2);
        let got = solve(corners(&want, 4.0, 4.0), 4, 4, Some(third), W).expect("solved");
        assert!((got.f - want.f).abs() < 1e-5, "{} vs {}", got.f, want.f);
        assert!(near(got.centre, want.centre, 1e-5), "{:?}", got.centre);
        assert!((got.depth - 1.0).abs() < 1e-9);
    }

    #[test]
    fn a_one_point_grid_takes_its_cells_as_square() {
        let want = shot(1500.0, [130.0, -90.0], 0.0, 0.0, [-2.0, 2.0, 7.0]);
        let got = solve(corners(&want, 4.0, 4.0), 4, 4, None, W).expect("solved");
        assert!((got.f - want.f).abs() < 1e-6 && near(got.centre, want.centre, 1e-6), "{got:?}");
    }

    #[test]
    fn grids_no_lens_sees_say_so() {
        let flat = [[-300.0, -200.0], [300.0, -200.0], [300.0, 200.0], [-300.0, 200.0]];
        assert_eq!(solve(flat, 4, 4, None, W), Err(NoCamera::Parallel));
        // A two-point grid slid so both its points are right of the middle.
        let good = shot(1400.0, [0.0, 0.0], 0.8, 0.0, [-1.0, 2.5, 9.0]);
        let slid = corners(&good, 4.0, 4.0).map(|[x, y]| [x + 4000.0, y]);
        assert_eq!(solve(slid, 4, 4, None, W), Err(NoCamera::SameSide));
        let folded = [[-300.0, -200.0], [300.0, -200.0], [-300.0, 200.0], [300.0, 200.0]];
        assert_eq!(solve(folded, 4, 4, None, W), Err(NoCamera::Broken));
    }

    /// Animator's camera over it: a point of the floor lands in the frame
    /// where the camera's own arithmetic puts it.
    #[test]
    fn a_framed_shot_shows_the_floor_through_animators_camera() {
        let s = shot(1400.0, [0.0, -120.0], 0.8, 0.0, [-1.0, 2.5, 9.0]);
        let (off, rot, scale) = ([100.0, -40.0], 0.3f64, 0.5);
        let framed = s.framed(off, rot, scale);
        for (u, v) in [(0.0, 0.0), (4.0, 0.0), (2.0, 4.0)] {
            let p = s.shows(u, v);
            let d = turned([p[0] - off[0], p[1] - off[1], 0.0], -rot);
            assert!(near(framed.shows(u, v), [d[0] / scale, d[1] / scale], 1e-6));
        }
    }

    /// Through Blender's own arithmetic — matrix, lens and shift into a
    /// projection — the floor's corners land back on the grid's.
    #[test]
    fn blenders_camera_sees_the_corners_where_the_grid_has_them() {
        let (w, h) = (1920.0, 1080.0);
        let s = shot(1400.0, [25.0, -120.0], 0.8, 0.0, [-1.0, 2.5, 9.0]).rolled(0.1);
        let (corner, unit) = ([3.0, -2.0, 1.0], 2.5);
        let c = s.blender(0, w, corner, unit);
        for (u, v) in [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)] {
            let p = [corner[0] + u * unit, corner[1] + v * unit, corner[2]];
            let d: V3 = std::array::from_fn(|k| p[k] - c.world[k * 4 + 3]);
            // World to camera: the rotation turned back.
            let q: V3 = std::array::from_fn(|k| (0..3).map(|r| c.world[r * 4 + k] * d[r]).sum());
            assert!(q[2] < 0.0, "in front");
            // Blender: a frame one sensor wide, shifted in frame widths.
            let x = (c.lens / SENSOR * q[0] / -q[2] - c.shift[0]) * w;
            let y = -(c.lens / SENSOR * q[1] / -q[2] - c.shift[1]) * w;
            assert!(near([x, y], s.shows(u, v), 1e-6), "({u}, {v}): {:?} vs {:?}, frame {h}", [x, y], s.shows(u, v));
        }
    }
}
