//! Actions for options that otherwise live in a panel: the active guide's
//! settings, the onion's counts, the active layer's row, the timeline, the
//! view and the camera. Each does what its control in the panel does — a
//! switch flips the same field, a blend mode or an opacity is the same undo
//! step — so a key or a pie wedge is just another way to reach it.
//!
//! A child of `app` so it can reach `AppState`'s private state.

use super::AppState;
use crate::doc::blend::BlendMode;
use crate::input::shortcuts::Action;
use crate::timeline::onion::ONION_RANGE;
use crate::tools::perspective::{GridKind, PerspectiveGrid};

/// What one press of an opacity key moves a layer's opacity by.
const OPACITY_STEP: f32 = 0.1;

impl AppState {
    /// Run one of the panel options' actions. One that can't apply now
    /// (no guide, a guide of a kind without that setting) does nothing.
    pub(super) fn dispatch_panel(&mut self, a: Action) {
        use Action as A;
        if self.panel_ready(a) == Some(false) {
            return;
        }
        let i = self.perspective.active;
        match a {
            A::GuideKeyAdd => self.add_grid_key(),
            A::GuideKeyDelete => self.delete_grid_key(),
            A::GuideResetShape => {
                if let Some(g) = self.perspective.grids.get_mut(i) {
                    let fresh = PerspectiveGrid::fresh(g.kind);
                    g.corners = fresh.corners;
                    g.bend = fresh.bend;
                    self.grid_pose_edited(i);
                }
            }
            A::GuideDuplicate => {
                if let Some(g) = self.perspective.grids.get(i).cloned() {
                    self.perspective.push(g);
                }
            }
            A::GuideRemove => {
                self.perspective.remove(i);
                self.perspective.relink();
            }
            _ if is_guide_switch(a) => {
                if let Some(g) = self.perspective.grids.get_mut(i) {
                    if let Some(b) = guide_switch(a, g) {
                        *b = !*b;
                    }
                }
            }
            A::OnionByKeysToggle => self.onion.by_key = !self.onion.by_key,
            A::OnionMoreBefore => self.onion.prev_shown = (self.onion.prev_shown + 1).min(ONION_RANGE),
            A::OnionFewerBefore => self.onion.prev_shown = self.onion.prev_shown.saturating_sub(1),
            A::OnionMoreAfter => self.onion.next_shown = (self.onion.next_shown + 1).min(ONION_RANGE),
            A::OnionFewerAfter => self.onion.next_shown = self.onion.next_shown.saturating_sub(1),
            A::LoopToggle => self.loop_timeline = !self.loop_timeline,
            A::StepOnes => self.frame_step = 1,
            A::StepTwos => self.frame_step = 2,
            A::StepThrees => self.frame_step = 3,
            A::AutoKeyDrawToggle => self.auto_key_draw = !self.auto_key_draw,
            A::AutoKeyTransformToggle => self.auto_key_transform = !self.auto_key_transform,
            A::LayerLockToggle | A::LayerReferenceToggle => {
                let current = self.project.current_layer;
                if let Some(l) = self.project.layers.get_mut(current) {
                    if a == A::LayerLockToggle {
                        l.locked = !l.locked;
                    } else {
                        l.reference = !l.reference;
                    }
                }
            }
            A::LayerBlendNext => {
                let now = self.project.layers.get(self.project.current_layer).map_or(BlendMode::Normal, |l| l.blend);
                let k = BlendMode::ALL.iter().position(|&m| m == now).unwrap_or(0);
                self.set_selected_blend(BlendMode::ALL[(k + 1) % BlendMode::ALL.len()]);
            }
            A::LayerBlendNormal => self.set_selected_blend(BlendMode::Normal),
            A::LayerBlendMultiply => self.set_selected_blend(BlendMode::Multiply),
            A::LayerOpacityUp | A::LayerOpacityDown => {
                let now = self.project.layers.get(self.project.current_layer).map_or(1.0, |l| l.opacity);
                let step = if a == A::LayerOpacityUp { OPACITY_STEP } else { -OPACITY_STEP };
                // To the next tenth, so 0.37 goes to 0.4 or 0.3, not 0.47.
                let to = if step > 0.0 { (now * 10.0 + 1e-3).floor() + 1.0 } else { (now * 10.0 - 1e-3).ceil() - 1.0 };
                self.set_selected_opacity((to / 10.0).clamp(0.0, 1.0));
                self.commit_layer_opacity();
            }
            A::CameraGuideToggle => self.show_camera_guide = !self.show_camera_guide,
            A::DimOutsideCameraToggle => self.dim_outside_camera = !self.dim_outside_camera,
            A::LayerBoundsToggle => self.show_layer_bounds = !self.show_layer_bounds,
            A::LockBrushToViewToggle => self.lock_brush_to_view = !self.lock_brush_to_view,
            A::TintOutsideToggle => self.tint_outside = !self.tint_outside,
            _ => {}
        }
    }

