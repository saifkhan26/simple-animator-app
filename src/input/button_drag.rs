//! What a drag with the middle or the right mouse button does on the canvas.
//! Pen barrel buttons arrive as these same buttons, so this is also what the
//! pen's side switches do.
//!
//! The left button always draws with the active tool. The other two are
//! workspace preferences, picked from [`ButtonDrag::ALL`] in Settings.

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ButtonDrag {
    /// Nothing: the button is ignored on the canvas.
    None,
    Pan,
    Zoom,
    Rotate,
    /// Sideways moves the playhead a frame at a time; with Shift held, a key
    /// drawing at a time. The playhead stays where it is let go.
    Scrub,
    /// Sideways flips through the active layer's drawings, and lets go back
    /// on the frame it started from — the animator's flip, to check motion
    /// without losing the drawing being worked on.
    Flip,
    /// Sideways and up and down change the active tool's two main values:
    /// size and opacity for a brush, gap and expand for the bucket,
    /// tolerance and gap for the magic select, grow or shrink and feather
    /// for a selection, and lines and opacity for a guide.
    ToolAdjust,
    /// A ring of the pinned swatches around the pen; let go over one to pick
    /// it, or in the middle to keep the colour.
    SwatchPie,
    /// A pie menu around the pen; let go over a wedge to run it. Never
    /// written to the prefs as itself (see `UiPrefs::middle_drag_pie`):
    /// a build without pies would fail to read it.
    Pie(crate::input::pie::PieId),
}

impl ButtonDrag {
    /// In the order the Settings picker lists them.
    pub const ALL: [ButtonDrag; 8] = [
        ButtonDrag::Pan,
        ButtonDrag::Zoom,
        ButtonDrag::Rotate,
        ButtonDrag::Scrub,
        ButtonDrag::Flip,
        ButtonDrag::ToolAdjust,
        ButtonDrag::SwatchPie,
        ButtonDrag::None,
    ];

    pub fn label(self) -> &'static str {
        match self {
            ButtonDrag::None => "Nothing",
            ButtonDrag::Pan => "Pan canvas",
            ButtonDrag::Zoom => "Zoom canvas",
            ButtonDrag::Rotate => "Rotate canvas",
            ButtonDrag::Scrub => "Scrub timeline",
            ButtonDrag::Flip => "Flip drawings",
            ButtonDrag::ToolAdjust => "Adjust tool",
            ButtonDrag::SwatchPie => "Swatch pie",
            ButtonDrag::Pie(p) => p.action().label(),
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            ButtonDrag::None => "The button does nothing on the canvas.",
            ButtonDrag::Pan => "Drag to move the view.",
            ButtonDrag::Zoom => "Drag up and down to zoom the view.",
            ButtonDrag::Rotate => "Drag sideways to rotate the view.",
            ButtonDrag::Scrub => {
                "Drag sideways to move through the frames. Hold Shift to step \
                 from one key drawing to the next."
            }
            ButtonDrag::Flip => {
                "Drag sideways to flip through the active layer's drawings. \
                 Letting go returns to the frame you started on."
            }
            ButtonDrag::ToolAdjust => {
                "Sideways and up and down each move one of the active tool's \
                 values: size and opacity for a brush, unless set otherwise. \
                 Which ones, tool by tool, is the Tool adjust table in Settings."
            }
            ButtonDrag::SwatchPie => {
                "Hold to open the pinned swatches around the pen, and let go \
                 over one to pick it. Let go in the middle to keep the colour."
            }
            ButtonDrag::Pie(_) => {
                "Hold to open this pie around the pen, and let go over a wedge \
                 to run it. Let go in the middle to do nothing."
            }
        }
    }
}

/// A value a tool adjust drag can move. Each tool, or group of tools, picks
/// one for each axis in Settings ([`AdjustMap`]). What a value means is the
/// tool's own: Opacity is a brush's or a guide's, Gap the bucket's or the
/// magic select's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustValue {
    Nothing,
    Size,
    Opacity,
    Flow,
    Hardness,
    /// The freehand tools' smoothing distance, for Weighted and Stabilizer.
    Smoothing,
    Strength,
    Gap,
    Expand,
    Tolerance,
    /// Out going one way, in going the other.
    Grow,
    Feather,
    Lines,
}

