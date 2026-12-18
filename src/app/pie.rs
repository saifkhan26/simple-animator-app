//! Pie menus, the app's side: which pie is open and where, the wedge under
//! the pen, and what a pick does. The rings' layout and contents are
//! `input::pie`; the shell draws them.
//!
//! A pie opens three ways. Its key held: letting go over a wedge picks it,
//! and a quick tap with the pen still in the middle leaves it open (sticky)
//! for a click. A middle- or right-button drag set to the pie: the release
//! picks. The middle of the ring, Esc and a right-click all close it
//! without doing anything.

use std::time::Instant;

use egui::{Pos2, Rect, Vec2};

use super::AppState;
use crate::input::button_drag::PIE_HOLE;
use crate::input::pie::{self, PieId, PIE_RIM, TAP_SECS, WEDGES};
use crate::input::shortcuts::Action;
use crate::tools::liquify::LiquifyMode;
use crate::tools::perspective::{GridKind, PerspectiveGrid, Preset};
use crate::tools::select_mask::SelShape;
use crate::tools::{ActiveTool, ShapeKind, Smoothing};

/// How an open pie was opened, which says what picks from it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PieVia {
    /// Its key is held down: letting go of `key` picks. `at` is when it
    /// opened, in egui's seconds.
    Key { key: egui::Key, at: f64 },
    /// Tapped open: the next click picks.
    Sticky,
    /// A button drag: the button's release picks.
    Button,
}

/// Room a ring keeps round its rim, and over it for its name, in points.
const RING_MARGIN: f32 = 10.0;
const RING_NAME_H: f32 = 22.0;

/// Where a ring of wedges is, and how the pen aims at it. It opens centred on
/// the pen — or near the window's edge, moved in until all of it shows, which
/// leaves the pen off its middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RingAim {
    /// The ring's middle, in screen points.
    pub centre: Pos2,
    /// Where the pen was when it opened, and when that was.
    start: Pos2,
    opened: Instant,
    /// The pen has left the spot it opened on.
    left: bool,
}

impl RingAim {
    pub fn new(at: Pos2, screen: Rect) -> Self {
        let r = PIE_RIM + RING_MARGIN;
        let room = Rect::from_min_max(screen.min + Vec2::new(r, r + RING_NAME_H), screen.max - Vec2::splat(r));
        // A window too small for the ring leaves it on the pen.
        let centre = if room.is_positive() { room.clamp(at) } else { at };
        Self { centre, start: at, opened: Instant::now(), left: false }
    }

    /// The pen's offset to read a wedge from. On a ring moved in from the
    /// edge, a quick flick reads by the way the pen went, as it does
    /// anywhere else; after that, by what is under the pen — but nothing
    /// until it leaves the spot it opened on, or a tap would pick the wedge
    /// the ring happened to put there.
    pub fn offset(&mut self, pen: Pos2) -> Vec2 {
        let moved = pen - self.start;
        self.left |= moved.length() >= PIE_HOLE;
        let flick = !self.left || self.opened.elapsed().as_secs_f64() < TAP_SECS;
        if self.centre != self.start && flick {
            moved
        } else {
            pen - self.centre
        }
    }
}

/// The pie that is open.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PieOpen {
    pub id: PieId,
    pub aim: RingAim,
    /// The wedge under the pen, if it is out of the middle.
    pub hover: Option<usize>,
    pub via: PieVia,
}

/// What a wedge holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PieItem {
    Action(Action),
    /// A brush radius, on the Brush sizes pie.
    Size(f32),
}

impl AppState {
    /// A pie's key went down: open it at the pen on the next frame (see
    /// [`AppState::take_pie_request`]), or close it if it is the one open.
    pub(super) fn pie_key(&mut self, id: PieId) {
        if !self.shortcuts.pie_exists(id) {
            return;
        }
        if self.pie.is_some_and(|p| p.id == id) {
            self.pie = None;
        } else {
            self.pie = None;
            self.pie_request = Some(id);
        }
    }

    /// Open the pie whose key went down this frame, at the pen. Never while
    /// a button is down: a pie can't open over a stroke or a drag.
    pub fn take_pie_request(&mut self, ctx: &egui::Context) {
        let Some(id) = self.pie_request.take() else {
            return;
        };
        let (pos, busy, now) = ctx.input(|i| {
            (i.pointer.hover_pos().or(i.pointer.latest_pos()), i.pointer.any_down(), i.time)
        });
        if busy || self.stroke.is_some() || self.button_drag.is_some() {
            return;
        }
        let at = pos.unwrap_or_else(|| self.canvas_rect.center());
        let via = match self.shortcuts.get(id.action()).and_then(|c| c.key) {
            Some(key) => PieVia::Key { key, at: now },
            None => PieVia::Sticky,
        };
        self.open_pie(id, at, via);
    }

