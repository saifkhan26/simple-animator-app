//! Pie menus: a ring of eight actions that opens around the pen.
//!
//! Each pie has its own key (an [`Action`] like [`Action::PieTools`]). Held
//! down, the pie opens at the pen; letting go over a wedge runs it. A quick
//! tap leaves the pie open for a click. A middle- or right-button drag set
//! to a pie in Settings opens it too, and the release picks.
//!
//! The eight wedges sit at the compass points, N first and on clockwise,
//! and never move: an empty wedge stays empty, so the hand learns where
//! each action is and a flick picks it without looking. The action pies'
//! wedges are the user's to change (Settings ▸ Pies, saved in
//! shortcuts.toml); Tool options and Brush sizes fill themselves.

use crate::input::button_drag::{pie_heading, PIE_HOLE};
use crate::input::shortcuts::Action;
use crate::tools::ActiveTool;

/// Wedges in a pie.
pub const WEDGES: usize = 8;

/// One pie's wedges, N first and on clockwise.
pub type Wedges = [Option<Action>; WEDGES];

/// The compass point each wedge sits at, as Settings labels them.
pub const WEDGE_NAMES: [&str; WEDGES] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];

/// Screen points from the pie's centre to where its labels sit, and to its
/// rim. Past the rim still picks, by direction alone.
pub const PIE_LABEL_R: f32 = 84.0;
pub const PIE_RIM: f32 = 128.0;

/// Seconds a pie key may be held and let go with the pen still in the
/// middle for it to count as a tap, which leaves the pie open.
pub const TAP_SECS: f64 = 0.3;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, serde::Serialize, serde::Deserialize)]
pub enum PieId {
    Tools,
    Timing,
    Layers,
    Selection,
    Transform,
    View,
    Aids,
    Picked,
    /// What the active tool can be set to: its modes and toggles.
    ToolOptions,
    /// The active brush's pinned and recent sizes.
    Sizes,
}

impl PieId {
    pub const ALL: [PieId; 10] = [
        PieId::Tools,
        PieId::Timing,
        PieId::Layers,
        PieId::Selection,
        PieId::Transform,
        PieId::View,
        PieId::Aids,
        PieId::Picked,
        PieId::ToolOptions,
        PieId::Sizes,
    ];

    /// The pies whose wedges Settings ▸ Pies lets the user change.
    pub const EDITABLE: [PieId; 8] = [
        PieId::Tools,
        PieId::Timing,
        PieId::Layers,
        PieId::Selection,
        PieId::Transform,
        PieId::View,
        PieId::Aids,
        PieId::Picked,
    ];