impl AdjustValue {
    const ALL: [AdjustValue; 13] = [
        AdjustValue::Nothing,
        AdjustValue::Size,
        AdjustValue::Opacity,
        AdjustValue::Flow,
        AdjustValue::Hardness,
        AdjustValue::Smoothing,
        AdjustValue::Strength,
        AdjustValue::Gap,
        AdjustValue::Expand,
        AdjustValue::Tolerance,
        AdjustValue::Grow,
        AdjustValue::Feather,
        AdjustValue::Lines,
    ];

    /// The value's name in the prefs file. Never rename one: a saved pick
    /// under the old name would be lost.
    fn key(self) -> &'static str {
        match self {
            AdjustValue::Nothing => "nothing",
            AdjustValue::Size => "size",
            AdjustValue::Opacity => "opacity",
            AdjustValue::Flow => "flow",
            AdjustValue::Hardness => "hardness",
            AdjustValue::Smoothing => "smoothing",
            AdjustValue::Strength => "strength",
            AdjustValue::Gap => "gap",
            AdjustValue::Expand => "expand",
            AdjustValue::Tolerance => "tolerance",
            AdjustValue::Grow => "grow",
            AdjustValue::Feather => "feather",
            AdjustValue::Lines => "lines",
        }
    }

    fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|v| v.key() == s)
    }

    pub fn label(self) -> &'static str {
        match self {
            AdjustValue::Nothing => "Nothing",
            AdjustValue::Size => "Size",
            AdjustValue::Opacity => "Opacity",
            AdjustValue::Flow => "Flow",
            AdjustValue::Hardness => "Hardness",
            AdjustValue::Smoothing => "Smoothing",
            AdjustValue::Strength => "Strength",
            AdjustValue::Gap => "Gap",
            AdjustValue::Expand => "Expand",
            AdjustValue::Tolerance => "Tolerance",
            AdjustValue::Grow => "Grow / shrink",
            AdjustValue::Feather => "Feather",
            AdjustValue::Lines => "Lines",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            AdjustValue::Nothing => "This way of the drag does nothing.",
            AdjustValue::Size => "Right or up is bigger.",
            AdjustValue::Opacity => "Right or up is more solid.",
            AdjustValue::Flow => {
                "How much each dab lays down. Right or up is more. Not for Krita brushes, \
                 which keep their own."
            }
            AdjustValue::Hardness => {
                "How crisp the brush's edge is. Right or up is harder. Not for Krita \
                 brushes, which keep their own."
            }
            AdjustValue::Smoothing => {
                "The smoothing's Distance, for Weighted and Stabilizer. Right or up is \
                 steadier. Basic and None have no distance to set."
            }
            AdjustValue::Strength => "How far the pixels follow the pen. Right or up is more.",
            AdjustValue::Gap => "Breaks in the lines up to this wide count as shut.",
            AdjustValue::Expand => "How far a pick or a fill reaches under the lines.",
            AdjustValue::Tolerance => "How different a colour can be and still match.",
            AdjustValue::Grow => "Right or up grows the selection, left or down shrinks it.",
            AdjustValue::Feather => "Right or up softens the selection's edge.",
            AdjustValue::Lines => "The active guide's lines, rays or divisions.",
        }
    }
}

/// The tools, or groups of them, that each keep their own pair of values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdjustTool {
    /// Every pen slot.
    Pens,
    Eraser,
    Shape,
    Fill,
    Liquify,
    MagicSelect,
    /// The Lasso's drawn shapes: freehand, rectangle and ellipse.
    Selection,
    /// The Perspective tool's active guide.
    Guides,
}

impl AdjustTool {
    /// In the order Settings lists them.
    pub const ALL: [AdjustTool; 8] = [
        AdjustTool::Pens,
        AdjustTool::Eraser,
        AdjustTool::Shape,
        AdjustTool::Fill,
        AdjustTool::Liquify,
        AdjustTool::MagicSelect,
        AdjustTool::Selection,
        AdjustTool::Guides,
    ];

    fn idx(self) -> usize {
        self as usize
    }