    pub fn open_pie(&mut self, id: PieId, at: egui::Pos2, via: PieVia) {
        self.pie = Some(PieOpen { id, aim: RingAim::new(at, self.canvas_rect), hover: None, via });
    }

    /// The pen is at screen point `at`: the wedge under it lights.
    pub fn pie_hover(&mut self, at: egui::Pos2) {
        if let Some(p) = &mut self.pie {
            // Tapped open, it waits for a click on what shows.
            let off = if p.via == PieVia::Sticky { at - p.aim.centre } else { p.aim.offset(at) };
            p.hover = pie::wedge_at([off.x, off.y]);
        }
    }

    /// Each frame a key-held pie is open: has its key come up? Let go over
    /// a wedge picks it; a quick tap in the middle leaves the pie open for a
    /// click; anything else closes it. `now` is egui's time.
    pub fn pie_key_held(&mut self, held: bool, now: f64) {
        let Some(p) = self.pie else {
            return;
        };
        let PieVia::Key { at, .. } = p.via else {
            return;
        };
        if held {
            return;
        }
        if p.hover.is_none() && now - at < TAP_SECS {
            self.pie = Some(PieOpen { via: PieVia::Sticky, ..p });
        } else {
            self.pie_release();
        }
    }

    /// Pick the wedge under the pen, if any, and close the pie.
    pub fn pie_release(&mut self) {
        let Some(p) = self.pie.take() else {
            return;
        };
        if let Some(w) = p.hover {
            self.pie_pick(p.id, w);
        }
    }

    /// Close the pie, picking nothing. `true` if one was open.
    pub fn close_pie(&mut self) -> bool {
        self.pie_request = None;
        self.pie.take().is_some()
    }

    /// Take `pie` away, built-in or the user's, with its key, and set back to
    /// Nothing a button that opened it. The last pie left stays.
    pub fn remove_pie(&mut self, pie: PieId) {
        use crate::input::button_drag::ButtonDrag;
        if !self.shortcuts.remove_pie(pie) {
            return;
        }
        for b in [&mut self.middle_drag, &mut self.right_drag] {
            if *b == ButtonDrag::Pie(pie) {
                *b = ButtonDrag::None;
            }
        }
        if self.pie.is_some_and(|p| p.id == pie) {
            self.pie = None;
        }
        if self.rebinding == Some(pie.action()) {
            self.rebinding = None;
        }
        if matches!(&self.pie_name_edit, Some((p, _)) if *p == pie) {
            self.pie_name_edit = None;
        }
    }

    /// What pie `id`'s wedges hold now.
    pub fn pie_items(&self, id: PieId) -> [Option<PieItem>; WEDGES] {
        let mut out = [None; WEDGES];
        match id {
            PieId::Sizes => {
                let m = self.size_memory();
                for (slot, r) in out.iter_mut().zip(pie::size_wedges(&m.pinned, &m.recent)) {
                    *slot = Some(PieItem::Size(r));
                }
            }
            PieId::ToolOptions => {
                for (slot, a) in out.iter_mut().zip(pie::tool_options(self.tool)) {
                    *slot = a.map(PieItem::Action);
                }
            }
            _ => {
                for (slot, a) in out.iter_mut().zip(self.shortcuts.pie(id)) {
                    *slot = a.map(PieItem::Action);
                }
            }
        }
        out
    }

    /// Run wedge `w` of pie `id`. An empty wedge, or one that can't run
    /// now, does nothing.
    pub fn pie_pick(&mut self, id: PieId, w: usize) {
        match self.pie_items(id).get(w).copied().flatten() {
            Some(PieItem::Size(r)) => self.brush.radius = r,
            Some(PieItem::Action(a)) if self.action_ready(a) => {
                // Fill again, from a pie, means Fill: not the key's swap of
                // bucket and lasso.
                if a == Action::ToolFill && self.tool == ActiveTool::Fill {
                    return;
                }
                self.dispatch(a);
            }
            _ => {}
        }
    }