    /// Whether a panel option's action is on now, for the ones that set
    /// something that stays. `None` for every other action.
    pub(super) fn panel_on(&self, a: Action) -> Option<bool> {
        use Action as A;
        let layer = self.project.layers.get(self.project.current_layer);
        if is_guide_switch(a) {
            let mut g = self.perspective.grids.get(self.perspective.active)?.clone();
            return guide_switch(a, &mut g).map(|b| *b);
        }
        Some(match a {
            A::OnionByKeysToggle => self.onion.by_key,
            A::LoopToggle => self.loop_timeline,
            A::StepOnes => self.frame_step == 1,
            A::StepTwos => self.frame_step == 2,
            A::StepThrees => self.frame_step == 3,
            A::AutoKeyDrawToggle => self.auto_key_draw,
            A::AutoKeyTransformToggle => self.auto_key_transform,
            A::LayerLockToggle => layer.is_some_and(|l| l.locked),
            A::LayerReferenceToggle => layer.is_some_and(|l| l.reference),
            A::LayerBlendNormal => layer.is_some_and(|l| l.blend == BlendMode::Normal),
            A::LayerBlendMultiply => layer.is_some_and(|l| l.blend == BlendMode::Multiply),
            A::CameraGuideToggle => self.show_camera_guide,
            A::DimOutsideCameraToggle => self.dim_outside_camera,
            A::LayerBoundsToggle => self.show_layer_bounds,
            A::LockBrushToViewToggle => self.lock_brush_to_view,
            A::TintOutsideToggle => self.tint_outside,
            _ => return None,
        })
    }

    /// Whether a panel option's action can do anything now: a guide's needs
    /// a guide of a kind that has that setting, a layer's a layer. `None`
    /// for every other action.
    pub(super) fn panel_ready(&self, a: Action) -> Option<bool> {
        use Action as A;
        let g = self.perspective.grids.get(self.perspective.active);
        let layer = self.project.layers.get(self.project.current_layer);
        let group = layer.is_some_and(|l| l.is_group());
        Some(match a {
            A::GuideKeyAdd | A::GuideRemove => g.is_some(),
            A::GuideKeyDelete => g.is_some_and(|g| g.has_key(self.project.current_frame)),
            A::GuideResetShape => g.is_some_and(|g| !g.is_wall() && !g.locked),
            A::GuideDuplicate => g.is_some_and(|g| !g.is_wall()),
            _ if is_guide_switch(a) => g.is_some_and(|g| guide_has(a, g)),
            A::OnionMoreBefore => self.onion.prev_shown < ONION_RANGE,
            A::OnionFewerBefore => self.onion.prev_shown > 0,
            A::OnionMoreAfter => self.onion.next_shown < ONION_RANGE,
            A::OnionFewerAfter => self.onion.next_shown > 0,
            A::LayerLockToggle => layer.is_some(),
            A::LayerReferenceToggle | A::LayerBlendNext | A::LayerBlendNormal | A::LayerBlendMultiply => {
                layer.is_some() && !group
            }
            A::LayerOpacityUp => layer.is_some_and(|l| l.opacity < 1.0),
            A::LayerOpacityDown => layer.is_some_and(|l| l.opacity > 0.0),
            A::OnionByKeysToggle
            | A::LoopToggle
            | A::StepOnes
            | A::StepTwos
            | A::StepThrees
            | A::AutoKeyDrawToggle
            | A::AutoKeyTransformToggle
            | A::CameraGuideToggle
            | A::DimOutsideCameraToggle
            | A::LayerBoundsToggle
            | A::LockBrushToViewToggle
            | A::TintOutsideToggle => true,
            _ => return None,
        })
    }
}