    /// The tool's name in the prefs file. Never rename one.
    fn key(self) -> &'static str {
        match self {
            AdjustTool::Pens => "pens",
            AdjustTool::Eraser => "eraser",
            AdjustTool::Shape => "shape",
            AdjustTool::Fill => "fill",
            AdjustTool::Liquify => "liquify",
            AdjustTool::MagicSelect => "magic_select",
            AdjustTool::Selection => "selection",
            AdjustTool::Guides => "guides",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AdjustTool::Pens => "Pens",
            AdjustTool::Eraser => "Eraser",
            AdjustTool::Shape => "Shape",
            AdjustTool::Fill => "Fill",
            AdjustTool::Liquify => "Liquify",
            AdjustTool::MagicSelect => "Magic select",
            AdjustTool::Selection => "Selection",
            AdjustTool::Guides => "Guides",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            AdjustTool::Pens => "Every pen slot: Pencil, Ink and any added.",
            AdjustTool::Eraser => "The Eraser.",
            AdjustTool::Shape => "The Shape tool's line.",
            AdjustTool::Fill => "The Fill tool, set before the click.",
            AdjustTool::Liquify => "The Liquify brush.",
            AdjustTool::MagicSelect => "The Lasso's magic select, set before the click.",
            AdjustTool::Selection => {
                "The Lasso's freehand, rectangle and ellipse shapes, working on the \
                 selection already made."
            }
            AdjustTool::Guides => "The Perspective tool's active guide.",
        }
    }

    /// What the tool can move, `Nothing` last.
    pub fn values(self) -> &'static [AdjustValue] {
        use AdjustValue as V;
        match self {
            AdjustTool::Pens | AdjustTool::Eraser => {
                &[V::Size, V::Opacity, V::Flow, V::Hardness, V::Smoothing, V::Nothing]
            }
            AdjustTool::Shape => &[V::Size, V::Opacity, V::Flow, V::Hardness, V::Nothing],
            AdjustTool::Fill => &[V::Gap, V::Expand, V::Tolerance, V::Nothing],
            AdjustTool::Liquify => &[V::Size, V::Strength, V::Nothing],
            AdjustTool::MagicSelect => &[V::Tolerance, V::Gap, V::Expand, V::Nothing],
            AdjustTool::Selection => &[V::Grow, V::Feather, V::Nothing],
            AdjustTool::Guides => &[V::Lines, V::Opacity, V::Nothing],
        }
    }

    /// The pair a fresh install has: what tool adjust always did.
    fn default_pair(self) -> AdjustPair {
        use AdjustValue as V;
        let (sideways, up_down) = match self {
            AdjustTool::Pens | AdjustTool::Eraser | AdjustTool::Shape => (V::Size, V::Opacity),
            AdjustTool::Fill => (V::Gap, V::Expand),
            AdjustTool::Liquify => (V::Size, V::Strength),
            AdjustTool::MagicSelect => (V::Tolerance, V::Gap),
            AdjustTool::Selection => (V::Grow, V::Feather),
            AdjustTool::Guides => (V::Lines, V::Opacity),
        };
        AdjustPair { sideways, up_down }
    }
}

/// What one tool's adjust moves along each axis of the drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AdjustPair {
    pub sideways: AdjustValue,
    pub up_down: AdjustValue,
}

/// What tool adjust moves, tool by tool. A workspace preference.
///
/// Saved as plain names rather than as the enums, so a prefs file from a
/// build that knows a tool or a value this one doesn't still reads: that
/// tool keeps its default, and every other preference is untouched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "Vec<(String, String, String)>", into = "Vec<(String, String, String)>")]
pub struct AdjustMap([AdjustPair; AdjustTool::ALL.len()]);

impl Default for AdjustMap {
    fn default() -> Self {
        Self(AdjustTool::ALL.map(AdjustTool::default_pair))
    }
}

impl AdjustMap {
    pub fn get(&self, t: AdjustTool) -> AdjustPair {
        self.0[t.idx()]
    }

    /// The value on one axis of `t`'s drag.
    pub fn axis(&self, t: AdjustTool, sideways: bool) -> AdjustValue {
        let p = self.get(t);
        if sideways {
            p.sideways
        } else {
            p.up_down
        }
    }