    pub fn label(self) -> &'static str {
        match self {
            PieId::Tools => "Tools",
            PieId::Timing => "Timing",
            PieId::Layers => "Layers",
            PieId::Selection => "Selection",
            PieId::Transform => "Transform art",
            PieId::View => "View",
            PieId::Aids => "Drawing aids",
            PieId::Picked => "Picked drawings",
            PieId::ToolOptions => "Tool options",
            PieId::Sizes => "Brush sizes",
        }
    }

    /// The name it goes by in the prefs and shortcuts.toml.
    pub fn key(self) -> &'static str {
        match self {
            PieId::Tools => "tools",
            PieId::Timing => "timing",
            PieId::Layers => "layers",
            PieId::Selection => "selection",
            PieId::Transform => "transform",
            PieId::View => "view",
            PieId::Aids => "aids",
            PieId::Picked => "picked",
            PieId::ToolOptions => "tool_options",
            PieId::Sizes => "sizes",
        }
    }

    pub fn from_key(key: &str) -> Option<PieId> {
        Self::ALL.into_iter().find(|p| p.key() == key)
    }

    /// The line its wedges are saved as in shortcuts.toml.
    pub fn wedges_key(self) -> String {
        format!("pie_{}_wedges", self.key())
    }

    pub fn from_wedges_key(name: &str) -> Option<PieId> {
        let key = name.strip_prefix("pie_")?.strip_suffix("_wedges")?;
        Self::from_key(key).filter(|p| p.editable())
    }

    pub fn editable(self) -> bool {
        !matches!(self, PieId::ToolOptions | PieId::Sizes)
    }

    /// The key action that opens it.
    pub fn action(self) -> Action {
        match self {
            PieId::Tools => Action::PieTools,
            PieId::Timing => Action::PieTiming,
            PieId::Layers => Action::PieLayers,
            PieId::Selection => Action::PieSelection,
            PieId::Transform => Action::PieTransform,
            PieId::View => Action::PieView,
            PieId::Aids => Action::PieAids,
            PieId::Picked => Action::PiePicked,
            PieId::ToolOptions => Action::PieToolOptions,
            PieId::Sizes => Action::PieSizes,
        }
    }

    pub fn of_action(a: Action) -> Option<PieId> {
        Self::ALL.into_iter().find(|p| p.action() == a)
    }

    /// The wedges it starts with. Opposites face each other (rotate
    /// clockwise E, anticlockwise W; grow NE, shrink SW), the most used sit
    /// on the four main points, and nothing that throws work away sits at N.
    pub fn defaults(self) -> Wedges {
        use Action as A;
        match self {
            PieId::Tools => [
                Some(A::ToolPencil),
                Some(A::ToolInk),
                Some(A::ToolFill),
                Some(A::ToolShape),
                Some(A::ToolEraser),
                Some(A::ToolLiquify),
                Some(A::ToolLasso),
                Some(A::ToolPerspective),
            ],
            PieId::Timing => [
                Some(A::FrameAdd),
                Some(A::KeyCopy),
                Some(A::FrameDuplicate),
                Some(A::Hold),
                Some(A::FrameDelete),
                Some(A::KeyInbetween),
                Some(A::FrameInsertBefore),
                Some(A::KeyBlank),
            ],
            PieId::Layers => [
                Some(A::LayerAdd),
                Some(A::LayerNewCleanup),
                Some(A::LayerClipToggle),
                Some(A::LayerAlphaLockToggle),
                Some(A::LayerDelete),
                Some(A::LayerToggleVisible),
                Some(A::LayerGroup),
                Some(A::PickLayer),
            ],
            PieId::Selection => [
                Some(A::SelectAll),
                Some(A::SelectionGrow),
                Some(A::SelectInvert),
                Some(A::SelectionDelete),
                Some(A::SelectionDeselect),
                Some(A::SelectionShrink),
                Some(A::SelectionFill),
                Some(A::SelectionFeather),
            ],
            PieId::Transform => [
                Some(A::ArtFlipH),
                Some(A::TransformKeyAdd),
                Some(A::ArtRotateCw),
                Some(A::ArtRotate180),
                Some(A::ArtFlipV),
                Some(A::TransformKeyDelete),
                Some(A::ArtRotateCcw),
                Some(A::LayerTransformToggle),
            ],
            PieId::View => [
                Some(A::FlipHorizontal),
                Some(A::FlipVertical),
                Some(A::ZoomReset),
                Some(A::RotateReset),
                Some(A::TogglePanels),
                Some(A::CameraLookThrough),
                Some(A::OnionToggle),
                Some(A::FadeOthersToggle),
            ],
            PieId::Aids => [
                Some(A::SymmetryLeftRight),
                Some(A::SymmetryRadial),
                Some(A::SymmetryTopBottom),
                Some(A::SymmetryReset),
                Some(A::Symmetrize),
                Some(A::PerspectiveNextGrid),
                Some(A::TogglePerspectiveGrid),
                Some(A::TogglePerspectiveSnap),
            ],
            PieId::Picked => [
                Some(A::TrackReverse),
                Some(A::TrackUnlink),
                Some(A::TrackSwing),
                None,
                Some(A::TrackClear),
                None,
                Some(A::TrackCloseGap),
                None,
            ],
            PieId::ToolOptions | PieId::Sizes => [None; WEDGES],
        }
    }
}

/// Whether `a` may sit on a wedge: anything pressed, but not a hold (read
/// as a drag starts, so it can't be run from a pie) and not another pie.
pub fn wedge_action(a: Action) -> bool {
    !a.is_hold() && PieId::of_action(a).is_none()
}