    /// Whether `item` is what is set now: the tool in hand, a mode picked,
    /// a switch that is on. Lit on its wedge.
    pub fn pie_item_on(&self, item: PieItem) -> bool {
        match item {
            PieItem::Size(r) => crate::app::brush_sizes::same_size(r, self.brush.radius),
            PieItem::Action(a) => self.action_on(a).unwrap_or(false),
        }
    }

    /// Whether `a` is on, for the actions that set something that stays:
    /// `None` for the rest, which only do something once.
    pub fn action_on(&self, a: Action) -> Option<bool> {
        use Action as A;
        let layer = self.project.layers.get(self.project.current_layer);
        let smoothing = |k: Smoothing| self.smoothing().map(|o| o.kind == k);
        Some(match a {
            A::ToolPencil | A::ToolInk | A::ToolPen3 | A::ToolPen4 | A::ToolPen5 | A::ToolPen6 => {
                a.pen_slot().is_some_and(|i| self.tool == ActiveTool::Pen(i as u8))
            }
            A::ToolEraser => self.tool == ActiveTool::Eraser,
            A::ToolFill => self.tool == ActiveTool::Fill,
            A::ToolShape => self.tool == ActiveTool::Shape,
            A::ToolTracker => self.tool == ActiveTool::Tracker,
            A::ToolLasso => self.tool == ActiveTool::Lasso,
            A::ToolPerspective => self.tool == ActiveTool::Perspective,
            A::ToolLiquify => self.tool == ActiveTool::Liquify,
            A::TogglePerspectiveGrid => self.perspective.show,
            A::TogglePerspectiveSnap => self.perspective.snap,
            A::OnionToggle => self.onion.enabled,
            A::LayerToggleVisible => layer.is_some_and(|l| l.visible),
            A::LayerClipToggle => layer.is_some_and(|l| l.clip),
            A::LayerAlphaLockToggle => layer.is_some_and(|l| l.alpha_lock),
            A::PickLayer => self.layer_pick,
            A::FadeOthersToggle => self.fade_others,
            A::WheelPinToggle => self.wheel_pinned,
            A::StabilizerToggle => return smoothing(Smoothing::Stabilizer),
            A::TogglePanels => self.show_panels,
            A::ToggleMiniTimeline => self.show_mini_timeline,
            A::ToggleLockAxes => self.lock_screen_axes,
            A::FlipHorizontal => self.view.flip_x,
            A::FlipVertical => self.view.flip_y,
            A::SymmetryLeftRight => self.symmetry.left_right,
            A::SymmetryTopBottom => self.symmetry.top_bottom,
            A::SymmetryRadial => self.symmetry.radial_on,
            A::Symmetrize => self.show_symmetrize,
            A::LayerTransformToggle => self.layer_xform,
            A::CameraEditToggle => self.camera_edit,
            A::CameraBoxToggle => self.camera_box,
            A::CameraLookThrough => self.camera_look_through,
            A::ShapeLine => self.brush.shape_kind == ShapeKind::Line,
            A::ShapeRect => self.brush.shape_kind == ShapeKind::Rect,
            A::ShapeEllipse => self.brush.shape_kind == ShapeKind::Ellipse,
            A::LassoFreehand => self.sel_shape == SelShape::Freehand,
            A::LassoRect => self.sel_shape == SelShape::Rect,
            A::LassoEllipse => self.sel_shape == SelShape::Ellipse,
            A::LassoWand => self.sel_shape == SelShape::Wand,
            A::FillBucket => self.fill_mode == super::FillMode::Bucket,
            A::FillLasso => self.fill_mode == super::FillMode::Lasso,
            A::FillEncloseToggle => self.fill_enclose,
            A::FillAllVisibleToggle => self.brush.fill_all_visible,
            A::FillBehindToggle => self.fill_behind,
            A::FillBoilToggle => self.brush.fill_grain_boil,
            A::OnionPinFrame => self.onion_pinned_here(),
            A::AliasedToggle => self.brush.aliased,
            A::LiquifyPush => self.brush.liquify_mode == LiquifyMode::Push,
            A::LiquifySmooth => self.brush.liquify_mode == LiquifyMode::Smooth,
            A::SmoothingNone => return smoothing(Smoothing::None),
            A::SmoothingBasic => return smoothing(Smoothing::Basic),
            A::SmoothingWeighted => return smoothing(Smoothing::Weighted),
            A::SmoothingStabilizer => return smoothing(Smoothing::Stabilizer),
            _ => return self.panel_on(a),
        })
    }