/// Whether `a` flips one of a guide's switches.
fn is_guide_switch(a: Action) -> bool {
    guide_switch(a, &mut PerspectiveGrid::default()).is_some()
}

/// The switch on guide `g` that action `a` flips, if `a` is one of the
/// guide switches. Whether `g`'s kind shows that switch is [`guide_has`].
fn guide_switch(a: Action, g: &mut PerspectiveGrid) -> Option<&mut bool> {
    use Action as A;
    Some(match a {
        A::GuideVisibleToggle => &mut g.visible,
        A::GuideLockToggle => &mut g.locked,
        A::GuideMagnetToggle => &mut g.magnet,
        A::GuideHorizonToggle => &mut g.horizon,
        A::GuideExtendToggle => &mut g.extend,
        A::GuideFillCanvasToggle => &mut g.fill_canvas,
        A::GuideInfiniteToggle => &mut g.infinite,
        A::GuideDiagonalsToggle => &mut g.diagonals,
        A::GuideCentreLinesToggle => &mut g.centre_lines,
        A::GuideRingsToggle => &mut g.rings,
        A::GuideInfiniteRulerToggle => &mut g.infinite_ruler,
        _ => return None,
    })
}

/// Whether guide `g` has the switch action `a` flips: the same rule as the
/// grid's settings, which show each switch only for the kinds it means
/// something to.
fn guide_has(a: Action, g: &PerspectiveGrid) -> bool {
    use Action as A;
    let perspective = g.kind == GridKind::Perspective;
    let wall = g.is_wall();
    // A whole-canvas fan has no floor to make infinite or lines to extend.
    let floor = perspective && !(g.fill_canvas && !wall);
    match a {
        A::GuideVisibleToggle | A::GuideLockToggle | A::GuideMagnetToggle => true,
        A::GuideHorizonToggle | A::GuideFillCanvasToggle => perspective && !wall,
        A::GuideInfiniteToggle => floor,
        A::GuideExtendToggle => floor && !g.infinite,
        A::GuideDiagonalsToggle => perspective,
        A::GuideCentreLinesToggle => perspective || g.kind == GridKind::Ellipse,
        A::GuideRingsToggle => g.kind == GridKind::Ellipse,
        A::GuideInfiniteRulerToggle => g.kind == GridKind::Ruler,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::perspective::Preset;

    fn with_guide(g: PerspectiveGrid) -> AppState {
        let mut st = AppState::for_test();
        st.perspective.grids.clear();
        st.perspective.push(g);
        st
    }

    #[test]
    fn guide_switches_flip_the_active_guide_and_only_where_the_kind_has_them() {
        let mut st = with_guide(PerspectiveGrid::preset(Preset::OnePoint));
        let h = st.perspective.grids[0].horizon;
        st.dispatch(Action::GuideHorizonToggle);
        assert_eq!(st.perspective.grids[0].horizon, !h);
        assert_eq!(st.action_on(Action::GuideHorizonToggle), Some(!h));
        assert!(!st.action_ready(Action::GuideRingsToggle), "a floor has no rings");
        let rings = st.perspective.grids[0].rings;
        st.dispatch(Action::GuideRingsToggle);
        assert_eq!(st.perspective.grids[0].rings, rings, "a switch it lacks does nothing");

        let mut st = with_guide(PerspectiveGrid::fresh(GridKind::Ellipse));
        assert!(st.action_ready(Action::GuideRingsToggle));
        assert!(st.action_ready(Action::GuideCentreLinesToggle));
        assert!(!st.action_ready(Action::GuideHorizonToggle));
        let r = st.perspective.grids[0].rings;
        st.dispatch(Action::GuideRingsToggle);
        assert_eq!(st.perspective.grids[0].rings, !r);
        st.dispatch(Action::GuideLockToggle);
        assert!(st.perspective.grids[0].locked);
        assert!(!st.action_ready(Action::GuideResetShape), "locked: its shape stays");
    }

    #[test]
    fn a_whole_canvas_fan_has_no_floor_to_extend() {
        let mut st = with_guide(PerspectiveGrid::preset(Preset::OnePoint));
        st.perspective.grids[0].fill_canvas = true;
        assert!(!st.action_ready(Action::GuideInfiniteToggle));
        assert!(!st.action_ready(Action::GuideExtendToggle));
        st.perspective.grids[0].fill_canvas = false;
        st.perspective.grids[0].infinite = true;
        assert!(st.action_ready(Action::GuideInfiniteToggle));
        assert!(!st.action_ready(Action::GuideExtendToggle));
    }

    #[test]
    fn guide_duplicate_remove_and_reset() {
        let mut st = with_guide(PerspectiveGrid::fresh(GridKind::Ruler));
        st.perspective.grids[0].rotate(0.5);
        st.dispatch(Action::GuideDuplicate);
        assert_eq!(st.perspective.grids.len(), 2);
        assert_eq!(st.perspective.active, 1, "the copy is the active one");
        assert_ne!(st.perspective.grids[0].id, st.perspective.grids[1].id);
        st.dispatch(Action::GuideResetShape);
        assert_eq!(st.perspective.grids[1].corners, PerspectiveGrid::fresh(GridKind::Ruler).corners);
        assert_ne!(st.perspective.grids[0].corners, st.perspective.grids[1].corners, "the first keeps its turn");
        st.dispatch(Action::GuideRemove);
        assert_eq!(st.perspective.grids.len(), 1);
        st.dispatch(Action::GuideRemove);
        assert!(st.perspective.grids.is_empty());
        assert!(!st.action_ready(Action::GuideVisibleToggle), "no guide, nothing to show");
    }

    #[test]
    fn onion_counts_step_within_their_range() {
        let mut st = AppState::for_test();
        st.onion.prev_shown = ONION_RANGE;
        assert!(!st.action_ready(Action::OnionMoreBefore));
        st.dispatch(Action::OnionMoreBefore);
        assert_eq!(st.onion.prev_shown, ONION_RANGE);
        st.onion.next_shown = 0;
        st.dispatch(Action::OnionFewerAfter);
        assert_eq!(st.onion.next_shown, 0);
        st.dispatch(Action::OnionMoreAfter);
        assert_eq!(st.onion.next_shown, 1);
        let k = st.onion.by_key;
        st.dispatch(Action::OnionByKeysToggle);
        assert_eq!(st.onion.by_key, !k);
    }

    #[test]
    fn layer_row_actions_match_the_row_and_blend_and_opacity_undo() {
        let mut st = AppState::for_test();
        st.dispatch(Action::LayerLockToggle);
        assert!(st.project.layers[0].locked);
        st.dispatch(Action::LayerReferenceToggle);
        assert!(st.project.layers[0].reference);
        st.dispatch(Action::LayerBlendNext);
        assert_eq!(st.project.layers[0].blend, BlendMode::ALL[1]);
        assert_eq!(st.action_on(Action::LayerBlendNormal), Some(false));
        st.dispatch(Action::Undo);
        assert_eq!(st.project.layers[0].blend, BlendMode::Normal, "one undo step");
        st.project.layers[0].opacity = 0.37;
        st.dispatch(Action::LayerOpacityUp);
        assert!((st.project.layers[0].opacity - 0.4).abs() < 1e-6);
        st.dispatch(Action::LayerOpacityDown);
        st.dispatch(Action::LayerOpacityDown);
        assert!((st.project.layers[0].opacity - 0.2).abs() < 1e-6);
        st.dispatch(Action::Undo);
        assert!((st.project.layers[0].opacity - 0.3).abs() < 1e-6, "a step per press");
    }

    #[test]
    fn timeline_and_view_switches_flip_their_settings() {
        let mut st = AppState::for_test();
        st.dispatch(Action::StepTwos);
        assert_eq!(st.frame_step, 2);
        assert_eq!(st.action_on(Action::StepTwos), Some(true));
        assert_eq!(st.action_on(Action::StepOnes), Some(false));
        for (a, get) in [
            (Action::LoopToggle, (|s: &AppState| s.loop_timeline) as fn(&AppState) -> bool),
            (Action::AutoKeyDrawToggle, |s| s.auto_key_draw),
            (Action::AutoKeyTransformToggle, |s| s.auto_key_transform),
            (Action::CameraGuideToggle, |s| s.show_camera_guide),
            (Action::DimOutsideCameraToggle, |s| s.dim_outside_camera),
            (Action::LayerBoundsToggle, |s| s.show_layer_bounds),
            (Action::LockBrushToViewToggle, |s| s.lock_brush_to_view),
            (Action::TintOutsideToggle, |s| s.tint_outside),
        ] {
            let was = get(&st);
            st.dispatch(a);
            assert_eq!(get(&st), !was, "{a:?}");
            assert_eq!(st.action_on(a), Some(!was), "{a:?} lights as it is");
        }
    }

    #[test]
    fn go_to_jumps_to_the_ends_and_the_loop_start() {
        let mut st = AppState::for_test();
        st.project.ensure_frame_count(10);
        st.project.loop_start = 3;
        st.project.goto(5);
        st.dispatch(Action::GoToFirstFrame);
        assert_eq!(st.project.current_frame, 0);
        st.dispatch(Action::GoToLastFrame);
        assert_eq!(st.project.current_frame, 9);
        st.dispatch(Action::GoToLoopStart);
        assert_eq!(st.project.current_frame, 3);
    }

    #[test]
    fn duplicate_layer_copies_its_drawings_above_it_in_one_undo_step() {
        use std::sync::Arc;
        let mut st = AppState::for_test();
        st.project.ensure_frame_count(8);
        // Frame 3 shows frame 0's drawing again; frame 5 has its own.
        st.project.layers[0].exposures[3] = Some(0);
        let own = st.project.alloc_cell_for(0);
        st.project.layers[0].set_key(5, own);
        st.project.layers[0].onion_pins.clear();
        let undos = st.history.undo_len();
        assert!(st.action_ready(Action::LayerDuplicate));
        st.dispatch(Action::LayerDuplicate);
        let p = &st.project;
        assert_eq!(p.layers.len(), 2);
        assert_eq!(p.current_layer, 1, "the copy is the active layer");
        assert_eq!(p.layers[1].name, format!("{} copy", p.layers[0].name));
        assert_ne!(p.layers[1].uid, p.layers[0].uid);
        let (a, b) = (&p.layers[0].exposures, &p.layers[1].exposures);
        assert_eq!(b[0], b[3], "keys sharing a drawing still share one");
        assert_ne!(b[0], b[5]);
        for f in [0, 5] {
            let (o, c) = (a[f].unwrap(), b[f].unwrap());
            assert_ne!(o, c, "a drawing is never shared between layers");
            assert!(Arc::ptr_eq(&p.cells[o], &p.cells[c]), "pixels shared until drawn on");
        }
        assert_eq!(st.history.undo_len(), undos + 1);
        st.undo();
        assert_eq!(st.project.layers.len(), 1);
    }

    #[test]
    fn duplicate_layer_stays_in_its_group_and_a_group_header_does_nothing() {
        let mut st = AppState::for_test();
        st.dispatch(Action::LayerAdd);
        st.dispatch(Action::LayerGroup);
        let header = st.project.layers.iter().position(|l| l.is_group()).unwrap();
        st.project.current_layer = header;
        assert!(!st.action_ready(Action::LayerDuplicate));
        let n = st.project.layers.len();
        st.dispatch(Action::LayerDuplicate);
        assert_eq!(st.project.layers.len(), n, "a header isn't duplicated");
        let kid = header - 1;
        let group = st.project.group_of(kid);
        assert!(group.is_some());
        st.project.current_layer = kid;
        st.dispatch(Action::LayerDuplicate);
        assert_eq!(st.project.layers.len(), n + 1);
        assert_eq!(st.project.current_layer, kid + 1);
        assert_eq!(st.project.group_of(kid + 1), st.project.group_of(kid), "the copy joins its group");
    }

    #[test]
    fn merge_down_runs_where_the_button_would() {
        let mut st = AppState::for_test();
        assert!(!st.action_ready(Action::LayerMergeDown), "nothing below");
        st.dispatch(Action::LayerDuplicate);
        assert!(st.action_ready(Action::LayerMergeDown));
        st.dispatch(Action::LayerMergeDown);
        assert_eq!(st.project.layers.len(), 1);
    }

    #[test]
    fn pin_frame_pins_this_frame_and_a_second_press_unpins_it() {
        let mut st = AppState::for_test();
        st.project.ensure_frame_count(6);
        st.project.goto(2);
        st.project.layers[0].onion_pins.clear();
        assert_eq!(st.action_on(Action::OnionPinFrame), Some(false));
        st.dispatch(Action::OnionPinFrame);
        let pins = &st.project.layers[0].onion_pins;
        assert_eq!(pins.iter().map(|p| p.frame).collect::<Vec<_>>(), vec![2]);
        assert!(pins[0].visible);
        assert_eq!(st.action_on(Action::OnionPinFrame), Some(true));
        st.dispatch(Action::OnionPinFrame);
        assert!(st.project.layers[0].onion_pins.is_empty());
        assert_eq!(st.action_on(Action::OnionPinFrame), Some(false));
    }

    #[test]
    fn fill_switches_flip_and_sit_in_the_fill_pie() {
        use crate::tools::ActiveTool;
        let mut st = AppState::for_test();
        for (a, get) in [
            (Action::FillAllVisibleToggle, (|s: &AppState| s.brush.fill_all_visible) as fn(&AppState) -> bool),
            (Action::FillBehindToggle, |s| s.fill_behind),
            (Action::FillBoilToggle, |s| s.brush.fill_grain_boil),
        ] {
            let was = get(&st);
            st.dispatch(a);
            assert_eq!(get(&st), !was, "{a:?}");
            assert_eq!(st.action_on(a), Some(!was), "{a:?} lights as it is");
            assert!(crate::input::pie::tool_options(ActiveTool::Fill).contains(&Some(a)), "{a:?}");
        }
        st.brush.fill_grain = 0.0;
        assert!(!st.action_ready(Action::FillBoilToggle), "no grain, nothing to boil");
        st.brush.fill_grain = 0.5;
        assert!(st.action_ready(Action::FillBoilToggle));
    }

    #[test]
    fn blender_actions_wait_for_a_linked_blender_and_say_why() {
        let mut st = AppState::for_test();
        for a in [
            Action::BlenderPerspective,
            Action::BlenderFrameToBackground,
            Action::BlenderFramesToBackground,
            Action::BlenderGrabAgain,
            Action::BlenderSendPerspective,
        ] {
            assert!(!st.action_ready(a), "{a:?}: no Blender linked");
            st.krita_toast = None;
            st.dispatch(a);
            assert!(st.krita_toast.is_some(), "{a:?} says why");
        }
        assert!(st.blender.dialog.is_none(), "no dialog with nothing to grab from");
    }
}