/// The Tool options pie for `tool`: the modes and switches it has, fixed
/// per tool.
pub fn tool_options(tool: ActiveTool) -> Wedges {
    use Action as A;
    match tool {
        ActiveTool::Pen(_) => [
            Some(A::SmoothingNone),
            Some(A::AliasedToggle),
            Some(A::SmoothingBasic),
            Some(A::SizeSwap),
            Some(A::SmoothingWeighted),
            None,
            Some(A::SmoothingStabilizer),
            Some(A::PenSwap),
        ],
        ActiveTool::Eraser => [
            Some(A::SmoothingNone),
            Some(A::AliasedToggle),
            Some(A::SmoothingBasic),
            Some(A::SizeSwap),
            Some(A::SmoothingWeighted),
            None,
            Some(A::SmoothingStabilizer),
            None,
        ],
        ActiveTool::Shape => [
            Some(A::ShapeLine),
            Some(A::AliasedToggle),
            Some(A::ShapeRect),
            None,
            Some(A::ShapeEllipse),
            None,
            Some(A::TogglePerspectiveSnap),
            None,
        ],
        ActiveTool::Fill => [
            Some(A::FillBucket),
            None,
            Some(A::FillLasso),
            None,
            Some(A::FillEncloseToggle),
            None,
            Some(A::AliasedToggle),
            None,
        ],
        ActiveTool::Lasso => [
            Some(A::LassoFreehand),
            Some(A::SelectAll),
            Some(A::LassoRect),
            Some(A::SelectInvert),
            Some(A::LassoEllipse),
            Some(A::SelectionDeselect),
            Some(A::LassoWand),
            Some(A::SelectionFill),
        ],
        ActiveTool::Liquify => [Some(A::LiquifyPush), None, None, None, Some(A::LiquifySmooth), None, None, None],
        ActiveTool::Perspective => [
            Some(A::GuideOnePoint),
            Some(A::GuideTwoPoint),
            Some(A::GuideSquare),
            Some(A::GuideIsometric),
            Some(A::GuideRuler),
            Some(A::GuideParallel),
            Some(A::GuidePoint),
            Some(A::GuideEllipse),
        ],
        ActiveTool::Tracker => [None; WEDGES],
    }
}

/// The wedge under a pen `off` screen points from the pie's centre, N = 0
/// and on clockwise, or `None` over the middle. Past the rim counts too.
pub fn wedge_at(off: [f32; 2]) -> Option<usize> {
    if off[0].hypot(off[1]) < PIE_HOLE {
        return None;
    }
    let step = std::f32::consts::TAU / WEDGES as f32;
    Some(((pie_heading(off) + step * 0.5) / step).floor() as usize % WEDGES)
}

/// The centre of wedge `i`'s label, from the pie's centre.
pub fn wedge_dir(i: usize) -> [f32; 2] {
    let a = i as f32 * std::f32::consts::TAU / WEDGES as f32;
    [a.sin(), -a.cos()]
}

/// The Brush sizes pie: the pinned sizes, then the recent ones, up to eight,
/// smallest at N and growing clockwise.
pub fn size_wedges(pinned: &[f32], recent: &[f32]) -> Vec<f32> {
    let mut v: Vec<f32> = Vec::new();
    for &s in pinned.iter().chain(recent) {
        if v.len() < WEDGES && !v.iter().any(|&t| crate::app::brush_sizes::same_size(t, s)) {
            v.push(s);
        }
    }
    v.sort_by(f32::total_cmp);
    v
}

/// Wedges as a shortcuts.toml line: action names in compass order, `-` for
/// an empty one.
pub fn wedges_text(w: &Wedges, name: impl Fn(Action) -> String) -> String {
    w.iter().map(|a| a.map(&name).unwrap_or_else(|| "-".to_string())).collect::<Vec<_>>().join(", ")
}