    /// Whether `a` can do anything now. A wedge that can't is drawn faint
    /// and picks nothing.
    pub fn action_ready(&self, a: Action) -> bool {
        use Action as A;
        let selected = self.sel_mask.is_some() || self.selection.is_some();
        match a {
            A::SelectionCut
            | A::SelectionCopy
            | A::SelectionDelete
            | A::SelectionDeselect
            | A::SelectionFill
            | A::SelectionGrow
            | A::SelectionShrink
            | A::SelectionFeather => selected,
            A::TrackClear
            | A::TrackCloseGap
            | A::TrackReverse
            | A::TrackSwing
            | A::TrackOnes
            | A::TrackTwos
            | A::TrackThrees
            | A::TrackUnlink => !self.track_selection().is_empty(),
            A::LoopPicked => !self.track_selection().is_empty() || !self.project.whole_loop(),
            A::LoopWhole => !self.project.whole_loop(),
            A::StabilizerToggle
            | A::SmoothingCycle
            | A::SmoothingNone
            | A::SmoothingBasic
            | A::SmoothingWeighted
            | A::SmoothingStabilizer => self.smoothing().is_some(),
            A::CellPaste => self.cell_clip.is_some(),
            A::SelectionPaste => !self.pixel_clip.is_empty(),
            // Undo also backs out of what is in hand.
            A::Undo => self.history.can_undo() || self.selection.is_some() || self.liquify.is_some(),
            A::Redo => self.history.can_redo(),
            A::LayerNewCleanup | A::LayerDuplicate | A::OnionPinFrame => {
                self.project.layers.get(self.project.current_layer).is_some_and(|l| !l.is_group())
            }
            A::LayerMergeDown => self.can_merge_down(),
            // The switch only shows once there is grain to boil.
            A::FillBoilToggle => self.brush.fill_grain > 0.0,
            A::BlenderPerspective
            | A::BlenderFrameToBackground
            | A::BlenderFramesToBackground
            | A::BlenderGrabAgain
            | A::BlenderSendPerspective => self.blender.ready(),
            _ => self.panel_ready(a).unwrap_or_else(|| PieId::of_action(a).is_none()),
        }
    }

    /// The modes and switches the Tool options pie holds, for the actions
    /// that name them. A mode of another tool takes that tool first.
    pub(super) fn dispatch_mode(&mut self, a: Action) {
        use Action as A;
        match a {
            A::ShapeLine | A::ShapeRect | A::ShapeEllipse => {
                self.set_tool(ActiveTool::Shape);
                self.brush.shape_kind = match a {
                    A::ShapeLine => ShapeKind::Line,
                    A::ShapeRect => ShapeKind::Rect,
                    _ => ShapeKind::Ellipse,
                };
            }
            A::LassoFreehand | A::LassoRect | A::LassoEllipse | A::LassoWand => {
                let shape = match a {
                    A::LassoFreehand => SelShape::Freehand,
                    A::LassoRect => SelShape::Rect,
                    A::LassoEllipse => SelShape::Ellipse,
                    _ => SelShape::Wand,
                };
                if self.tool != ActiveTool::Lasso {
                    self.set_tool(ActiveTool::Lasso);
                }
                // A half-placed polygon means nothing to the other shapes.
                if shape != self.sel_shape {
                    self.cancel_gesture();
                }
                self.sel_shape = shape;
            }
            A::FillBucket | A::FillLasso => {
                if self.tool != ActiveTool::Fill {
                    self.set_tool(ActiveTool::Fill);
                }
                let m = if a == A::FillBucket { super::FillMode::Bucket } else { super::FillMode::Lasso };
                self.set_fill_mode(m);
            }
            A::FillEncloseToggle => self.fill_enclose = !self.fill_enclose,
            A::FillAllVisibleToggle => self.brush.fill_all_visible = !self.brush.fill_all_visible,
            A::FillBehindToggle => self.fill_behind = !self.fill_behind,
            A::FillBoilToggle => self.brush.fill_grain_boil = !self.brush.fill_grain_boil,
            A::AliasedToggle => self.brush.aliased = !self.brush.aliased,
            A::LiquifyPush | A::LiquifySmooth => {
                if self.tool != ActiveTool::Liquify {
                    self.set_tool(ActiveTool::Liquify);
                }
                self.brush.liquify_mode =
                    if a == A::LiquifyPush { LiquifyMode::Push } else { LiquifyMode::Smooth };
            }
            A::SmoothingNone => self.set_smoothing_kind(Smoothing::None),
            A::SmoothingBasic => self.set_smoothing_kind(Smoothing::Basic),
            A::SmoothingWeighted => self.set_smoothing_kind(Smoothing::Weighted),
            A::SmoothingStabilizer => self.set_smoothing_kind(Smoothing::Stabilizer),
            A::SelectionGrow => self.grow_selection(),
            A::SelectionShrink => self.shrink_selection(),
            A::SelectionFeather => self.feather_selection(),
            A::LayerNewCleanup => self.add_cleanup_layer(self.project.current_layer),
            A::GuideOnePoint => self.add_guide(PerspectiveGrid::preset(Preset::OnePoint)),
            A::GuideTwoPoint => self.add_guide(PerspectiveGrid::preset(Preset::TwoPoint)),
            A::GuideSquare => self.add_guide(PerspectiveGrid::fresh(GridKind::Flat)),
            A::GuideIsometric => self.add_guide(PerspectiveGrid::fresh(GridKind::Isometric)),
            A::GuideRuler => self.add_guide(PerspectiveGrid::fresh(GridKind::Ruler)),
            A::GuideParallel => self.add_guide(PerspectiveGrid::fresh(GridKind::Parallel)),
            A::GuidePoint => self.add_guide(PerspectiveGrid::fresh(GridKind::Point)),
            A::GuideEllipse => self.add_guide(PerspectiveGrid::fresh(GridKind::Ellipse)),
            _ => {}
        }
    }