    /// Put `v` on one axis of `t`'s drag. If the other axis already moves
    /// `v`, it takes this axis's old value instead, so no value is ever on
    /// both.
    pub fn set(&mut self, t: AdjustTool, sideways: bool, v: AdjustValue) {
        let p = &mut self.0[t.idx()];
        let (this, other) = if sideways {
            (&mut p.sideways, &mut p.up_down)
        } else {
            (&mut p.up_down, &mut p.sideways)
        };
        if v != AdjustValue::Nothing && *other == v {
            *other = *this;
        }
        *this = v;
    }

    /// The drag along whichever axis of `t`'s moves `v`: `dx` sideways, `up`
    /// up and down. `None` when neither does.
    pub fn along(&self, t: AdjustTool, v: AdjustValue, dx: f32, up: f32) -> Option<f32> {
        let p = self.get(t);
        match v {
            AdjustValue::Nothing => None,
            v if p.sideways == v => Some(dx),
            v if p.up_down == v => Some(up),
            _ => None,
        }
    }
}

impl From<Vec<(String, String, String)>> for AdjustMap {
    /// Saved rows over the defaults. A row naming a tool or a value this
    /// build doesn't offer it, or one value on both axes, is passed over.
    fn from(rows: Vec<(String, String, String)>) -> Self {
        let mut m = Self::default();
        for (tool, sideways, up_down) in rows {
            let Some(t) = AdjustTool::ALL.into_iter().find(|t| t.key() == tool) else {
                continue;
            };
            let read = |k: &str| AdjustValue::from_key(k).filter(|v| t.values().contains(v));
            if let (Some(s), Some(u)) = (read(&sideways), read(&up_down)) {
                if s != u || s == AdjustValue::Nothing {
                    m.0[t.idx()] = AdjustPair { sideways: s, up_down: u };
                }
            }
        }
        m
    }
}

impl From<AdjustMap> for Vec<(String, String, String)> {
    fn from(m: AdjustMap) -> Self {
        AdjustTool::ALL
            .into_iter()
            .map(|t| {
                let p = m.get(t);
                (t.key().to_string(), p.sideways.key().to_string(), p.up_down.key().to_string())
            })
            .collect()
    }
}

/// Screen points a value-adjusting drag moves before it starts counting, so
/// the small wander of a plain press never changes a value.
const DEAD_ZONE: f32 = 8.0;
/// Screen points of drag per step of a stepped value.
const STEP_PX: f32 = 12.0;

/// A drag of `d` screen points along one axis with the dead zone taken off,
/// signed like `d`.
pub fn past_dead_zone(d: f32) -> f32 {
    let past = d.abs() - DEAD_ZONE;
    if past.is_nan() || past <= 0.0 {
        0.0
    } else {
        past * d.signum()
    }
}

/// Whole steps in a drag of `d` screen points along one axis: none inside the
/// dead zone, then one per [`STEP_PX`], signed like `d`.
pub fn drag_steps(d: f32) -> i32 {
    (past_dead_zone(d) / STEP_PX).trunc() as i32
}

/// Screen points of sideways drag per frame when scrubbing.
pub const SCRUB_PX_PER_FRAME: f32 = 10.0;
/// Screen points of sideways drag per key drawing when flipping, or scrubbing
/// with Shift.
pub const FLIP_PX_PER_KEY: f32 = 24.0;

/// Swatch pie geometry, in screen points from the press. Inside `PIE_HOLE` is
/// the cancel spot; the first [`PIE_INNER`] swatches ring it out to
/// `PIE_RING`, the rest ring those out to `PIE_OUTER`.
pub const PIE_HOLE: f32 = 26.0;
pub const PIE_RING: f32 = 78.0;
pub const PIE_OUTER: f32 = 128.0;
/// Swatches on the inner ring, usually. A pinned colour wheel puts its
/// set there instead, however many that is.
pub const PIE_INNER: usize = 8;

/// How the `n` swatches split between the inner ring, which takes up to
/// `cap`, and the outer ring.
pub fn pie_rings(n: usize, cap: usize) -> (usize, usize) {
    let inner = n.min(cap);
    (inner, n - inner)
}

/// Heading of `off` in radians, 0 straight up and growing clockwise, in
/// `0..TAU`.
pub fn pie_heading(off: [f32; 2]) -> f32 {
    off[0].atan2(-off[1]).rem_euclid(std::f32::consts::TAU)
}