/// [`wedges_text`] read back. `None` unless it names eight wedges, each an
/// action that may sit on one, or `-`.
pub fn parse_wedges(text: &str, named: impl Fn(&str) -> Option<Action>) -> Option<Wedges> {
    let parts: Vec<&str> = text.split(',').map(str::trim).collect();
    if parts.len() != WEDGES {
        return None;
    }
    let mut w = [None; WEDGES];
    for (slot, p) in w.iter_mut().zip(parts) {
        if p == "-" || p.is_empty() {
            continue;
        }
        let a = named(p)?;
        if !wedge_action(a) {
            return None;
        }
        *slot = Some(a);
    }
    Some(w)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wedges_run_clockwise_from_north_and_the_middle_is_none() {
        assert_eq!(wedge_at([0.0, 0.0]), None);
        assert_eq!(wedge_at([10.0, 10.0]), None);
        assert_eq!(wedge_at([0.0, -60.0]), Some(0));
        assert_eq!(wedge_at([60.0, -60.0]), Some(1));
        assert_eq!(wedge_at([60.0, 0.0]), Some(2));
        assert_eq!(wedge_at([0.0, 60.0]), Some(4));
        assert_eq!(wedge_at([-60.0, 0.0]), Some(6));
        assert_eq!(wedge_at([-60.0, -60.0]), Some(7));
        // Far past the rim, by direction alone.
        assert_eq!(wedge_at([900.0, 10.0]), Some(2));
        for i in 0..WEDGES {
            let d = wedge_dir(i);
            assert_eq!(wedge_at([d[0] * PIE_LABEL_R, d[1] * PIE_LABEL_R]), Some(i));
        }
    }

    #[test]
    fn every_default_wedge_is_a_wedge_action_and_no_pie_repeats_one() {
        for p in PieId::ALL {
            let w = p.defaults();
            let set: Vec<Action> = w.iter().flatten().copied().collect();
            for &a in &set {
                assert!(wedge_action(a), "{p:?}: {a:?}");
                assert_eq!(set.iter().filter(|&&b| b == a).count(), 1, "{p:?}: {a:?} twice");
            }
            assert_eq!(p.editable(), !set.is_empty(), "{p:?}");
        }
        let tools = [ActiveTool::Pen(0), ActiveTool::Eraser, ActiveTool::Fill, ActiveTool::Shape];
        for t in tools.into_iter().chain(ActiveTool::OTHERS) {
            for a in tool_options(t).into_iter().flatten() {
                assert!(wedge_action(a), "{t:?}: {a:?}");
            }
        }
    }

    #[test]
    fn keys_and_wedge_lines_name_each_pie_once() {
        for p in PieId::ALL {
            assert_eq!(PieId::from_key(p.key()), Some(p));
            assert_eq!(PieId::of_action(p.action()), Some(p));
            assert_eq!(PieId::from_wedges_key(&p.wedges_key()), p.editable().then_some(p));
        }
        assert_eq!(PieId::from_wedges_key("pie_nope_wedges"), None);
        assert_eq!(PieId::from_wedges_key("pie_tools"), None);
    }

    #[test]
    fn wedge_text_round_trips_and_a_bad_line_does_not_read() {
        let name = |a: Action| format!("{a:?}");
        let named = |s: &str| Action::ALL.iter().copied().find(|a| format!("{a:?}") == s);
        let w = PieId::Picked.defaults();
        let text = wedges_text(&w, name);
        assert!(text.contains(", -,"), "{text}");
        assert_eq!(parse_wedges(&text, named), Some(w));
        assert_eq!(parse_wedges("Undo, -", named), None, "too few");
        assert_eq!(parse_wedges("Nope, -, -, -, -, -, -, -", named), None, "unknown name");
        assert_eq!(parse_wedges("CanvasPan, -, -, -, -, -, -, -", named), None, "a hold");
        assert_eq!(parse_wedges("PieView, -, -, -, -, -, -, -", named), None, "another pie");
    }

    #[test]
    fn sizes_are_pinned_first_then_recent_up_to_eight_smallest_at_north() {
        assert_eq!(size_wedges(&[20.0, 4.0], &[4.0, 9.0, 2.0]), vec![2.0, 4.0, 9.0, 20.0]);
        let recent: Vec<f32> = (1..=12).map(|i| i as f32).collect();
        let v = size_wedges(&[50.0], &recent);
        assert_eq!(v.len(), WEDGES);
        assert_eq!(v, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 50.0]);
    }
}