    /// Add guide `g` as the active one, and show the guides.
    fn add_guide(&mut self, g: PerspectiveGrid) {
        self.perspective.push(g);
        self.perspective.show = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::pie::{PIE_LABEL_R, wedge_dir};

    fn at(w: usize) -> egui::Pos2 {
        let d = wedge_dir(w);
        egui::pos2(500.0 + d[0] * PIE_LABEL_R, 400.0 + d[1] * PIE_LABEL_R)
    }

    fn open(st: &mut AppState, id: PieId) {
        st.open_pie(id, egui::pos2(500.0, 400.0), PieVia::Key { key: egui::Key::E, at: 10.0 });
    }

    #[test]
    fn letting_go_over_a_wedge_runs_it() {
        let mut st = AppState::for_test();
        open(&mut st, PieId::Tools);
        st.pie_hover(at(4));
        st.pie_key_held(true, 10.5);
        assert!(st.pie.is_some(), "still held");
        st.pie_key_held(false, 10.6);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::Eraser, "S is the eraser");
    }

    #[test]
    fn a_tap_in_the_middle_stays_open_and_a_slow_one_closes() {
        let mut st = AppState::for_test();
        open(&mut st, PieId::Tools);
        st.pie_key_held(false, 10.1);
        assert_eq!(st.pie.map(|p| p.via), Some(PieVia::Sticky));
        // Sticky: the next pick comes from a click.
        st.pie_hover(at(6));
        st.pie_release();
        assert_eq!(st.tool, ActiveTool::Lasso, "W is the lasso");

        let mut st = AppState::for_test();
        open(&mut st, PieId::Tools);
        st.pie_key_held(false, 11.0);
        assert!(st.pie.is_none(), "held past a tap, let go in the middle: nothing");
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    /// By the window's edge the ring moves in until it all shows. A tap
    /// there picks nothing, a quick flick reads as it does anywhere, and
    /// after that the pen picks what is under it, the wedges it opened
    /// beyond among them.
    #[test]
    fn a_pie_by_the_edge_shows_whole_and_every_wedge_is_in_reach() {
        let screen = Rect::from_min_max(Pos2::ZERO, egui::pos2(1200.0, 800.0));
        let pen = egui::pos2(1195.0, 790.0);
        let corner = || {
            let mut st = AppState::for_test();
            st.canvas_rect = screen;
            st.open_pie(PieId::Tools, pen, PieVia::Key { key: egui::Key::E, at: 10.0 });
            st
        };
        let hover = |st: &AppState| st.pie.and_then(|p| p.hover);

        let mut st = corner();
        let c = st.pie.unwrap().aim.centre;
        assert!(screen.contains_rect(Rect::from_center_size(c, Vec2::splat(2.0 * PIE_RIM))), "{c:?}");
        st.pie_hover(pen);
        assert_eq!(hover(&st), None, "the pen hasn't moved");
        st.pie_key_held(false, 10.1);
        assert_eq!(st.pie.map(|p| p.via), Some(PieVia::Sticky), "a tap leaves it open");
        st.pie_hover(pen);
        assert_eq!(hover(&st), Some(3), "then a click takes what is under it");

        let mut st = corner();
        st.pie_hover(pen - egui::vec2(40.0, 0.0));
        assert_eq!(hover(&st), Some(6), "flicked left: W");

        // Past the flick, by what shows: the E wedge, right of the middle.
        st.pie.as_mut().unwrap().aim.opened = Instant::now() - std::time::Duration::from_secs(1);
        st.pie_hover(c + egui::vec2(PIE_LABEL_R, 0.0));
        assert_eq!(hover(&st), Some(2));
        st.pie_hover(c);
        assert_eq!(hover(&st), None);

        // With room all round it, it opens on the pen.
        let mut st = corner();
        st.open_pie(PieId::Tools, egui::pos2(500.0, 400.0), PieVia::Button);
        assert_eq!(st.pie.unwrap().aim.centre, egui::pos2(500.0, 400.0));
    }

    #[test]
    fn the_middle_and_an_empty_wedge_pick_nothing() {
        let mut st = AppState::for_test();
        open(&mut st, PieId::Picked);
        st.pie_hover(egui::pos2(505.0, 400.0));
        assert_eq!(st.pie.and_then(|p| p.hover), None);
        st.pie_hover(at(3));
        st.pie_key_held(false, 12.0);
        assert!(st.pie.is_none());
    }

    #[test]
    fn the_same_key_closes_its_pie_and_another_swaps() {
        let mut st = AppState::for_test();
        open(&mut st, PieId::Tools);
        st.pie_key(PieId::Tools);
        assert!(st.pie.is_none() && st.pie_request.is_none());
        open(&mut st, PieId::Tools);
        st.pie_key(PieId::View);
        assert!(st.pie.is_none());
        assert_eq!(st.pie_request, Some(PieId::View));
    }

    #[test]
    fn tool_options_follow_the_tool_and_light_the_mode_set() {
        let mut st = AppState::for_test();
        st.dispatch(Action::ToolShape);
        let items = st.pie_items(PieId::ToolOptions);
        assert_eq!(items[0], Some(PieItem::Action(Action::ShapeLine)));
        st.pie_pick(PieId::ToolOptions, 2);
        assert_eq!(st.brush.shape_kind, ShapeKind::Rect);
        assert!(st.pie_item_on(PieItem::Action(Action::ShapeRect)));
        assert!(!st.pie_item_on(PieItem::Action(Action::ShapeLine)));

        st.dispatch(Action::ToolLasso);
        assert_eq!(st.pie_items(PieId::ToolOptions)[6], Some(PieItem::Action(Action::LassoWand)));
        st.pie_pick(PieId::ToolOptions, 6);
        assert_eq!(st.sel_shape, SelShape::Wand);
    }

    #[test]
    fn a_mode_key_takes_its_tool() {
        let mut st = AppState::for_test();
        st.dispatch(Action::FillLasso);
        assert_eq!((st.tool, st.fill_mode), (ActiveTool::Fill, super::super::FillMode::Lasso));
        st.dispatch(Action::LiquifySmooth);
        assert_eq!((st.tool, st.brush.liquify_mode), (ActiveTool::Liquify, LiquifyMode::Smooth));
        st.dispatch(Action::ShapeEllipse);
        assert_eq!((st.tool, st.brush.shape_kind), (ActiveTool::Shape, ShapeKind::Ellipse));
    }

    #[test]
    fn smoothing_modes_set_the_pen_and_stand_for_nothing_off_it() {
        let mut st = AppState::for_test();
        st.dispatch(Action::SmoothingWeighted);
        assert_eq!(st.smoothing().map(|o| o.kind), Some(Smoothing::Weighted));
        assert_eq!(st.action_on(Action::SmoothingWeighted), Some(true));
        st.dispatch(Action::SmoothingStabilizer);
        // The Stabilizer key goes back to what it had before.
        st.dispatch(Action::StabilizerToggle);
        assert_eq!(st.smoothing().map(|o| o.kind), Some(Smoothing::Weighted));
        st.dispatch(Action::ToolFill);
        assert!(!st.action_ready(Action::SmoothingBasic));
        assert_eq!(st.action_on(Action::SmoothingBasic), None);
    }

    #[test]
    fn selection_and_track_wedges_wait_for_something_to_work_on() {
        let st = AppState::for_test();
        assert!(!st.action_ready(Action::SelectionGrow));
        assert!(!st.action_ready(Action::TrackReverse));
        assert!(st.action_ready(Action::SelectAll));
        assert!(!st.action_ready(Action::PieTools), "never from a wedge");
    }

    #[test]
    fn a_guide_wedge_adds_that_guide_and_shows_the_guides() {
        let mut st = AppState::for_test();
        st.perspective.show = false;
        let n = st.perspective.grids.len();
        st.dispatch(Action::GuideRuler);
        assert_eq!(st.perspective.grids.len(), n + 1);
        assert_eq!(st.perspective.grids[st.perspective.active].kind, GridKind::Ruler);
        assert!(st.perspective.show);
    }

    #[test]
    fn the_sizes_pie_sets_the_brush_radius() {
        let mut st = AppState::for_test();
        st.toggle_pinned_size(3.0);
        st.toggle_pinned_size(12.0);
        let items = st.pie_items(PieId::Sizes);
        assert_eq!(items[0], Some(PieItem::Size(3.0)));
        st.pie_pick(PieId::Sizes, 1);
        assert_eq!(st.brush.radius, 12.0);
        assert!(st.pie_item_on(PieItem::Size(12.0)));
    }

    #[test]
    fn a_custom_pie_opens_only_once_added_and_leaves_no_trace_removed() {
        use crate::input::button_drag::ButtonDrag;
        let mut st = AppState::for_test();
        let p = PieId::Custom(3);
        st.dispatch(p.action());
        assert_eq!(st.pie_request, None, "not added yet");
        assert_eq!(st.shortcuts.add_pie([Some(Action::ToolEraser), None, None, None, None, None, None, None], None), Some(PieId::Custom(0)));
        let p = PieId::Custom(0);
        st.dispatch(p.action());
        assert_eq!(st.pie_request, Some(p));
        st.right_drag = ButtonDrag::Pie(p);
        open(&mut st, p);
        st.pie_hover(at(0));
        st.pie_key_held(false, 11.0);
        assert_eq!(st.tool, ActiveTool::Eraser);
        open(&mut st, p);
        st.remove_pie(p);
        assert!(st.pie.is_none());
        assert_eq!(st.right_drag, ButtonDrag::None);
        assert!(!st.shortcuts.pie_exists(p));
    }

    #[test]
    fn a_removed_built_in_pie_neither_opens_nor_answers_its_button() {
        use crate::input::button_drag::ButtonDrag;
        let mut st = AppState::for_test();
        st.shortcuts.set(Action::PieView, crate::input::shortcuts::KeyCombo::plain(egui::Key::P));
        st.middle_drag = ButtonDrag::Pie(PieId::View);
        open(&mut st, PieId::View);
        st.remove_pie(PieId::View);
        assert!(st.pie.is_none(), "the open pie closes");
        assert_eq!(st.middle_drag, ButtonDrag::None);
        assert_eq!(st.shortcuts.get(Action::PieView), None, "its key is free");
        st.dispatch(Action::PieView);
        assert_eq!(st.pie_request, None);
        st.shortcuts.add_back_pie(PieId::View);
        st.dispatch(Action::PieView);
        assert_eq!(st.pie_request, Some(PieId::View));
    }

    #[test]
    fn the_last_pie_left_stays() {
        let mut st = AppState::for_test();
        for p in PieId::ALL {
            st.remove_pie(p);
        }
        assert_eq!(st.shortcuts.pie_count(), 1);
        assert!(st.shortcuts.pie_exists(PieId::Sizes), "the last in the list is the one kept");
        let c = st.shortcuts.add_pie([None; WEDGES], None).unwrap();
        st.remove_pie(PieId::Sizes);
        assert_eq!(st.shortcuts.pie_count(), 1);
        st.remove_pie(c);
        assert!(st.shortcuts.pie_exists(c), "now the only one");
    }

    #[test]
    fn picking_fill_from_a_pie_keeps_the_fill_mode() {
        let mut st = AppState::for_test();
        st.dispatch(Action::ToolFill);
        let mode = st.fill_mode;
        st.pie_pick(PieId::Tools, 2);
        assert_eq!(st.fill_mode, mode);
    }
}