/// Which of `n` wedges a heading falls in, wedge 0 centred straight up.
fn wedge(heading: f32, n: usize) -> usize {
    let step = std::f32::consts::TAU / n as f32;
    ((heading + step * 0.5) / step).floor() as usize % n
}

/// The swatch under a pen `off` from the pie's centre, out of `n`, or `None`
/// over the cancel spot. Past the rings still counts, by heading alone, so a
/// quick flick picks as well as a careful aim.
pub fn pie_slot(n: usize, cap: usize, off: [f32; 2]) -> Option<usize> {
    let d = off[0].hypot(off[1]);
    if n == 0 || d < PIE_HOLE {
        return None;
    }
    let (inner, outer) = pie_rings(n, cap);
    let heading = pie_heading(off);
    if outer == 0 || d < PIE_RING {
        Some(wedge(heading, inner))
    } else {
        Some(inner + wedge(heading, outer))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hole_cancels_and_an_empty_pie_picks_nothing() {
        assert_eq!(pie_slot(8, PIE_INNER, [0.0, 0.0]), None);
        assert_eq!(pie_slot(8, PIE_INNER, [10.0, -10.0]), None);
        assert_eq!(pie_slot(0, PIE_INNER, [0.0, -60.0]), None);
    }

    #[test]
    fn inner_wedges_run_clockwise_from_the_top() {
        let up = [0.0, -50.0];
        let right = [50.0, 0.0];
        let down = [0.0, 50.0];
        let left = [-50.0, 0.0];
        assert_eq!(pie_slot(8, PIE_INNER, up), Some(0));
        assert_eq!(pie_slot(8, PIE_INNER, right), Some(2));
        assert_eq!(pie_slot(8, PIE_INNER, down), Some(4));
        assert_eq!(pie_slot(8, PIE_INNER, left), Some(6));
        // Wedge 0 straddles the top: a little left of up is still 0.
        assert_eq!(pie_slot(8, PIE_INNER, [-5.0, -50.0]), Some(0));
        // Fewer swatches, wider wedges.
        assert_eq!(pie_slot(3, PIE_INNER, right), Some(1));
    }

    #[test]
    fn the_outer_ring_holds_the_rest_and_a_flick_past_it_still_counts() {
        // 20 swatches: 8 inside, 12 outside.
        assert_eq!(pie_rings(20, PIE_INNER), (8, 12));
        assert_eq!(pie_slot(20, PIE_INNER, [0.0, -100.0]), Some(8));
        assert_eq!(pie_slot(20, PIE_INNER, [100.0, 0.0]), Some(8 + 3));
        assert_eq!(pie_slot(20, PIE_INNER, [400.0, 0.0]), Some(8 + 3));
        // With no outer ring, far out still means the inner ring.
        assert_eq!(pie_slot(5, PIE_INNER, [0.0, -300.0]), Some(0));
    }

    #[test]
    fn a_smaller_cap_moves_the_rest_out() {
        // A pinned wheel's pair inside, three swatches round them.
        assert_eq!(pie_rings(5, 2), (2, 3));
        assert_eq!(pie_slot(5, 2, [0.0, 50.0]), Some(1));
        assert_eq!(pie_slot(5, 2, [0.0, -100.0]), Some(2));
    }

    #[test]
    fn the_default_map_is_what_tool_adjust_always_did() {
        use AdjustValue as V;
        let m = AdjustMap::default();
        let pair = |t| {
            let p = m.get(t);
            (p.sideways, p.up_down)
        };
        assert_eq!(pair(AdjustTool::Pens), (V::Size, V::Opacity));
        assert_eq!(pair(AdjustTool::Eraser), (V::Size, V::Opacity));
        assert_eq!(pair(AdjustTool::Shape), (V::Size, V::Opacity));
        assert_eq!(pair(AdjustTool::Fill), (V::Gap, V::Expand));
        assert_eq!(pair(AdjustTool::Liquify), (V::Size, V::Strength));
        assert_eq!(pair(AdjustTool::MagicSelect), (V::Tolerance, V::Gap));
        assert_eq!(pair(AdjustTool::Selection), (V::Grow, V::Feather));
        assert_eq!(pair(AdjustTool::Guides), (V::Lines, V::Opacity));
        // Every default is one the tool offers.
        for t in AdjustTool::ALL {
            let p = m.get(t);
            assert!(t.values().contains(&p.sideways) && t.values().contains(&p.up_down), "{t:?}");
        }
    }

    #[test]
    fn a_value_put_on_the_other_axis_swaps_rather_than_doubles() {
        use AdjustValue as V;
        let mut m = AdjustMap::default();
        m.set(AdjustTool::Pens, true, V::Opacity);
        let p = m.get(AdjustTool::Pens);
        assert_eq!((p.sideways, p.up_down), (V::Opacity, V::Size));
        // A free value just replaces.
        m.set(AdjustTool::Pens, false, V::Smoothing);
        let p = m.get(AdjustTool::Pens);
        assert_eq!((p.sideways, p.up_down), (V::Opacity, V::Smoothing));
        // Nothing on both is allowed.
        m.set(AdjustTool::Pens, true, V::Nothing);
        m.set(AdjustTool::Pens, false, V::Nothing);
        let p = m.get(AdjustTool::Pens);
        assert_eq!((p.sideways, p.up_down), (V::Nothing, V::Nothing));
        assert_eq!(m.along(AdjustTool::Pens, V::Nothing, 5.0, 5.0), None);
        // Other tools are untouched.
        assert_eq!(m.get(AdjustTool::Eraser), AdjustMap::default().get(AdjustTool::Eraser));
    }

    #[test]
    fn along_reads_the_axis_a_value_is_on() {
        use AdjustValue as V;
        let mut m = AdjustMap::default();
        assert_eq!(m.along(AdjustTool::Pens, V::Size, 3.0, 7.0), Some(3.0));
        assert_eq!(m.along(AdjustTool::Pens, V::Opacity, 3.0, 7.0), Some(7.0));
        assert_eq!(m.along(AdjustTool::Pens, V::Flow, 3.0, 7.0), None);
        m.set(AdjustTool::Pens, false, V::Flow);
        assert_eq!(m.along(AdjustTool::Pens, V::Flow, 3.0, 7.0), Some(7.0));
        assert_eq!(m.along(AdjustTool::Pens, V::Opacity, 3.0, 7.0), None);
    }

    #[test]
    fn the_map_round_trips_and_reads_past_what_it_does_not_know() {
        use AdjustValue as V;
        let mut m = AdjustMap::default();
        m.set(AdjustTool::Pens, true, V::Hardness);
        m.set(AdjustTool::Pens, false, V::Smoothing);
        m.set(AdjustTool::Guides, true, V::Nothing);
        let text = ron::to_string(&m).unwrap();
        assert_eq!(ron::from_str::<AdjustMap>(&text).unwrap(), m);

        // A later build's tool, a later build's value, a value this tool
        // doesn't offer and the same value twice all keep the defaults;
        // the good row still lands.
        let rows = r#"[
            ("timeline", "size", "opacity"),
            ("eraser", "grain", "opacity"),
            ("fill", "size", "gap"),
            ("liquify", "size", "size"),
            ("shape", "flow", "hardness"),
        ]"#;
        let read: AdjustMap = ron::from_str(rows).unwrap();
        let d = AdjustMap::default();
        for t in [AdjustTool::Eraser, AdjustTool::Fill, AdjustTool::Liquify, AdjustTool::Pens] {
            assert_eq!(read.get(t), d.get(t), "{t:?}");
        }
        let s = read.get(AdjustTool::Shape);
        assert_eq!((s.sideways, s.up_down), (V::Flow, V::Hardness));
    }

    #[test]
    fn drag_steps_wait_out_the_dead_zone() {
        assert_eq!(drag_steps(0.0), 0);
        assert_eq!(drag_steps(7.9), 0);
        assert_eq!(drag_steps(19.9), 0);
        assert_eq!(drag_steps(20.0), 1);
        assert_eq!(drag_steps(-20.0), -1);
        assert_eq!(drag_steps(40.0), 2);
        assert_eq!(drag_steps(f32::NAN), 0);
        assert_eq!(past_dead_zone(-20.0), -12.0);
        assert_eq!(past_dead_zone(5.0), 0.0);
    }
}
