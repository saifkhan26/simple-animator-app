//! Top-level egui layout: modern dark UI with Phosphor icons.
//! Floating windows, transparent canvas, layered + onion composite.

use egui::{Align, Color32, Frame, Margin, Rect, Sense, Stroke, Vec2};
use egui_phosphor::regular as ic;

use crate::app::{
    AppState, CameraFraming, ExportKind, FillMode, LassoHeld, NavKind, PanelId, PieVia, RecolorSpan, SelGesture,
    SettingsTab, Well,
    MP4_PRESETS,
};
use crate::app::autosave::{Pending, Unsaved};
use crate::app::blender::Status as BlenderStatus;
use crate::app::brush_sizes::{same_size, size_label};
use crate::app::pen_slots::{pen_action, MAX_PENS, PEN_ICONS};
use crate::color::{fmt_rgb, parse_color, ColorFormat};
use crate::doc::blend::BlendMode;
use crate::doc::camera::{Camera, Ease, Fill};
use crate::doc::canvas::DirtyRect;
use crate::doc::layer::CellId;
use crate::input::button_drag::{self, ButtonDrag};
use crate::input::shortcuts::{Action, Clash};
use crate::input::tablet::PenPacket;
use crate::io::frame_order::shot_len;
use crate::timeline::onion::{OnionConfig, OnionDirection, OnionStep, ONION_RANGE};
use crate::app::symmetry::{SymGrab, SymmetrizeDir};
use crate::app::Reach;
use crate::tools::fill;
use crate::tools::symmetry::{Affine, RADIAL_MAX, RADIAL_MIN};
use crate::tools::select_mask::{SelOp, SelShape};
use crate::tools::selection::Grab as SelGrab;
use crate::tools::{ActiveTool, BrushMode, ShapeKind, Smoothing, SmoothingOptions, StrokeCap};
use crate::ui::canvas_gpu::StackItem;
use crate::ui::theme::Scheme;
use crate::ui::{color_mix, color_wheel, expr, theme};

/// Tooltip text including the currently-bound shortcut (e.g. "Pencil  (Q)").
fn tip(state: &AppState, action: Action, base: &str) -> String {
    match state.shortcuts.get(action) {
        Some(c) => format!("{base}  ({})", c.display()),
        None => base.to_string(),
    }
}

/// [`tip`] for a key-jump button, naming the layer whose drawings it also
/// stops at when the active layer is linked to one.
fn key_jump_tip(state: &AppState, action: Action, base: &str) -> String {
    let p = &state.project;
    match p.key_link(p.current_layer) {
        Some(s) => tip(state, action, &format!("{base} — this layer + {}", p.layers[s].name)),
        None => tip(state, action, base),
    }
}

/// Bare shortcut text for an action (e.g. "Ctrl+S"), empty if unbound.
pub(crate) fn combo_text(state: &AppState, action: Action) -> String {
    state
        .shortcuts
        .get(action)
        .map(|c| c.display())
        .unwrap_or_default()
}

/// What the mid-drag keys do, for the hints on a shape or box drag:
/// "Space moves it, Alt from the middle", naming whichever are bound.
fn mid_drag_hint(state: &AppState) -> String {
    let key = |a| state.shortcuts.get(a).map(|c| c.display());
    match (key(Action::ShapeMove), key(Action::ShapeCentre)) {
        (Some(m), Some(c)) => format!("{m} moves it, {c} from the middle"),
        (Some(m), None) => format!("{m} moves it"),
        (None, Some(c)) => format!("{c} from the middle"),
        (None, None) => String::new(),
    }
}

/// `base` with the mid-drag keys' hint after it, if any are bound.
fn with_mid_drag_hint(state: &AppState, base: &str) -> String {
    match mid_drag_hint(state) {
        h if h.is_empty() => base.to_owned(),
        h => format!("{base}, {h}"),
    }
}

pub fn draw(state: &mut AppState, ctx: &egui::Context) {
    crate::color::set_color_format(state.color_format);
    if state.show_panels {
        // Did the window change size since panels were last drawn? If so each
        // panel is nudged to keep its distance from the screen edge it sits
        // nearest, so the right-hand column tracks the right edge instead of
        // being stranded mid-canvas. The baseline is only updated on frames that
        // actually draw panels — a resize while they're hidden is still applied
        // once they come back.
        let screen = ctx.screen_rect();
        let resized = state
            .viewport_rect
            .replace(screen)
            .filter(|prev| *prev != screen);
        // A new padding is walked to a few points a frame, so every panel it
        // held — against an edge, the bar or another panel — keeps up.
        let was = state.panel_padding_laid;
        let step = state.panel_padding.abs_diff(was).min(PADDING_STEP);
        let now = if state.panel_padding > was { was + step } else { was - step };
        state.panel_padding_laid = now;
        if now != state.panel_padding {
            ctx.request_repaint();
        }
        let pad = f32::from(now);

        menu_window(state, ctx);
        let edges = PanelEdges {
            screen,
            pad,
            was: (was != now).then(|| f32::from(was)),
            bar: egui::AreaState::load(ctx, egui::Id::new("menu_bar")).map(|s| s.rect()),
        };
        let e = Some(edges);
        // Left: tools + brush.  Right: layers / onion / x-sheet.  Bottom: timeline.
        // Where each first opens: the columns' top corners at the padding,
        // each panel a padding under the one above, the timeline centred.
        let under = |ctx: &egui::Context, state: &AppState, id| {
            egui::AreaState::load(ctx, panel_area(state, id))
                .filter(|s| s.size.is_some())
                .map(|s| s.rect().bottom() + pad)
        };
        let under_bar = edges.bar.map_or(48.0, |b| b.bottom() + pad);
        let right = (screen.right() - pad - 272.0).max(pad);
        panel_window(state, ctx, PanelId::Tools, [pad, under_bar], 232.0, true, resized, e);
        let under_tools = under(ctx, state, PanelId::Tools).unwrap_or(under_bar + TOOLS_START_H + pad);
        panel_window(state, ctx, PanelId::Brush, [pad, under_tools], 200.0, true, resized, e);
        panel_window(state, ctx, PanelId::Layers, [right, pad], 252.0, true, resized, e);
        let mut below = under(ctx, state, PanelId::Layers).unwrap_or(300.0);
        for id in [PanelId::Onion, PanelId::Camera, PanelId::Xsheet] {
            panel_window(state, ctx, id, [right, below], 252.0, false, resized, e);
            below = under(ctx, state, id).unwrap_or(below);
        }
        // Between the two columns when it fits there, else on the window.
        let left_col = egui::AreaState::load(ctx, panel_area(state, PanelId::Tools))
            .filter(|s| s.size.is_some())
            .map_or(pad + 252.0, |s| s.rect().right());
        let (lo, hi) = (left_col + pad, right - pad);
        let centred = if hi - lo >= TIMELINE_START_W {
            lo + (hi - lo - TIMELINE_START_W) * 0.5
        } else {
            ((screen.width() - TIMELINE_START_W) * 0.5).max(pad)
        };
        panel_window(
            state,
            ctx,
            PanelId::Timeline,
            [centred, 600.0],
            640.0,
            true,
            resized,
            e,
        );
        // After the rest, since it opens clear of them.
        let beside = beside_brush(state, ctx, edges);
        panel_window(state, ctx, PanelId::Mix, beside, color_mix::OPEN_W, true, resized, e);
        settings_window(state, ctx);
    } else if state.show_mini_timeline {
        mini_timeline_window(state, ctx);
    }
    // Deliberately outside the `show_panels` branch that holds
    // `settings_window`: hiding the panels is what you do to draw, and
    // drawing is when brush feel wants adjusting.
    brush_settings_window(state, ctx);
    crate::ui::krita_import::krita_import_window(state, ctx);
    // Outside it too: snapping is set per grid, and set while drawing.
    grid_settings_window(state, ctx);
    new_project_dialog(state, ctx);
    export_dialog(state, ctx);
    import_range_dialog(state, ctx);
    blender_grab_dialog(state, ctx);
    recolor_window(state, ctx);
    symmetrize_window(state, ctx);
    if let Some(label) = state.bg_label {
        busy_overlay(ctx, label);
    }
    recovery_dialog(state, ctx);
    unsaved_dialog(state, ctx);
    save_error_dialog(state, ctx);
    export_error_dialog(state, ctx);
    save_toast(state, ctx);
    krita_toast(state, ctx);
    blender_progress(state, ctx);
    export_progress(state, ctx);
    wheel_map(state, ctx);

    egui::CentralPanel::default()
        .frame(Frame::none().fill(Color32::TRANSPARENT))
        .show(ctx, |ui| {
            let avail = ui.available_size();
            let (canvas_rect, resp) = ui.allocate_exact_size(avail, Sense::drag());
            state.canvas_rect = canvas_rect;
            // Republish the doc → screen scale before anything reads it: the
            // brush-size lock and the stroke input filter both need it, and
            // only the canvas knows the fit-to-window base scale.
            state.view_scale = Xform::new(state, canvas_rect).scale;
            let tail_slot = paint_canvas(state, ui, canvas_rect);

            // A live stroke is fed from the tablet packet queue, which is only
            // drained when a frame runs. eframe is reactive by default, so
            // without this the redraw cadence follows the OS mouse and the
            // queue backs up between events — dropping exactly the samples the
            // Wintab path exists to collect.
            if state.stroke.is_some() {
                ctx.request_repaint();
            }

            // While live screen-pick is active the canvas swallows all drawing
            // input — a tap commits a sampled colour instead (see
            // `screen_pick_live`). Skip the entire draw/nav interaction.
            if !state.screen_pick {
            let canvas_to_doc = canvas_to_doc_mapping(state, canvas_rect);

            // A selection mode held as the drag starts. Only the Lasso reads
            // them, and while it is active they win over a drag gesture held
            // on the same keys.
            let held_op = if state.tool == ActiveTool::Lasso {
                ui.input(|i| held_sel_op(state, i))
            } else {
                None
            };
            // The Fill lasso's holds, read the same way and only by it.
            let lasso_fill = state.tool == ActiveTool::Fill && state.fill_mode == FillMode::Lasso;
            let lasso_held = if lasso_fill {
                ui.input(|i| held_lasso(state, i))
            } else {
                LassoHeld::default()
            };
            // What the middle or right button does, when one of those — not
            // the left, which always uses the tool — is what went down.
            let (middle, right) = (state.middle_drag, state.right_drag);
            let (held, button) = ui.input(|i| {
                // A held key or modifiers (configurable in Settings) turn a
                // drag into a gesture instead of a stroke.
                let g = if held_op.is_some() || lasso_held != LassoHeld::default() {
                    None
                } else {
                    state
                        .shortcuts
                        .held_drag(i)
                        .and_then(|(a, c)| Some((a.hold_drag()?, c)))
                };
                let b = if i.pointer.primary_down() {
                    None
                } else if i.pointer.button_down(egui::PointerButton::Middle) {
                    Some(middle)
                } else if i.pointer.button_down(egui::PointerButton::Secondary) {
                    Some(right)
                } else {
                    None
                };
                (g, b)
            });

            if resp.drag_started() {
                state.canvas_pressed();
                state.drag_inert = false;
                state.drag_began();
                // A press on the transform box takes it, whatever bare
                // modifiers are held: there Shift keeps proportions and Alt
                // scales from the centre, not pan and rotate, and a selection
                // mode mustn't start a new shape over a handle. A held key
                // (Space) still wins — it only ever means the view.
                let on_box = state.tool == ActiveTool::Lasso
                    && button.is_none()
                    && !held.is_some_and(|(_, c)| c.key.is_some())
                    && resp
                        .interact_pointer_pos()
                        .is_some_and(|p| state.transform_grab_at(canvas_to_doc(p)).is_some());
                let (held, held_op) = if on_box { (None, None) } else { (held, held_op) };
                // Decide once, on press, what this drag does. A middle or
                // right button does what Settings binds it to, the view
                // gestures among those through the navigation drag. Otherwise
                // a held key or modifiers pick a gesture, or the tool draws.
                // When layer-transform mode is on, the view gestures retarget
                // the active layer instead of the view.
                let nav_of = |b| match b {
                    ButtonDrag::Pan => Some(NavKind::Pan),
                    ButtonDrag::Zoom => Some(NavKind::Zoom),
                    ButtonDrag::Rotate => Some(NavKind::Rotate),
                    _ => None,
                };
                let (button_nav, button_drag) = match button {
                    Some(b) if nav_of(b).is_some() => (nav_of(b), None),
                    other => (None, other),
                };
                // Holds only reinterpret a left-button drag: Shift with a
                // scrub means keys, not pan.
                let held = if button.is_some() { None } else { held };
                state.hold_latch = held.map(|(_, c)| c);
                let (nav_gesture, held_drag) = match held {
                    Some((b, c)) if nav_of(b).is_none() => (None, Some((b, c))),
                    Some((b, _)) => (nav_of(b), None),
                    None => (None, None),
                };
                state.nav_drag = nav_gesture.or(button_nav);
                state.nav_to_layer = state.layer_xform && nav_gesture.is_some();
                state.nav_to_camera =
                    !state.nav_to_layer && state.camera_edit && nav_gesture.is_some();
                if state.nav_to_layer {
                    state.begin_layer_xform();
                } else if state.nav_to_camera {
                    state.begin_camera_drag();
                } else if let Some(b) = button_drag {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        state.begin_button_drag(b, pos);
                    }
                } else if let Some((b, c)) = held_drag {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        state.begin_held_drag(b, pos, c.shift);
                    }
                } else if state.nav_drag.is_none() && state.layer_pick {
                    // An armed layer pick has the press, picking or missing,
                    // and the rest of the pen-down draws nothing.
                    if let Some(pos) = resp.interact_pointer_pos() {
                        state.layer_pick_at(canvas_to_doc(pos));
                    }
                    state.drag_inert = true;
                } else if state.nav_drag.is_none() {
                    // A tool key held down goes back on letting go only if
                    // its tool was used.
                    state.spring_used();
                    // One complaint per stroke, not one per frame.
                    state.pen_outlier_logged = false;
                    if let Some(pos) = resp.interact_pointer_pos() {
                        if let Some(grab) = symmetry_grab_at(state, canvas_rect, pos) {
                            // The axis's handles take a press in any tool;
                            // the line between them still draws.
                            let (x, y) = canvas_to_doc(pos);
                            state.sym_down(grab, [x, y]);
                        } else if state.camera_box {
                            // Draw camera mode has every press: a new box,
                            // inside the frame or out — and while playing,
                            // none, and no stroke either.
                            if !state.camera_box_down(canvas_to_doc(pos)) {
                                state.drag_inert = true;
                            }
                        } else if state.camera_frame_down(canvas_to_doc(pos)) {
                            // In camera edit mode a press on the camera's
                            // frame takes hold of it; anywhere else, and
                            // always with the mode off, the tool has it.
                        } else if state.paint_refusal().is_some() {
                            // The tag beside the pen says why.
                            state.playback.stop();
                            state.drag_inert = true;
                        } else if state.tool == ActiveTool::Tracker {
                            // Tracker takes the raw doc-space point — no cell
                            // mapping, no cell allocation.
                            state.tracker_click(canvas_to_doc(pos));
                        } else if state.tool == ActiveTool::Perspective {
                            // So do the grids: they live in document space,
                            // on no layer.
                            let (x, y) = canvas_to_doc(pos);
                            state.perspective_down([x, y]);
                        } else if state.tool == ActiveTool::Lasso {
                            // As does the selection: it belongs to the canvas,
                            // not to the layer under it. The cursor, not pen
                            // packets — a selection edge has no pressure.
                            state.select_down(canvas_to_doc(pos), held_op);
                            // A magic select press keeps listening: dragging
                            // before the pen lifts retunes it, counted from here.
                            state.wand_anchor(pos);
                        } else if lasso_fill {
                            // So does a lasso fill, until it lands.
                            state.fill_lasso_down(canvas_to_doc(pos), lasso_held);
                        } else {
                            // Decided once, here: see `AppState::stroke_from_pen`.
                            let ppp = ui.ctx().pixels_per_point();
                            let start = pen_stroke_start(state, ppp, pos);
                            state.stroke_from_pen = start.is_some();
                            state.stroke_pen_samples = 0;
                            state.stroke_mouse_samples = 0;
                            let (at, packet) = match start {
                                Some((at, p)) => (at, Some(p)),
                                None => (pos, None),
                            };
                            let (x, y) = canvas_to_doc(at);
                            let [x, y] = state.snap_begin([x, y]);
                            let (cx, cy) = doc_to_active_cell(state, (x, y));
                            let t = ui.input(|i| i.time as f32);
                            let s = stroke_sample(state, cx, cy, t, packet);
                            state.pointer_down(s);
                            // A Fill press keeps listening: dragging before
                            // the pen lifts retunes it, counted from here.
                            state.fill_anchor(pos);
                        }
                    }
                }
            }
            // Letting go of the held combo ends its gesture where it is, the
            // way letting go of Space ends a pan in Krita, and the rest of this
            // pen-down does nothing: carrying on as a stroke would draw from
            // wherever the pen happened to be.
            if resp.dragged() && !resp.drag_started() {
                if let Some(c) = state.hold_latch.take() {
                    if ui.input(|i| c.still_held(i)) {
                        state.hold_latch = Some(c);
                    } else {
                        finish_canvas_drag(state);
                        state.drag_inert = true;
                    }
                }
            }
            if resp.dragged() && !state.drag_inert {
                if state.nav_to_layer {
                    // Apply the gesture to the active layer's transform.
                    match state.nav_drag {
                        Some(NavKind::Pan) => {
                            // Un-rotate through the transform actually used to
                            // render, not `view.rotation` — they differ while
                            // the view is locked to the camera.
                            let xform = Xform::new(state, canvas_rect);
                            let (ddx, ddy) = xform.screen_delta_to_doc(resp.drag_delta());
                            state.apply_layer_pan(ddx, ddy);
                        }
                        Some(NavKind::Rotate) => {
                            state.apply_layer_rotate(resp.drag_delta().x * 0.01);
                        }
                        Some(NavKind::Zoom) => {
                            let dy = resp.drag_delta().y;
                            if dy.abs() > 0.0 {
                                state.apply_layer_scale((-dy * 0.01).exp());
                            }
                        }
                        None => {}
                    }
                } else if state.nav_to_camera {
                    // Same retarget as the layer path, aimed at the camera. The
                    // guide rect follows the cursor: drag right to look right.
                    match state.nav_drag {
                        Some(NavKind::Pan) => {
                            let xform = Xform::new(state, canvas_rect);
                            let (ddx, ddy) = xform.screen_delta_to_doc(resp.drag_delta());
                            state.apply_camera_pan(ddx, ddy);
                        }
                        Some(NavKind::Rotate) => {
                            state.apply_camera_rotate(resp.drag_delta().x * 0.01);
                        }
                        Some(NavKind::Zoom) => {
                            let dy = resp.drag_delta().y;
                            if dy.abs() > 0.0 {
                                state.apply_camera_zoom((-dy * 0.01).exp());
                            }
                        }
                        None => {}
                    }
                } else if state.camera_look_through && state.nav_drag.is_some() {
                    // While the view is locked to the camera, `Xform` ignores
                    // `state.view` entirely. Swallow the view gestures rather
                    // than let them accumulate invisibly and jump the canvas
                    // the moment the lock comes off.
                } else {
                    match state.nav_drag {
                        Some(NavKind::Pan) => {
                            state.view.pan += resp.drag_delta();
                        }
                        Some(NavKind::Rotate) => {
                            let dx = resp.drag_delta().x;
                            if dx.abs() > 0.0 {
                                // Anchor rotation on the viewport center, so the
                                // doc point in the middle of the window holds
                                // still. Without the correction the pivot is the
                                // *document* center — invisible at fit zoom, but
                                // it swings the canvas off-screen once you are
                                // zoomed in and panned away from it.
                                let anchor = canvas_rect.center();
                                let before =
                                    Xform::new(state, canvas_rect).screen_to_doc(anchor);
                                state.view.rotation += dx * 0.01;
                                let after =
                                    Xform::new(state, canvas_rect).doc_to_screen(before.0, before.1);
                                state.view.pan += anchor - after;
                            }
                        }
                        Some(NavKind::Zoom) => {
                            let dy = resp.drag_delta().y;
                            if dy.abs() > 0.0 {
                                // Anchor zoom on the pointer: keep the doc point
                                // under the cursor fixed while the scale changes.
                                let cursor = resp
                                    .interact_pointer_pos()
                                    .unwrap_or_else(|| canvas_rect.center());
                                zoom_view_at(state, canvas_rect, cursor, (-dy * 0.01).exp());
                            }
                        }
                        None if state.button_drag.is_some() => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.button_drag_to(pos);
                            }
                        }
                        None if state.sym_drag.is_some() => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                let (x, y) = canvas_to_doc(pos);
                                state.sym_drag_to([x, y]);
                            }
                        }
                        None if state.cam_drag.is_some() => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.camera_frame_move(canvas_to_doc(pos));
                            }
                        }
                        None if state.cam_box.is_some() => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.camera_box_move(canvas_to_doc(pos));
                                // The box was painted before this step of it:
                                // show it now, not on the pen's next move.
                                ctx.request_repaint();
                            }
                        }
                        None if state.tool == ActiveTool::Perspective => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                let (x, y) = canvas_to_doc(pos);
                                state.perspective_move([x, y]);
                            }
                        }
                        None if state.tool == ActiveTool::Lasso => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.select_move(canvas_to_doc(pos));
                                // In screen points, as the Fill drag counts.
                                state.wand_drag_to(pos);
                            }
                        }
                        None if lasso_fill => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.fill_lasso_move(canvas_to_doc(pos));
                            }
                        }
                        // Screen points, not canvas: a drag step is the same
                        // length of pen travel at any zoom.
                        None if state.fill_dragging() => {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                state.fill_drag_to(pos);
                            }
                        }
                        // The press frame: `pointer_down` has just started
                        // the stroke at the newest packet, and this frame's
                        // other packets lie at or behind it. Feeding them
                        // too would double the line back on itself.
                        None if resp.drag_started() => {}
                        None => {
                            let t = ui.input(|i| i.time as f32);
                            let pointer = resp.interact_pointer_pos();
                            let frame = if state.stroke_from_pen {
                                let ppp = ui.ctx().pixels_per_point();
                                pen_stroke_points(state, ppp, pointer)
                            } else {
                                PenFrame::Untrusted
                            };
                            let samples =
                                stroke_frame_samples(&mut state.stroke_from_pen, frame, pointer);
                            for (pos, packet) in samples {
                                let doc = snapped(state, canvas_to_doc(pos));
                                let (cx, cy) = doc_to_active_cell(state, doc);
                                let s = stroke_sample(state, cx, cy, t, packet);
                                state.pointer_move(s);
                            }
                        }
                    }
                }
            }
            if resp.drag_stopped() {
                if !state.drag_inert {
                    finish_canvas_drag(state);
                }
                state.hold_latch = None;
                state.drag_inert = false;
            }
            // A warp's dabs from this frame's pen samples, resampled at once.
            state.flush_liquify();
            // And a stroke's ink from them, sent now so it shows this frame,
            // its tail with it, rather than a frame behind the pen.
            state.stream_stroke(ctx);
            if let Some(tail) = live_tail(state, canvas_rect) {
                ui.painter_at(canvas_rect).set(tail_slot, tail);
            }
            // A double-click closes a polygon, selection or fill, when both
            // its presses landed on one spot: its second press has put a
            // corner on top of the first. A double-click soon after the last
            // corner's tap counts as a triple.
            let double = ui.input(|i| {
                let p = egui::PointerButton::Primary;
                i.pointer.button_double_clicked(p) || i.pointer.button_triple_clicked(p)
            });
            // On the axis's centre dot: back to the canvas centre, upright.
            let on_dot = double
                && resp
                    .hover_pos()
                    .is_some_and(|p| symmetry_grab_at(state, canvas_rect, p) == Some(SymGrab::Move));
            if on_dot {
                state.reset_symmetry_axis();
            } else if double && resp.hovered() {
                if state.polygon_active() {
                    state.polygon_double_click();
                } else if state.fill_polygon_active() {
                    state.fill_lasso_double_click();
                }
            }

            // Tool cursor preview — only while drawing (not during nav gestures),
            // when the pointer is over the canvas and not over a floating panel.
            // A tool adjust holds the brush ring where the press landed, so the
            // size can be judged against the drawing under it; the swatch pie
            // shows the pointer instead.
            // Over a pie the pen picks from the ring, so no brush ring.
            let pie = state.pie.is_some() || state.button_drag.is_some_and(|d| d.kind == ButtonDrag::SwatchPie);
            // Draw camera mode draws no stroke, so it shows no brush.
            let boxing = state.camera_box && state.button_drag.is_none();
            // A layer that can't be drawn on: no brush, and a tag saying why.
            // A gesture in hand has its own pointer, and camera edit mode
            // takes hold of the frame whatever the layer.
            let over = resp.hovered() || resp.dragged();
            let drawing = state.nav_drag.is_none() && state.button_drag.is_none() && !pie && !state.camera_edit;
            let refused = if over && drawing { state.paint_refusal() } else { None };
            let on_handle = !resp.dragged()
                && resp.hover_pos().is_some_and(|p| symmetry_grab_at(state, canvas_rect, p).is_some());
            if state.sym_drag.is_some() {
                ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
            } else if on_handle && state.nav_drag.is_none() {
                ctx.set_cursor_icon(egui::CursorIcon::Grab);
            } else if boxing && state.nav_drag.is_none() && (resp.hovered() || resp.dragged()) {
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
            } else if state.layer_pick && state.nav_drag.is_none() && resp.hovered() {
                // No brush: a press picks a layer. The tag names the one it
                // would pick.
                ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
                if let Some(pos) = resp.hover_pos() {
                    let text = state
                        .layer_pick_label(canvas_to_doc(pos))
                        .unwrap_or_else(|| "No layer here".to_owned());
                    draw_readout(&ui.painter_at(canvas_rect), pos, text);
                }
            } else if let Some(why) = refused {
                ctx.set_cursor_icon(egui::CursorIcon::NotAllowed);
                if let Some(pos) = resp.hover_pos().or_else(|| resp.interact_pointer_pos()) {
                    draw_readout(&ui.painter_at(canvas_rect), pos, why);
                }
            } else if state.nav_drag.is_none() && !pie && (resp.hovered() || resp.dragged()) {
                let pos = resp.hover_pos().or_else(|| resp.interact_pointer_pos());
                if let Some(pos) = pos {
                    if canvas_rect.contains(pos) {
                        let ring = match state.button_drag {
                            Some(d) if d.kind == ButtonDrag::ToolAdjust => d.anchor,
                            _ => pos,
                        };
                        draw_tool_cursor(state, ui, canvas_rect, ring);
                        if let Some(text) = state.button_drag_readout().or_else(|| state.grid_drag_readout()) {
                            draw_readout(&ui.painter_at(canvas_rect), pos, text);
                        }
                        ctx.set_cursor_icon(egui::CursorIcon::None);
                    }
                }
            }
            if let Some(d) = state.button_drag.filter(|d| d.kind == ButtonDrag::SwatchPie) {
                let (colors, cap) = state.pie_colors();
                draw_swatch_pie(ctx, &colors, cap, &d, state.brush.color);
            }
            } // end: if !state.screen_pick
        });

    // After the canvas, so a pie a button press opened draws the same frame.
    pie_menu(state, ctx);

    // Live screen colour-pick: sample the pixel under the cursor each frame and
    // commit on tap. Drawn last so the loupe sits above the canvas.
    screen_pick_live(state, ctx);
}

/// Drive live screen-pick mode: read the pixel under the OS cursor straight
/// from the screen, show a swatch/hex loupe at the cursor, and commit the
/// colour on the next tap. Escape cancels.
///
/// Because the sample comes from the OS framebuffer, this picks whatever is
/// literally on screen — the canvas and its backdrop as currently configured,
/// or whatever sits behind the window wherever the backdrop is transparent.
/// Pick mode never changes the backdrop to make that happen.
fn screen_pick_live(state: &mut AppState, ctx: &egui::Context) {
    if !state.screen_pick {
        return;
    }
    ctx.set_cursor_icon(egui::CursorIcon::Crosshair);
    ctx.request_repaint(); // keep sampling live

    if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        state.end_screen_pick();
        return;
    }

    let (down, pressed) = ctx.input(|i| {
        (
            i.pointer.primary_down(),
            i.pointer.primary_pressed(),
        )
    });

    // Consume the press that opened the mode (e.g. clicking the toolbar button):
    // a tap only commits once the pointer has been released at least once.
    if state.screen_pick_arm && !down {
        state.screen_pick_arm = false;
    }

    // Don't sample/commit when the pointer is over a floating panel (toolbar
    // etc.) — a click there is aimed at the widget, not at a colour. NOTE: can't use
    // `is_pointer_over_area()` here: the canvas allocates its whole rect as a
    // widget, so that returns true over the canvas too. Check the layer instead
    // — the canvas is `Order::Background`, floating panels are `Order::Middle`.
    let over_ui = ctx
        .input(|i| i.pointer.interact_pos())
        .and_then(|p| ctx.layer_id_at(p))
        .map_or(false, |l| l.order != egui::Order::Background);

    // Live region capture around the OS cursor: the centre pixel is the colour,
    // the whole region is the zoom-loupe preview. HALF is in screen pixels.
    const HALF: i32 = 12; // 25x25 px sampled around the cursor
    let region = crate::input::screen_pixel::cursor_pos()
        .and_then(|(x, y)| crate::input::screen_pixel::capture_region(x, y, HALF));
    let color = region.as_ref().map(|r| r.center());

    // Refresh the loupe texture (kept on AppState so it outlives this frame).
    if let Some(r) = &region {
        let img = crate::app::premultiplied_image([r.w as usize, r.h as usize], &r.buf);
        if let Some(t) = &mut state.screen_pick_tex {
            t.set(img, egui::TextureOptions::NEAREST);
        } else {
            state.screen_pick_tex =
                Some(ctx.load_texture("screen_pick_loupe", img, egui::TextureOptions::NEAREST));
        }
    }

    if !over_ui {
        if let Some(pos) = ctx.input(|i| i.pointer.hover_pos()) {
            draw_screen_pick_loupe(ctx, pos, state.screen_pick_tex.as_ref(), color, HALF);
        }
    }
    screen_pick_banner(ctx);

    if let Some(col) = color {
        if !state.screen_pick_arm && pressed && !over_ui {
            state.commit_screen_pick(col);
        }
    }
}

/// Small top-centre hint shown while screen-pick mode is active.
fn screen_pick_banner(ctx: &egui::Context) {
    let scr = ctx.screen_rect();
    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("screen_pick_banner"));
    let painter = ctx.layer_painter(layer);
    let center = egui::pos2(scr.center().x, scr.min.y + 22.0);
    let text = "Pick colour — click to sample · Esc to cancel";
    let galley = painter.layout_no_wrap(
        text.to_string(),
        egui::FontId::proportional(13.0),
        Color32::WHITE,
    );
    let pad = Vec2::new(12.0, 6.0);
    let rect = Rect::from_center_size(center, galley.size() + pad * 2.0);
    painter.rect_filled(rect, 6.0, theme::premul(10, 11, 14, 230));
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, Color32::from_gray(80)));
    painter.galley(rect.min + pad, galley, Color32::WHITE);
}

/// PowerToys-style zoom loupe: the captured region magnified, the centre pixel
/// outlined, plus a hex readout. Offset from the cursor so it never covers (or
/// gets captured into) the pixel being sampled.
fn draw_screen_pick_loupe(
    ctx: &egui::Context,
    cursor: egui::Pos2,
    tex: Option<&egui::TextureHandle>,
    color: Option<[u8; 4]>,
    half: i32,
) {
    let side = (half * 2 + 1) as f32;
    let size = 144.0_f32;
    let scr = ctx.screen_rect();

    // Place clear of the captured region so the loupe isn't grabbed into it.
    let mut min = cursor + Vec2::new(34.0, 34.0);
    if min.x + size > scr.max.x {
        min.x = cursor.x - 34.0 - size;
    }
    if min.y + size + 28.0 > scr.max.y {
        min.y = cursor.y - 34.0 - size - 28.0;
    }
    let rect = Rect::from_min_size(min, Vec2::splat(size));

    let layer = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("screen_pick_loupe"));
    let painter = ctx.layer_painter(layer);

    painter.rect_filled(rect, 6.0, theme::premul(10, 11, 14, 235));
    if let Some(t) = tex {
        painter.image(
            t.id(),
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    }
    // Outline the centre pixel (the one being sampled).
    let cell = size / side;
    let cpix = Rect::from_center_size(rect.center(), Vec2::splat(cell));
    painter.rect_stroke(cpix, 0.0, Stroke::new(1.5, Color32::BLACK));
    painter.rect_stroke(cpix, 0.0, Stroke::new(0.5, Color32::WHITE));
    painter.rect_stroke(rect, 6.0, Stroke::new(1.0, Color32::from_gray(90)));

    // HSL readout + swatch below the loupe.
    let (swatch, label) = match color {
        Some(c) => (Color32::from_rgb(c[0], c[1], c[2]), fmt_rgb([c[0], c[1], c[2]])),
        None => (Color32::from_gray(40), "—".to_string()),
    };
    let galley = painter.layout_no_wrap(label, egui::FontId::monospace(13.0), Color32::WHITE);
    // `hsl(360, 100%, 100%)` is wider than the loupe, so the bar grows to fit.
    // It grows away from the cursor, so it stays out of the sampled region.
    let bar_w = size.max(galley.size().x + 32.0);
    let bar_x = if rect.min.x < cursor.x { rect.max.x - bar_w } else { rect.min.x };
    let bar = Rect::from_min_size(egui::pos2(bar_x, rect.max.y + 4.0), Vec2::new(bar_w, 22.0));
    painter.rect_filled(bar, 4.0, theme::premul(10, 11, 14, 235));
    let sw = Rect::from_min_size(bar.min + Vec2::new(5.0, 4.0), Vec2::splat(14.0));
    painter.rect_filled(sw, 2.0, swatch);
    painter.rect_stroke(sw, 2.0, Stroke::new(1.0, Color32::from_gray(90)));
    painter.galley(bar.min + Vec2::new(26.0, 3.0), galley, Color32::WHITE);
}

/// Where the Color mix panel first opens: level with the Brush panel, whose
/// wheel it goes with, a padding to its right — or to its left, for one kept
/// at the right of the window. Under the top bar while the Brush panel is
/// closed.
fn beside_brush(state: &AppState, ctx: &egui::Context, e: PanelEdges) -> [f32; 2] {
    // Its frame and title bar over and above what is in it, near enough.
    const W: f32 = color_mix::OPEN_W + 20.0;
    const H: f32 = color_mix::OPEN_H + 52.0;
    let laid = |id| {
        egui::AreaState::load(ctx, panel_area(state, id))
            .filter(|s| s.size.is_some() && state.panel_shown(id))
            .map(|s| s.rect())
    };
    let Some(brush) = laid(PanelId::Brush) else {
        return [e.pad + 260.0, e.bar.map_or(48.0, |b| b.bottom() + e.pad)];
    };
    let right = brush.right() + e.pad;
    let x = if right + W <= e.screen.right() - e.pad { right } else { (brush.left() - e.pad - W).max(e.pad) };
    // Over the Timeline when it would run into it — where that will be once
    // it is held inside the window, which a new one isn't on its first frame.
    let floor = laid(PanelId::Timeline)
        .filter(|t| t.x_range().intersects(egui::Rangef::new(x, x + W)) && t.top() > brush.top())
        .map_or(e.screen.bottom(), |t| t.top().min(e.screen.bottom() - e.pad - t.height()));
    let y = brush.top().min(floor - e.pad - H).max(e.pad);
    // That high, it can be level with the Tools panel, which is wider than
    // the Brush panel under it: then beside that one.
    let at = Rect::from_min_size(egui::pos2(x, y), egui::vec2(W, H));
    let x = laid(PanelId::Tools).filter(|t| t.intersects(at)).map_or(x, |t| t.right() + e.pad);
    [x, y]
}

/// Icon + title for a panel.
fn panel_meta(id: PanelId) -> (&'static str, &'static str) {
    match id {
        PanelId::Tools => (ic::TOOLBOX, "Tools"),
        PanelId::Brush => (ic::PAINT_BRUSH, "Brush"),
        PanelId::Layers => (ic::STACK, "Layers"),
        PanelId::Onion => (ic::CIRCLES_THREE, "Onion"),
        PanelId::Xsheet => (ic::TABLE, "X-sheet"),
        PanelId::Timeline => (ic::FILM_STRIP, "Timeline"),
        PanelId::Camera => (ic::VIDEO_CAMERA, "Camera"),
        PanelId::Mix => (ic::GRID_NINE, "Color mix"),
        PanelId::Color => (ic::PALETTE, "Color"),
    }
}

/// The mouse wheel over the canvas, the Timeline or the mini timeline, doing
/// what the wheel map in Settings holds for the modifiers down
/// ([`ShortcutMap::wheel_action`](crate::input::shortcuts::ShortcutMap::wheel_action)).
///
/// Reads the raw `MouseWheel` events rather than `smooth_scroll_delta`: a mouse
/// reports whole `Line`s (one per notch), which maps to one step with no
/// threshold guessing, while `smooth_scroll_delta` has already been eaten by
/// whichever `ScrollArea` the pointer sits over. The raw events survive that
/// consumption, so the layer test below is what stops us double-handling a
/// scroll meant for a panel's own list.
fn wheel_map(state: &mut AppState, ctx: &egui::Context) {
    use crate::input::shortcuts::WheelAction;
    // Mid-stroke or mid-nav-drag the frame must not move: the stroke is writing
    // into the cell resolved for the frame it started on.
    if state.stroke.is_some() || state.nav_drag.is_some() {
        return;
    }

    // Which surface is under the pointer? Same trick as the colour-pick guard
    // above: the canvas is `Order::Background`, floating panels are `Middle`,
    // so a layer id identifies the window. Only the canvas and the two timeline
    // windows take the wheel — everything else keeps scrolling normally.
    let Some(pointer) = ctx.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    let Some(layer) = ctx.layer_id_at(pointer) else {
        return;
    };
    let over_canvas = layer.order == egui::Order::Background;
    let over_timeline = layer.id == panel_area(state, PanelId::Timeline);
    if !(over_canvas || over_timeline || layer.id == egui::Id::new("mini_timeline")) {
        return;
    }
    let mods = ctx.input(|i| i.modifiers);
    let action = state.shortcuts.wheel_action(mods);
    // The tracks zoom and pan themselves (`tracks::wheel`), and the wheel
    // over the layer names scrolls the rows.
    if over_timeline {
        let on_names = crate::ui::tracks::header_rect(ctx).is_some_and(|r| r.contains(pointer));
        if on_names || matches!(action, WheelAction::Zoom | WheelAction::PanTimeline) {
            return;
        }
    }

    // The vertical axis. Horizontal (a sideways trackpad swipe) is left for
    // the tracks to pan with — except under Shift, which a Mac reports as a
    // sideways scroll of the wheel itself.
    let (lines, points) = ctx.input(|i| {
        let mut lines = 0.0_f32;
        let mut points = 0.0_f32;
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = e {
                let d = if mods.shift { delta.y + delta.x } else { delta.y };
                match unit {
                    egui::MouseWheelUnit::Line => lines += d,
                    egui::MouseWheelUnit::Point => points += d,
                    egui::MouseWheelUnit::Page => lines += d,
                }
            }
        }
        (lines, points)
    });

    // Trackpads report points, and one flick is many tiny events — bank them
    // until they add up to a notch. A direction change drops the bank so the
    // reversal is felt immediately instead of paying off the old debt first.
    let mut notches = lines;
    if points != 0.0 {
        if state.wheel_scrub_accum != 0.0 && points.signum() != state.wheel_scrub_accum.signum() {
            state.wheel_scrub_accum = 0.0;
        }
        state.wheel_scrub_accum += points;
        let whole = (state.wheel_scrub_accum / POINTS_PER_SCRUB_NOTCH).trunc();
        state.wheel_scrub_accum -= whole * POINTS_PER_SCRUB_NOTCH;
        notches += whole;
    }
    if notches == 0.0 {
        return;
    }
    // Positive is wheel *up*.
    let n = notches.abs() as usize;
    let up = notches > 0.0;

    match action {
        WheelAction::Frames | WheelAction::Drawings => {
            // Down advances the timeline by default.
            let forward = up == state.invert_timeline_scroll;
            // Playback rewrites `current_frame` every tick, so a scrub during
            // playback would be invisible. Stop it, as a pointer-down on the
            // canvas already does.
            state.playback.stop();
            if action == WheelAction::Frames {
                let dir = if forward { 1 } else { -1 };
                let delta = dir * n as isize * state.frame_step_delta();
                state.project.step(delta, state.loop_timeline);
            } else {
                // Key to key, clamped like Shift+A / Shift+S.
                for _ in 0..n {
                    let to = if forward {
                        state.project.next_key_frame()
                    } else {
                        state.project.prev_key_frame()
                    };
                    let Some(f) = to else { break };
                    state.project.goto(f);
                }
            }
        }
        WheelAction::Zoom => {
            if over_canvas && state.canvas_rect.is_positive() {
                let rect = state.canvas_rect;
                zoom_view_at(state, rect, pointer, WHEEL_ZOOM_STEP.powf(notches));
            }
        }
        WheelAction::BrushSize => {
            let a = if up { Action::SizeUp } else { Action::SizeDown };
            for _ in 0..n {
                state.dispatch(a);
            }
        }
        WheelAction::Layers => {
            let a = if up { Action::LayerSelectAbove } else { Action::LayerSelectBelow };
            for _ in 0..n {
                state.dispatch(a);
            }
        }
        // Panning is the tracks' own, above.
        WheelAction::PanTimeline | WheelAction::Nothing => {}
    }
}

/// View zoom per wheel notch.
const WHEEL_ZOOM_STEP: f32 = 1.15;

/// Scale the view by `factor` about the screen point `at`, keeping the doc
/// point under it where it is.
fn zoom_view_at(state: &mut AppState, canvas_rect: Rect, at: egui::Pos2, factor: f32) {
    let before = Xform::new(state, canvas_rect).screen_to_doc(at);
    state.view.zoom = (state.view.zoom * factor).clamp(0.05, 64.0);
    let after = Xform::new(state, canvas_rect).doc_to_screen(before.0, before.1);
    state.view.pan += at - after;
}

/// Trackpad scroll (in points) that counts as one wheel notch.
const POINTS_PER_SCRUB_NOTCH: f32 = 24.0;

/// Stable egui Id for a panel window. Without this the Id is hashed from the
/// window's title — which embeds a phosphor glyph — so bumping the icon font or
/// editing a title in `panel_meta` would silently orphan every saved position.
fn panel_key(id: PanelId) -> &'static str {
    match id {
        PanelId::Tools => "panel_tools",
        PanelId::Brush => "panel_brush",
        PanelId::Layers => "panel_layers",
        PanelId::Onion => "panel_onion",
        PanelId::Xsheet => "panel_xsheet",
        PanelId::Timeline => "panel_timeline",
        PanelId::Camera => "panel_camera",
        PanelId::Mix => "panel_mix",
        PanelId::Color => "panel_color",
    }
}

/// Draw a panel's body.
fn panel_content(state: &mut AppState, ctx: &egui::Context, ui: &mut egui::Ui, id: PanelId) {
    match id {
        PanelId::Tools => tools_content(state, ui),
        PanelId::Brush | PanelId::Color => brush_content(state, ui),
        PanelId::Layers => layers_content(state, ui),
        PanelId::Onion => onion_content(state, ui),
        PanelId::Xsheet => xsheet_content(state, ui),
        PanelId::Timeline => timeline_content(state, ctx, ui),
        PanelId::Camera => camera_content(state, ui),
        PanelId::Mix => color_mix::color_mix_panel(state, ui, title_bar_shortfall(ctx, id)),
    }
}

/// The Layers panel's starting height, in points: its two toolbars, the
/// blend mode and opacity rows, three rows of list and the folded sections
/// under it.
const LAYERS_DEFAULT_H: f32 = 531.0;

/// The X-sheet panel's starting height, in points: its toolbar and about
/// ten frames of sheet, what the sheet's old 260-point cap came to.
const XSHEET_DEFAULT_H: f32 = 330.0;

/// The Onion panel's starting height, in points: the strip with its bars
/// at their shortest, the settings under it and the pin controls.
const ONION_DEFAULT_H: f32 = 210.0;

/// The Brush panel's starting height, in points: its wheel, which takes
/// whatever height the rest leaves, at the size it opened at before it did.
const BRUSH_DEFAULT_H: f32 = 366.0;

/// The Tools panel's height as it first opens, on the pencil: where the
/// Brush panel under it starts.
const TOOLS_START_H: f32 = 248.0;

/// The widest the Tools panel goes, inside its frame.
const TOOLS_MAX_W: f32 = 560.0;

/// The Timeline's width as it first opens, its toolbar's: what centres it.
const TIMELINE_START_W: f32 = 718.0;

/// How near, in points, a panel let go by an edge has to be to settle at
/// the padding from it.
const PANEL_SNAP_PX: f32 = 20.0;

/// How far the panels' padding moves in a frame on its way to a new one.
/// Small enough that a panel a padding from another one moved by it is
/// still in snapping reach of it the next frame.
const PADDING_STEP: u8 = 4;

/// What the panels keep to: `pad` in from the window's edges, and as far
/// under the top bar.
#[derive(Clone, Copy, Debug)]
struct PanelEdges {
    screen: Rect,
    pad: f32,
    /// The padding before it changed this frame: panels it held against
    /// the window's edges move to the new one.
    was: Option<f32>,
    /// The top bar. A panel under it keeps `pad` below it.
    bar: Option<Rect>,
}

/// Where a panel at `rect` settles against the padding, if it moves. On
/// each axis a place within [`PANEL_SNAP_PX`] pulls it there: a padding in
/// from the window's edge, a padding from the side of another panel
/// (`others`) level with it — overlapping it a little, too — or, for one
/// held at the padding before it changed, the new padding. The top bar is
/// the top edge for a panel under it, and one overlapping the bar goes
/// below it. Nothing pulls a panel out of the padded window, or one too big
/// for it.
///
/// The window's edges win over other panels, and among panels hanging
/// wins over resting: under a panel before over one, right of a panel
/// before left of one. So a stack closes up under a panel that shrinks,
/// rather than each panel in it holding the one above where it was.
fn padded_pos(rect: Rect, e: PanelEdges, others: &[Rect]) -> Option<egui::Pos2> {
    let (s, pad) = (e.screen, e.pad);
    let moved = e.was.map(|w| pad - w);
    // `(place, where the padding before had it, rank)`: one it held goes
    // with it; otherwise one in reach, lowest rank, then the nearest.
    let pick = |at: f32, places: &[(f32, Option<f32>, u8)]| {
        places
            .iter()
            .find(|(_, before, _)| before.is_some_and(|b| (at - b).abs() <= 1.0))
            .map(|&(p, _, _)| p)
            .or_else(|| {
                places
                    .iter()
                    .filter(|&&(p, _, _)| (at - p).abs() <= PANEL_SNAP_PX)
                    .min_by(|a, b| (a.2, (at - a.0).abs()).partial_cmp(&(b.2, (at - b.0).abs())).unwrap())
                    .map(|&(p, _, _)| p)
            })
    };
    const EDGE: u8 = 0;
    const HANG: u8 = 1;
    const REST: u8 = 2;
    let mut pos = rect.min;
    let (w, h) = (rect.width(), rect.height());
    let (fits_x, fits_y) = (w <= s.width() - 2.0 * pad, h <= s.height() - 2.0 * pad);
    let (left, right) = (s.left() + pad, s.right() - pad - w);
    let mut xs = Vec::new();
    if fits_x {
        xs.push((left, moved.map(|d| left - d), EDGE));
        xs.push((right, moved.map(|d| right + d), EDGE));
        for o in others.iter().filter(|o| o.y_range().intersects(rect.y_range())) {
            for (p, rank) in [(o.right() + pad, HANG), (o.left() - pad - w, REST)] {
                if (left..=right).contains(&p) {
                    xs.push((p, None, rank));
                }
            }
        }
    }
    if let Some(x) = pick(rect.left(), &xs) {
        pos.x = x;
    }
    let x_range = egui::Rangef::new(pos.x, pos.x + w);
    let bar = e.bar.filter(|b| b.x_range().intersects(x_range));
    // The bar sits at the padding too, so it moves with it.
    let top = bar.map_or(s.top() + pad, |b| b.bottom() + pad);
    let bottom = s.bottom() - pad - h;
    let mut ys = Vec::new();
    if fits_y {
        ys.push((top, moved.map(|d| bar.map_or(top - d, |_| top - 2.0 * d)), EDGE));
        ys.push((bottom, moved.map(|d| bottom + d), EDGE));
        for o in others.iter().filter(|o| o.x_range().intersects(x_range)) {
            for (p, rank) in [(o.bottom() + pad, HANG), (o.top() - pad - h, REST)] {
                if (top..=bottom).contains(&p) {
                    ys.push((p, None, rank));
                }
            }
        }
    }
    match pick(rect.top(), &ys) {
        Some(y) => pos.y = y,
        None if fits_y && bar.is_some() && rect.top() < top => pos.y = top,
        None => {}
    }
    ((pos - rect.min).length() > 0.5).then_some(pos)
}

/// Render a panel as a draggable floating window.
///
/// `resized` carries the previous viewport rect on frames where the window
/// changed size; the panel is then re-stuck to its nearest edge. With
/// `edges`, the panel keeps the padding from the window's edges: it can't
/// be dragged nearer, and settles at the padding once let go near one.
#[allow(clippy::too_many_arguments)]
fn panel_window(
    state: &mut AppState,
    ctx: &egui::Context,
    id: PanelId,
    default_pos: [f32; 2],
    width: f32,
    open: bool,
    resized: Option<Rect>,
    edges: Option<PanelEdges>,
) {
    if !state.panel_shown(id) {
        return;
    }
    let (icon, label) = panel_meta(id);
    let title = theme::icon_text(icon, label);
    let area = panel_area(state, id);
    // egui's title bar still lays the panel out, moves it and folds it on a
    // double-click; `panel_header` draws over it. The title it measures is
    // the one every size helper here works from, drawn clear.
    let clear_title = egui::RichText::new(title.as_str()).color(Color32::TRANSPARENT);
    let mut window = egui::Window::new(clear_title)
        .id(area)
        .default_pos(default_pos)
        .default_width(width)
        .default_open(open)
        .resizable(true)
        .collapsible(true)
        .frame(floating_frame());
    if let Some(old) = resized {
        if let Some(pos) = resticked_pos(ctx, area, old, ctx.screen_rect()) {
            window = window.current_pos(pos);
        }
    }
    let laid = egui::AreaState::load(ctx, area).filter(|s| s.size.is_some()).map(|s| s.rect());
    if let (None, Some(e)) = (resized, edges) {
        // Not mid-drag: a panel settles once it is let go. A new padding
        // moves the panels it held at once, though, even while its value
        // is being dragged.
        let settled = e.was.is_some() || ctx.input(|i| !i.pointer.any_down());
        if let Some(r) = laid.filter(|_| settled) {
            let others: Vec<Rect> = PanelId::ALL
                .into_iter()
                .filter(|&p| p != id && state.panel_shown(p))
                .filter_map(|p| egui::AreaState::load(ctx, panel_area(state, p)))
                .filter(|s| s.size.is_some())
                .map(|s| s.rect())
                .collect();
            if let Some(pos) = padded_pos(r, e, &others) {
                window = window.current_pos(pos);
            }
        }
    }
    if let Some(e) = edges {
        // Not on its first frame: egui lays a new window out at a stand-in
        // size, and holding that inside would shove a right-hand panel in.
        window = match laid {
            Some(_) => window.constrain_to(e.screen.shrink(e.pad)),
            None => window.constrain(false),
        };
    }
    // The layer list, the sheet and the mix's grid fill whatever height their
    // panel has, so those panels need one to start at.
    let start_h = match id {
        PanelId::Layers => Some(LAYERS_DEFAULT_H),
        PanelId::Xsheet => Some(XSHEET_DEFAULT_H),
        PanelId::Onion => Some(ONION_DEFAULT_H),
        PanelId::Mix => Some(color_mix::OPEN_H),
        PanelId::Brush => Some(BRUSH_DEFAULT_H),
        _ => None,
    };
    if let Some(h) = start_h {
        window = window.default_height(h);
    }
    let mut resizing = Resizing::new(area, &title);
    // Tools' sliders fill its width, so a width it once grew to for any
    // reason it would keep for good: held to a sane one, which also brings
    // a panel stretched before back.
    if id == PanelId::Tools {
        resizing.max_w = Some(TOOLS_MAX_W);
    }
    // The toolbar row can't wrap, so it is the timeline's narrowest: without
    // this a drag could pull the panel under it until the drag ends.
    if id == PanelId::Timeline {
        resizing.min_w = ctx.data(|d| d.get_temp::<f32>(timeline_bar_id()));
    }
    resizing.bounds = laid.and(edges).map(|e| e.screen.shrink(e.pad));
    window.show_resizing(ctx, resizing, |ui| {
        drag_by_title_only(ui);
        panel_content(state, ctx, ui, id)
    });
    if panel_header(ctx, area, icon, label, &title, open) {
        state.set_panel_shown(id, false);
    }
}

/// A panel's title bar, drawn over egui's: the title as a tab on the left,
/// fold and close on the right. Returns whether close was clicked.
///
/// egui's own bar is still there underneath, so its sizes and the helpers
/// that work from them (`title_budget`, [`title_bar_width`]) hold, and a
/// drag on the bar still moves the panel. Drawn on the panel's own layer
/// after it, so its buttons are hit before egui's.
fn panel_header(ctx: &egui::Context, area: egui::Id, icon: &str, label: &str, title: &str, default_open: bool) -> bool {
    let Some(outer) = egui::AreaState::load(ctx, area).filter(|s| s.size.is_some()).map(|s| s.rect()) else {
        return false;
    };
    let collapsing_id = area.with("collapsing");
    let mut fold = egui::collapsing_header::CollapsingState::load_with_default_open(ctx, collapsing_id, default_open);
    let open = fold.is_open();
    // Open, egui's bar is its title's height and the content starts under
    // it. Folded, the window is egui's title row, which is at least a
    // widget tall: the bar fills it, so the tab sits in its middle.
    let m = floating_frame().inner_margin;
    let title_h = title_budget(ctx, title);
    let row_h = if open { title_h } else { title_h.max(ctx.style().spacing.interact_size.y) };
    let bar_h = (row_h + m.top + m.bottom).min(outer.height());
    let bar = Rect::from_min_size(outer.min, egui::vec2(outer.width(), bar_h));
    let layer = egui::LayerId::new(egui::Order::Middle, area);
    let mut ui = egui::Ui::new(ctx.clone(), layer, area.with("header"), egui::UiBuilder::new().max_rect(bar));
    let painter = ui.painter().clone();

    // The bar, inside the frame's outline: folded, it is the whole panel.
    let r = theme::WINDOW_ROUNDING - 1.0;
    let rounding = if open { egui::Rounding { nw: r, ne: r, sw: 0.0, se: 0.0 } } else { egui::Rounding::same(r) };
    let inner = Rect::from_min_max(bar.min + egui::vec2(1.0, 1.0), egui::pos2(bar.max.x - 1.0, bar.max.y - if open { 0.0 } else { 1.0 }));
    painter.rect_filled(inner, rounding, theme::well());
    if open {
        painter.hline(bar.x_range(), bar.bottom(), Stroke::new(1.0, theme::stroke_thin()));
    }

    // The title as a tab. It takes clicks, so egui's fold arrow under it
    // never does; a double-click folds, as egui's own bar would.
    let font = egui::FontId::proportional(11.5);
    let icon_font = egui::FontId::proportional(12.5);
    let text = if open { theme::text() } else { theme::text_muted() };
    let icon_g = ctx.fonts(|f| f.layout_no_wrap(icon.to_owned(), icon_font, text));
    let label_g = ctx.fonts(|f| f.layout_no_wrap(label.to_owned(), font, text));
    const PAD: f32 = 8.0;
    const GAP: f32 = 6.0;
    const BUTTON: f32 = 20.0;
    let room = (bar.width() - 2.0 * BUTTON - 3.0 * 6.0).max(0.0);
    let tab_w = (PAD + icon_g.size().x + GAP + label_g.size().x + PAD).min(room);
    let tab = Rect::from_center_size(
        egui::pos2(bar.left() + 6.0 + tab_w / 2.0, bar.center().y),
        egui::vec2(tab_w, 20.0),
    );
    let tab_resp = ui.interact(tab, area.with("header_tab"), Sense::click());
    if open {
        painter.rect(tab, 4.0, theme::bg_inactive(), Stroke::new(1.0, theme::stroke_thin()));
    }
    let clip = painter.with_clip_rect(tab.shrink2(egui::vec2(PAD - 2.0, 0.0)));
    let x = tab.left() + PAD;
    clip.galley(egui::pos2(x, tab.center().y - icon_g.size().y / 2.0), icon_g.clone(), text);
    let lx = x + icon_g.size().x + GAP;
    clip.galley(egui::pos2(lx, tab.center().y - label_g.size().y / 2.0), label_g, text);

    // Close, and fold beside it.
    let button = |ui: &mut egui::Ui, at: f32, id: &str, icon: &str, tip: &str| {
        let rect = Rect::from_center_size(egui::pos2(at, bar.center().y), egui::vec2(BUTTON, BUTTON));
        let resp = ui.interact(rect, area.with(id), Sense::click());
        if resp.hovered() {
            painter.rect_filled(rect, 4.0, theme::bg_hover());
        }
        let color = if resp.hovered() { theme::text() } else { theme::text_muted() };
        painter.text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(13.0), color);
        resp.on_hover_text(tip).clicked()
    };
    let close_x = bar.right() - 6.0 - BUTTON / 2.0;
    let closed = button(&mut ui, close_x, "header_close", ic::X, "Close. Open it again from the Panels menu.");
    let (fold_icon, fold_tip) = if open { (ic::CARET_DOWN, "Fold") } else { (ic::CARET_RIGHT, "Unfold") };
    let folded = button(&mut ui, close_x - BUTTON - 2.0, "header_fold", fold_icon, fold_tip);
    if folded || tab_resp.double_clicked() {
        fold.set_open(!open);
        fold.store(ctx);
    }
    closed
}

/// The egui id a panel's window is kept under: its key, plus the layout
/// generation once Reset panel layout has been used.
fn panel_area(state: &AppState, id: PanelId) -> egui::Id {
    let key = egui::Id::new(panel_key(id));
    match state.panel_layout_gen {
        0 => key,
        g => key.with(g),
    }
}

/// Make a window move by its title bar only.
///
/// egui moves a window on a drag anywhere no widget claims — the margins, the
/// gap between two sliders — so a slightly-off grab on a control dragged the
/// whole panel. This lays a drag-only catcher over the body, above egui's
/// move handle and under every control, since those are added after it.
/// The outer edges stay clear so they still resize.
///
/// Call it first thing in the window's contents. A collapsed window has no
/// contents, so it still drags from its header.
pub(crate) fn drag_by_title_only(ui: &mut egui::Ui) {
    // Contents live on the window's own layer, whose id is the window's.
    let id = ui.layer_id().id;
    let Some(outer) = egui::AreaState::load(ui.ctx(), id).map(|s| s.rect()) else {
        return;
    };
    let edge = ui.style().interaction.resize_grab_radius_side;
    let body = Rect::from_min_max(
        egui::pos2(outer.left() + edge, ui.max_rect().top()),
        outer.max - Vec2::splat(edge),
    );
    if !body.is_positive() {
        return;
    }
    // The body clip would trim the catcher to the content and leave the
    // margins draggable, so interact under the catcher's own rect.
    let clip = ui.clip_rect();
    ui.set_clip_rect(body);
    ui.interact(body, id.with("body_drag_catcher"), Sense::drag());
    ui.set_clip_rect(clip);
}

/// How a window shown with [`ShowResizing::show_resizing`] may be resized.
#[derive(Clone, Copy)]
pub(crate) struct Resizing<'a> {
    /// The window's id, as given to `Window::id`.
    pub id: egui::Id,
    /// Its title, as given to `Window::new`.
    pub title: &'a str,
    /// Its narrowest and widest inside its frame, as `Window::min_width` and
    /// `max_width` take them — given here instead of to the window.
    pub min_w: Option<f32>,
    pub max_w: Option<f32>,
    /// What it is kept inside, as `Window::constrain_to` takes it; the
    /// screen if `None`.
    pub bounds: Option<Rect>,
}

impl<'a> Resizing<'a> {
    pub(crate) fn new(id: egui::Id, title: &'a str) -> Self {
        Self { id, title, min_w: None, max_w: None, bounds: None }
    }
}

/// Showing a resizable window so that dragging its edges only resizes it.
pub(crate) trait ShowResizing {
    /// `Window::show` for a resizable window with [`floating_frame`], whose
    /// edge or corner drags only ever resize it.
    ///
    /// egui 0.29 resizes a window from the pointer: the held edge goes where
    /// the pointer is, then the size is held to the window's limits. Held by
    /// its left or top edge, a window at its narrowest or widest got the
    /// pointer's position but its limit's size, so the far edge followed the
    /// pointer and the whole window moved; and an edge dragged past the
    /// screen's edge was pushed back, moving the window the other way. So
    /// while an edge is dragged, the window is laid out here instead, from
    /// where it was when the drag began: the held edge follows the pointer as
    /// far as the limits and `bounds` let it, and the rest stay put.
    fn show_resizing<R>(
        self,
        ctx: &egui::Context,
        r: Resizing<'_>,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>>;
}

impl ShowResizing for egui::Window<'_> {
    fn show_resizing<R>(
        self,
        ctx: &egui::Context,
        r: Resizing<'_>,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>> {
        let key = r.id.with("held_edge");
        let Some(mut held) = held_edge(ctx, r.id, key) else {
            ctx.data_mut(|d| d.remove::<HeldEdge>(key));
            let mut window = self;
            if let Some(w) = r.min_w {
                window = window.min_width(w);
            }
            if let Some(w) = r.max_w {
                window = window.max_width(w);
            }
            return window.show(ctx, add_contents);
        };
        let margins = window_margins(ctx, r.title);
        let bounds = r.bounds.unwrap_or_else(|| ctx.screen_rect());
        // As narrow as egui lets a window go — `Window`'s default `min_size`,
        // and its title bar — and the limits given, as outer sizes.
        let narrowest = r.min_w.unwrap_or(0.0).max(96.0).max(title_bar_width(ctx, r.title));
        let least = egui::vec2(narrowest, 32.0) + margins;
        let most = egui::vec2(r.max_w.map_or(f32::INFINITY, |w| w + margins.x), f32::INFINITY);
        // Rounded to pixels as egui rounds it.
        let ppp = ctx.pixels_per_point();
        let pointer = ctx.input(|i| i.pointer.interact_pos()).map(|p| (p.to_vec2() * ppp).round() / ppp);
        let [left, right, top, bottom] = held.sides;
        let s = held.start;
        let size = |d: usize, near: bool, far: bool| {
            let (lo, hi, b) = (s.min[d], s.max[d], bounds);
            let now = hi - lo;
            let Some(p) = pointer.map(|p| p[d]) else { return now };
            // An edge goes no further than the bounds, unless already past.
            let (asked, room) = match (near, far) {
                (true, _) => (hi - p, hi - b.min[d]),
                (_, true) => (p - lo, b.max[d] - lo),
                _ => return now,
            };
            asked.min(most[d]).min(room.max(now)).max(least[d]).max(held.floor[d])
        };
        let want = egui::vec2(size(0, left, right), size(1, top, bottom));
        // The size it will come out at: what is asked, as far as its content
        // has been seen to let it. A window held by its left or top edge is
        // placed by it.
        let expect = want.max(held.lo).min(held.hi);
        let pos = egui::pos2(
            if left { s.max.x - expect.x } else { s.min.x },
            if top { s.max.y - expect.y } else { s.min.y },
        );
        // Not resizable this frame: egui would move it to the pointer. The
        // handle being dragged stays dragged without its widget, and egui
        // takes the drag up again the frame after it ends.
        let shown = self
            .fixed_size((want - margins).max(Vec2::ZERO))
            .current_pos(pos)
            // Placed inside already; and held to last frame's size, egui
            // would push a left-held window that is shrinking.
            .constrain(false)
            .show(ctx, add_contents);
        let layer = egui::LayerId::new(egui::Order::Middle, r.id);
        if let Some(got) = egui::AreaState::load(ctx, r.id).map(|a| a.rect()) {
            let seen = got.size();
            for d in 0..2 {
                let g = seen[d];
                if g > want[d] + 0.5 {
                    // Held bigger than asked: a row that can't wrap.
                    held.lo[d] = g;
                    held.hi[d] = held.hi[d].max(g);
                } else if g < want[d] - 0.5 {
                    // Content that doesn't fill what it is given.
                    held.hi[d] = g;
                    held.lo[d] = held.lo[d].min(g);
                } else {
                    held.lo[d] = held.lo[d].min(g);
                    held.hi[d] = held.hi[d].max(g);
                }
            }
            // Where it belongs at the size it came out: the sides not held
            // where they were.
            let placed = Rect::from_min_size(
                egui::pos2(
                    if left { s.max.x - seen.x } else { s.min.x },
                    if top { s.max.y - seen.y } else { s.min.y },
                ),
                seen,
            );
            let mut again = (placed.min - got.min).length() > 0.5;
            let inside = |r: Rect, d: usize| r.min[d] >= bounds.min[d] - 0.5 && r.max[d] <= bounds.max[d] + 0.5;
            // Narrowed, text that wraps taller than the bounds would push it
            // out of them: no narrower than it last fit. (Likewise lower.)
            for d in 0..2 {
                let across = 1 - d;
                let held_d = [left || right, top || bottom][d];
                if held_d && inside(s, across) && !inside(placed, across) && want[d] < held.fit[d] {
                    held.floor[d] = held.fit[d];
                    again = true;
                }
            }
            if inside(placed, 0) && inside(placed, 1) {
                held.fit = want;
            }
            ctx.data_mut(|d| d.insert_temp(key, held));
            let mut drawn = got;
            if again {
                // Laid out for another size than it came out: once more for
                // the one seen, rather than show its far edge out of place.
                ctx.request_discard("a window being resized came out another size than it was placed for");
                if !ctx.will_discard() {
                    // No pass left: what this one painted goes where it
                    // belongs, and the next frame places it there.
                    let by = placed.min - got.min;
                    ctx.transform_layer_shapes(layer, egui::emath::TSTransform::from_translation(by));
                    drawn = got.translate(by);
                }
            }
            paint_held_edges(ctx, layer, drawn, held.sides);
        }
        ctx.move_to_top(layer);
        ctx.set_cursor_icon(resize_cursor(held.sides));
        shown
    }
}

/// A window's resize handles, as egui 0.29's `resize_interaction` names them
/// under `Id::new(layer).with("edge_drag")`, with the sides each one moves:
/// left, right, top, bottom.
const RESIZE_HANDLES: [(&str, [bool; 4]); 8] = [
    ("left", [true, false, false, false]),
    ("right", [false, true, false, false]),
    ("top", [false, false, true, false]),
    ("bottom", [false, false, false, true]),
    ("left_top", [true, false, true, false]),
    ("right_top", [false, true, true, false]),
    ("left_bottom", [true, false, false, true]),
    ("right_bottom", [false, true, false, true]),
];

/// An edge or corner drag on a window, from the frame it began.
#[derive(Clone, Copy, Debug)]
struct HeldEdge {
    /// The sides it moves: left, right, top, bottom.
    sides: [bool; 4],
    /// Where the press was, which tells this drag from the next.
    origin: egui::Pos2,
    /// The window's outer rect when the drag began.
    start: Rect,
    /// The outer sizes the window's content has been seen to hold it to
    /// this drag: no smaller than `lo`, and no bigger than `hi`.
    lo: Vec2,
    hi: Vec2,
    /// The last size asked for that it came out inside its bounds at, and
    /// the least it may be asked for: that, once a smaller one wrapped it
    /// out of them.
    fit: Vec2,
    floor: Vec2,
}

/// The edge drag window `id` is held by, if any, kept under `key`.
fn held_edge(ctx: &egui::Context, id: egui::Id, key: egui::Id) -> Option<HeldEdge> {
    let dragged = ctx.dragged_id()?;
    let handles = egui::Id::new(egui::LayerId::new(egui::Order::Middle, id)).with("edge_drag");
    let sides = RESIZE_HANDLES.iter().find(|(name, _)| handles.with(name) == dragged)?.1;
    let origin = ctx.input(|i| i.pointer.press_origin())?;
    let kept = ctx.data(|d| d.get_temp::<HeldEdge>(key)).filter(|h| h.sides == sides && h.origin == origin);
    kept.or_else(|| {
        let start = egui::AreaState::load(ctx, id)?.rect();
        Some(HeldEdge { sides, origin, start, lo: Vec2::ZERO, hi: Vec2::INFINITY, fit: start.size(), floor: Vec2::ZERO })
    })
}

/// What a resizable window's frame and title bar add to its body, in
/// points, by egui 0.29's count: what `Window` takes off a dragged outer
/// size to get the size it gives the body. It counts the title bar a Heading
/// row tall — see [`title_shortfall`].
fn window_margins(ctx: &egui::Context, title: &str) -> Vec2 {
    let frame = floating_frame();
    let m = frame.inner_margin;
    frame.outer_margin.sum() + m.sum() + egui::vec2(0.0, title_budget(ctx, title) + m.top + m.bottom)
}

/// The narrowest egui 0.29 lets a window's body be for its title bar: the
/// title, with room for a collapse and a close button (`TitleBar::new`).
fn title_bar_width(ctx: &egui::Context, title: &str) -> f32 {
    let style = ctx.style();
    let s = &style.spacing;
    let height = title_budget(ctx, title).max(s.interact_size.y);
    let pad = (height - s.icon_width) / 2.0;
    let font = egui::TextStyle::Heading.resolve(&style);
    let text = ctx.fonts(|f| f.layout_no_wrap(title.to_owned(), font, Color32::PLACEHOLDER)).size().x;
    2.0 * (pad + s.icon_width + s.item_spacing.x) + text
}

/// egui's resize cursor for a drag moving `sides`.
fn resize_cursor([left, right, top, bottom]: [bool; 4]) -> egui::CursorIcon {
    if (left && top) || (right && bottom) {
        egui::CursorIcon::ResizeNwSe
    } else if (right && top) || (left && bottom) {
        egui::CursorIcon::ResizeNeSw
    } else if left || right {
        egui::CursorIcon::ResizeHorizontal
    } else {
        egui::CursorIcon::ResizeVertical
    }
}

/// egui 0.29's highlight on the edges of a window being resized
/// (`paint_frame_interaction`), which it leaves off while
/// [`ShowResizing::show_resizing`] lays the window out.
fn paint_held_edges(ctx: &egui::Context, layer: egui::LayerId, rect: Rect, [left, right, top, bottom]: [bool; 4]) {
    use egui::epaint::tessellator::path::add_circle_quadrant;
    let style = ctx.style();
    let r = style.visuals.window_rounding;
    let Rect { min, max } = rect;
    let mut points = Vec::new();
    if right && !bottom && !top {
        points.push(egui::pos2(max.x, min.y + r.ne));
        points.push(egui::pos2(max.x, max.y - r.se));
    }
    if right && bottom {
        points.push(egui::pos2(max.x, min.y + r.ne));
        points.push(egui::pos2(max.x, max.y - r.se));
        add_circle_quadrant(&mut points, egui::pos2(max.x - r.se, max.y - r.se), r.se, 0.0);
    }
    if bottom {
        points.push(egui::pos2(max.x - r.se, max.y));
        points.push(egui::pos2(min.x + r.sw, max.y));
    }
    if left && bottom {
        add_circle_quadrant(&mut points, egui::pos2(min.x + r.sw, max.y - r.sw), r.sw, 1.0);
    }
    if left {
        points.push(egui::pos2(min.x, max.y - r.sw));
        points.push(egui::pos2(min.x, min.y + r.nw));
    }
    if left && top {
        add_circle_quadrant(&mut points, egui::pos2(min.x + r.nw, min.y + r.nw), r.nw, 2.0);
    }
    if top {
        points.push(egui::pos2(min.x + r.nw, min.y));
        points.push(egui::pos2(max.x - r.ne, min.y));
    }
    if right && top {
        add_circle_quadrant(&mut points, egui::pos2(max.x - r.ne, min.y + r.ne), r.ne, 3.0);
        points.push(egui::pos2(max.x, min.y + r.ne));
        points.push(egui::pos2(max.x, max.y - r.se));
    }
    ctx.layer_painter(layer).add(egui::Shape::line(points, style.visuals.widgets.active.bg_stroke));
}

/// Where a panel should sit after the viewport went from `old` to `new`.
///
/// Each axis is handled independently and keeps the panel's gap from whichever
/// edge it was nearest — a right-hand panel tracks the right edge, a bottom one
/// tracks the bottom. `None` means leave it alone.
fn resticked_pos(ctx: &egui::Context, area: egui::Id, old: Rect, new: Rect) -> Option<[f32; 2]> {
    let st = egui::AreaState::load(ctx, area)?;
    // `size` is `None` until the area has been laid out once (and it is
    // deliberately not persisted by egui). Without it `rect()` reports a
    // zero-sized box and every gap below would be nonsense.
    let size = st.size?;
    let top_left = st.left_top_pos();
    Some([
        restick_axis(
            top_left.x,
            top_left.x + size.x,
            size.x,
            old.min.x,
            old.max.x,
            new.min.x,
            new.max.x,
        ),
        restick_axis(
            top_left.y,
            top_left.y + size.y,
            size.y,
            old.min.y,
            old.max.y,
            new.min.y,
            new.max.y,
        ),
    ])
}

/// One axis of [`resticked_pos`] — returns the new minimum coordinate.
fn restick_axis(lo: f32, hi: f32, len: f32, o_lo: f32, o_hi: f32, n_lo: f32, n_hi: f32) -> f32 {
    let gap_lo = lo - o_lo;
    let gap_hi = o_hi - hi;
    // A panel that was centred to within a few pixels stays centred, so the
    // bottom-centre Timeline doesn't slide off to one side on a wider window.
    const CENTRED_TOL: f32 = 8.0;
    let pos = if (gap_lo - gap_hi).abs() <= CENTRED_TOL {
        n_lo + ((n_hi - n_lo) - len) * 0.5
    } else if gap_lo <= gap_hi {
        n_lo + gap_lo
    } else {
        n_hi - gap_hi - len
    };
    // Never push a panel off the new viewport. `max` guards the case where the
    // panel is larger than the window, which would invert the clamp range.
    pos.clamp(n_lo, (n_hi - len).max(n_lo))
}

fn tools_content(state: &mut AppState, ui: &mut egui::Ui) {
    {
            // The pen slots on the first row, the eraser at its end; every
            // other tool on the second, the colour picker last.
            ui.horizontal(|ui| {
                pen_row(state, ui);
                let e = tip(state, Action::ToolEraser, "Eraser");
                tool_toggle(ui, state, ActiveTool::Eraser, ic::ERASER, &e);
            });
            ui.horizontal(|ui| {
                let f = tip(state, Action::ToolFill, "Fill — press again for bucket / lasso");
                let g = tip(state, Action::ToolShape, "Shape");
                let l = tip(state, Action::ToolLasso, "Lasso select");
                let fill_icon = match state.fill_mode {
                    FillMode::Bucket => ic::PAINT_BUCKET,
                    FillMode::Lasso => ic::SCRIBBLE_LOOP,
                };
                tool_toggle(ui, state, ActiveTool::Fill, fill_icon, &f);
                tool_toggle(ui, state, ActiveTool::Shape, ic::SHAPES, &g);
                let lasso_icon = match state.sel_shape {
                    SelShape::Wand => ic::MAGIC_WAND,
                    _ => ic::LASSO,
                };
                tool_toggle(ui, state, ActiveTool::Lasso, lasso_icon, &l);
                let tr = tip(state, Action::ToolTracker, "Tracker (stabilize)");
                tool_toggle(ui, state, ActiveTool::Tracker, ic::CROSSHAIR, &tr);
                let pg = tip(state, Action::ToolPerspective, "Perspective grid");
                tool_toggle(ui, state, ActiveTool::Perspective, ic::PERSPECTIVE, &pg);
                let lq = tip(state, Action::ToolLiquify, "Liquify");
                tool_toggle(ui, state, ActiveTool::Liquify, ic::DROP, &lq);
                ui.add_space(6.0);
                // The one colour picker — a momentary mode, not a persistent
                // tool. Samples any pixel on screen, canvas included, leaving
                // the backdrop as-is, then returns to the tool that was active.
                let sp = tip(state, Action::PickScreenColor, "Color picker");
                if theme::icon_toggle(ui, ic::EYEDROPPER, &sp, state.screen_pick).clicked() {
                    state.dispatch(Action::PickScreenColor);
                }
            });
            ui.add_space(6.0);
            theme::section_header(ui, ic::SLIDERS, &tool_name(state, state.tool));

            // Tool-specific options only — keeps this panel about tools alone.
            if state.tool == ActiveTool::Fill {
                fill_mode_toggles(state, ui);
                let lasso = state.fill_mode == FillMode::Lasso;
                ui.add(egui::Slider::new(&mut state.brush.opacity, 0.0..=1.0).text("Opacity"))
                    .on_hover_text("Fill selection uses this opacity too.");
                fill_grain_options(state, ui);
                if lasso {
                    lasso_fill_options(state, ui);
                }
                // The bucket's settings; the lasso's Enclose & fill floods
                // too, so it takes them all but the tolerance.
                let floods = !lasso || state.fill_enclose;
                if !lasso {
                    ui.add(
                        egui::Slider::new(&mut state.brush.fill_tolerance, 0..=128).text("Tolerance"),
                    );
                }
                if floods {
                    ui.add(
                        egui::Slider::new(&mut state.brush.fill_expand, 0..=fill::MAX_EXPAND)
                            .text("Expand (px)"),
                    )
                    .on_hover_text(
                        "Grow the fill by this many pixels so the colour tucks under \
                         anti-aliased lines instead of leaving a halo. Meant for the \
                         'lines from' workflow — on a same-layer fill it eats into \
                         your own strokes.\n\nWith the bucket, or press on the canvas and drag up / down.",
                    );
                    ui.add(
                        // Logarithmic, so the small gaps line art mostly needs
                        // keep most of the track.
                        egui::Slider::new(&mut state.brush.fill_gap, 0..=fill::MAX_GAP)
                            .logarithmic(true)
                            .smallest_positive(1.0)
                            .text("Gap (px)"),
                    )
                    .on_hover_text(
                        "Treat breaks in the lines up to this wide as closed, so the \
                         colour doesn't pour out through them.\n\nWith the bucket, or \
                         press on the canvas and drag left / right.",
                    );
                    ui.checkbox(&mut state.brush.fill_all_visible, "Read all visible layers")
                        .on_hover_text(
                            "Stop at lines on any visible layer, not only this layer or \
                             the one it takes its lines from.",
                        );
                    // The boundary source is a per-layer link, set in the Layers
                    // panel — surface it here so the coupling is visible.
                    let hint = match state.fill_boundary_name() {
                        _ if state.brush.fill_all_visible => {
                            "Lines from: all visible layers".to_string()
                        }
                        Some(name) => format!("Lines from: {name} and this layer"),
                        None => "Lines from: this layer — set it in the Layers panel".to_string(),
                    };
                    // One line whatever the layer is called: a long name
                    // wrapped, and grew the panel for good.
                    let text = egui::RichText::new(&hint).color(theme::text_muted()).size(11.0);
                    ui.add(egui::Label::new(text).truncate()).on_hover_text(hint);
                }
            } else if state.tool == ActiveTool::Shape {
                ui.horizontal(|ui| {
                    shape_kind_toggle(ui, state, ShapeKind::Line, ic::LINE_SEGMENT, "Line");
                    shape_kind_toggle(ui, state, ShapeKind::Rect, ic::RECTANGLE, "Rectangle");
                    shape_kind_toggle(ui, state, ShapeKind::Ellipse, ic::CIRCLE, "Ellipse");
                });
                let hint = if state.shapes_on_grid() {
                    let n = state.perspective.active + 1;
                    format!("On perspective grid {n} — once dragging: Shift square / circle")
                } else {
                    "Once dragging: Shift for 15° lines, square / circle".to_string()
                };
                let hint = with_mid_drag_hint(state, &hint);
                ui.label(egui::RichText::new(hint).color(theme::text_muted()).size(11.0));
                let label = "Thickness";
                // Same range as the pens' Size: the slider clamps whatever it
                // shows, so a narrower one would cut a big pen down.
                let hover = format!(
                    "Shared with the {}, the pen you used last: change one and the \
                     other follows.",
                    tool_name(state, state.last_pen)
                );
                size_slider(state, ui, label, Some(&hover));
                size_strip(state, ui);
            } else if state.tool == ActiveTool::Tracker {
                help_line(
                    ui,
                    "Click one feature on each frame",
                    "Click the same feature of the drawing on each frame. The view goes on a frame \
                     after each click; click a frame again to fix a miss.",
                );
                let two_before = state.tracker_two_points;
                ui.checkbox(
                    &mut state.tracker_two_points,
                    "Second point (fix rotation/zoom)",
                )
                .on_hover_text(
                    "Each frame takes two clicks: point A, then point B on another feature. \
                     Stabilize then corrects rotation and zoom shake too.",
                );
                if two_before != state.tracker_two_points {
                    state.tracker_pending_b = None;
                }
                if state.tracker_pending_b == Some(state.project.current_frame) {
                    ui.label(
                        egui::RichText::new("Now click point B…")
                            .color(theme::accent())
                            .size(11.0),
                    );
                }
                let count = state.tracked_point_count();
                ui.label(
                    egui::RichText::new(format!("Tracked frames: {count}"))
                        .color(theme::text_muted())
                        .size(11.0),
                );
                ui.horizontal(|ui| {
                    if ui
                        .add_enabled(count >= 2, egui::Button::new("Stabilize"))
                        .on_hover_text(
                            "Offset this layer per frame so the tracked point stays still",
                        )
                        .clicked()
                    {
                        state.stabilize_active_layer();
                    }
                    if ui
                        .add_enabled(count > 0, egui::Button::new("Clear points"))
                        .clicked()
                    {
                        state.clear_track_points();
                    }
                });
            } else if state.tool == ActiveTool::Perspective {
                perspective_options(state, ui);
            } else if state.tool == ActiveTool::Lasso {
                selection_options(state, ui);
            } else if state.tool == ActiveTool::Liquify {
                liquify_options(state, ui);
            } else {
                size_slider(state, ui, "Size", None);
                size_strip(state, ui);
                // Two decimals at most: a value a drag left long (0.9225)
                // would be wider than the row leaves it.
                let opacity = egui::Slider::new(&mut state.brush.opacity, 0.0..=1.0).max_decimals(2).text("Opacity");
                fill_slider(ui, "Opacity", opacity);
            }
    }
}

/// The active tool's Aliased switch. A Krita preset keeps its own edge, so
/// its settings never show it.
fn aliased_toggle(state: &mut AppState, ui: &mut egui::Ui) {
    let hover = if state.tool == ActiveTool::Fill {
        "The lasso fill's edge all in or all out, with no soft rim. Also cuts \
         a soft selection edge it is held to."
    } else {
        "Every pixel fully inked or left bare, with no soft rim, so a fill \
         meets the line exactly. Jagged up close; Opacity still applies."
    };
    ui.checkbox(&mut state.brush.aliased, "Aliased").on_hover_text(hover);
}

/// The pens' and Shape's size range.
const BRUSH_SIZES: std::ops::RangeInclusive<f32> = 0.5..=128.0;

/// A brush's size slider, as long as its row allows next to the lock
/// toggle at its end, its value to a tenth as the strip under it shows
/// sizes. Logarithmic, so the fine sizes line work is drawn at get as much of
/// it as the big ones. A line marks each pinned size, and a fainter one each size drawn
/// at lately, over the slider.
fn size_slider(state: &mut AppState, ui: &mut egui::Ui, label: &str, hover: Option<&str>) {
    let m = state.size_memory();
    ui.horizontal(|ui| {
        let lock = LOCK_W + ui.spacing().item_spacing.x;
        let slider = egui::Slider::new(&mut state.brush.radius, BRUSH_SIZES).logarithmic(true).max_decimals(1).text(label);
        let resp = fill_slider_leaving(ui, label, slider, lock);
        ui.painter().extend(size_marks(ui, resp.rect, &m));
        if let Some(h) = hover {
            resp.on_hover_text(h);
        }
        brush_size_lock(state, ui);
    });
}

/// The lines [`size_slider`] marks remembered sizes with, for a slider row
/// whose rect is `row`: where egui puts those values on the slider, the
/// slider being the row's first `slider_width` points. That width is the
/// one the row was laid out with, so this goes right after the slider.
fn size_marks(ui: &egui::Ui, row: Rect, m: &crate::app::brush_sizes::SizeMemory) -> Vec<egui::Shape> {
    let w = ui.spacing().slider_width;
    let h = ui.text_style_height(&egui::TextStyle::Body).max(ui.spacing().interact_size.y);
    // egui keeps the handle's centre a handle radius in from either end;
    // a flat handle's radius is its half width.
    let r = match ui.style().visuals.handle_shape {
        egui::style::HandleShape::Circle => h / 2.5,
        egui::style::HandleShape::Rect { aspect_ratio } => h / 2.5 * aspect_ratio,
    };
    let (x0, x1, y) = (row.left() + r, row.left() + w - r, row.center().y);
    let (lo, hi) = (BRUSH_SIZES.start().log10(), BRUSH_SIZES.end().log10());
    let x_at = |s: f32| x0 + (x1 - x0) * ((s.max(f32::MIN_POSITIVE).log10() - lo) / (hi - lo)).clamp(0.0, 1.0);
    let mut lines = Vec::new();
    for &s in &m.recent {
        if !m.pinned.iter().any(|&p| same_size(p, s)) {
            let x = x_at(s);
            lines.push(egui::Shape::line_segment(
                [egui::pos2(x, y - h * 0.25), egui::pos2(x, y + h * 0.25)],
                Stroke::new(1.0, theme::text_muted().gamma_multiply(0.6)),
            ));
        }
    }
    for &s in &m.pinned {
        let x = x_at(s);
        lines.push(egui::Shape::line_segment(
            [egui::pos2(x, y - h * 0.4), egui::pos2(x, y + h * 0.4)],
            Stroke::new(1.5, theme::accent()),
        ));
    }
    lines
}

/// The sizes this brush was drawn at lately and the ones pinned, under its
/// size slider: click one to draw at it, right-click to take it off the
/// strip, the pin to keep the size the brush is at. One row: pinned sizes first, then as
/// many recent ones as fit. Wrapping would grow the panel for good.
fn size_strip(state: &mut AppState, ui: &mut egui::Ui) {
    let m = state.size_memory();
    let r = state.brush.radius;
    let mut sizes: Vec<(f32, bool)> = m.pinned.iter().map(|&s| (s, true)).collect();
    for &s in &m.recent {
        if !sizes.iter().any(|&(p, _)| same_size(p, s)) {
            sizes.push((s, false));
        }
    }
    let pinned_now = m.pinned.iter().any(|&s| same_size(s, r));
    let swap_key = combo_text(state, Action::SizeSwap);
    let pin_tip = format!(
        "{}{}",
        if pinned_now { "This size is pinned" } else { "Pin this size, to keep it here" },
        if swap_key.is_empty() {
            String::new()
        } else {
            format!("\n{swap_key}: swap to the size drawn at last, and back")
        },
    );
    let (mut pick, mut pin_size, mut forget) = (None, None, None);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let pin = egui::Button::new(egui::RichText::new(ic::PUSH_PIN_SIMPLE).size(13.0)).frame(false);
        if ui
            .add_enabled(!pinned_now, pin)
            .on_hover_text(&pin_tip)
            .on_disabled_hover_text(&pin_tip)
            .clicked()
        {
            pin_size = Some(r);
        }
        for (s, pinned) in sizes {
            let mut text = egui::RichText::new(size_label(s)).size(11.5);
            if pinned {
                text = text.strong().color(theme::accent());
            }
            let w = egui::WidgetText::from(text.clone())
                .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
                .size()
                .x
                + 2.0 * ui.spacing().button_padding.x;
            if w > ui.available_width() {
                break;
            }
            let resp = ui
                .add(egui::SelectableLabel::new(same_size(s, r), text))
                .on_hover_text(if pinned {
                    "Pinned: click to draw at this size, right-click to unpin and remove it"
                } else {
                    "Drawn at lately: click to draw at this size, right-click to remove it"
                });
            if resp.clicked() {
                pick = Some(s);
            }
            if resp.secondary_clicked() {
                forget = Some(s);
            }
        }
    });
    if let Some(s) = pick {
        state.brush.radius = s;
    }
    if let Some(s) = pin_size {
        state.toggle_pinned_size(s);
    }
    if let Some(s) = forget {
        state.forget_size(s);
    }
}

/// The Fill tool's two modes, side by side.
fn fill_mode_toggles(state: &mut AppState, ui: &mut egui::Ui) {
    let key = combo_text(state, Action::ToolFill);
    ui.horizontal(|ui| {
        for (m, icon, name, what) in [
            (FillMode::Bucket, ic::PAINT_BUCKET, "Bucket", "Fill the area a press lands in"),
            (
                FillMode::Lasso,
                ic::SCRIBBLE_LOOP,
                "Lasso",
                "Drag round what to fill, or tap it out corner by corner",
            ),
        ] {
            let on = state.fill_mode == m;
            if ui
                .add(egui::SelectableLabel::new(on, theme::icon_text(icon, name)))
                .on_hover_text(format!("{what}. {key} again swaps the two."))
                .clicked()
            {
                state.set_fill_mode(m);
            }
        }
    });
}

/// Paper grain on fills: how much, and once there is some, the paper's size
/// and contrast and whether each drawing gets its own patch.
fn fill_grain_options(state: &mut AppState, ui: &mut egui::Ui) {
    ui.add(egui::Slider::new(&mut state.brush.fill_grain, 0.0..=1.0).text("Grain"))
        .on_hover_text(
            "Paper shows through the fill where it dips, like a pencil's tooth. \
             It's Krita's paper, the one Pencil-5 Tilted draws on. 0 = flat \
             colour. Fill selection uses it too.",
        );
    if state.brush.fill_grain <= 0.0 {
        return;
    }
    ui.add(
        egui::Slider::new(&mut state.brush.fill_grain_size, fill::GRAIN_SIZES)
            .logarithmic(true)
            .text("Grain size"),
    )
    .on_hover_text("How big the paper's tooth is. At 1 it lines up with Pencil-5 Tilted's.");
    ui.add(
        egui::Slider::new(&mut state.brush.fill_grain_contrast, fill::GRAIN_CONTRASTS)
            .logarithmic(true)
            .text("Grain contrast"),
    )
    .on_hover_text("Harder or softer tooth. 1 = the paper as scanned.");
    ui.checkbox(&mut state.brush.fill_grain_boil, "Boil per drawing").on_hover_text(
        "Each drawing fills on its own patch of paper, so the grain changes \
         from drawing to drawing like real sheets. Off, every drawing shares \
         one sheet, as the pencils' grain does.",
    );
}

/// A muted "?" that says `help` while it is hovered: for what is worth
/// reading once, where a paragraph would stand in the panel for good.
fn help_mark(ui: &mut egui::Ui, help: &str) -> egui::Response {
    ui.label(egui::RichText::new(ic::QUESTION).color(theme::text_muted()).size(13.0)).on_hover_text(help)
}

/// One line on what to do, after a "?" that has the rest ([`help_mark`]).
/// The line itself says it too.
fn help_line(ui: &mut egui::Ui, short: &str, help: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        help_mark(ui, help);
        let text = egui::RichText::new(short).color(theme::text_muted()).size(11.0);
        ui.add(egui::Label::new(text).truncate()).on_hover_text(help);
    });
}

/// The lasso fill's switches and how to draw one.
fn lasso_fill_options(state: &mut AppState, ui: &mut egui::Ui) {
    let enclose_key = combo_text(state, Action::FillLassoEnclose);
    let erase_key = combo_text(state, Action::FillLassoErase);
    let snap_key = combo_text(state, Action::FillPolygonSnap);
    ui.checkbox(&mut state.fill_enclose, "Enclose & fill").on_hover_text(format!(
        "Fill only the areas the lines inside the lasso shut in, not the \
         space between them and the lasso. Holding {enclose_key} as it lands \
         does the other."
    ));
    ui.checkbox(&mut state.fill_behind, "Behind existing paint").on_hover_text(
        "The fill goes under what is already on the drawing, as if on a \
         layer below: line art keeps its colour and its soft edges.",
    );
    help_line(
        ui,
        "Drag round it, or tap corners",
        &format!(
            "Drag round what to fill. Or tap its corners, then tap the first again, double-click or \
             press Enter to fill.\n\nHold {erase_key} as it lands to erase instead, and {snap_key} for edges \
             in 15° steps."
        ),
    );
}

/// How wide the lock toggle at the end of a size row is, exactly: the
/// slider before it fills the rest of the row.
const LOCK_W: f32 = 22.0;

/// "Lock brush to screen size", at the end of every size row (the pens',
/// Shape's Thickness, Liquify's): an icon, lit while on, saying what it does
/// only in its tooltip.
///
/// Painted into a rect of exactly [`LOCK_W`] rather than added as a widget:
/// a widget sizes itself to its text and padding, and a few points wider
/// than the slider left for it, the row overflowed, the panel grew, the
/// slider filled the new width, and the panel grew again every frame.
fn brush_size_lock(state: &mut AppState, ui: &mut egui::Ui) {
    let on = state.lock_brush_to_view;
    let h = ui.spacing().interact_size.y;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(LOCK_W, h), Sense::click());
    if ui.is_rect_visible(rect) {
        let v = ui.style().interact_selectable(&resp, on);
        if on || resp.hovered() {
            ui.painter().rect_filled(rect.expand(v.expansion), v.rounding, v.weak_bg_fill);
        }
        let color = if on { theme::accent() } else { theme::text_muted() };
        ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, ic::MONITOR, egui::FontId::proportional(14.0), color);
    }
    let tip = format!(
        "Lock brush to screen size: {}\n\nOn, the brush is the same size on screen at \
         every zoom, so the same hand movement always draws the same stroke.\n\nOff \
         (default), size is in document pixels, so a line keeps its weight in the \
         exported frame no matter what zoom you drew it at.",
        if on { "on" } else { "off" }
    );
    if resp.on_hover_text(tip).clicked() {
        state.lock_brush_to_view = !on;
    }
}

/// Pinned colour swatches: click to use, `+` to pin the current colour,
/// right-click a swatch to remove it. Wraps, so a full palette costs two rows.
fn swatch_strip(state: &mut AppState, ui: &mut egui::Ui) {
    const SIZE: f32 = 16.0;
    let cur = {
        let c = state.brush.color;
        [c[0], c[1], c[2]]
    };
    let mut pick: Option<[u8; 3]> = None;
    let mut remove: Option<usize> = None;

    ui.horizontal_wrapped(|ui| {
        for (i, rgb) in state.palette.iter().copied().enumerate() {
            let (rect, resp) =
                ui.allocate_exact_size(Vec2::splat(SIZE), Sense::click());
            let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
            ui.painter().rect_filled(rect, 3.0, fill);
            // The active colour is called out with an accent ring, so a palette
            // of near-identical greys still tells you where you are.
            let stroke = if rgb == cur {
                Stroke::new(2.0, theme::accent())
            } else {
                Stroke::new(1.0, theme::stroke_thin())
            };
            ui.painter().rect_stroke(rect, 3.0, stroke);
            if resp.clicked() {
                pick = Some(rgb);
            }
            if resp.secondary_clicked() {
                remove = Some(i);
            }
            resp.on_hover_text(format!("{}\nRight-click to remove it", fmt_rgb(rgb)));
        }
        let full = state.palette.len() >= AppState::MAX_SWATCHES;
        let held = state.palette.contains(&cur);
        if ui
            .add_enabled(!held, egui::Button::new("+").min_size(Vec2::splat(SIZE)))
            .on_hover_text(if full {
                "Pin this colour (the oldest swatch drops)"
            } else {
                "Pin this colour"
            })
            .on_disabled_hover_text("Already pinned")
            .clicked()
        {
            state.pin_swatch();
        }
    });

    if let Some(rgb) = pick {
        state.set_brush_color(rgb);
    }
    if let Some(i) = remove {
        state.palette.remove(i);
    }
}

/// The colours painted with lately, newest first, as many as fit in `w`:
/// click one to paint with it, right-click to pin it. Takes `w` even before
/// the first stroke, so what is beside it keeps its place.
fn recent_colors(state: &mut AppState, ui: &mut egui::Ui, w: f32) {
    const SIZE: f32 = 14.0;
    let (mut pick, mut pin) = (None, None);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(w, SETTINGS_ROW_H), Sense::hover());
    // A child of its own, which leaves the row's cursor past all of `w`.
    let row = egui::UiBuilder::new().max_rect(rect).layout(egui::Layout::left_to_right(egui::Align::Center));
    let ui = &mut ui.new_child(row);
    if !state.recent_colors.is_empty() {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label(egui::RichText::new(ic::CLOCK_COUNTER_CLOCKWISE).size(12.0).color(theme::text_muted()))
            .on_hover_text("Colours painted with lately");
        for &rgb in &state.recent_colors {
            if ui.available_width() < SIZE {
                break;
            }
            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(SIZE), Sense::click());
            ui.painter().rect_filled(rect, 2.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
            ui.painter().rect_stroke(rect, 2.0, Stroke::new(1.0, theme::stroke_thin()));
            if resp.clicked() {
                pick = Some(rgb);
            }
            if resp.secondary_clicked() {
                pin = Some(rgb);
            }
            resp.on_hover_text(format!("{}\nRight-click to pin it", fmt_rgb(rgb)));
        }
    }
    if let Some(rgb) = pick {
        state.set_brush_color(rgb);
    }
    if let Some(rgb) = pin {
        state.pin_set(&[rgb]);
    }
}

fn brush_content(state: &mut AppState, ui: &mut egui::Ui) {
    // The colour wheel and its harmony set, then the pinned swatches. The
    // wheel takes the height the rest leaves, so it grows and shrinks with
    // the panel; the rest is measured as it is drawn, and a change runs the
    // frame again rather than show a wheel that overflows the panel, which
    // would grow the panel for good. Unmeasured, a generous guess leaves the
    // wheel short for that pass.
    let below_id = ui.id().with("wheel_below");
    let below = ui.data(|d| d.get_temp::<f32>(below_id)).unwrap_or(BRUSH_BELOW_GUESS);
    let shortfall = title_bar_shortfall(ui.ctx(), PanelId::Brush);
    let fit = color_wheel::WheelFit { below, shortfall };
    let wheel_bottom = color_wheel::color_panel_fit(state, ui, Some(fit));
    ui.add_space(4.0);
    swatch_strip(state, ui);

    ui.add_space(4.0);
    // The colours painted with lately, the brush settings, and how the pen is
    // getting through as an icon beside them: three states, not two. A driver
    // whose context opens but never reports is the failure worth seeing at a
    // glance — it draws exactly like a mouse, and "Tablet active" would be a
    // lie about it.
    let (icon, color, tip) = tablet_status(state);
    ui.horizontal(|ui| {
        let taken = SETTINGS_BUTTON_W + TABLET_ICON_W + 2.0 * ui.spacing().item_spacing.x;
        recent_colors(state, ui, (ui.available_width() - taken).floor().max(0.0));
        if ui
            .add_sized(
                [SETTINGS_BUTTON_W, SETTINGS_ROW_H],
                egui::Button::new(egui::RichText::new(ic::SLIDERS).size(15.0)),
            )
            .on_hover_text("Brush settings: presets, dab shape, paper grain, pressure and tilt, smoothing.")
            .clicked()
        {
            state.show_brush_settings = true;
        }
        ui.add_sized(
            [TABLET_ICON_W, SETTINGS_ROW_H],
            egui::Label::new(egui::RichText::new(icon).size(15.0).color(color)),
        )
        .on_hover_text(tip);
    });

    ui.add_space(4.0);
    backdrop_row(state, ui);

    let measured = (ui.min_rect().bottom() - wheel_bottom).ceil();
    if (measured - below).abs() > 0.5 {
        ui.data_mut(|d| d.insert_temp(below_id, measured));
        ui.ctx().request_discard("the Brush panel's wheel is sized from what is under it");
    }
}

/// More than the Brush panel ever has under its wheel, for the pass before
/// that is measured.
const BRUSH_BELOW_GUESS: f32 = 400.0;

/// Room for the tablet status icon beside Brush settings.
const TABLET_ICON_W: f32 = 18.0;

/// The Brush settings button, an icon only, and the height of its row.
const SETTINGS_BUTTON_W: f32 = 32.0;
const SETTINGS_ROW_H: f32 = 24.0;

/// The tablet's state as an icon, its colour, and what it means.
fn tablet_status(state: &AppState) -> (&'static str, Color32, &'static str) {
    match (state.pen.is_active(), state.pen.pen_active()) {
        (_, true) => (
            ic::PEN,
            theme::accent(),
            "Tablet active: pen packets are arriving, so pressure, tilt and \
             sub-pixel positions are live.",
        ),
        (true, false) => (
            ic::WARNING,
            theme::text_muted(),
            "Tablet idle: a tablet context is open but no packets have arrived \
             recently. Normal while the pen is away from the tablet; if it \
             persists while drawing, the driver is not sending Wintab data and \
             strokes fall back to the mouse.",
        ),
        (false, _) => (
            ic::CURSOR,
            theme::text_muted(),
            "Mouse mode: no tablet driver was found, so pressure is fixed and \
             tilt reports none.",
        ),
    }
}

/// The canvas backdrop on one row: its name, its colour, and its opacity as
/// a percentage to drag or type. Below 100% the desktop shows through the
/// window. The name gives way first when the panel is narrow.
fn backdrop_row(state: &mut AppState, ui: &mut egui::Ui) {
    let tip = "Canvas backdrop: the colour behind the canvas, and how opaque it is. \
               Below 100% the desktop shows through the window.";
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let mut pct = (state.bg_opacity * 100.0).round();
            let field = ui
                .add(
                    egui::DragValue::new(&mut pct)
                        .range(0.0..=100.0)
                        .speed(0.5)
                        .fixed_decimals(0)
                        .suffix("%"),
                )
                .on_hover_text("Backdrop opacity: drag sideways, or click and type");
            if field.changed() {
                state.bg_opacity = pct / 100.0;
            }
            color_wheel::hsl_edit_button_f32(ui, &mut state.bg_color);
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(theme::icon_text(ic::IMAGE, "Backdrop")).color(theme::text_muted()),
                    )
                    .truncate(),
                )
                .on_hover_text(tip);
            });
        });
    });
}

/// Narrow the sliders laid out next in `ui` so that one, with its value box
/// and `label`, fits the width left (less `extra` for what follows it on the
/// row). Laid out at the theme's slider width instead, a narrow panel widens
/// to fit it the first time it shows, and egui never narrows it back. Never
/// wider than the theme's width.
fn fit_sliders(ui: &mut egui::Ui, label: &str, extra: f32) {
    let style = ui.style().clone();
    let width = |text: &str, ts: egui::TextStyle| {
        ui.fonts(|f| f.layout_no_wrap(text.to_owned(), ts.resolve(&style), Color32::WHITE).size().x)
    };
    let s = &style.spacing;
    let value = (width("0.000", egui::TextStyle::Button) + s.button_padding.x * 2.0).max(s.interact_size.x);
    // Rounded up, with a margin: a row even a fraction too wide grows the
    // panel a point a frame until the slider stops shrinking.
    let fixed = (value.ceil() + width(label, egui::TextStyle::Body).ceil() + s.item_spacing.x * 2.0 + extra).ceil() + 2.0;
    ui.spacing_mut().slider_width = (ui.available_width() - fixed).floor().clamp(40.0, s.slider_width);
}

/// Add `slider`, labelled `label`, as long as its row has room for beside
/// its value and label — growing it as well as shrinking it, unlike
/// [`fit_sliders`].
///
/// A slider that fills its row feeds back: a row even a point too wide
/// grows the panel, which gives the slider a point more, and so on across
/// the screen. So a row that came out wider than the room it had is
/// remembered, and the slider gives that much back from then on: the panel
/// grows once, by that much, at most.
fn fill_slider(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>) -> egui::Response {
    fill_slider_leaving(ui, label, slider, 0.0)
}

/// [`fill_slider`], leaving `after` points of its row for what follows it.
fn fill_slider_leaving(ui: &mut egui::Ui, label: &str, slider: egui::Slider<'_>, after: f32) -> egui::Response {
    let id = ui.id().with(("fill_slider", label));
    let over = ui.data(|d| d.get_temp::<f32>(id)).unwrap_or(0.0);
    let room = ui.available_width() - after;
    ui.spacing_mut().slider_width = room;
    fit_sliders(ui, label, over + after);
    let resp = ui.add(slider);
    let past = resp.rect.width() - room;
    if past > 0.0 {
        ui.data_mut(|d| d.insert_temp(id, over + past.ceil()));
    }
    resp
}

/// Where the timeline toolbar leaves its full width for the panel.
fn timeline_bar_id() -> egui::Id {
    egui::Id::new("timeline_bar_width")
}

fn timeline_content(state: &mut AppState, ctx: &egui::Context, ui: &mut egui::Ui) {
    // One strip: transport, step size, whole-timeline frame edits, then the
    // active layer's own frame edits, with the frame counter and fps pinned to
    // the right. The ruler under it scrubs, so there is no frame slider.
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        let gap = |ui: &mut egui::Ui| {
            ui.add(egui::Separator::default().spacing(12.0));
        };

        let play_icon = if state.playback.playing {
            ic::PAUSE
        } else {
            ic::PLAY
        };
        if play_button(state, ui, play_icon).clicked() {
            let now = ctx.input(|i| i.time);
            if ui.input(|i| i.modifiers.shift) {
                state.play_pause_here(Some(now));
            } else {
                state.play_pause(Some(now));
            }
        }
        if loop_toggle(ui, state).clicked() {
            state.loop_timeline = !state.loop_timeline;
        }
        gap(ui);

        let start_tip = tip(state, Action::GoToLoopStart, "Go to loop start");
        if theme::icon_button(ui, ic::SKIP_BACK, &start_tip).clicked() {
            state.project.goto(state.project.loop_start);
        }
        let prev_tip = tip(state, Action::FramePrev, "Step back");
        if theme::icon_button(ui, ic::CARET_LEFT, &prev_tip).clicked() {
            state.project.step(-state.frame_step_delta(), state.loop_timeline);
        }
        let next_tip = tip(state, Action::FrameNext, "Step forward");
        if theme::icon_button(ui, ic::CARET_RIGHT, &next_tip).clicked() {
            state.project.step(state.frame_step_delta(), state.loop_timeline);
        }
        // Jump drawing-to-drawing, skipping holds. Resolved before the
        // closures: `add_enabled_ui` borrows `state` for the duration, so the
        // target frame has to be in hand first.
        let key_prev = state.project.prev_key_frame();
        let key_next = state.project.next_key_frame();
        let key_prev_tip = key_jump_tip(state, Action::KeyJumpPrev, "Previous drawing key");
        ui.add_enabled_ui(key_prev.is_some(), |ui| {
            if theme::icon_button(ui, ic::CARET_LINE_LEFT, &key_prev_tip).clicked() {
                state.project.goto(key_prev.unwrap_or_default());
            }
        });
        let key_next_tip = key_jump_tip(state, Action::KeyJumpNext, "Next drawing key");
        ui.add_enabled_ui(key_next.is_some(), |ui| {
            if theme::icon_button(ui, ic::CARET_LINE_RIGHT, &key_next_tip).clicked() {
                state.project.goto(key_next.unwrap_or_default());
            }
        });
        // One value for both halves of the toolbar: how far the arrows move,
        // and how many frames the + / copy buttons insert.
        let step_tip = format!(
            "Step size — frames moved by {} / {}, frames inserted by {} / {}",
            combo_text(state, Action::FramePrev),
            combo_text(state, Action::FrameNext),
            combo_text(state, Action::FrameAdd),
            combo_text(state, Action::FrameDuplicate),
        );
        ui.add(
            egui::DragValue::new(&mut state.frame_step)
                .range(1..=999)
                .speed(1)
                .prefix("×"),
        )
        .on_hover_text(step_tip);
        gap(ui);

        let n = state.frame_step_count();
        let before_base = if n == 1 {
            "Insert a frame before this one, on the selected layers — blank at the start".to_string()
        } else {
            format!("Insert {n} frames before this one, on the selected layers — blank at the start")
        };
        let before_tip = tip(state, Action::FrameInsertBefore, &before_base);
        if theme::icon_button(ui, ic::COLUMNS_PLUS_LEFT, &before_tip).clicked() {
            state.insert_frames_before();
        }
        // Every frame button acts on the selected layers (the active one when
        // none are picked) — the whole scene when every layer is selected —
        // and by the step size: adds grow the timeline, deletes keep it.
        let add_base = if n == 1 {
            "Add a frame after this one, on the selected layers (hold)".to_string()
        } else {
            format!("Add {n} frames after this one, on the selected layers (hold)")
        };
        let add_tip = tip(state, Action::FrameAdd, &add_base);
        if theme::icon_button(ui, ic::PLUS, &add_tip).clicked() {
            state.add_frames();
        }
        let dup_base = if n == 1 {
            "Duplicate this frame, on the selected layers".to_string()
        } else {
            format!("Duplicate this frame ×{n}, on the selected layers")
        };
        let dup_tip = tip(state, Action::FrameDuplicate, &dup_base);
        if theme::icon_button(ui, ic::COPY, &dup_tip).clicked() {
            state.duplicate_frames();
        }
        let del_base = if n == 1 {
            "Delete this frame, on the selected layers — later drawings slide up, the playhead steps back"
                .to_string()
        } else {
            format!(
                "Delete {n} frames from this one, on the selected layers — later drawings slide up, \
                 the playhead steps back"
            )
        };
        let del_tip = tip(state, Action::FrameDelete, &del_base);
        // A minus beside the plus: it takes time away, as the plus adds it.
        // A bin would read as "delete what's picked" — the drawings, which
        // is the Delete key's.
        if theme::icon_button(ui, ic::MINUS, &del_tip).clicked() {
            state.delete_frames();
        }

        // Right to left: fps at the edge, the frame counter beside it.
        let count = state.project.frame_count.max(1);
        let mut cur = state.project.current_frame;
        // Frozen before the widget is built: a relative expression must
        // measure from where the edit started, not from a value the edit has
        // already moved.
        let base = cur as f64;
        let left_w = ui.min_rect().width();
        let right = ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::DragValue::new(&mut state.project.fps)
                    .range(FPS_RANGE)
                    .speed(0.1)
                    .max_decimals(1)
                    .suffix(" fps"),
            )
            .on_hover_text("Playback speed");
            gap(ui);
            // A slot four digits wide, so the bar — and the panel, which
            // takes it as its narrowest — keeps its width as the scene grows.
            let count_text = egui::RichText::new(format!("/ {count}")).color(theme::text_muted());
            let slot = ["/ 0000".to_string(), format!("/ {count}")]
                .map(|t| {
                    egui::WidgetText::from(t)
                        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Body)
                        .size()
                        .x
                })
                .into_iter()
                .fold(0.0, f32::max)
                .ceil();
            ui.add_sized([slot, ui.spacing().interact_size.y], egui::Label::new(count_text));
            let field = ui
                .add(
                    egui::DragValue::new(&mut cur)
                        .range(0..=count.saturating_sub(1))
                        .speed(1)
                        .update_while_editing(false)
                        .custom_parser(move |s| expr::eval(s, base).map(f64::round)),
                )
                .on_hover_text(
                    "Frame number. Takes arithmetic: 22/2, 8+12, (4+8)*2.\n\n\
                     Start with an operator to go relative to this frame: +12 jumps 12 \
                     ahead, -3 back, /2 to the halfway frame. Enter applies it.",
                );
            if field.changed() {
                state.project.goto(cur);
            }
            ui.label(egui::RichText::new(ic::CLOCK).color(theme::text_muted()).size(13.0));
        });
        // A right-to-left child that runs out of room keeps going left, over
        // the buttons, and adds nothing to the row's width — so the panel
        // could shrink under it. The row claims both groups instead, and the
        // panel takes that as its narrowest (see `panel_window`).
        let need = left_w + ui.spacing().item_spacing.x + right.response.rect.width();
        // Not `set_min_width`: that measures from the cursor, which is past
        // the right-hand group by now.
        let row = ui.min_rect();
        ui.expand_to_include_rect(Rect::from_min_size(row.min, egui::vec2(need, row.height())));
        ctx.data_mut(|d| d.insert_temp(timeline_bar_id(), need));
    });

    ui.add_space(6.0);
    // The tracks fill the panel, so they are the one body egui's resize
    // arithmetic can push around — leave its shortfall unused.
    let avail = ui.available_size();
    let h = (avail.y - title_bar_shortfall(ctx, PanelId::Timeline)).max(0.0);
    ui.allocate_ui(egui::vec2(avail.x, h), |ui| crate::ui::tracks::show(state, ui));
}

/// How much taller a panel's title bar is than egui budgets for.
///
/// While a window edge is dragged, egui 0.29 sizes the body as the dragged
/// outer rect minus the frame and a title bar one Heading row tall — but the
/// title bar it lays out is at least `interact_size.y` tall, which our theme
/// makes taller than that row. A body that fills the height it is given then
/// ends up that much taller than the rect being dragged, and since each
/// frame's drag starts from the last frame's rect, a sideways drag grows the
/// panel by this much every frame. Content that leaves it unused comes out
/// exactly the size dragged.
fn title_bar_shortfall(ctx: &egui::Context, id: PanelId) -> f32 {
    let (icon, title) = panel_meta(id);
    title_shortfall(ctx, &theme::icon_text(icon, title))
}

/// [`title_bar_shortfall`] for any window, by its title. A window whose body
/// fills the height it is given (a scroll list set not to shrink) leaves
/// this much of it unused, or a sideways drag grows it taller.
pub(crate) fn title_shortfall(ctx: &egui::Context, title: &str) -> f32 {
    (ctx.style().spacing.interact_size.y - title_budget(ctx, title)).max(0.0)
}

/// How tall egui 0.29 counts a window's title row, by its title, when it
/// works out the window's body size: one Heading row.
fn title_budget(ctx: &egui::Context, title: &str) -> f32 {
    let style = ctx.style();
    // Measured exactly as `Window` measures its title: a plain `RichText`,
    // which `Window::new` falls back to the Heading style.
    let text = egui::RichText::new(title).text_style(egui::TextStyle::Heading);
    ctx.fonts(|f| text.font_height(f, &style))
}

/// Midtone noise: how much, and once there is some, how big, from where, and
/// whether it is pure dots.
fn brush_noise(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::tools::noise::{NoiseSource, NOISE_SIZES};
    ui.add(egui::Slider::new(&mut state.brush.noise, 0.0..=1.0).text("Noise"))
        .on_hover_text(
            "Breaks the stroke's soft edge into specks, while what lands solid \
             stays solid and the paper round it stays clean. 0 = smooth.",
        );
    if state.brush.noise <= 0.0 {
        return;
    }
    ui.add(egui::Slider::new(&mut state.brush.noise_size, NOISE_SIZES).text("Noise size"))
        .on_hover_text("How big the specks are, in canvas pixels.");
    ui.horizontal(|ui| {
        ui.label("Noise from");
        ui.selectable_value(&mut state.brush.noise_source, NoiseSource::Fine, "Fine")
            .on_hover_text("Random specks, a pixel each at size 1.");
        ui.selectable_value(&mut state.brush.noise_source, NoiseSource::Paper, "Paper")
            .on_hover_text(
                "Specks that follow Krita's paper, the one Pencil-5 Tilted draws on.",
            );
    });
    ui.checkbox(&mut state.brush.noise_stipple, "Stipple")
        .on_hover_text("Every pixel fully inked or bare: pure dots, no greys.");
}

/// Compact playback HUD shown when the floating panels are hidden (Tab).
/// Pinned bottom-centre: play/pause, step, frame counter, scrub strip.
/// One-click brush presets, matched to the Krita brushes they are named
/// after. Colour is deliberately kept: swapping preset should not change
/// what you are drawing with.
/// Brush shape and response. Which controls appear depends on the brush's
/// rasterization model: flow, spacing and tilt only mean anything to a
/// brush that stamps dabs.
fn brush_dynamics(state: &mut AppState, ui: &mut egui::Ui) {
    crate::ui::brush_picker::brush_head(state, ui);
    let dab = state.brush.mode == BrushMode::Dab;
    ui.horizontal(|ui| {
        ui.label("Model");
        ui.selectable_value(&mut state.brush.mode, BrushMode::Ribbon, "Ribbon")
            .on_hover_text(
                "One continuous band. Even density however slowly you draw, \
                 and no darkening where the stroke crosses itself — ink.",
            );
        ui.selectable_value(&mut state.brush.mode, BrushMode::Dab, "Dabs")
            .on_hover_text(
                "Stamps that build up where they overlap. Density comes from \
                 how much you go over the same ground — graphite.",
            );
    });

    if state.brush.mode == BrushMode::Krita {
        crate::ui::krita_editor::krita_editor(state, ui);
        krita_notes(state, ui);
        return;
    }

    ui.add(egui::Slider::new(&mut state.brush.hardness, 0.0..=1.0).text("Hardness"))
        .on_hover_text("Fraction of the radius that stays fully solid.");
    aliased_toggle(state, ui);
    ui.add(egui::Slider::new(&mut state.brush.softness, 0.2..=4.0).text("Softness"))
        .on_hover_text("Bends the edge falloff inwards. 1.0 is a plain taper.");
    ui.add(egui::Slider::new(&mut state.brush.grain, 0.0..=1.0).text("Grain"))
        .on_hover_text("How deeply the paper tooth eats into the stroke.");
    ui.add(egui::Slider::new(&mut state.brush.grain_scale, 0.5..=6.0).text("Grain scale"))
        .on_hover_text("Canvas pixels per grain texel — coarser paper as it rises.");
    brush_noise(state, ui);

    ui.add_enabled_ui(!dab, |ui| {
        ui.horizontal(|ui| {
            ui.label("Ends");
            ui.selectable_value(&mut state.brush.cap, StrokeCap::Round, "Round")
                .on_hover_text("The stroke ends in a half-circle.");
            ui.selectable_value(&mut state.brush.cap, StrokeCap::Flat, "Flat")
                .on_hover_text(
                    "Cut straight across where the pen touched down and lifted. \
                     A quick tap still leaves a dot.",
                );
        });
    });

    ui.add_enabled_ui(dab, |ui| {
        ui.add(egui::Slider::new(&mut state.brush.flow, 0.02..=1.0).text("Flow"))
            .on_hover_text("Alpha of a single stamp. Low values build density slowly.");
        ui.add(egui::Slider::new(&mut state.brush.spacing, 0.02..=1.0).text("Spacing"))
            .on_hover_text("Gap between stamps, as a fraction of the dab.");
    });

    ui.add(egui::Slider::new(&mut state.brush.size.amount, 0.0..=1.0).text(format!("Pres {} size", ic::ARROW_RIGHT)));
    ui.add(egui::Slider::new(&mut state.brush.size.gamma, 0.3..=3.0).text("Size curve"))
        .on_hover_text(
            "Below 1 the brush reaches full width the moment it touches; \
             above 1 it holds thin until you lean on it, which is what \
             gives a long taper.",
        );
    ui.add(egui::Slider::new(&mut state.brush.flow_dyn.amount, 0.0..=1.0).text(format!("Pres {} flow", ic::ARROW_RIGHT)));
    ui.add(egui::Slider::new(&mut state.brush.flow_dyn.gamma, 0.3..=3.0).text("Flow curve"));

    ui.add_enabled_ui(dab, |ui| {
        ui.add(
            egui::Slider::new(&mut state.brush.tilt_elongation, 0.0..=1.0).text(format!("Tilt {} shape", ic::ARROW_RIGHT)),
        )
        .on_hover_text("Leaning the pen flattens the dab across the lean.");
        ui.add(egui::Slider::new(&mut state.brush.tilt_size, 0.0..=1.0).text(format!("Tilt {} size", ic::ARROW_RIGHT)));
    });
    if dab && !state.pen.pen_active() {
        ui.label(
            egui::RichText::new("Tilt needs a tablet — mouse input reports none.")
                .small()
                .color(theme::text_muted()),
        );
    }
}

/// What still holds under a Krita preset: Size and Opacity are Krita's own
/// sliders, and tilt needs a pen.
fn krita_notes(state: &AppState, ui: &mut egui::Ui) {
    ui.label(
        egui::RichText::new("Size and Opacity work as Krita's own sliders.")
            .small()
            .color(theme::text_muted()),
    );
    if !state.pen.pen_active() {
        ui.label(
            egui::RichText::new("Tilt needs a tablet — mouse input reports none.")
                .small()
                .color(theme::text_muted()),
        );
    }
}

/// One `key   value` line of the tablet readout.
fn diag_row(ui: &mut egui::Ui, key: &str, value: String) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(key).color(theme::text_muted()).size(11.0));
        ui.label(egui::RichText::new(value).monospace().size(11.0));
    });
}

/// The screens, and where the tablet driver puts the pen on them. The usual
/// cause of a pen that covers only part of the window is a driver work area
/// spread over every monitor; this says so in as many words — going by what
/// the cursor shows, since drivers misreport their own area.
fn display_diagnostics(ui: &mut egui::Ui, d: &crate::input::tablet::PenDiagnostics) {
    use crate::input::tablet::{monitors_spanned, reach_fits_one_monitor, ScreenRect};
    let rect = |r: ScreenRect| format!("{}×{} @{},{}", r.w, r.h, r.x, r.y);
    let note = |ui: &mut egui::Ui, text: &str, bad: bool| {
        ui.label(
            egui::RichText::new(text)
                .color(if bad { theme::warn() } else { theme::text_muted() })
                .size(11.0),
        );
    };
    let monitors: Vec<String> = d
        .display
        .monitors
        .iter()
        .map(|&(m, primary)| format!("{}{}", rect(m), if primary { " (primary)" } else { "" }))
        .collect();
    diag_row(ui, "monitors", monitors.join(" · "));
    diag_row(ui, "desktop", rect(d.display.desktop));
    if let Some(a) = d.context_area {
        diag_row(ui, "context area", rect(a));
    }
    if let Some(h) = d.hwnd {
        let by_title = match d.hwnd_by_title {
            Some(t) if t == h => "same as by title".to_owned(),
            Some(t) => format!("by title {t:#x}"),
            None => "none by title".to_owned(),
        };
        diag_row(ui, "window", format!("{h:#x}, {by_title}"));
    }
    if let Some(area) = d.display.driver {
        diag_row(ui, "driver says", rect(area.screen));
        let driver_spans = monitors_spanned(area.screen, &d.display.monitors);
        match d.reach {
            Some((w, h)) => {
                diag_row(ui, "pen reaches", format!("{w:.0}×{h:.0}, measured from the cursor"));
                if !reach_fits_one_monitor((w, h), &d.display.monitors) {
                    note(
                        ui,
                        "the pen covers more than one monitor — set the driver's work area \
                         to one monitor so this window gets the whole tablet",
                        true,
                    );
                } else if driver_spans > 1 {
                    note(
                        ui,
                        "the driver names the whole desktop, but the cursor keeps to one \
                         monitor: the work area is set, and the pen is mapped from the cursor",
                        false,
                    );
                }
            }
            None if driver_spans > 1 => note(
                ui,
                &format!(
                    "the driver says the pen spans {driver_spans} monitors (some drivers \
                     always say so) — hover the pen over this window to measure"
                ),
                false,
            ),
            None => {}
        }
    }
    diag_row(ui, "ui scale", format!("{:.2} px/pt", ui.ctx().pixels_per_point()));
    if let Some((x, y)) = crate::input::screen_pixel::cursor_pos() {
        diag_row(ui, "cursor", format!("{x}, {y} desktop px"));
    }
    if d.reopens > 0 {
        let why = d.last_reopen.map_or("", |r| r.label());
        diag_row(ui, "reopened", format!("{}× (last: {why})", d.reopens));
    }
}

/// What the tablet driver is actually reporting.
///
/// A release build has no console, so nothing this module logs is reachable
/// when it matters. And a tablet whose axis mapping is wrong does not fail —
/// it draws, confidently, somewhere else. The number that settles it is the
/// last line: the gap between where the pen says it is and where the cursor
/// is. If that grows the further you get from the middle of the screen, an
/// axis is inverted.
fn tablet_diagnostics(state: &mut AppState, ui: &mut egui::Ui) {
    let d = state.pen.diagnostics();
    let cursor = ui.input(|i| i.pointer.latest_pos());

    if ui
        .small_button("Reconnect tablet")
        .on_hover_text(
            "Close and reopen the connection to the tablet driver. It also \
             reopens by itself when monitors or the driver's work area change.",
        )
        .clicked()
    {
        state.pen.reconnect();
    }
    ui.horizontal(|ui| {
        if state.pen_record.is_some() {
            ui.label(
                egui::RichText::new("recording — sweep the pen over the tablet, edge to edge")
                    .color(theme::warn())
                    .size(11.0),
            );
        } else if ui
            .small_button("Record pen (6 s)")
            .on_hover_text(
                "Writes where the pen, the cursor and this app's pointer are, frame by \
                 frame, while this window is active — what a screenshot of this readout \
                 can't show, since the screenshot tool takes over.",
            )
            .clicked()
        {
            state.pen_record_saved = None;
            state.pen_record = Some(crate::input::pen_record::PenRecord::start(&state.pen));
        }
    });
    match &state.pen_record_saved {
        Some(Ok(path)) => {
            ui.label(egui::RichText::new(format!("saved {}", path.display())).color(theme::text_muted()).size(11.0));
        }
        Some(Err(e)) => {
            ui.label(egui::RichText::new(format!("couldn't save: {e}")).color(theme::warn()).size(11.0));
        }
        None => {}
    }
    display_diagnostics(ui, &d);

    if !d.backend {
        let mut text = match &d.init_error {
            Some(e) => format!("No tablet connection: {e}"),
            None => "No tablet connection yet.".to_owned(),
        };
        if d.waiting_for_reconnect {
            text.push_str(" Install or start the tablet driver, then press Reconnect.");
        } else if let Some(wait) = d.retry_in {
            text.push_str(&format!(" Trying again in {:.0} s.", wait.as_secs_f32().ceil()));
        }
        ui.label(egui::RichText::new(text).color(theme::text_muted()).size(11.0));
        return;
    }

    diag_row(
        ui,
        "packets",
        format!(
            "{} this frame, {} peak, {} total",
            d.packets_this_frame, d.max_packets_per_frame, d.total_packets
        ),
    );
    // The stride question, answered. 76 bytes on a 64-bit build means the
    // driver granted every field; anything less means the packet is shorter
    // than the reference struct, which is the case that used to misread every
    // packet after the first in a batch.
    diag_row(
        ui,
        "packet",
        format!(
            "{} bytes, mask {:#06x}, x {:?} y {:?} pressure {:?} tilt {:?}",
            d.layout.size, d.layout.mask, d.layout.x, d.layout.y, d.layout.pressure,
            d.layout.orientation
        ),
    );
    // What Krita's rotation, tangential and speed sensors read from the pen.
    if let Some(p) = state.pen.last_packet() {
        diag_row(
            ui,
            "twist / wheel",
            format!(
                "{:.1}° / {:.2}{}",
                p.rotation,
                p.tangential,
                if d.layout.time.is_some() { ", packet time" } else { ", frame time" }
            ),
        );
    }
    diag_row(
        ui,
        "rejected",
        format!(
            "{} batches, {} stray packets, {} full drains",
            state.pen_batches_rejected, state.pen_packets_dropped, d.drained_full
        ),
    );
    // A pen stroke should read "0 cursor": any cursor sample in it is a
    // whole-pixel position among sub-pixel ones, and shows up as a kink.
    diag_row(
        ui,
        "last stroke",
        format!(
            "{} pen / {} cursor samples",
            state.stroke_pen_samples, state.stroke_mouse_samples
        ),
    );
    diag_row(ui, "pressure", format!("{:.3}", d.pressure));
    diag_row(ui, "tilt", format!("{:.1}, {:.1} deg", d.tilt.0, d.tilt.1));
    {
        // The same tilt as a Krita brush reads it: whole degrees, then its
        // elevation and direction sensors.
        use crate::tools::krita::{qt_tilt, sensors};
        let info = sensors::PaintInfo {
            x_tilt: qt_tilt(d.tilt.0) as f64,
            y_tilt: qt_tilt(d.tilt.1) as f64,
            ..Default::default()
        };
        diag_row(
            ui,
            "krita tilt",
            format!(
                "elevation {:.2}, direction {:.0} deg",
                sensors::tilt_elevation(&info, 60.0, 60.0, true),
                sensors::tilt_direction(&info, false).to_degrees()
            ),
        );
    }
    diag_row(
        ui,
        "map x",
        format!("origin {:.0}, packet origin {:.0}, {:.5} px/unit", d.map_x.0, d.map_x.1, d.map_x.2),
    );
    diag_row(
        ui,
        "map y",
        format!("origin {:.0}, packet origin {:.0}, {:.5} px/unit", d.map_y.0, d.map_y.1, d.map_y.2),
    );
    // What the positions actually go through once learned — the rows above
    // are only what the driver claims.
    for (name, fit) in [("fit x", d.fit_x), ("fit y", d.fit_y)] {
        let text = match fit {
            Some(f) => format!(
                "origin {:.1}, {:.5} px/unit, rms {:.2} px",
                f.origin, f.scale, f.rms
            ),
            None => format!("learning, {} pairs — move the pen around", d.fit_pairs),
        };
        diag_row(ui, name, text);
    }
    if let Some((rx, ry)) = d.last_raw {
        diag_row(ui, "raw", format!("{rx}, {ry}"));
    }
    if let Some((mx, my)) = d.last_mapped {
        diag_row(ui, "mapped", format!("{mx:.1}, {my:.1} desktop px"));
    }
    if let Some((ox, oy)) = d.client_origin {
        diag_row(ui, "client origin", format!("{ox:.0}, {oy:.0}"));
    }
    if d.queue_overflowed {
        ui.label(
            egui::RichText::new("packet queue has overflowed")
                .color(theme::warn())
                .size(11.0),
        );
    }

    // The one that matters.
    let ppp = ui.ctx().pixels_per_point();
    match (d.last_mapped, d.client_origin, cursor) {
        (Some((mx, my)), Some((ox, oy)), Some(c)) => {
            let pen = egui::pos2((mx - ox) / ppp, (my - oy) / ppp);
            let (dx, dy) = (pen.x - c.x, pen.y - c.y);
            let bad = dx.abs() > 4.0 || dy.abs() > 4.0;
            ui.label(
                egui::RichText::new(format!("pen - cursor: {dx:+.1}, {dy:+.1} pt"))
                    .monospace()
                    .size(11.0)
                    .color(if bad { theme::warn() } else { theme::accent() }),
            )
            .on_hover_text(
                "Move the pen around the screen with this open. Both numbers should \
                 stay near zero. One that is near zero across the middle of the \
                 screen and grows towards the edges means that axis is inverted.",
            );
        }
        _ => {
            diag_row(ui, "pen - cursor", "hover the pen over the window".into());
        }
    }
}

/// Line smoothing controls, mirroring Krita's freehand tool options.
///
/// Basic is the default in both apps, and it does no positional filtering at
/// all — a clean line comes from sub-pixel tablet input and the Bezier fit
/// through it, not from averaging the hand away. Weighted is there for people
/// who want the extra help and can live with the lag it costs.
fn smoothing_controls(o: &mut SmoothingOptions, ui: &mut egui::Ui, hint: &str) {
    let label = match o.kind {
        Smoothing::None => "None",
        Smoothing::Basic => "Basic",
        Smoothing::Weighted => "Weighted",
        Smoothing::Stabilizer => "Stabilizer",
    };
    egui::ComboBox::from_id_salt("smoothing_kind")
        .selected_text(label)
        .show_ui(ui, |ui| {
            ui.selectable_value(&mut o.kind, Smoothing::None, "None")
                .on_hover_text("Straight lines between raw samples.");
            ui.selectable_value(&mut o.kind, Smoothing::Basic, "Basic")
                .on_hover_text(
                    "Krita's default. No averaging — samples are joined by a cubic \
                     Bezier fitted to the local tangents.",
                );
            ui.selectable_value(&mut o.kind, Smoothing::Weighted, "Weighted")
                .on_hover_text(
                    "A gaussian average over the recent samples, then the same \
                     Bezier fit. Steadier, at the cost of the stroke trailing \
                     the pen.",
                );
            ui.selectable_value(&mut o.kind, Smoothing::Stabilizer, "Stabilizer")
                .on_hover_text(
                    "Krita's stabilizer: the line follows the pen on a timer, \
                     averaging away the hand's shake, and can trail it on a string.",
                );
        })
        .response
        .on_hover_text(hint);

    if o.kind == Smoothing::Stabilizer {
        stabilizer_controls(o, ui);
        return;
    }

    ui.add_enabled_ui(o.kind == Smoothing::Weighted, |ui| {
        // Krita keeps a separate width for fast strokes. Dragging the main
        // slider carries the other with it unless the artist has deliberately
        // split them, which is the same thing Krita's linked-ratio button does.
        let linked = (o.distance_min - o.distance_max).abs() < 0.01;
        let resp = ui.add(
            egui::Slider::new(&mut o.distance_max, 3.0..=200.0).text("Distance"),
        );
        if linked && resp.changed() {
            o.distance_min = o.distance_max;
        }
        ui.add(
            egui::Slider::new(&mut o.distance_min, 3.0..=200.0)
                .text("Distance (fast)"),
        )
        .on_hover_text("Filter width once the pen is moving quickly.");
        ui.add(
            egui::Slider::new(&mut o.tail_aggressiveness, 0.0..=1.0)
                .text("Tail aggressiveness"),
        )
        .on_hover_text("How hard the filter resists the thinning at a stroke's start.");
        ui.checkbox(&mut o.smooth_pressure, "Smooth pressure")
            .on_hover_text("Run pressure through the same filter as position.");
        ui.checkbox(&mut o.scalable_distance, "Scale distance with zoom")
            .on_hover_text(
                "Measure the distance above in screen pixels rather than canvas \
                 pixels, so smoothing feels the same at every zoom. Off, a \
                 zoomed-out stroke is barely smoothed at all.",
            );
    });
}

/// What the smoothing picker belongs to, and the keys that change it
/// without opening this window.
fn smoothing_hint(state: &AppState) -> String {
    let mut hint = "This pen's own: every pen slot and the Eraser keep their own smoothing.".to_owned();
    for (action, what) in [(Action::StabilizerToggle, "Stabilizer on / off"), (Action::SmoothingCycle, "next kind")] {
        let key = combo_text(state, action);
        if !key.is_empty() {
            hint += &format!("\n{key}: {what}");
        }
    }
    hint
}

/// Krita's Stabilizer options.
fn stabilizer_controls(o: &mut SmoothingOptions, ui: &mut egui::Ui) {
    let linked = (o.distance_min - o.distance_max).abs() < 0.01;
    let resp = ui
        .add(egui::Slider::new(&mut o.distance_max, 3.0..=1000.0).logarithmic(true).text("Distance"))
        .on_hover_text("How much movement each point of the line averages, in milliseconds. Higher is steadier and trails further behind.");
    if linked && resp.changed() {
        o.distance_min = o.distance_max;
    }
    ui.checkbox(&mut o.use_delay, "Delay")
        .on_hover_text("Hold the line back on a string: nothing is drawn until the pen is this far from the line's end.");
    ui.add_enabled(
        o.use_delay,
        egui::Slider::new(&mut o.delay_distance, 5.0..=500.0).text("Delay distance").suffix(" px"),
    );
    ui.checkbox(&mut o.finish_stabilized, "Finish line")
        .on_hover_text("At pen-up, draw the line on to where the pen lifted.");
    ui.checkbox(&mut o.stabilize_sensors, "Stabilize sensors")
        .on_hover_text("Average pressure and tilt along with position.");
    ui.checkbox(&mut o.scalable_distance, "Scale distance with zoom")
        .on_hover_text("On, the distance is the same number of samples at every zoom; off, it shrinks as you zoom in.");
}

/// The Loop toggle shared by both timeline windows. One flag covers playback,
/// wheel scrub and the frame step actions, so "loop off" means the same thing
/// however the playhead is being moved.
/// The Timeline's and the mini timeline's Play / Pause button. Shift-click
/// pauses where the playhead is instead of going back to the start frame.
fn play_button(state: &AppState, ui: &mut egui::Ui, icon: &str) -> egui::Response {
    let base = if state.playback.playing {
        format!(
            "Pause, back on the frame playback started on. Shift-click, or {}, to stay where it stops",
            combo_text(state, Action::PlayPauseHere)
        )
    } else {
        "Play".to_string()
    };
    let tip = tip(state, Action::PlayPause, &base);
    theme::icon_button(ui, icon, &tip)
}

fn loop_toggle(ui: &mut egui::Ui, state: &AppState) -> egui::Response {
    let mut tip = if state.loop_timeline {
        "Loop on — playback repeats, and stepping wraps at both ends"
    } else {
        "Loop off — playback stops at the end, and stepping clamps"
    }
    .to_string();
    let p = &state.project;
    if p.whole_loop() {
        tip.push_str("\n\nTo play part of the timeline, right-click its frame numbers.");
    } else {
        tip.push_str(&format!(
            "\n\nPlaying frames {}–{} only. Right-click the frame numbers to change that.",
            p.loop_start,
            p.loop_end.saturating_sub(1),
        ));
    }
    theme::icon_toggle(ui, ic::REPEAT, &tip, state.loop_timeline)
}

/// The mini bar's slot for the active layer's name, in points: room for
/// the 18 characters it cuts a name to.
const MINI_BAR_NAME_W: f32 = 140.0;

fn mini_timeline_window(state: &mut AppState, ctx: &egui::Context) {
    egui::Window::new("mini_timeline")
        .title_bar(false)
        .resizable(false)
        .collapsible(false)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -12.0))
        .default_width(360.0)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                let play_icon = if state.playback.playing {
                    ic::PAUSE
                } else {
                    ic::PLAY
                };
                if play_button(state, ui, play_icon).clicked() {
                    let now = ctx.input(|i| i.time);
                    if ui.input(|i| i.modifiers.shift) {
                        state.play_pause_here(Some(now));
                    } else {
                        state.play_pause(Some(now));
                    }
                }
                if loop_toggle(ui, state).clicked() {
                    state.loop_timeline = !state.loop_timeline;
                }
                let prev_tip = tip(state, Action::FramePrev, "Step back");
                if theme::icon_button(ui, ic::CARET_LEFT, &prev_tip).clicked() {
                    state.project.step(-state.frame_step_delta(), state.loop_timeline);
                }
                let next_tip = tip(state, Action::FrameNext, "Step forward");
                if theme::icon_button(ui, ic::CARET_RIGHT, &next_tip).clicked() {
                    state.project.step(state.frame_step_delta(), state.loop_timeline);
                }
                // Jump drawing-to-drawing, skipping holds. Resolved before
                // the closures: `add_enabled_ui` borrows `state` for the
                // duration, so the target frame has to be in hand first.
                let key_prev = state.project.prev_key_frame();
                let key_next = state.project.next_key_frame();
                let key_prev_tip = key_jump_tip(state, Action::KeyJumpPrev, "Previous drawing key");
                ui.add_enabled_ui(key_prev.is_some(), |ui| {
                    if theme::icon_button(ui, ic::CARET_LINE_LEFT, &key_prev_tip).clicked() {
                        state.project.goto(key_prev.unwrap_or_default());
                    }
                });
                let key_next_tip = key_jump_tip(state, Action::KeyJumpNext, "Next drawing key");
                ui.add_enabled_ui(key_next.is_some(), |ui| {
                    if theme::icon_button(ui, ic::CARET_LINE_RIGHT, &key_next_tip).clicked() {
                        state.project.goto(key_next.unwrap_or_default());
                    }
                });
                // Same step size as the timeline panel. Drag-only here: the
                // panels-hidden path surrenders keyboard focus every frame.
                ui.add(
                    egui::DragValue::new(&mut state.frame_step)
                        .range(1..=999)
                        .speed(1)
                        .prefix("×"),
                )
                .on_hover_text("Step size (move / insert)");
                ui.separator();
                // The bar sits centred, so anything that changes its width
                // moves every button on it. The counter gets a slot wide
                // enough for four-digit counts, the name below a fixed one.
                // Frames count from 0, as on the Timeline's ruler.
                let n = state.project.frame_count.max(1);
                let digits = n.to_string().len().max(4);
                let counter = egui::RichText::new(format!(
                    "{:>digits$} / {n:<digits$}",
                    state.project.current_frame
                ))
                .monospace()
                .color(theme::text());
                let font = egui::TextStyle::Monospace.resolve(ui.style());
                let slot = ui.fonts(|f| f.glyph_width(&font, '0')) * (digits * 2 + 3) as f32;
                ui.add_sized([slot, ui.spacing().interact_size.y], egui::Label::new(counter));
                ui.separator();
                // Active tool icon + brush colour swatch.
                ui.label(
                    egui::RichText::new(tool_icon(state, state.tool))
                        .size(15.0)
                        .color(theme::text()),
                )
                .on_hover_text(tool_name(state, state.tool));
                let c = state.brush.color;
                let (rect, _) = ui.allocate_exact_size(egui::vec2(13.0, 13.0), Sense::hover());
                ui.painter().rect_filled(
                    rect,
                    3.0,
                    Color32::from_rgb(c[0], c[1], c[2]),
                );
                ui.painter()
                    .rect_stroke(rect, 3.0, Stroke::new(1.0, theme::stroke_thin()));
                // Which layer the layer keys landed on — the Layers panel is
                // hidden whenever this bar is up. Long names are cut short,
                // and wide glyphs further, in a slot of their own, so the bar
                // keeps its width.
                if let Some(l) = state.project.layers.get(state.project.current_layer) {
                    ui.separator();
                    let name: String = if l.name.chars().count() > 18 {
                        l.name.chars().take(17).chain(['…']).collect()
                    } else {
                        l.name.clone()
                    };
                    let size = egui::vec2(MINI_BAR_NAME_W, ui.spacing().interact_size.y);
                    ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(Align::Center), |ui| {
                        ui.set_min_size(size);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!("{} {name}", ic::STACK)).color(theme::text()),
                            )
                            .truncate(),
                        )
                        .on_hover_text(format!("Active layer: {}", l.name));
                    });
                }
            });
            ui.add_space(3.0);
            mini_frame_dots(state, ui);
        });
}

/// Phosphor icon for a tool — shared by the mini bar. A pen slot's is the
/// one it was given.
fn tool_icon(state: &AppState, tool: ActiveTool) -> &'static str {
    match tool {
        ActiveTool::Pen(i) => state.pens.get(i as usize).map_or(ic::PENCIL, |p| p.glyph()),
        ActiveTool::Eraser => ic::ERASER,
        ActiveTool::Fill => ic::PAINT_BUCKET,
        ActiveTool::Shape => ic::SHAPES,
        ActiveTool::Tracker => ic::CROSSHAIR,
        ActiveTool::Lasso => ic::LASSO,
        ActiveTool::Perspective => ic::PERSPECTIVE,
        ActiveTool::Liquify => ic::DROP,
    }
}

/// A tool's name as the Tools panel heads its options. A pen slot's is the
/// one it was given.
fn tool_name(state: &AppState, tool: ActiveTool) -> String {
    let name = match tool {
        ActiveTool::Pen(i) => return state.pen_name(i as usize),
        ActiveTool::Eraser => "Eraser",
        ActiveTool::Fill => "Fill",
        ActiveTool::Shape => "Shape",
        ActiveTool::Tracker => "Tracker",
        ActiveTool::Lasso => "Lasso select",
        ActiveTool::Perspective => "Perspective grid",
        ActiveTool::Liquify => "Liquify",
    };
    name.to_owned()
}

/// Minimal frame indicator for the mini bar: one fixed-size dot per frame,
/// active filled. Horizontally scrollable so dots stay distinguishable on long
/// timelines; auto-scrolls to keep the active frame in view. Click / drag to
/// scrub. (Unhide the full Timeline panel for detail.)
fn mini_frame_dots(state: &mut AppState, ui: &mut egui::Ui) {
    let n = state.project.frame_count.max(1);
    let cur = state.project.current_frame;
    let (layer_keys, camera_keys) = key_flags(state, n);
    let mut grid_keys = vec![false; n];
    let grid_color = grid_key_marks(state).map(|(frames, color)| {
        for f in frames.into_iter().filter(|&f| f < n) {
            grid_keys[f] = true;
        }
        color
    });
    let dot_step = 14.0;
    let height = 16.0;
    let view_w = 320.0_f32;

    // Room for the scroll bar whether it shows or not: it turning up on a
    // long scene made the whole bar taller.
    let full = height + ui.spacing().scroll.allocated_width();
    ui.scope(|ui| {
        ui.set_min_height(full);
        egui::ScrollArea::horizontal()
            .max_width(view_w)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                let total_w = (n as f32 * dot_step).max(view_w);
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(total_w, height), Sense::click_and_drag());
                let painter = ui.painter_at(rect);
                let cy = rect.center().y;

                for i in 0..n {
                    let center = egui::pos2(rect.min.x + (i as f32 + 0.5) * dot_step, cy);
                    if i == cur {
                        painter.circle_filled(center, 4.0, theme::accent());
                        painter.circle_stroke(center, 5.5, Stroke::new(1.0, theme::accent()));
                    } else {
                        let in_loop = i >= state.project.loop_start && i < state.project.loop_end;
                        let col = if in_loop { theme::text_muted() } else { theme::bg_hover() };
                        painter.circle_filled(center, 2.6, col);
                    }
                    // Keyed frames get a tick under the dot — the layer, the
                    // active grid and the camera, side by side when they share a
                    // frame, in the colours the full timeline uses.
                    let ty = rect.max.y - 1.5;
                    let ticks: Vec<Color32> = [
                        (layer_keys[i], theme::key_layer()),
                        (grid_keys[i], grid_color.unwrap_or(theme::key_layer())),
                        (camera_keys[i], theme::key_camera()),
                    ]
                    .into_iter()
                    .filter_map(|(on, c)| on.then_some(c))
                    .collect();
                    let x0 = center.x - (ticks.len() as f32 - 1.0) * 2.5;
                    for (k, c) in ticks.into_iter().enumerate() {
                        painter.circle_filled(egui::pos2(x0 + k as f32 * 5.0, ty), 1.5, c);
                    }
                }

                // Auto-scroll to the active dot only when the frame changes, so the
                // user can still scroll freely the rest of the time.
                let mem_id = ui.id().with("mini_dots_frame");
                let last: Option<usize> = ui.data(|d| d.get_temp(mem_id));
                if last != Some(cur) {
                    let active = egui::Rect::from_center_size(
                        egui::pos2(rect.min.x + (cur as f32 + 0.5) * dot_step, cy),
                        egui::vec2(dot_step * 3.0, height),
                    );
                    ui.scroll_to_rect(active, Some(Align::Center));
                    ui.data_mut(|d| d.insert_temp(mem_id, cur));
                }

                if resp.dragged() || resp.clicked() {
                    if let Some(pos) = resp.interact_pointer_pos() {
                        let rel = ((pos.x - rect.min.x) / dot_step).floor() as isize;
                        let idx = rel.clamp(0, n as isize - 1) as usize;
                        state.project.goto(idx);
                    }
                }
            });
    });
}

/// The active grid's keyed frames and its colour, while grids are on show —
/// the perspective tool is up, or "Show grids" is on — and it has keys.
pub(crate) fn grid_key_marks(state: &AppState) -> Option<(Vec<usize>, Color32)> {
    let shown = state.tool == ActiveTool::Perspective || state.perspective.show;
    let g = state.perspective.active_grid().filter(|g| shown && g.visible && !g.keys.is_empty())?;
    let [r, gr, b] = g.color;
    Some((g.keys.iter().map(|k| k.frame).collect(), Color32::from_rgb(r, gr, b)))
}

/// Per-frame "is there a key here" flags for the active layer's transform and
/// for the camera, as two `n`-long tables.
///
/// Built once per timeline widget rather than probed inside the draw loop:
/// `has_transform_key` is a linear scan, so asking it per frame is quadratic on
/// a long scene.
fn key_flags(state: &AppState, n: usize) -> (Vec<bool>, Vec<bool>) {
    let mut layer = vec![false; n];
    let mut camera = vec![false; n];
    if let Some(l) = state.project.layers.get(state.project.current_layer) {
        for k in &l.transform_keys {
            if k.frame < n {
                layer[k.frame] = true;
            }
        }
    }
    for k in &state.project.camera_keys {
        if k.frame < n {
            camera[k.frame] = true;
        }
    }
    (layer, camera)
}

fn onion_content(state: &mut AppState, ui: &mut egui::Ui) {
    let key = state.shortcuts.get(Action::OnionToggle).map(|c| c.display());
    // The bars take the height the panel has beyond everything under them,
    // as tall as that was last frame: drag the panel taller and they grow.
    // Never shorter than `STRIP_BAR_H`; past that the panel grows instead.
    // Floored, and less the title-bar shortfall, so it can't creep. Before
    // the rest has been measured once, the shortest.
    let below_id = ui.id().with("onion_below_h");
    let shortfall = title_bar_shortfall(ui.ctx(), PanelId::Onion);
    let bar_h = ui.data(|d| d.get_temp::<f32>(below_id)).map_or(STRIP_BAR_H, |below| {
        (ui.available_height() - STRIP_NUM_H - STRIP_GAP - below - shortfall)
            .floor()
            .max(STRIP_BAR_H)
    });
    onion_strip(&mut state.onion, key.as_deref(), bar_h, ui);
    let strip_bottom = ui.min_rect().bottom();

    // Everything else, in a child that claims no room by itself — the
    // Layers list's rule. A pin added makes it taller than the bars made
    // room for; claiming that would grow the panel for good, so while the
    // bars can still shrink the overflow is clipped for the frame, and the
    // bars give it room next frame.
    let squeezable = bar_h > STRIP_BAR_H;
    let bottom = ui.max_rect().bottom() - shortfall;
    let mut rest = ui.new_child(egui::UiBuilder::new().id_salt("onion_rest"));
    if squeezable {
        let mut clip = rest.clip_rect();
        clip.max.y = clip.max.y.min(bottom);
        rest.set_clip_rect(clip);
    }
    onion_settings(state, &mut rest);
    let r = rest.min_rect();
    ui.data_mut(|d| d.insert_temp(below_id, r.bottom() - strip_bottom));
    let claim = if squeezable { r.bottom().min(bottom).max(r.top()) } else { r.bottom() };
    ui.advance_cursor_after_rect(Rect::from_min_max(r.min, egui::pos2(r.max.x, claim)));
}

/// The Onion panel under the strip: stepping, Reset, the tints and the pins.
fn onion_settings(state: &mut AppState, ui: &mut egui::Ui) {
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.onion.by_key, "Step by drawings")
            .on_hover_text(
                "Count distinct drawings instead of frames, so on twos and \
                 threes −2 is the drawing before the previous one rather \
                 than two frames of the same held one.\n\nOff: steps frame \
                 by frame, and a hold simply shows fewer ghosts.",
            );
        let reset_w = button_width(ui, "Reset", 0.0);
        pad_to_right(ui, reset_w);
        let reset = ui
            .button("Reset")
            .on_hover_text("Bars back to the default fade, three lit each way");
        if reset.clicked() {
            state.onion.reset_bars();
        }
    });
    // Past on the left, future on the right, as in the strip. Right-to-left
    // inside the row, so it's only as tall as the row; the row above already
    // keeps the panel wide enough for both.
    ui.horizontal(|ui| {
        color_picker_u8(ui, "Prev", &mut state.onion.prev_tint);
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            color_picker_u8(ui, "Next", &mut state.onion.next_tint);
        });
    });
    ui.add_space(6.0);
    onion_pins_content(state, ui);
}

/// Width of a button showing `text`, at least `min`.
fn button_width(ui: &egui::Ui, text: impl Into<egui::WidgetText>, min: f32) -> f32 {
    let w = text
        .into()
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Button)
        .size()
        .x;
    (w + 2.0 * ui.spacing().button_padding.x).max(min)
}

/// Space a row out so a `w`-wide widget added next ends at its right edge,
/// floored and a pixel short. In place of a right-to-left layout, which on a
/// narrow panel overlaps what's before it rather than keeping the panel wide
/// enough; and a row a hair too wide grows the panel a little every frame.
fn pad_to_right(ui: &mut egui::Ui, w: f32) {
    let pad = (ui.available_width() - w.ceil() - 1.0).floor();
    if pad > 0.0 {
        ui.add_space(pad);
    }
}

/// Tooltip of a layer's onion toggle, in the Layers panel and the tracks.
pub(crate) fn layer_onion_tip(on: bool) -> &'static str {
    if on {
        "Onion skin on: this layer's ghosts show even while another layer is \
         active. Click to show them only while it's the active layer."
    } else {
        "Onion skin follows the active layer: ghosts show while this one is \
         selected. Click to keep them on while another layer is active."
    }
}

/// Onion strip heights: the offset numbers, the gap, and the bars at their
/// shortest. A taller panel makes the bars taller.
const STRIP_NUM_H: f32 = 16.0;
const STRIP_GAP: f32 = 3.0;
const STRIP_BAR_H: f32 = 46.0;

/// The offset a strip column stands for: `−8 … −1`, then 0 (`None`), then
/// `1 … 8`.
fn strip_offset(i: usize) -> Option<(u8, OnionDirection)> {
    let r = usize::from(ONION_RANGE);
    match i.cmp(&r) {
        std::cmp::Ordering::Less => Some(((r - i) as u8, OnionDirection::Prev)),
        std::cmp::Ordering::Equal => None,
        std::cmp::Ordering::Greater => Some(((i - r) as u8, OnionDirection::Next)),
    }
}

/// The Krita-style strip, `−8 … 0 … 8`. A lit number shows that ghost and
/// its bar sets how strongly; Alt-click shows only that one, and again
/// brings the rest back. 0 switches the onion skin on and off. One drag
/// over the bars sets every bar it crosses. The bars are `bar_h` tall.
fn onion_strip(onion: &mut OnionConfig, key: Option<&str>, bar_h: f32, ui: &mut egui::Ui) {
    let n = 2 * usize::from(ONION_RANGE) + 1;
    // Floored, so the strip never asks for a fraction more than the panel
    // has — that would grow it a hair every frame.
    let width = ui.available_width().floor().max(n as f32 * 6.0);
    let col_w = width / n as f32;
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(width, STRIP_NUM_H + STRIP_GAP + bar_h),
        Sense::hover(),
    );
    let id = ui.id().with("onion_strip");
    let bars = Rect::from_min_max(egui::pos2(rect.min.x, rect.max.y - bar_h), rect.max);
    let col_x = |i: usize| rect.min.x + i as f32 * col_w;
    let col_at = |x: f32| (((x - rect.min.x) / col_w).floor().max(0.0) as usize).min(n - 1);
    let value_at = |y: f32| ((bars.max.y - y) / bars.height()).clamp(0.0, 1.0);
    let unit = if onion.by_key { "drawing" } else { "frame" };

    // Bars: a press sets the bar under it, and a drag sweeps — every column
    // between the last pointer position and this one takes the height the
    // line between them has there, so a fast sweep leaves no gaps.
    let bar_resp = ui.interact(bars, id.with("bars"), Sense::click_and_drag());
    let last_id = id.with("last");
    let mut held_col = None;
    if bar_resp.is_pointer_button_down_on() {
        if let Some(p) = bar_resp.interact_pointer_pos() {
            let a: egui::Pos2 = ui.data(|d| d.get_temp(last_id)).unwrap_or(p);
            let (ca, cb) = (col_at(a.x), col_at(p.x));
            for c in ca.min(cb)..=ca.max(cb) {
                let Some((k, dir)) = strip_offset(c) else {
                    continue;
                };
                // The column the sweep started from was set last frame.
                if c == ca && ca != cb {
                    continue;
                }
                let y = if c == cb {
                    p.y
                } else {
                    let cx = col_x(c) + col_w / 2.0;
                    let t = ((cx - a.x) / (p.x - a.x)).clamp(0.0, 1.0);
                    a.y + t * (p.y - a.y)
                };
                onion.set_opacity(k, dir, (value_at(y) * 100.0).round() / 100.0);
            }
            ui.data_mut(|d| d.insert_temp(last_id, p));
            held_col = Some(cb);
        }
    } else {
        ui.data_mut(|d| d.remove::<egui::Pos2>(last_id));
    }
    let show_value = held_col.or_else(|| bar_resp.hover_pos().map(|p| col_at(p.x)));
    bar_resp.on_hover_text(
        "Drag a bar up or down to set how strongly that ghost shows. \
         Drag across to set several in one go.",
    );

    let alt = ui.input(|i| i.modifiers.alt);
    let painter = ui.painter_at(rect);
    let font = egui::FontId::proportional(9.5);
    // Room for the minus sign? On a narrow panel the side says it.
    let signed = col_w >= 12.5;
    for i in 0..n {
        let x0 = col_x(i);
        let num = Rect::from_min_size(egui::pos2(x0, rect.min.y), egui::vec2(col_w, STRIP_NUM_H))
            .shrink2(egui::vec2(0.5, 0.0));
        let slot = Rect::from_min_max(egui::pos2(x0, bars.min.y), egui::pos2(x0 + col_w, bars.max.y))
            .shrink2(egui::vec2(1.0, 0.0));
        // Drags too, though a number does nothing with one: egui hands a
        // near miss on a click-only widget to the panel's move handle, so a
        // grab a pixel off the top row would drag the panel.
        let resp = ui.interact(num, id.with(("num", i)), Sense::click_and_drag());
        let Some((k, dir)) = strip_offset(i) else {
            // 0: the current frame, and the switch for the whole skin.
            let on = onion.enabled;
            let text = if on {
                painter.rect_filled(num, 3.0, theme::accent());
                theme::accent_text()
            } else {
                painter.rect_stroke(num, 3.0, Stroke::new(1.0, theme::stroke_thin()));
                theme::text_muted()
            };
            if resp.hovered() {
                painter.rect_stroke(num, 3.0, Stroke::new(1.0, theme::text()));
            }
            painter.text(num.center(), egui::Align2::CENTER_CENTER, "0", font.clone(), text);
            painter.vline(slot.center().x, slot.y_range().shrink(4.0), Stroke::new(1.0, theme::stroke_thin()));
            let what = if on { "on — click to turn it off" } else { "off — click to turn it on" };
            let key = key.map_or(String::new(), |k| format!("  ({k})"));
            if resp.on_hover_text(format!("Onion skin is {what}{key}")).clicked() {
                onion.enabled = !on;
            }
            continue;
        };
        let shown = onion.is_shown(k, dir);
        let [r, g, b] = onion.tint_rgb(dir);
        // Off, the lit offsets still read as lit, just quieter.
        let tint = Color32::from_rgb(r, g, b).gamma_multiply(if onion.enabled { 1.0 } else { 0.45 });

        // The number.
        let text = if shown {
            painter.rect_filled(num, 3.0, tint);
            let luma = 0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32;
            if luma > 150.0 && onion.enabled { Color32::BLACK } else { Color32::WHITE }
        } else {
            theme::text_muted()
        };
        if onion.is_soloed(k, dir) {
            painter.rect_stroke(num, 3.0, Stroke::new(1.5, theme::accent()));
        } else if resp.hovered() {
            painter.rect_stroke(num, 3.0, Stroke::new(1.0, theme::text()));
        }
        let label = match dir {
            OnionDirection::Prev if signed => format!("\u{2212}{k}"),
            _ => k.to_string(),
        };
        painter.text(num.center(), egui::Align2::CENTER_CENTER, label, font.clone(), text);

        // The bar.
        let v = onion.opacity(k, dir);
        painter.rect_filled(slot, 2.0, theme::well());
        if v > 0.0 {
            let h = (v * slot.height()).max(1.0);
            let fill = Rect::from_min_max(egui::pos2(slot.min.x, slot.max.y - h), slot.max);
            painter.rect_filled(fill, 2.0, if shown { tint } else { theme::bar() });
        }
        if show_value == Some(i) {
            painter.text(
                egui::pos2(slot.center().x, slot.min.y + 6.0),
                egui::Align2::CENTER_CENTER,
                format!("{:.0}", v * 100.0),
                egui::FontId::proportional(8.5),
                theme::text(),
            );
        }

        let way = match dir {
            OnionDirection::Prev => "back",
            OnionDirection::Next => "ahead",
        };
        let plural = if k == 1 { "" } else { "s" };
        let state = if shown { "shown — click to hide" } else { "hidden — click to show" };
        let tip = format!(
            "{k} {unit}{plural} {way}, {:.0}%: {state}.\nAlt-click to show only this one.",
            v * 100.0
        );
        if resp.on_hover_text(tip).clicked() {
            if alt {
                onion.solo(k, dir);
            } else {
                onion.toggle_shown(k, dir);
            }
        }
    }
}

/// Pinned frames of the active layer: pin one by number or from the
/// playhead, then recolour, hide or remove each.
fn onion_pins_content(state: &mut AppState, ui: &mut egui::Ui) {
    theme::section_header(ui, ic::PUSH_PIN, "Pinned frames");
    let count = state.project.frame_count.max(1);
    let cur = state.project.current_frame;
    let li = state.project.current_layer;
    let start_opacity = state.onion.pin_opacity();
    let pin_tip = tip(
        state,
        Action::OnionPinFrame,
        "Pin the current frame. Its ghost shows once the playhead moves off it.",
    );
    let Some(layer) = state.project.layers.get_mut(li) else {
        return;
    };
    // The name on a line of its own, cut to fit: wrapped into the sentence,
    // a long one took more lines, which grew the panel for good.
    let muted = |text: String| egui::RichText::new(text).color(theme::text_muted()).size(10.5);
    ui.add(egui::Label::new(muted(format!("Pins on \u{201c}{}\u{201d}", layer.name))).truncate());
    ui.label(muted("show while it's active or its onion is on.".into()));

    // The frame to pin: a scratch value, kept in egui memory rather than in
    // the state. Numbered like the timeline, from 0.
    let mem_id = ui.id().with("onion_pin_frame");
    let mut typed: usize = ui.data(|d| d.get_temp(mem_id)).unwrap_or(0);
    typed = typed.min(count - 1);
    let mut add = None;
    ui.horizontal(|ui| {
        ui.label("Frame");
        ui.add(egui::DragValue::new(&mut typed).range(0..=count - 1).speed(0.25));
        if theme::icon_button(ui, ic::PLUS, "Pin this frame").clicked() {
            add = Some(typed);
        }
        if theme::icon_button(ui, ic::PUSH_PIN, &pin_tip).clicked() {
            add = Some(cur);
        }
    });
    ui.data_mut(|d| d.insert_temp(mem_id, typed));
    if let Some(frame) = add {
        layer.pin_onion(frame, start_opacity);
    }

    let mut remove = None;
    for (i, pin) in layer.onion_pins.iter_mut().enumerate() {
        ui.horizontal(|ui| {
            let eye = if pin.visible { ic::EYE } else { ic::EYE_SLASH };
            if theme::icon_button(ui, eye, "Show / hide this pin").clicked() {
                pin.visible = !pin.visible;
            }
            color_picker_u8(ui, "", &mut pin.tint);
            ui.label("Frame");
            ui.add(egui::DragValue::new(&mut pin.frame).range(0..=count - 1).speed(0.25));
            // In percent; egui keeps the unrounded value while dragging.
            let mut pct = (pin.opacity * 100.0).round();
            let field = egui::DragValue::new(&mut pct)
                .range(0.0..=100.0)
                .speed(0.5)
                .fixed_decimals(0)
                .suffix("%");
            if ui.add(field).on_hover_text("How strongly this pin's ghost shows").changed() {
                pin.opacity = pct / 100.0;
            }
            // Same size as `theme::icon_button` draws it.
            let trash_w = button_width(ui, egui::RichText::new(ic::TRASH).size(15.0), 28.0);
            pad_to_right(ui, trash_w);
            if theme::icon_button(ui, ic::TRASH, "Remove pin").clicked() {
                remove = Some(i);
            }
        });
    }
    if let Some(i) = remove {
        layer.onion_pins.remove(i);
    }
    if !state.onion.enabled && !layer.onion_pins.is_empty() {
        ui.label(
            egui::RichText::new("Onion skin is off — pins show when it's enabled.")
                .color(theme::text_muted())
                .size(10.5),
        );
    }
}

/// The camera's frame size, which is what every export comes out at. Its
/// own, it is a window onto a bigger canvas: zoom and keys are left alone when
/// it changes, so the frame just takes in more or less.
fn camera_size_ui(state: &mut AppState, ui: &mut egui::Ui) {
    let canvas = (state.project.width, state.project.height);
    let own = state.project.camera_opts.size.is_some();
    let (mut w, mut h) = state.project.output_size();
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label("W");
        changed |= ui
            .add(egui::DragValue::new(&mut w).range(1..=MAX_SIDE).speed(1))
            .changed();
        ui.label("H");
        changed |= ui
            .add(egui::DragValue::new(&mut h).range(1..=MAX_SIDE).speed(1))
            .changed();
    });
    ui.horizontal(|ui| {
        changed |= orientation_toggle(ui, &mut w, &mut h);
    });
    ui.horizontal_wrapped(|ui| {
        // As in New project: a preset keeps the orientation picked above.
        let landscape = w >= h;
        for &(label, pw, ph) in &SIZE_PRESETS[..4] {
            if ui.button(label).clicked() {
                (w, h) = if landscape { (pw, ph) } else { (ph, pw) };
                changed = true;
            }
        }
        if ui
            .add_enabled(own, egui::Button::new("Match canvas"))
            .on_hover_text("Give the camera the canvas's size again")
            .clicked()
        {
            (w, h) = canvas;
            changed = true;
        }
        // The size doesn't outlive the session; this is how it comes back.
        if let Some((lw, lh)) = state.last_camera_size.filter(|&last| last != (w, h)) {
            if ui
                .button(format!("Last: {lw}×{lh}"))
                .on_hover_text("The camera size set last")
                .clicked()
            {
                (w, h) = (lw, lh);
                changed = true;
            }
        }
    });
    if changed {
        state.set_camera_size(Some((w, h)));
    }
    let note = if state.project.camera_opts.size.is_some() {
        format!(
            "Exports are {w}×{h}: at zoom 1, that much of the {}×{} canvas. Kept until the \
             project is closed, not saved in it.",
            canvas.0, canvas.1
        )
    } else {
        format!(
            "The canvas's size, {}×{}. Make it smaller to pan a frame around the canvas.",
            canvas.0, canvas.1
        )
    };
    ui.label(egui::RichText::new(note).color(theme::text_muted()).size(10.5));
}

/// How many passes of the animation the camera's move lasts, and what the
/// drawings do meanwhile: a short cycle under one long pan.
fn camera_loops_ui(state: &mut AppState, ui: &mut egui::Ui) {
    let opts = &mut state.project.camera_opts;
    ui.horizontal(|ui| {
        ui.label("Move spans");
        ui.add(egui::DragValue::new(&mut opts.loops).range(1..=999).speed(0.1));
        ui.label(if opts.loops == 1 { "loop" } else { "loops" });
        ui.add_enabled_ui(opts.loops > 1, |ui| {
            egui::ComboBox::from_id_salt("cam_fill")
                .selected_text(opts.fill.label())
                .show_ui(ui, |ui| {
                    for fill in Fill::ALL {
                        ui.selectable_value(&mut opts.fill, fill, fill.label());
                    }
                });
        });
    });
    let p = &state.project;
    let note = if p.camera_opts.loops <= 1 {
        "More than 1, and the animation comes round again under one long camera move.".to_string()
    } else if p.camera_loops() == 1 {
        "Needs two camera keys — a move to stretch.".to_string()
    } else {
        // What plays: the loop range.
        let last = p.frame_count.saturating_sub(1);
        let lo = p.loop_start.min(last);
        let hi = p.loop_end.saturating_sub(1).min(last).max(lo);
        let len = shot_len(lo, hi, p.camera_loops(), p.camera_opts.fill);
        format!(
            "The move keyed along the timeline plays once over {len} frames ({:.1}s) while the \
             drawings repeat — in playback and in exports. Keys stay where they are: halfway \
             along the timeline is halfway through the move. Kept until the project is closed.",
            len as f32 / p.fps.max(1.0)
        )
    };
    ui.label(egui::RichText::new(note).color(theme::text_muted()).size(10.5));
}

/// Camera panel — what the export sees, and how that moves over time.
fn camera_content(state: &mut AppState, ui: &mut egui::Ui) {
    // Folded away like the Layers panel's extras, with what is set said in
    // the header: the panel is tall enough, and the size is set and left.
    let (ow, oh) = state.project.output_size();
    egui::CollapsingHeader::new(theme::icon_text(
        ic::FRAME_CORNERS,
        &format!("Resolution · {ow}×{oh}"),
    ))
    .id_salt("camera_resolution")
    .default_open(true)
    .show(ui, |ui| camera_size_ui(state, ui));
    ui.add_space(4.0);
    ui.separator();

    let toggle = combo_text(state, Action::CameraEditToggle);
    ui.horizontal(|ui| {
        if ui.checkbox(&mut state.camera_edit, "Camera edit mode").changed() && state.camera_edit {
            state.camera_box = false;
        }
        help_mark(
            ui,
            &format!(
                "The camera frames the exported video. Layers can sit outside it: park a character \
                 off to the side, then key the camera to pan over.\n\n\
                 In edit mode ({toggle}), drag the frame on the canvas: inside moves it, a corner \
                 zooms, just outside a corner rolls. Your canvas gesture keys work too: pan moves the \
                 camera, zoom pushes in, rotate rolls."
            ),
        );
    });
    let how = if state.camera_box_free {
        "Drag a box on the canvas: the camera takes its size and frames it, keyed on this \
         frame. Tap to centre the camera there."
    } else {
        "Drag a box on the canvas: the camera frames it, keyed on this frame, and moves \
         into it from the key before (the dashed frame). Tap to centre the camera there."
    };
    let how = match mid_drag_hint(state) {
        h if h.is_empty() => how.to_owned(),
        h => format!("{how}\n\nOnce dragging: {h}."),
    };
    let mut boxing = state.camera_box;
    let box_tip = tip(state, Action::CameraBoxToggle, "Draw camera box");
    ui.horizontal(|ui| {
        if ui
            .checkbox(&mut boxing, "Draw camera box")
            .on_hover_text(box_tip)
            .changed()
        {
            state.set_camera_box(boxing);
        }
        help_mark(ui, &how);
    });
    ui.horizontal(|ui| {
        ui.add_space(18.0);
        ui.checkbox(&mut state.camera_box_free, "Free shape").on_hover_text(
            "Draw the box any shape: its size becomes the camera's own, the size exports \
             come out at, and the camera frames it at zoom 1. Off, the box keeps the \
             camera's shape.",
        );
    });
    ui.add_space(4.0);

    ui.horizontal(|ui| {
        ui.label("X");
        ui.add(egui::DragValue::new(&mut state.project.camera.tx).speed(1.0));
        ui.label("Y");
        ui.add(egui::DragValue::new(&mut state.project.camera.ty).speed(1.0));
    });
    ui.horizontal(|ui| {
        ui.label("Zoom");
        ui.add(
            egui::DragValue::new(&mut state.project.camera.zoom)
                .speed(0.01)
                .range(0.05..=64.0),
        );
        ui.label("Roll°");
        let mut deg = state.project.camera.rot.to_degrees();
        if ui.add(egui::DragValue::new(&mut deg).speed(0.5)).changed() {
            state.project.camera.rot = deg.to_radians();
        }
    });
    ui.horizontal(|ui| {
        for (label, how, tip) in [
            (
                "Fit",
                CameraFraming::Fit,
                "Centre on the canvas and pull out until all of it is in the frame",
            ),
            (
                "Fill",
                CameraFraming::Fill,
                "Centre on the canvas, as wide as the frame goes without showing past its edge",
            ),
            (
                "1:1",
                CameraFraming::OneToOne,
                "Zoom 1: one canvas pixel to one exported pixel",
            ),
            (
                "Centre",
                CameraFraming::Centre,
                "Back over the middle of the canvas",
            ),
        ] {
            if ui.button(label).on_hover_text(tip).clicked() {
                state.frame_camera(how);
            }
        }
    });
    if ui
        .checkbox(
            &mut state.project.camera_opts.keep_inside,
            "Keep inside canvas",
        )
        .on_hover_text(
            "Push in and move the camera by the least that keeps its whole frame on the canvas, \
             on every frame, so an export never shows past the edge. Kept until the project is \
             closed.",
        )
        .changed()
    {
        state.camera_opts_changed();
    }

    let cf = state.project.current_frame;
    let nkeys = state.project.camera_keys.len();
    let here = state.project.has_camera_key(cf);
    let status = if nkeys == 0 {
        "no keys (static)".to_string()
    } else {
        format!(
            "{nkeys} key(s){}",
            if here { " — keyed on this frame" } else { "" }
        )
    };
    // Key to key, beside the count. Resolved first, as on the timeline:
    // `add_enabled_ui` holds `state` while it runs.
    let key_prev = state.project.prev_camera_key();
    let key_next = state.project.next_camera_key();
    let prev_tip = tip(state, Action::CameraKeyPrev, "Previous camera key");
    let next_tip = tip(state, Action::CameraKeyNext, "Next camera key");
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.add_enabled_ui(key_prev.is_some(), |ui| {
            if theme::icon_button(ui, ic::CARET_LINE_LEFT, &prev_tip).clicked() {
                state.project.goto(key_prev.unwrap_or_default());
            }
        });
        ui.add_enabled_ui(key_next.is_some(), |ui| {
            if theme::icon_button(ui, ic::CARET_LINE_RIGHT, &next_tip).clicked() {
                state.project.goto(key_next.unwrap_or_default());
            }
        });
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(status)
                .color(theme::text_muted())
                .size(10.5),
        );
    });

    // Ease of the key on this frame. It shapes the segment running *from* this
    // key to the next, which is why it lives on the key rather than the pair.
    let mut ease = state
        .project
        .camera_keys
        .iter()
        .find(|k| k.frame == cf)
        .map(|k| k.ease)
        .unwrap_or_default();
    ui.add_enabled_ui(here, |ui| {
        ui.horizontal(|ui| {
            ui.label("Ease out of key");
            let mut changed = false;
            egui::ComboBox::from_id_salt("cam_ease")
                .selected_text(ease.label())
                .show_ui(ui, |ui| {
                    for e in Ease::ALL {
                        changed |= ui.selectable_value(&mut ease, e, e.label()).changed();
                    }
                });
            if changed {
                state.set_camera_key_ease(ease);
            }
        });
    });

    ui.horizontal(|ui| {
        let add = combo_text(state, Action::CameraKeyAdd);
        if ui
            .button(theme::icon_text(ic::PLUS_SQUARE, &format!("Add key ({add})")))
            .clicked()
        {
            state.add_camera_key();
        }
        if ui.button(theme::icon_text(ic::X, "Del key")).clicked() {
            state.delete_camera_key();
        }
        if ui
            .button(theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Reset"))
            .clicked()
        {
            state.reset_camera();
        }
    });
    if ui
        .checkbox(
            &mut state.project.camera_opts.smooth,
            "Smooth path through keys",
        )
        .on_hover_text(
            "With three keys or more, the camera curves through the middle ones instead of \
             turning a corner at each. Kept until the project is closed.",
        )
        .changed()
    {
        state.camera_opts_changed();
    }

    ui.add_space(4.0);
    let loops = state.project.camera_opts.loops;
    let over_loops = if loops > 1 {
        format!("Over loops · {loops}×")
    } else {
        "Over loops".to_string()
    };
    egui::CollapsingHeader::new(theme::icon_text(ic::REPEAT, &over_loops))
        .id_salt("camera_loops")
        .default_open(false)
        .show(ui, |ui| camera_loops_ui(state, ui));

    ui.add_space(6.0);
    ui.separator();
    theme::section_header(ui, ic::EYE, "View");
    let look = combo_text(state, Action::CameraLookThrough);
    ui.checkbox(
        &mut state.camera_look_through,
        format!("Look through camera ({look})"),
    );
    ui.checkbox(&mut state.show_camera_guide, "Show camera frame");
    ui.checkbox(&mut state.dim_outside_camera, "Dim outside camera");
    ui.checkbox(&mut state.camera_overlay, "Thirds and safe areas")
        .on_hover_text(
            "Thirds, the centre, and the action-safe (90%) and title-safe (80%) boxes inside \
             the camera's frame. Never exported.",
        );
    ui.checkbox(&mut state.show_layer_bounds, "Show active layer bounds");

    if state.project.camera.zoom > 1.001 {
        let (ow, oh) = state.project.output_size();
        ui.add_space(4.0);
        ui.label(
            egui::RichText::new(format!(
                "Zoom {:.2}× upscales: the export is fixed at {}×{}. For a clean push-in, \
                 expand the layer canvas and start zoomed out.",
                state.project.camera.zoom, ow, oh
            ))
            .color(theme::text_muted())
            .size(10.5),
        );
    }
}

/// The shortest the layer list gets when the sections under it want the
/// room, in points: about three rows. Past this the panel grows instead.
const LAYER_LIST_MIN_H: f32 = 96.0;

/// Drag-and-drop payload for a layer row: the dragged layer's index.
struct LayerDrag(usize);

/// Width of the ⋮ button at a layer row's top right.
const ROW_DOTS_W: f32 = 22.0;

/// What a layer row's ⋮ menu picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RowCmd {
    Rename,
    Duplicate,
    GroupSelected,
    Krita,
    Ungroup,
    MergeGroup,
    DeleteGroup,
}

/// What a layer row's menu needs to know about the row.
struct RowMenu<'a> {
    header: bool,
    grp_key: &'a str,
    /// "Duplicate layer", with its key when it has one.
    dup_label: &'a str,
    krita_label: &'static str,
    /// Not a reference or `-x` layer, which never go to Krita.
    krita_ok: bool,
}

/// A layer row's menu, behind its ⋮ and a right-click on its name: what
/// the toolbars over the list and the row itself don't already show.
fn layer_row_menu(ui: &mut egui::Ui, m: &RowMenu, out: &mut Option<RowCmd>) {
    let mut item = |ui: &mut egui::Ui, resp: egui::Response, cmd: RowCmd| {
        if resp.clicked() {
            *out = Some(cmd);
            ui.close_menu();
        }
    };
    let r = ui.button(theme::icon_text(ic::PENCIL_SIMPLE, "Rename")).on_hover_text("Or double-click the name");
    item(ui, r, RowCmd::Rename);
    if m.header {
        let r = ui.button(theme::icon_text(ic::FOLDER_OPEN, "Ungroup"));
        item(ui, r, RowCmd::Ungroup);
        let r = ui
            .button(theme::icon_text(ic::ARROWS_MERGE, "Merge group into one layer"))
            .on_hover_text(
                "Its layers as they show, at the group's opacity. \
                 Hidden and reference layers stay as they are.",
            );
        item(ui, r, RowCmd::MergeGroup);
        let r = ui.button(theme::icon_text(ic::TRASH, "Delete group"));
        item(ui, r, RowCmd::DeleteGroup);
        return;
    }
    let r = ui.button(theme::icon_text(ic::COPY, m.dup_label)).on_hover_text(
        "A copy just above it, with copies of its drawings",
    );
    item(ui, r, RowCmd::Duplicate);
    let r = ui.button(theme::icon_text(
        ic::FOLDER_SIMPLE_PLUS,
        &format!("Group selected layers ({})", m.grp_key),
    ));
    item(ui, r, RowCmd::GroupSelected);
    ui.separator();
    let r = ui
        .add_enabled(m.krita_ok, egui::Button::new(theme::icon_text(ic::PAINT_BRUSH, m.krita_label)))
        .on_hover_text(
            "Opens just this layer in Krita. The other layers stay \
             here, and a save there only changes this layer (and \
             any layer added in Krita).",
        )
        .on_disabled_hover_text("Reference layers and layers named …-x stay here");
    item(ui, r, RowCmd::Krita);
}

/// An icon button that stays lit while `on`, sized like
/// [`theme::icon_button`] so it sits in the same row.
fn icon_button_on(ui: &mut egui::Ui, icon: &str, tooltip: &str, on: bool) -> egui::Response {
    let text = egui::RichText::new(icon).size(15.0);
    let text = if on { text.color(theme::accent()) } else { text };
    ui.add(egui::Button::new(text).selected(on).min_size(egui::vec2(28.0, 22.0)))
        .on_hover_text(tooltip)
}

/// The Layers panel's second toolbar and its opacity slider: what acts on
/// the active layer and every layer picked with it.
fn layer_selection_actions(state: &mut AppState, ui: &mut egui::Ui) {
    let sel = state.selected_layer_indices();
    let cur = state.project.current_layer;
    let many = sel.len() > 1;
    let which = if many { "the selected layers" } else { "this layer" };
    ui.horizontal(|ui| {
        // Seven buttons in a 252-point panel: tighter than the row above.
        ui.spacing_mut().item_spacing.x = 3.0;
        ui.spacing_mut().button_padding.x = 4.0;
        let paintable = sel.iter().any(|&i| {
            let p = &state.project;
            if p.is_group(i) {
                p.children(i).any(|c| p.paintable(c))
            } else {
                p.paintable(i)
            }
        });
        let mut orient = None;
        ui.add_enabled_ui(paintable, |ui| {
            for (o, _, icon, name) in ORIENT_ART {
                let tip = format!("{name}: every drawing on {which}, about the canvas centre");
                if theme::icon_button(ui, icon, &tip)
                    .on_disabled_hover_text("Locked and reference layers stay as they are")
                    .clicked()
                {
                    orient = Some(o);
                }
            }
        });
        if let Some(o) = orient {
            state.orient_selected_layers(o);
        }
        ui.separator();
        // Lit by the active layer: a mixed pick all goes the other way.
        let lead = sel.iter().copied().find(|&i| i == cur && !state.project.is_group(i))
            .or_else(|| sel.iter().copied().find(|&i| !state.project.is_group(i)));
        let (clip_on, lock_on) = lead.map_or((false, false), |i| {
            let l = &state.project.layers[i];
            (l.clip, l.alpha_lock)
        });
        let clip_key = combo_text(state, Action::LayerClipToggle);
        let lock_key = combo_text(state, Action::LayerAlphaLockToggle);
        ui.add_enabled_ui(lead.is_some(), |ui| {
            if icon_button_on(
                ui,
                ic::ARROW_BEND_LEFT_DOWN,
                &format!(
                    "Clip to layer below ({clip_key}): show {which} only where the first \
                     unclipped layer under it has paint"
                ),
                clip_on,
            )
            .clicked()
            {
                state.toggle_selected_clip();
            }
            if icon_button_on(
                ui,
                ic::CHECKERBOARD,
                &format!("Lock alpha ({lock_key}): painting on {which} only changes pixels that already have paint"),
                lock_on,
            )
            .clicked()
            {
                state.toggle_selected_alpha_lock();
            }
        });
    });

    layer_blend_menu(state, ui);

    // Opacity: the active layer's, set on every picked layer at once. One
    // undo step per drag; a double-click puts it back to full.
    let Some(mut v) = state.project.layers.get(cur).map(|l| l.opacity) else { return };
    let label = if many { format!("opacity ×{}", sel.len()) } else { "opacity".to_string() };
    // The same distance under the blend menu, and the row's whole width.
    ui.add_space(LAYER_ROW_GAP);
    let resp = fill_slider(ui, &label, egui::Slider::new(&mut v, 0.0..=1.0).text(&label))
        .on_hover_text(if many {
            "Every selected layer takes this opacity. Double-click for 100%."
        } else {
            "The active layer's opacity. Double-click for 100%."
        });
    if resp.double_clicked() {
        v = 1.0;
    }
    if (v - state.project.layers[cur].opacity).abs() > f32::EPSILON || (resp.changed() && many) {
        state.set_selected_opacity(v);
    }
    // A row's % being dragged owns the open undo step; it closes it.
    if !resp.dragged() && !resp.has_focus() && state.opacity_row_uid.is_none() {
        state.commit_layer_opacity();
    }

    layer_links(state, ui);
}

/// What the active layer is linked to: the layer whose lines its fills stop
/// at, and the one whose drawings its key jumps also stop at, with the button
/// that adds a cleanup layer over it. Each is set on every layer picked with
/// it, so one line layer can serve a stack of colour layers at once.
fn layer_links(state: &mut AppState, ui: &mut egui::Ui) {
    let p = &state.project;
    let cur = p.current_layer;
    let sel: Vec<usize> = state.selected_layer_indices().into_iter().filter(|&i| !p.is_group(i)).collect();
    let lead = sel.iter().copied().find(|&i| i == cur).or_else(|| sel.first().copied());
    // Every layer it could name, top of the stack first, as the list has them.
    let names: Vec<(u64, &str)> = p.layers.iter().rev().filter(|l| !l.is_group()).map(|l| (l.uid, l.name.as_str())).collect();
    let lines_of = |i: usize| p.layers[i].lines_from.and_then(|s| p.layers.get(s)).map(|l| l.uid);
    let keys_of = |i: usize| p.key_link(i).map(|s| p.layers[s].uid);

    // One dropdown as wide as `w`: the layer picked in it, `Some(None)` for
    // "none", and nothing while it is left alone.
    let combo = |ui: &mut egui::Ui, salt: &str, of: &dyn Fn(usize) -> Option<u64>, w: f32, tip: &str| {
        let on = lead.and_then(of);
        let mixed = sel.iter().any(|&i| of(i) != on);
        let shown = if mixed {
            "Mixed"
        } else {
            names.iter().find(|(u, _)| Some(*u) == on).map_or("— none —", |(_, n)| n)
        };
        let mut chosen = None;
        ui.add_enabled_ui(lead.is_some(), |ui| {
            ui.set_max_width(w);
            egui::ComboBox::from_id_salt(salt)
                .selected_text(shown)
                .width(w)
                .truncate()
                .show_ui(ui, |ui| {
                    if ui.selectable_label(!mixed && on.is_none(), "— none —").clicked() {
                        chosen = Some(None);
                    }
                    for &(uid, name) in names.iter().filter(|(u, _)| lead.map(|l| p.layers[l].uid) != Some(*u)) {
                        if ui.selectable_label(!mixed && on == Some(uid), name).clicked() {
                            chosen = Some(Some(uid));
                        }
                    }
                })
                .response
                .on_hover_text(if sel.len() > 1 { format!("{tip}\nEvery selected layer takes it.") } else { tip.to_string() })
                .on_disabled_hover_text("A group has no drawings of its own: pick a layer inside it.");
        });
        chosen
    };

    // The captions after them in one column, like the rows above.
    let caption_w = ["lines from", "keys with"]
        .map(|t| {
            let font = egui::TextStyle::Body.resolve(ui.style());
            ui.fonts(|f| f.layout_no_wrap(t.into(), font, Color32::WHITE).size().x)
        })
        .into_iter()
        .fold(0.0, f32::max)
        .ceil();
    let gap = ui.spacing().item_spacing.x;
    let room = (ui.available_width() - caption_w - gap - 2.0).floor();
    let caption = |ui: &mut egui::Ui, text: &str| {
        let size = egui::vec2(caption_w, ui.spacing().interact_size.y);
        ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| ui.label(text));
    };
    ui.add_space(LAYER_ROW_GAP);
    let lines = ui
        .horizontal(|ui| {
            let tip = "Fills on this layer stop at that layer's lines, so colour can go under line art.";
            let chosen = combo(ui, "lines_from", &lines_of, room.max(LAYER_LINK_MIN_W), tip);
            caption(ui, "lines from");
            chosen
        })
        .inner;
    ui.add_space(LAYER_ROW_GAP);
    let (keys, cleanup) = ui
        .horizontal(|ui| {
            let tip = "Stepping from drawing to drawing on this layer also stops at that layer's \
                       drawings — for redrawing a rough on a layer over it.";
            let chosen = combo(ui, "keys_with", &keys_of, (room - CLEANUP_W - gap).max(LAYER_LINK_MIN_W), tip);
            let add = ui
                .add_enabled_ui(lead.is_some(), |ui| {
                    theme::icon_button(
                        ui,
                        ic::STACK_PLUS,
                        "New cleanup layer: a layer over this one to redraw it on, \
                         its key jumps following this layer's drawings",
                    )
                    .clicked()
                })
                .inner;
            caption(ui, "keys with");
            (chosen, add)
        })
        .inner;

    if let Some(uid) = lines {
        let from = uid.and_then(|u| state.project.layers.iter().position(|l| l.uid == u));
        for &i in sel.iter().filter(|&&i| Some(i) != from) {
            state.project.layers[i].lines_from = from;
        }
    }
    if let Some(uid) = keys {
        for &i in &sel {
            let l = &mut state.project.layers[i];
            if Some(l.uid) != uid {
                l.keys_from = uid;
            }
        }
    }
    if let (true, Some(i)) = (cleanup, lead) {
        state.add_cleanup_layer(i);
    }
}

/// The least the link dropdowns narrow to, and the cleanup button's room.
const LAYER_LINK_MIN_W: f32 = 64.0;
const CLEANUP_W: f32 = 28.0;

/// The icon a blend mode goes by in the Layers panel: what it does to the
/// picture, at a glance — its group in the menu's, Linear Dodge's glow apart.
fn blend_icon(mode: BlendMode) -> &'static str {
    match mode {
        BlendMode::Normal => ic::STACK_SIMPLE,
        BlendMode::Darken
        | BlendMode::Multiply
        | BlendMode::ColorBurn
        | BlendMode::LinearBurn
        | BlendMode::DarkerColor => ic::MOON,
        BlendMode::Add => ic::SPARKLE,
        BlendMode::Lighten | BlendMode::Screen | BlendMode::ColorDodge | BlendMode::LighterColor => ic::SUN,
        BlendMode::Overlay
        | BlendMode::SoftLight
        | BlendMode::HardLight
        | BlendMode::VividLight
        | BlendMode::LinearLight
        | BlendMode::PinLight
        | BlendMode::HardMix => ic::CIRCLE_HALF,
        BlendMode::Difference | BlendMode::Exclusion | BlendMode::Subtract | BlendMode::Divide => ic::EXCLUDE,
        BlendMode::Hue | BlendMode::Saturation | BlendMode::Color | BlendMode::Luminosity => ic::DROP_HALF,
    }
}

/// What a [`tall_popup`] leaves of the window's height.
const TALL_POPUP_MARGIN: f32 = 40.0;

/// A combo box's button, drawn as `egui::ComboBox` draws its own, for a menu
/// whose popup has to be a [`tall_popup`].
fn combo_button(ui: &mut egui::Ui, text: String, width: f32, open: bool) -> egui::Response {
    let pad = ui.spacing().button_padding;
    let icon = Vec2::splat(ui.spacing().icon_width);
    let room = width - 2.0 * pad.x - icon.x - ui.spacing().icon_spacing;
    let galley = egui::WidgetText::from(text).into_galley(
        ui,
        Some(egui::TextWrapMode::Truncate),
        room,
        egui::TextStyle::Button,
    );
    let height = (galley.size().y.max(icon.y) + 2.0 * pad.y).max(ui.spacing().interact_size.y);
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(width, height), Sense::click());
    if ui.is_rect_visible(rect) {
        let look = if open { &ui.visuals().widgets.open } else { ui.style().interact(&resp) };
        ui.painter().rect(rect.expand(look.expansion), look.rounding, look.weak_bg_fill, look.bg_stroke);
        let inner = rect.shrink2(pad);
        let at = egui::Align2::LEFT_CENTER.align_size_within_rect(galley.size(), inner);
        let arrow = egui::Align2::RIGHT_CENTER.align_size_within_rect(icon, inner).expand(look.expansion);
        let arrow = egui::Rect::from_center_size(
            arrow.center(),
            egui::vec2(arrow.width() * 0.7, arrow.height() * 0.45),
        );
        let points = vec![arrow.left_top(), arrow.right_top(), arrow.center_bottom()];
        ui.painter().add(egui::Shape::convex_polygon(points, look.fg_stroke.color, Stroke::NONE));
        ui.painter().galley(at.min, galley, look.text_color());
    }
    resp
}

/// `contents` in a popup at `button` while `popup` is open, as tall as they
/// are: they scroll only in a window too short for them, where a combo box's
/// own popup scrolls past 400 points in any. Under the button, or over it
/// when only there is room. A click anywhere closes it.
fn tall_popup<R>(
    ui: &mut egui::Ui,
    popup: egui::Id,
    button: &egui::Response,
    contents: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    let screen = ui.ctx().screen_rect();
    let height = egui::AreaState::load(ui.ctx(), popup).and_then(|s| s.size).map_or(0.0, |s| s.y);
    let (over, under) = (button.rect.top() - screen.top(), screen.bottom() - button.rect.bottom());
    let side = if under < height && over > under {
        egui::AboveOrBelow::Above
    } else {
        egui::AboveOrBelow::Below
    };
    let most = screen.height() - TALL_POPUP_MARGIN;
    let close = egui::PopupCloseBehavior::CloseOnClick;
    egui::popup_above_or_below_widget(ui, popup, button, side, close, |ui| {
        egui::ScrollArea::vertical()
            .max_height(most)
            .min_scrolled_height(most)
            .show(ui, |ui| {
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                contents(ui)
            })
            .inner
    })
}

/// Width of each of the blend mode menu's two columns.
const BLEND_COLUMN_W: f32 = 150.0;

/// How many of [`BlendMode::GROUPS`] the menu's first column holds: what a
/// layer covers, darkens and lightens. The rest fill the second.
const BLEND_FIRST_COLUMN: usize = 3;

/// The blend mode menu's contents: every mode under its group's heading, in
/// two columns, `on` lit. The one clicked, if any.
fn blend_mode_list(ui: &mut egui::Ui, on: Option<BlendMode>) -> Option<BlendMode> {
    let mut chosen = None;
    let (first, second) = BlendMode::GROUPS.split_at(BLEND_FIRST_COLUMN);
    ui.horizontal_top(|ui| {
        for groups in [first, second] {
            let column = egui::Layout::top_down_justified(egui::Align::Min);
            ui.allocate_ui_with_layout(egui::vec2(BLEND_COLUMN_W, 0.0), column, |ui| {
                ui.set_width(BLEND_COLUMN_W);
                for (k, (heading, modes)) in groups.iter().enumerate() {
                    if k > 0 {
                        ui.separator();
                    }
                    ui.horizontal(|ui| {
                        // In line with the names under it.
                        ui.add_space(ui.spacing().button_padding.x);
                        ui.label(egui::RichText::new(*heading).color(theme::text_muted()).size(11.0));
                    });
                    for &m in *modes {
                        if ui.selectable_label(on == Some(m), m.label()).on_hover_text(m.hint()).clicked() {
                            chosen = Some(m);
                        }
                    }
                }
            });
        }
    });
    chosen
}

/// The Layers panel's blend mode menu: the active layer's mode, set on every
/// layer picked with it. Groups have none of their own.
fn layer_blend_menu(state: &mut AppState, ui: &mut egui::Ui) {
    let sel = state.selected_layer_indices();
    let cur = state.project.current_layer;
    let drawing: Vec<usize> = sel.iter().copied().filter(|&i| !state.project.is_group(i)).collect();
    let lead = drawing.iter().copied().find(|&i| i == cur).or_else(|| drawing.first().copied());
    let mode = lead.map_or(BlendMode::Normal, |i| state.project.layers[i].blend);
    let mixed = drawing.iter().any(|&i| state.project.layers[i].blend != mode);
    let mut chosen = None;
    // As far under the toolbars as they sit apart.
    ui.add_space(LAYER_ROW_GAP);
    ui.horizontal(|ui| {
        // The menu takes the row, its label at the end. Floored, with a
        // margin: a row even a fraction too wide grows the panel a point a
        // frame.
        let label_w = ui.fonts(|f| {
            f.layout_no_wrap("blend".into(), egui::TextStyle::Body.resolve(ui.style()), Color32::WHITE).size().x
        });
        let width = (ui.available_width() - label_w.ceil() - ui.spacing().item_spacing.x - 2.0)
            .floor()
            .max(LAYER_BLEND_MIN_W);
        ui.add_enabled_ui(lead.is_some(), |ui| {
            let shown = if mixed { "Mixed".to_string() } else { theme::icon_text(blend_icon(mode), mode.label()) };
            let popup = ui.make_persistent_id("layer_blend");
            let resp = combo_button(ui, shown, width, ui.memory(|m| m.is_popup_open(popup)));
            if resp.clicked() {
                ui.memory_mut(|m| m.toggle_popup(popup));
            }
            let on = (!mixed).then_some(mode);
            chosen = tall_popup(ui, popup, &resp, |ui| blend_mode_list(ui, on)).flatten();
            resp.on_hover_text(if drawing.len() > 1 {
                "Blend mode: how these layers mix with what is under them. Every selected layer takes the one you pick."
            } else {
                "Blend mode: how this layer mixes with what is under it."
            })
            .on_disabled_hover_text("A group has no blend mode of its own: pick a layer inside it.");
        });
        ui.label("blend");
    });
    if let Some(m) = chosen {
        state.set_selected_blend(m);
    }
}

/// The least the Layers panel's blend mode menu narrows to.
const LAYER_BLEND_MIN_W: f32 = 96.0;

/// Room over the blend mode menu and the opacity slider, on top of the
/// usual spacing: what puts them the toolbars' distance apart.
const LAYER_ROW_GAP: f32 = 3.0;

/// Size of the marks after a layer's name: alpha lock, blend mode.
const ROW_MARK_SIZE: f32 = 14.0;

/// The least a layer's name keeps on its row before a mark gives way:
/// room for its first letters and the "…".
const ROW_NAME_MIN_W: f32 = 28.0;

/// A layer row's button: an icon in `color` with no frame, lit under the
/// pointer, as small as a pen still hits.
fn row_icon(ui: &mut egui::Ui, icon: &str, tip: &str, color: Color32) -> egui::Response {
    let under = ui.painter().add(egui::Shape::Noop);
    let text = egui::RichText::new(icon).size(15.0).color(color);
    let resp = ui.add(egui::Button::new(text).frame(false).min_size(egui::vec2(21.0, 22.0)));
    if resp.hovered() {
        ui.painter().set(under, egui::Shape::rect_filled(resp.rect, 4.0, theme::bg_hover()));
    }
    resp.on_hover_text(tip)
}

/// Width a row mark takes: its glyph, measured.
fn row_mark_w(ui: &egui::Ui, icon: &str) -> f32 {
    ui.fonts(|f| f.layout_no_wrap(icon.to_owned(), egui::FontId::proportional(ROW_MARK_SIZE), Color32::WHITE).size().x)
        .ceil()
}

/// Opacity one notch of Ctrl+wheel over a layer row moves it by.
const OPACITY_WHEEL_STEP: f32 = 0.05;

/// How long after the last notch a Ctrl+wheel stays one undo step, while
/// Ctrl is held.
const OPACITY_WHEEL_HOLD: std::time::Duration = std::time::Duration::from_millis(600);

/// This frame's Ctrl+wheel, in notches up — a mouse's lines, a trackpad's
/// points at 40 to the notch — and whether it came in whole notches. None
/// without Ctrl: the plain wheel scrolls the list.
fn ctrl_wheel(ui: &egui::Ui) -> Option<(f32, bool)> {
    ui.input(|i| {
        if !(i.modifiers.command || i.modifiers.ctrl) {
            return None;
        }
        let (mut notches, mut whole) = (0.0f32, true);
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = e {
                match unit {
                    egui::MouseWheelUnit::Line | egui::MouseWheelUnit::Page => notches += delta.y,
                    egui::MouseWheelUnit::Point => {
                        notches += delta.y / 40.0;
                        whole = false;
                    }
                }
            }
        }
        (notches != 0.0).then_some((notches, whole))
    })
}

/// `opacity` moved `notches` of Ctrl+wheel. A mouse's notches go from one
/// whole 5% step to the next — 37% goes up to 40% and down to 35% — and a
/// trackpad's glide.
fn wheeled_opacity(opacity: f32, notches: f32, whole: bool) -> f32 {
    let v = if whole {
        let at = opacity / OPACITY_WHEEL_STEP;
        // The step it is on, or the one past it the way the wheel turns.
        let from = if notches > 0.0 { (at + 1e-3).floor() } else { (at - 1e-3).ceil() };
        (from + notches.round()) * OPACITY_WHEEL_STEP
    } else {
        opacity + notches * OPACITY_WHEEL_STEP
    };
    v.clamp(0.0, 1.0)
}

/// Side padding of the % on a layer row: as little as still reads as a
/// field, so it takes no more room than the plain text it once was.
const OPACITY_BADGE_PAD: f32 = 2.0;

/// The % on a layer row, to drag or click and type: small, in the room
/// its text takes.
fn opacity_badge(ui: &mut egui::Ui, pct: &mut f32) -> egui::Response {
    let w = opacity_badge_w(ui, *pct / 100.0);
    ui.scope(|ui| {
        ui.style_mut().drag_value_text_style = egui::TextStyle::Small;
        ui.spacing_mut().button_padding.x = OPACITY_BADGE_PAD;
        let h = ui.spacing().interact_size.y;
        ui.add_sized(
            [w, h],
            egui::DragValue::new(pct).range(0.0..=100.0).speed(0.5).fixed_decimals(0).suffix("%"),
        )
    })
    .inner
    .on_hover_text("This layer's opacity: drag sideways, or click and type")
}

/// Width of [`opacity_badge`] showing `opacity`.
fn opacity_badge_w(ui: &egui::Ui, opacity: f32) -> f32 {
    let text = format!("{:.0}%", (opacity * 100.0).round());
    let w = egui::WidgetText::from(text)
        .into_galley(ui, Some(egui::TextWrapMode::Extend), f32::INFINITY, egui::TextStyle::Small)
        .size()
        .x;
    (w + 2.0 * OPACITY_BADGE_PAD).ceil()
}

fn layers_content(state: &mut AppState, ui: &mut egui::Ui) {
    {
            ui.horizontal(|ui| {
                let add = tip(state, Action::LayerAdd, "Add layer above the selected one");
                if theme::icon_button(ui, ic::PLUS, &add).clicked() {
                    state.structural_edit(false, |p| {
                        p.add_layer_above_active();
                    });
                }
                let del = tip(state, Action::LayerDelete, "Delete the selected layers");
                if theme::icon_button(ui, ic::MINUS, &del).clicked() {
                    state.delete_selected_layers();
                }
                let grp = tip(
                    state,
                    Action::LayerGroup,
                    "Group the selected layers (Ctrl- or Shift-click to pick several)",
                );
                if theme::icon_button(ui, ic::FOLDER_SIMPLE_PLUS, &grp).clicked() {
                    state.group_selected_layers();
                }
                let up = tip(state, Action::LayerMoveUp, "Move layer up");
                if theme::icon_button(ui, ic::ARROW_UP, &up).clicked() {
                    state.move_active_layer(true);
                }
                let down = tip(state, Action::LayerMoveDown, "Move layer down");
                if theme::icon_button(ui, ic::ARROW_DOWN, &down).clicked() {
                    state.move_active_layer(false);
                }
                let merge = tip(state, Action::LayerMergeDown, "Merge layer down");
                ui.add_enabled_ui(state.can_merge_down(), |ui| {
                    if theme::icon_button(ui, ic::ARROWS_MERGE, &merge).clicked() {
                        state.merge_layer_down();
                    }
                });
                let fade_key = combo_text(state, Action::FadeOthersToggle);
                if theme::icon_toggle(
                    ui,
                    ic::CIRCLE_HALF,
                    &format!("Fade other layers ({fade_key})"),
                    state.fade_others,
                )
                .clicked()
                {
                    state.fade_others = !state.fade_others;
                }
            });
            layer_selection_actions(state, ui);
            // How faint the other layers go. Dragging either slider switches
            // the fade on — adjusting an amount you can't see is guesswork.
            // Folded away with the rest: the toggle above is what gets used.
            egui::CollapsingHeader::new(theme::icon_text(ic::CIRCLE_HALF, "Fade other layers"))
                .id_salt("layers_fade")
                .default_open(false)
                .show(ui, |ui| {
                    fit_sliders(ui, "fade above", 0.0);
                    let fade_help = "How visible the other layers stay while faded. \
                                     View only: layer opacity and export are unaffected.";
                    let above = ui
                        .add(egui::Slider::new(&mut state.fade.above, 0.0..=1.0).text("fade above"))
                        .on_hover_text(fade_help);
                    let below = ui
                        .add(egui::Slider::new(&mut state.fade.below, 0.0..=1.0).text("fade below"))
                        .on_hover_text(fade_help);
                    if above.changed() || below.changed() {
                        state.fade_others = true;
                    }
                });
            ui.add_space(4.0);
            ui.separator();

            let n = state.project.layers.len();
            let cur = state.project.current_layer;
            let mut select: Option<usize> = None;
            let mut start_rename: Option<usize> = None;
            let mut rename_commit = false;
            let mut rename_cancel = false;
            let mut drop: Option<(usize, usize, bool)> = None;
            // Group rows' fold, a row's ⋮ menu pick, and Ctrl/Shift-click picks.
            let mut toggle_fold: Option<usize> = None;
            let mut menu_pick: Option<(usize, RowCmd)> = None;
            let mut pick: Option<(usize, bool)> = None;
            // A row's % dragged to a new opacity, and the layer whose % is
            // still in hand.
            let mut row_opacity: Option<(usize, f32)> = None;
            // Ctrl+wheel this frame, and the row it turned over.
            let wheel = ctrl_wheel(ui);
            let mut wheel_row: Option<usize> = None;
            let mut row_live: Option<u64> = None;
            let live_uid = state.opacity_row_uid;
            let rows = state.project.panel_rows();
            let picked = state.selected_layers.clone();
            let grp_key = combo_text(state, Action::LayerGroup);
            let dup_label = tip(state, Action::LayerDuplicate, "Duplicate layer");
            let krita_label = krita_menu_label(state, true);
            let lock_key = combo_text(state, Action::LayerAlphaLockToggle);
            // What each clipped layer clips to — `None` for one clipped with
            // nothing under it to clip to.
            let bases: Vec<Option<usize>> =
                (0..n).map(|i| state.project.clip_base(i)).collect();
            // Owned copy: a row names the layers its own is clipped or linked
            // to while it is mutably borrowed below.
            let names: Vec<String> = state
                .project
                .layers
                .iter()
                .map(|l| l.name.clone())
                .collect();
            // Split borrow: rows need &mut layer while the rename edit buffer
            // lives on AppState next to it.
            let headers: Vec<bool> = state.project.layers.iter().map(|l| l.is_group()).collect();
            let uids: Vec<u64> = state.project.layers.iter().map(|l| l.uid).collect();
            // Where each layer's key jumps are linked to, resolved.
            let key_links: Vec<Option<usize>> = (0..n).map(|i| state.project.key_link(i)).collect();
            let layer_in_group: Vec<bool> = state.project.layers.iter().map(|l| l.in_group).collect();
            // Reference and `-x` layers never go to Krita.
            let krita_stays: Vec<bool> =
                (0..n).map(|i| crate::krita_link::stays_here_at(&state.project, i)).collect();
            let (layers, rename) = (&mut state.project.layers, &mut state.layer_rename);
            // The rows scroll rather than growing the window: a stack of them
            // would otherwise push the Transform section below the bottom of
            // the screen. Only the list scrolls —
            // the toolbar above and Transform below stay put, which is what
            // makes reordering a layer while looking at its transform possible.
            //
            // The list takes the panel's height, less what the sections under
            // it took last frame, whatever the number of rows. Sized to its
            // rows instead, each new layer grew the panel, and egui never
            // shrinks a window below what its content once asked for. Floored:
            // a fraction over the panel's height would ratchet it up a hair
            // every frame. See `title_shortfall` for the rest.
            let below_id = ui.id().with("layers_below_h");
            let below_h = ui.data(|d| d.get_temp::<f32>(below_id)).unwrap_or(0.0);
            let shortfall = title_bar_shortfall(ui.ctx(), PanelId::Layers);
            let list_h = (ui.available_height() - below_h - shortfall)
                .floor()
                .max(LAYER_LIST_MIN_H);
            let list = egui::ScrollArea::vertical()
                .id_salt("layer_rows")
                .max_height(list_h)
                .min_scrolled_height(list_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Rows close together: the space between them is added
                    // under each, and is all there is.
                    ui.spacing_mut().item_spacing.y = 0.0;
                    for i in rows.iter().copied() {
                        let layer = &mut layers[i];
                        let selected = i == cur;
                        let header = layer.is_group();

                        let row = Frame::none()
                            .fill(if selected {
                                theme::accent_dim()
                            } else if picked.contains(&layer.uid) {
                                theme::tint(14)
                            } else {
                                Color32::TRANSPARENT
                            })
                            .rounding(egui::Rounding::same(6.0))
                            .inner_margin(Margin::symmetric(6.0, 2.0))
                            .show(ui, |ui| {
                                // A frame hugs what's in it; the row's fill
                                // should span the list.
                                ui.set_min_width(ui.available_width());
                                // A long name (a cleanup of a cleanup is
                                // "… clean clean") is cut short rather than
                                // widening the panel for good.
                                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                                ui.horizontal(|ui| {
                                    // Close together: what the buttons take,
                                    // the name does without.
                                    ui.spacing_mut().item_spacing.x = 3.0;
                                    // A group's layers sit indented under it.
                                    if layer.in_group {
                                        ui.add_space(14.0);
                                    }
                                    // A group: fold it, and know it's a group.
                                    if header {
                                        let (chev, what) = if layer.collapsed {
                                            (ic::CARET_RIGHT, "Show the group's layers")
                                        } else {
                                            (ic::CARET_DOWN, "Fold the group")
                                        };
                                        if row_icon(ui, chev, what, theme::text()).clicked() {
                                            toggle_fold = Some(i);
                                        }
                                        let folder = if layer.collapsed { ic::FOLDER_SIMPLE } else { ic::FOLDER_OPEN };
                                        ui.label(egui::RichText::new(folder).size(16.0).color(theme::text_muted()));
                                    }
                                    // A clipped layer sits indented, an arrow
                                    // pointing down at its base.
                                    if layer.clip {
                                        ui.add_space(8.0);
                                        let (tint, tip) = match bases[i] {
                                            Some(b) => (
                                                theme::accent(),
                                                format!("Clipped to {}", names[b]),
                                            ),
                                            None => (
                                                theme::text_muted(),
                                                "Clipped, but there is nothing under it to clip to"
                                                    .to_string(),
                                            ),
                                        };
                                        ui.label(
                                            egui::RichText::new(ic::ARROW_BEND_LEFT_DOWN)
                                                .size(16.0)
                                                .color(tint),
                                        )
                                        .on_hover_text(tip);
                                    }
                                    // As in the Timeline's rows: a resting
                                    // state is quiet, and the unusual one, which
                                    // explains why a layer won't draw, stands out.
                                    let loud = |on: bool| if on { theme::text() } else { theme::text_muted() };
                                    let eye = if layer.visible { ic::EYE } else { ic::EYE_SLASH };
                                    if row_icon(ui, eye, "Toggle visibility", loud(!layer.visible)).clicked() {
                                        layer.visible = !layer.visible;
                                    }
                                    let lock = if layer.locked { ic::LOCK_SIMPLE } else { ic::LOCK_SIMPLE_OPEN };
                                    if row_icon(ui, lock, "Toggle lock", loud(layer.locked)).clicked() {
                                        layer.locked = !layer.locked;
                                    }
                                    // The light table, and onion skin kept on
                                    // while another layer is active. Not for a
                                    // group, which has no drawings of its own.
                                    if !header {
                                        let lit = |on: bool| if on { theme::accent() } else { theme::text_muted() };
                                        if row_icon(ui, ic::LIGHTBULB, "Light-table reference layer", lit(layer.reference))
                                            .clicked()
                                        {
                                            layer.reference = !layer.reference;
                                        }
                                        if row_icon(ui, ic::CIRCLES_THREE, layer_onion_tip(layer.onion), lit(layer.onion))
                                            .clicked()
                                        {
                                            layer.onion = !layer.onion;
                                        }
                                    }
                                    // Name: click selects, double-click renames inline.
                                    let editing = matches!(rename.as_ref(), Some(r) if r.index == i);
                                    if editing {
                                        let r = rename.as_mut().unwrap();
                                        let mut out = egui::TextEdit::singleline(&mut r.buf)
                                            .desired_width(110.0)
                                            .show(ui);
                                        let te = out.response.clone();
                                        if !r.focused {
                                            // The whole name picked, so typing
                                            // replaces it, as F2 does in
                                            // Explorer; and the row in view,
                                            // since F2 starts it off-list too.
                                            te.request_focus();
                                            let end = egui::text::CCursor::new(r.buf.chars().count());
                                            out.state.cursor.set_char_range(Some(
                                                egui::text::CCursorRange::two(egui::text::CCursor::new(0), end),
                                            ));
                                            out.state.store(ui.ctx(), te.id);
                                            te.scroll_to_me(None);
                                            r.focused = true;
                                        }
                                        if ui.input(|inp| inp.key_pressed(egui::Key::Escape)) {
                                            rename_cancel = true;
                                        } else if te.lost_focus() {
                                            // Covers Enter and clicking away.
                                            rename_commit = true;
                                        }
                                    } else {
                                        // The name is also the drag handle. A drag
                                        // only starts once the pointer moves, so a
                                        // click still selects and a double-click
                                        // still renames. One widget senses both:
                                        // a drag-only one laid over the label
                                        // would win the hit test and eat clicks.
                                        //
                                        // What follows the name keeps its
                                        // room: the alpha-lock mark, the
                                        // opacity when under full, and the ⋮.
                                        // The opacity stays while its % is in
                                        // hand, so a drag up to 100% keeps it.
                                        let badge = layer.opacity < 0.995 || live_uid == Some(layer.uid);
                                        let room = ui.available_width();
                                        let gap = ui.spacing().item_spacing.x;
                                        let badge_w = if badge { opacity_badge_w(ui, layer.opacity) + gap } else { 0.0 };
                                        // The marks take only the room the name
                                        // can spare past its least: one that
                                        // won't fit goes into the name's hover
                                        // text instead, rather than pushing the
                                        // row past the panel's edge.
                                        let mut spare = room - badge_w - ROW_DOTS_W - gap - ROW_NAME_MIN_W;
                                        let mut fits = |on: bool, icon: &str| {
                                            let w = row_mark_w(ui, icon) + gap;
                                            let fit = on && spare >= w;
                                            if fit {
                                                spare -= w;
                                            }
                                            (fit, if fit { w } else { 0.0 })
                                        };
                                        let (show_lock, lock_w) = fits(layer.alpha_lock, ic::CHECKERBOARD);
                                        let blends = layer.blend != BlendMode::Normal && !layer.is_group();
                                        let (show_blend, blend_w) = fits(blends, blend_icon(layer.blend));
                                        // What it is linked to, above the list
                                        // for the active layer, is one mark here.
                                        let lines = layer.lines_from.and_then(|s| names.get(s));
                                        let links: Vec<String> = [
                                            lines.map(|n| format!("Fills stop at {n}'s lines")),
                                            key_links[i].map(|s| format!("Key jumps also stop at {}'s drawings", names[s])),
                                        ]
                                        .into_iter()
                                        .flatten()
                                        .collect();
                                        let (show_links, links_w) = fits(!links.is_empty(), ic::LINK_SIMPLE);
                                        let name_w =
                                            (room - badge_w - lock_w - blend_w - links_w - ROW_DOTS_W - gap).max(0.0);
                                        let mut tip = format!("{}\nDouble-click to rename, drag to reorder", layer.name);
                                        if layer.alpha_lock && !show_lock {
                                            tip.push_str("\nAlpha locked");
                                        }
                                        if blends && !show_blend {
                                            tip.push_str(&format!("\nBlend mode: {}", layer.blend.label()));
                                        }
                                        if !show_links {
                                            links.iter().for_each(|l| tip.push_str(&format!("\n{l}")));
                                        }
                                        let resp = ui
                                            .scope(|ui| {
                                                ui.set_max_width(name_w);
                                                ui.add(egui::SelectableLabel::new(
                                                    selected,
                                                    egui::RichText::new(&layer.name).strong(),
                                                ))
                                            })
                                            .inner
                                            .interact(Sense::click_and_drag())
                                            .on_hover_text(tip);
                                        resp.dnd_set_drag_payload(LayerDrag(i));
                                        if resp.dragged() {
                                            ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                                        }
                                        if resp.double_clicked() {
                                            start_rename = Some(i);
                                        } else if resp.clicked() {
                                            // Ctrl-click picks this one too;
                                            // Shift-click, every row between.
                                            let m = ui.input(|inp| inp.modifiers);
                                            if m.command || m.ctrl {
                                                pick = Some((i, false));
                                            } else if m.shift {
                                                pick = Some((i, true));
                                            } else {
                                                select = Some(i);
                                            }
                                        }
                                        if show_links {
                                            ui.label(
                                                egui::RichText::new(ic::LINK_SIMPLE)
                                                    .size(ROW_MARK_SIZE)
                                                    .color(theme::text_muted()),
                                            )
                                            .on_hover_text(links.join("\n"));
                                        }
                                        if show_lock {
                                            ui.label(
                                                egui::RichText::new(ic::CHECKERBOARD)
                                                    .size(ROW_MARK_SIZE)
                                                    .color(theme::accent()),
                                            )
                                            .on_hover_text(format!(
                                                "Alpha locked ({lock_key}): painting only \
                                                 changes pixels that already have paint"
                                            ));
                                        }
                                        if show_blend {
                                            ui.label(
                                                egui::RichText::new(blend_icon(layer.blend))
                                                    .size(ROW_MARK_SIZE)
                                                    .color(theme::accent()),
                                            )
                                            .on_hover_text(format!(
                                                "Blend mode: {}. {}",
                                                layer.blend.label(),
                                                layer.blend.hint()
                                            ));
                                        }
                                        if badge {
                                            let mut pct = (layer.opacity * 100.0).round();
                                            let resp = opacity_badge(ui, &mut pct);
                                            if resp.changed() {
                                                row_opacity = Some((i, pct / 100.0));
                                            }
                                            if resp.dragged() || resp.has_focus() {
                                                row_live = Some(layer.uid);
                                            }
                                        }
                                        // The rest of what the layer offers: the
                                        // ⋮ at the row's top right, and the same
                                        // menu on a right-click of the name.
                                        let menu = RowMenu {
                                            header,
                                            grp_key: &grp_key,
                                            dup_label: &dup_label,
                                            krita_label,
                                            krita_ok: !krita_stays[i],
                                        };
                                        let mut cmd = None;
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            let dots = egui::Button::new(
                                                egui::RichText::new(ic::DOTS_THREE_VERTICAL).size(15.0),
                                            )
                                            .frame(false)
                                            .min_size(egui::vec2(ROW_DOTS_W, 22.0));
                                            egui::menu::menu_custom_button(ui, dots, |ui| layer_row_menu(ui, &menu, &mut cmd))
                                                .response
                                                .on_hover_text("Layer options");
                                        });
                                        resp.context_menu(|ui| layer_row_menu(ui, &menu, &mut cmd));
                                        if let Some(c) = cmd {
                                            menu_pick = Some((i, c));
                                        }
                                    }
                                });
                            })
                            .response;
                        if wheel.is_some() && ui.rect_contains_pointer(row.rect) {
                            wheel_row = Some(i);
                        }
                        // Keep the active row in view when the selection
                        // moves — the layer keys walk it off the list — but
                        // only then, so the list still scrolls freely.
                        if selected {
                            let mem_id = egui::Id::new("layers_active_row");
                            let last: Option<usize> = ui.data(|d| d.get_temp(mem_id));
                            if last != Some(i) {
                                ui.scroll_to_rect(row.rect, None);
                                ui.data_mut(|d| d.insert_temp(mem_id, i));
                            }
                        }
                        // Every row is a drop target: the top half drops the
                        // dragged layer above this one, the bottom half below.
                        // Under a group's header, the line is indented: the
                        // drop lands inside the group, as its top layer.
                        if let Some(from) = row.dnd_hover_payload::<LayerDrag>() {
                            let above = ui
                                .input(|inp| inp.pointer.interact_pos())
                                .is_some_and(|p| p.y < row.rect.center().y);
                            if from.0 != i {
                                let y = if above { row.rect.top() } else { row.rect.bottom() };
                                let inside = (header && !above && !headers[from.0]) || layer_in_group[i];
                                let x = row.rect.x_range();
                                let x = if inside { egui::Rangef::new(x.min + 14.0, x.max) } else { x };
                                ui.painter().hline(x, y, Stroke::new(2.0, theme::accent()));
                            }
                            if row.dnd_release_payload::<LayerDrag>().is_some() {
                                drop = Some((from.0, i, above));
                            }
                        }
                        ui.add_space(2.0);
                    }
            });
            if let Some((from, to, above)) = drop.filter(|&(from, to, above)| state.project.clone().drop_item(from, to, above)) {
                // One undo step, ending on the dropped layer. Both edit
                // buffers below are keyed by index.
                let uid = state.project.layers[from].uid;
                state.structural_edit(false, |p| {
                    p.drop_item(from, to, above);
                    if let Some(i) = p.layers.iter().position(|l| l.uid == uid) {
                        p.current_layer = i;
                    }
                });
                state.selected_layers.clear();
                state.layer_rename = None;
                state.expand_cfg = None;
            }
            if let Some(g) = toggle_fold {
                if let Some(l) = state.project.layers.get_mut(g) {
                    l.collapsed = !l.collapsed;
                }
                // Folded away under it, the active layer hands over to the
                // group's row.
                let cur = state.project.current_layer;
                state.project.current_layer = state.project.panel_row_of(cur);
            }
            if let Some((i, range)) = pick {
                let uid = |p: &crate::doc::project::Project, i: usize| p.layers[i].uid;
                let cur = state.project.current_layer;
                if range {
                    let rows = state.project.panel_rows();
                    let (a, b) = (
                        rows.iter().position(|&r| r == cur),
                        rows.iter().position(|&r| r == i),
                    );
                    if let (Some(a), Some(b)) = (a, b) {
                        for &r in &rows[a.min(b)..=a.max(b)] {
                            state.selected_layers.insert(uid(&state.project, r));
                        }
                    }
                    state.project.current_layer = i;
                } else {
                    let u = uid(&state.project, i);
                    state.selected_layers.insert(uid(&state.project, cur));
                    if state.selected_layers.contains(&u) && i != cur {
                        // Unpicked; the active layer stays where it is.
                        state.selected_layers.remove(&u);
                    } else {
                        state.selected_layers.insert(u);
                        state.project.current_layer = i;
                    }
                }
            }
            match menu_pick {
                Some((i, RowCmd::Rename)) => start_rename = Some(i),
                Some((i, RowCmd::Duplicate)) => state.duplicate_layer(i),
                Some((_, RowCmd::GroupSelected)) => state.group_selected_layers(),
                Some((i, RowCmd::Krita)) => state.edit_in_krita(i, Some(i)),
                Some((g, RowCmd::Ungroup)) => {
                    state.project.current_layer = g;
                    state.ungroup_active();
                }
                Some((g, RowCmd::MergeGroup)) => state.merge_group(g),
                Some((g, RowCmd::DeleteGroup)) => {
                    state.structural_edit(false, |p| p.delete_block(g));
                    state.selected_layers.clear();
                }
                None => {}
            }
            if rename_cancel {
                state.layer_rename = None;
            } else if rename_commit {
                if let Some(r) = state.layer_rename.take() {
                    let name = r.buf.trim().to_string();
                    if !name.is_empty()
                        && r.index < state.project.layers.len()
                        && state.project.layers[r.index].name != name
                    {
                        state.structural_edit(false, |p| p.layers[r.index].name = name);
                    }
                }
            } else if let Some(i) = start_rename {
                state.layer_rename = Some(crate::app::LayerRename {
                    index: i,
                    buf: state.project.layers[i].name.clone(),
                    focused: false,
                });
            }
            if let Some(i) = select {
                state.project.current_layer = i;
                state.selected_layers.clear();
            }
            if let Some((i, v)) = row_opacity {
                state.set_layer_opacity(i, v);
            }
            // Ctrl+wheel over a row: its layer's opacity, and its % on the
            // row while the wheel turns. One undo step while Ctrl stays
            // down and the notches keep coming.
            let now = std::time::Instant::now();
            if let (Some(i), Some((notches, whole))) = (wheel_row, wheel) {
                let v = wheeled_opacity(state.project.layers[i].opacity, notches, whole);
                state.set_layer_opacity(i, v);
                state.opacity_wheel = Some((uids[i], now + OPACITY_WHEEL_HOLD));
            }
            let ctrl = ui.input(|inp| inp.modifiers.command || inp.modifiers.ctrl);
            match state.opacity_wheel {
                Some((uid, until)) if ctrl && now < until && row_live.is_none() => {
                    row_live = Some(uid);
                    ui.ctx().request_repaint_after(until - now);
                }
                _ => state.opacity_wheel = None,
            }
            // Let go: the row's whole drag, or what was typed, is one undo.
            if row_live.is_none() && state.opacity_row_uid.is_some() {
                state.commit_layer_opacity();
            }
            state.opacity_row_uid = row_live;

            // The sections under the list, laid out in a child that claims no
            // room by itself. Opening one makes it taller than last frame's
            // height, which the list made room for. Claiming the overflow
            // would grow the panel for good, so the overflow is only claimed
            // once the list is as short as it goes. Otherwise it's clipped for
            // the frame until the list shrinks next frame.
            let squeezable = list_h > LAYER_LIST_MIN_H;
            let bottom = ui.max_rect().bottom() - shortfall;
            let mut below = ui.new_child(egui::UiBuilder::new().id_salt("layers_below"));
            if squeezable {
                let mut clip = below.clip_rect();
                clip.max.y = clip.max.y.min(bottom);
                below.set_clip_rect(clip);
            }
            {
                let ui = &mut below;
                // --- Layer transform ---
                ui.add_space(6.0);
                egui::CollapsingHeader::new(theme::icon_text(ic::RECTANGLE, "Transform"))
                    .id_salt("layers_transform")
                    .default_open(false)
                    .show(ui, |ui| layer_transform_section(state, ui));

                // --- Layer canvas ---
                //
                // Strokes are clipped to the cell buffer, so a layer parked off to
                // the side of the camera still only gets a frame-sized sheet to
                // draw on until it's expanded here.
                egui::CollapsingHeader::new(theme::icon_text(ic::FRAME_CORNERS, "Layer canvas"))
                    .id_salt("layers_canvas")
                    .default_open(false)
                    .show(ui, |ui| layer_canvas_section(state, ui));
            }
            let r = below.min_rect();
            ui.data_mut(|d| d.insert_temp(below_id, r.bottom() - list.inner_rect.bottom()));
            let claim = if squeezable { r.bottom().min(bottom).max(r.top()) } else { r.bottom() };
            ui.advance_cursor_after_rect(Rect::from_min_max(r.min, egui::pos2(r.max.x, claim)));
    }
}

/// The Layers panel's Transform section: the active layer's pose, its
/// transform keys and their ease.
fn layer_transform_section(state: &mut AppState, ui: &mut egui::Ui) {
    let toggle = combo_text(state, Action::LayerTransformToggle);
    ui.horizontal(|ui| {
        ui.checkbox(&mut state.layer_xform, "Transform mode");
        help_mark(
            ui,
            &format!(
                "In transform mode ({toggle}) your canvas gesture keys act on the active layer: pan \
                 moves it, zoom scales it, rotate turns it."
            ),
        );
    });
    ui.checkbox(&mut state.auto_key_transform, "Auto-key transform")
        .on_hover_text(
            "Moving, scaling or rotating the active layer sets a \
             transform key on the current frame, so the change animates \
             from here instead of shifting the layer on every \
             frame.\n\nOff (default): the layer moves as a whole until \
             you add a key yourself.",
        );
    ui.add_space(4.0);

    let cf = state.project.current_frame;
    let li = state.project.current_layer;
    // A group has no pose of its own: the gestures move its layers.
    if state.project.is_group(li) {
        let n = state.project.children(li).len();
        let what = if n == 1 { "layer" } else { "layers" };
        help_line(
            ui,
            &format!("Moves its {n} {what} together"),
            "Moves, turns and scales the group's layers together, about their middle. Keyed layers \
             move on every frame — or, with auto-key, get a key here.",
        );
        return;
    }
    // Set once an edit *settles*, never on every `changed()`: keying
    // mid-drag would push one undo entry per mouse-move.
    let mut xform_settled = false;
    if let Some(l) = state.project.layers.get_mut(li) {
        let mut settle = |r: &egui::Response| {
            if r.drag_stopped() || r.lost_focus() {
                xform_settled = true;
            }
        };
        ui.horizontal(|ui| {
            ui.label("X");
            settle(&ui.add(egui::DragValue::new(&mut l.transform.tx).speed(1.0)));
            ui.label("Y");
            settle(&ui.add(egui::DragValue::new(&mut l.transform.ty).speed(1.0)));
        });
        ui.horizontal(|ui| {
            ui.label("Scale");
            settle(&ui.add(
                egui::DragValue::new(&mut l.transform.scale)
                    .speed(0.01)
                    .range(0.01..=100.0),
            ));
            ui.label("Rot°");
            let mut deg = l.transform.rot.to_degrees();
            let r = ui.add(egui::DragValue::new(&mut deg).speed(0.5));
            if r.changed() {
                l.transform.rot = deg.to_radians();
            }
            settle(&r);
        });
        let nkeys = l.transform_keys.len();
        let here = l.has_transform_key(cf);
        let status = if nkeys == 0 {
            "no keys (static)".to_string()
        } else {
            format!(
                "{nkeys} key(s){}",
                if here { " — keyed on this frame" } else { "" }
            )
        };
        ui.label(
            egui::RichText::new(status)
                .color(theme::text_muted())
                .size(10.5),
        );
    }
    if xform_settled && state.auto_key_transform {
        state.add_transform_key();
    }

    // Ease of the key on this frame, same contract as the camera's: it
    // shapes the segment running *from* this key to the next.
    let here = state
        .project
        .layers
        .get(li)
        .map(|l| l.has_transform_key(cf))
        .unwrap_or(false);
    let mut ease = state
        .project
        .layers
        .get(li)
        .and_then(|l| l.transform_keys.iter().find(|k| k.frame == cf))
        .map(|k| k.ease)
        .unwrap_or_default();
    ui.add_enabled_ui(here, |ui| {
        ui.horizontal(|ui| {
            ui.label("Ease out of key");
            let mut changed = false;
            egui::ComboBox::from_id_salt("layer_ease")
                .selected_text(ease.label())
                .show_ui(ui, |ui| {
                    for e in Ease::ALL {
                        changed |= ui.selectable_value(&mut ease, e, e.label()).changed();
                    }
                });
            if changed {
                state.set_transform_key_ease(ease);
            }
        });
    });

    // Wider than the panel's default width: wrapped, rather than widening
    // the panel for good the first time the section opens.
    ui.horizontal_wrapped(|ui| {
        let add = combo_text(state, Action::TransformKeyAdd);
        if ui
            .button(theme::icon_text(ic::PLUS_SQUARE, &format!("Add key ({add})")))
            .clicked()
        {
            state.add_transform_key();
        }
        if ui.button(theme::icon_text(ic::X, "Del key")).clicked() {
            state.delete_transform_key();
        }
        if ui
            .button(theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Reset"))
            .clicked()
        {
            state.reset_active_layer_transform();
        }
    });
}

/// The Layers panel's Layer canvas section: grow the active layer's cells
/// past the frame.
fn layer_canvas_section(state: &mut AppState, ui: &mut egui::Ui) {
    let (cur_w, cur_h) = state.active_layer_cell_size();
    let li = state.project.current_layer;
    // One texture per cell, so no side may exceed what the GPU holds
    // in one texture — past it the upload fails outright.
    let max = state.max_tex;
    let (mut ew, mut eh) = match state.expand_cfg {
        Some((l, w, h)) if l == li => (w, h),
        _ => (cur_w, cur_h),
    };
    let size_tip = "Size in pixels. Takes arithmetic: 3840*3, (1920+64)*2.\n\n\
                    Start with an operator to change what's there: *3 triples it, \
                    +512 adds 512, /2 halves it. Enter applies it.";
    ui.horizontal(|ui| {
        /// A pixel-size field that takes arithmetic, as the frame
        /// field does. The base is frozen before the widget is built:
        /// a relative expression measures from where the edit started.
        fn size_field(value: &mut u32, max: u32) -> egui::DragValue<'_> {
            let base = *value as f64;
            egui::DragValue::new(value)
                .speed(8.0)
                .range(1..=max)
                .update_while_editing(false)
                .custom_parser(move |s| expr::eval(s, base).map(f64::round))
        }
        ui.label("W");
        ui.add(size_field(&mut ew, max)).on_hover_text(size_tip);
        ui.label("H");
        ui.add(size_field(&mut eh, max)).on_hover_text(size_tip);
    });
    state.expand_cfg = Some((li, ew, eh));
    ui.horizontal(|ui| {
        for (label, mul) in [("2×", 2u32), ("3×", 3)] {
            if ui.small_button(label).clicked() {
                let (w, h) = (state.project.width * mul, state.project.height * mul);
                state.expand_cfg = Some((li, w.min(max), h.min(max)));
            }
        }
        if ui.small_button("Frame").clicked() {
            state.expand_cfg = Some((li, state.project.width, state.project.height));
        }
    });
    let changed = (ew, eh) != (cur_w, cur_h);
    let muted = |text: String| egui::RichText::new(text).color(theme::text_muted()).size(10.5);
    let cells = state.active_layer_cell_count();
    ui.label(muted(format!("now {cur_w}×{cur_h} · {cells} cell(s)")));
    if changed {
        let mb = state.layer_resize_bytes(ew, eh) as f64 / (1024.0 * 1024.0);
        ui.label(muted(format!("resize costs about {:.0} MB", mb.ceil()))).on_hover_text(
            "Memory for a copy of each drawing on this layer, which undo needs, and for \
             painting on one of them at the new size.\n\n\
             Empty canvas around a drawing takes none.",
        );
    }
    if ew == max || eh == max {
        ui.label(
            egui::RichText::new(format!("GPU limit: {max} px per side"))
                .color(theme::text_muted())
                .size(10.5),
        );
    }
    if ui
        .add_enabled(
            changed,
            egui::Button::new(theme::icon_text(ic::ARROWS_OUT, "Resize layer canvas")),
        )
        .on_hover_text(
            "Re-pads every cell on this layer, keeping the artwork centred. Undoable.",
        )
        .clicked()
    {
        state.expand_active_layer_canvas(ew, eh);
    }
}

fn xsheet_content(state: &mut AppState, ui: &mut egui::Ui) {
    {
            ui.horizontal(|ui| {
                if theme::icon_button(ui, ic::PLUS_SQUARE, "Insert blank key").clicked() {
                    state.structural_edit(false, |p| {
                        p.insert_blank_key_here();
                    });
                }
                if theme::icon_button(ui, ic::COPY, "Insert duplicate key").clicked() {
                    state.structural_edit(false, |p| {
                        p.insert_duplicate_key_here();
                    });
                }
                let between = tip(
                    state,
                    Action::KeyInbetween,
                    "Insert in-between: a blank drawing in the middle of the gap to the next one",
                );
                if theme::icon_button(ui, ic::SQUARE_SPLIT_HORIZONTAL, &between).clicked() {
                    state.insert_inbetween_here();
                }
                if theme::icon_button(ui, ic::PUSH_PIN, "Hold (delete key)").clicked() {
                    state.structural_edit(false, |p| p.hold_here());
                }
                ui.separator();
                // Drawing clipboard: moves one cell between frames or layers.
                // Cut-then-paste is how a drawing gets retimed.
                if theme::icon_button(ui, ic::SCISSORS, &tip(state, Action::CellCut, "Cut drawing"))
                    .clicked()
                {
                    state.cut_cell();
                }
                if theme::icon_button(
                    ui,
                    ic::CLIPBOARD_TEXT,
                    &tip(state, Action::CellCopy, "Copy drawing"),
                )
                .clicked()
                {
                    state.cell_clip = state.project.copy_active_cell();
                }
                let has_clip = state.cell_clip.is_some();
                let paste_tip = tip(state, Action::CellPaste, "Paste drawing");
                ui.add_enabled_ui(has_clip, |ui| {
                    if theme::icon_button(ui, ic::CLIPBOARD, &paste_tip).clicked() {
                        state.paste_cell();
                    }
                });
            });
            ui.checkbox(&mut state.auto_key_draw, "Auto-key drawing")
                .on_hover_text(
                    "Drawing on a held frame starts a new blank key on that \
                     frame first, so you can keep drawing frame after frame \
                     without inserting keys by hand.\n\nOff (default): the \
                     stroke edits the cell shared by every frame in the \
                     hold.\n\nThe previous drawing stays visible through onion \
                     skin, and an auto-keyed stroke takes two undos — one for \
                     the stroke, one for the key.",
                );
            ui.add_space(4.0);
            ui.separator();

            let frame_count = state.project.frame_count;
            // A column per row the Layers panel shows, bottom first: a
            // group's own column carries its name and no cells, its layers'
            // columns follow it marked, and a folded group's are left out.
            let cols: Vec<usize> = state.project.panel_rows().into_iter().rev().collect();
            // Each drawing by its number on its layer, as the Timeline has it.
            let numbers: Vec<std::collections::HashMap<crate::doc::layer::CellId, usize>> = cols
                .iter()
                .map(|&li| state.numbered_drawings(li).into_iter().enumerate().map(|(i, id)| (id, i + 1)).collect())
                .collect();
            // Whether each column is holding a drawing, going down the sheet.
            let mut held = vec![false; cols.len()];
            let mut unread = false;

            // The sheet takes the panel's height, whatever the frame and
            // layer counts. Sized to its rows, every frame added grew the
            // panel, and so did the scroll bar appearing; egui never shrinks
            // a window back. Floored, and see `title_shortfall`, so the
            // panel holds still frame to frame and on a sideways drag.
            let shortfall = title_bar_shortfall(ui.ctx(), PanelId::Xsheet);
            egui::ScrollArea::both()
                .auto_shrink([false, false])
                .max_height((ui.available_height() - shortfall).floor().max(0.0))
                .show(ui, |ui| {
                    // Striped by hand: egui stripes a grid only as wide as
                    // its columns add up to, which stops short of the panel
                    // edge when there are few layers.
                    egui::Grid::new("xsheet_grid")
                        .min_col_width(XSHEET_COL_W)
                        .show(ui, |ui| {
                            ui.label(egui::RichText::new("Fr").color(theme::text_muted()).strong());
                            for &li in &cols {
                                let l = &state.project.layers[li];
                                let name = if l.is_group() {
                                    format!("{} {}", ic::FOLDER_SIMPLE, l.name)
                                } else if l.in_group {
                                    format!("› {}", l.name)
                                } else {
                                    l.name.clone()
                                };
                                ui.label(egui::RichText::new(name).color(theme::text_muted()).strong());
                            }
                            ui.end_row();

                            for f in 0..frame_count {
                                let stripe = (f % 2 == 0).then(|| ui.painter().add(egui::Shape::Noop));
                                let active_f = f == state.project.current_frame;
                                let lbl = if active_f {
                                    egui::RichText::new(format!("{}  {f}", ic::CARET_RIGHT))
                                        .color(theme::accent())
                                        .strong()
                                } else {
                                    egui::RichText::new(format!("{f}")).color(theme::text_muted())
                                };
                                let fr_resp = ui.button(lbl);
                                if let Some(idx) = stripe {
                                    let clip = ui.clip_rect();
                                    let rect = Rect::from_x_y_ranges(clip.x_range(), fr_resp.rect.y_range());
                                    ui.painter().set(
                                        idx,
                                        egui::Shape::rect_filled(rect, 2.0, ui.visuals().faint_bg_color),
                                    );
                                }
                                if fr_resp.clicked() {
                                    state.project.goto(f);
                                }
                                // Scroll the active frame into view, but only when
                                // the frame changes — otherwise the user can't
                                // scroll the sheet freely.
                                if active_f {
                                    let mem_id = egui::Id::new("xsheet_active_frame");
                                    let last: Option<usize> = ui.data(|d| d.get_temp(mem_id));
                                    if last != Some(f) {
                                        ui.scroll_to_rect(fr_resp.rect, Some(Align::Center));
                                        ui.data_mut(|d| d.insert_temp(mem_id, f));
                                    }
                                }
                                for (k, &li) in cols.iter().enumerate() {
                                    if state.project.is_group(li) {
                                        ui.label("");
                                        continue;
                                    }
                                    let cell = state.project.layers[li].exposures[f];
                                    let active_l = li == state.project.current_layer;
                                    let label = match cell {
                                        Some(id) => {
                                            let blank = state.cell_is_blank(id);
                                            unread |= blank.is_none();
                                            held[k] = blank != Some(true);
                                            match numbers[k].get(&id) {
                                                Some(n) if held[k] => n.to_string(),
                                                _ => "×".to_string(),
                                            }
                                        }
                                        None => String::new(),
                                    };
                                    // The sheet is frames × layers, so unlike the
                                    // frame strip it can show every layer's
                                    // transform keys, not just the active one.
                                    let label = if state.project.layers[li].has_transform_key(f) {
                                        format!("{label} {}", ic::DIAMOND)
                                    } else {
                                        label
                                    };
                                    let selected = active_f && active_l;
                                    let size = egui::vec2(XSHEET_COL_W, ui.spacing().interact_size.y);
                                    let resp = ui.add_sized(size, egui::SelectableLabel::new(selected, label));
                                    if cell.is_none() && held[k] {
                                        // Through the space between the rows
                                        // too, so a hold reads as one line.
                                        let reach = ui.spacing().item_spacing.y * 0.5;
                                        ui.painter().vline(
                                            resp.rect.center().x,
                                            resp.rect.y_range().expand(reach),
                                            Stroke::new(1.0, theme::text_muted().gamma_multiply(0.6)),
                                        );
                                    }
                                    if resp.clicked() {
                                        state.project.current_frame = f;
                                        state.project.current_layer = li;
                                    }
                                }
                                ui.end_row();
                            }
                        });
                });
            if unread {
                ui.ctx().request_repaint();
            }
    }
}

/// How wide a slot of the X-sheet is: the whole of it takes the click.
const XSHEET_COL_W: f32 = 28.0;

/// Brush shape, response and smoothing.
///
/// Split out of the brush panel because it outgrew it: the panel is a docked
/// 232-pixel column holding the handful of controls reached mid-drawing —
/// colour, size, opacity — and a dozen sliders below them pushed those off the
/// top. These are the ones set once and left alone.
fn brush_settings_window(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_brush_settings {
        return;
    }
    let mut open = state.show_brush_settings;
    let title = theme::icon_text(ic::PAINT_BRUSH, "Brush settings");
    let shortfall = title_shortfall(ctx, &title);
    // Pinned, for the same reason as the Settings window: egui derives a
    // window's persisted position from its title, so a rename would strand
    // it off-screen.
    let id = egui::Id::new("window_brush_settings");
    egui::Window::new(title.as_str())
        .id(id)
        .open(&mut open)
        .default_pos([260.0, 120.0])
        .default_width(300.0)
        .resizable(true)
        .collapsible(true)
        .frame(floating_frame())
        .show_resizing(ctx, Resizing::new(id, &title), |ui| {
            drag_by_title_only(ui);
            // Taller than the window, the list fills it; see `title_shortfall`.
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - shortfall).max(0.0))
                .show(ui, |ui| {
                    theme::section_header(ui, ic::PEN_NIB, "Preset");
                    crate::ui::brush_picker::brush_grid(state, ui);
                    // A row no taller than its small buttons, so the
                    // window's contents sit where they always have.
                    let row = egui::Layout::left_to_right(egui::Align::Center);
                    ui.allocate_ui_with_layout(egui::vec2(ui.available_width(), 0.0), row, |ui| {
                        if ui
                            .small_button(theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import from Krita…"))
                            .on_hover_text("Copy brushes from your Krita into this app")
                            .clicked()
                        {
                            state.open_krita_import();
                        }
                        crate::ui::brush_picker::new_brush_menu(state, ui);
                    });

                    ui.add_space(6.0);
                    theme::section_header(ui, ic::SLIDERS, "Dynamics");
                    brush_dynamics(state, ui);

                    ui.add_space(6.0);
                    theme::section_header(ui, ic::SCRIBBLE, "Smoothing");
                    let hint = smoothing_hint(state);
                    match state.smoothing_mut() {
                        Some(o) => smoothing_controls(o, ui, &hint),
                        None => {
                            ui.weak("Every pen slot and the Eraser keep their own.");
                        }
                    }

                    ui.add_space(6.0);
                    egui::CollapsingHeader::new(theme::icon_text(ic::PEN, "Tablet"))
                        .default_open(false)
                        .show(ui, |ui| tablet_diagnostics(state, ui));
                });
        });
    state.show_brush_settings = open;
}

/// Height the Settings window opens at. Every tab fills it and scrolls
/// inside, so switching tabs never changes the window's size.
const SETTINGS_DEFAULT_H: f32 = 560.0;
/// The widest an action's name gets in Settings ▸ Keys before it wraps.
const SHORTCUT_NAME_W: f32 = 200.0;
/// The least a column of Settings ▸ Keys takes: the unbind button and the
/// clash mark need no more than their own width.
const SHORTCUT_COL_MIN: f32 = 16.0;

fn settings_window(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_settings {
        return;
    }
    let mut open = state.show_settings;
    let title = theme::icon_text(ic::GEAR, "Settings");
    let shortfall = title_shortfall(ctx, &title);
    // Bindings that share their combo with something. Recomputed each
    // frame: a few thousand comparisons, and only while this is open. The
    // Keys tab's label carries the count, so it is needed on every tab.
    let clashes = state.shortcuts.clashes();
    let n_conflicts = clashes
        .values()
        .filter(|v| v.iter().any(|c| c.is_conflict()))
        .count();
    // Pinned: without it the window's persisted position is derived from
    // its title, so renaming it would strand the window off-screen.
    let id = egui::Id::new("window_settings");
    egui::Window::new(title.as_str())
        .id(id)
        .open(&mut open)
        .default_pos([360.0, 80.0])
        .default_width(420.0)
        .default_height(SETTINGS_DEFAULT_H)
        .resizable(true)
        .collapsible(true)
        .frame(floating_frame())
        .show_resizing(ctx, Resizing::new(id, &title), |ui| {
            drag_by_title_only(ui);
            settings_tab_bar(state, ui, n_conflicts);
            ui.add_space(4.0);
            match state.settings_tab {
                SettingsTab::General => {
                    settings_page(ui, shortfall, SettingsTab::General, |ui| settings_general(state, ui))
                }
                SettingsTab::Appearance => {
                    settings_page(ui, shortfall, SettingsTab::Appearance, |ui| appearance_section(state, ui))
                }
                SettingsTab::Input => {
                    settings_page(ui, shortfall, SettingsTab::Input, |ui| settings_input(state, ui))
                }
                SettingsTab::Keys => settings_keys(state, ui, shortfall, &clashes, n_conflicts),
                SettingsTab::Pies => {
                    settings_page(ui, shortfall, SettingsTab::Pies, |ui| settings_pies(state, ui))
                }
            }
        });
    state.show_settings = open;
}

/// The row of tabs across the top of Settings. The Keys tab says how many
/// bindings clash, and only when some do.
fn settings_tab_bar(state: &mut AppState, ui: &mut egui::Ui, n_conflicts: usize) {
    ui.horizontal(|ui| {
        for tab in SettingsTab::ALL {
            let selected = state.settings_tab == tab;
            let clash = tab == SettingsTab::Keys && n_conflicts > 0;
            let text = if clash {
                egui::RichText::new(format!("{} {} {n_conflicts}", tab.label(), ic::WARNING))
                    .color(theme::warn())
            } else {
                egui::RichText::new(tab.label())
            };
            let mut resp = ui.selectable_label(selected, text);
            if clash {
                resp = resp.on_hover_text(if n_conflicts == 1 {
                    "1 shortcut clashes".to_string()
                } else {
                    format!("{n_conflicts} shortcuts clash")
                });
            }
            if resp.clicked() {
                state.settings_tab = tab;
            }
        }
    });
    ui.separator();
}

/// A Settings tab's body: fills the window's height and scrolls inside,
/// each tab keeping its own scroll position.
fn settings_page(ui: &mut egui::Ui, shortfall: f32, tab: SettingsTab, add: impl FnOnce(&mut egui::Ui)) {
    egui::ScrollArea::vertical()
        .id_salt(("settings_page", tab.key()))
        .auto_shrink([false, false])
        .max_height((ui.available_height() - shortfall).max(0.0))
        .show(ui, add);
}

/// Settings ▸ General: files and the Blender link.
fn settings_general(state: &mut AppState, ui: &mut egui::Ui) {
    theme::section_header(ui, ic::FLOPPY_DISK, "Files");
    ui.horizontal(|ui| {
        ui.label("Autosave every");
        ui.add(
            egui::DragValue::new(&mut state.autosave.minutes)
                .range(0..=60)
                .speed(0.1)
                .custom_formatter(|m, _| if m < 0.5 { "off".to_string() } else { format!("{m:.0} min") })
                .custom_parser(|s| {
                    let s = s.trim().trim_end_matches("min").trim();
                    if s.eq_ignore_ascii_case("off") { Some(0.0) } else { s.parse().ok() }
                }),
        )
        .on_hover_text(
            "Unsaved work is copied to a separate autosave this often — never \
             over your file. If Animator closes without saving, it is offered \
             back the next time Animator starts. 0 = off.",
        );
    });
    ui.add_space(6.0);
    theme::section_header(ui, ic::CUBE, "Blender");
    blender_settings(state, ui);
}

/// Settings ▸ Input: everything turned or dragged rather than pressed —
/// the mouse and pen buttons, tool adjust and the wheel.
fn settings_input(state: &mut AppState, ui: &mut egui::Ui) {
    theme::section_header(ui, ic::MOUSE, "Mouse and pen");
    ui.checkbox(&mut state.invert_timeline_scroll, "Invert timeline scroll")
        .on_hover_text(
            "Which way the wheel goes through the timeline, for the wheel \
             slots set to Step frames or Jump drawings (Mouse wheel, below).\n\n\
             Off (default): wheel down advances.  On: wheel up advances.",
        );
    ui.checkbox(&mut state.lock_screen_axes, "Shift lock follows the screen")
        .on_hover_text(
            "Shift pressed partway through a drag holds it straight: a move \
             or a stroke to the horizontal or vertical, a shape's line to \
             15° steps.\n\n\
             Off (default): straight on the canvas, however the view is \
             turned.  On: straight on the screen.",
        );
    ui.add_space(4.0);
    // Pen barrel buttons arrive as these same two buttons.
    // Every pie a button can open, the user's own by the names they gave.
    let pie_names: Vec<(crate::input::pie::PieId, String)> = crate::input::pie::PieId::ALL
        .into_iter()
        .filter(|&p| state.shortcuts.pie_exists(p))
        .chain(state.shortcuts.custom_pies())
        .map(|p| (p, state.shortcuts.pie_name(p)))
        .collect();
    egui::Grid::new("button_drags")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for (label, slot) in [
                ("Middle button drag", &mut state.middle_drag),
                ("Right button drag", &mut state.right_drag),
            ] {
                ui.label(label);
                egui::ComboBox::from_id_salt(label)
                    .selected_text(match *slot {
                    ButtonDrag::Pie(p) => pie_names
                        .iter()
                        .find(|(q, _)| *q == p)
                        .map_or_else(|| slot.label().to_string(), |(_, n)| format!("Pie: {n}")),
                    b => b.label().to_string(),
                })
                    .width(160.0)
                    .show_ui(ui, |ui| {
                        for b in ButtonDrag::ALL {
                            ui.selectable_value(slot, b, b.label())
                                .on_hover_text(b.hint());
                        }
                        ui.separator();
                        for (p, name) in &pie_names {
                            let b = ButtonDrag::Pie(*p);
                            ui.selectable_value(slot, b, format!("Pie: {name}")).on_hover_text(b.hint());
                        }
                    })
                    .response
                    .on_hover_text(slot.hint());
                ui.end_row();
            }
        });
    tool_adjust_rows(state, ui);
    wheel_rows(state, ui);
}


/// How a pie's wedges sit in Settings ▸ Pies: as on the pie, N at the top,
/// with the pie's name in the middle.
const PIE_COMPASS: [[Option<usize>; 3]; 3] =
    [[Some(7), Some(0), Some(1)], [Some(6), None, Some(2)], [Some(5), Some(4), Some(3)]];
/// The width of a wedge's picker in Settings ▸ Pies.
const PIE_PICKER_W: f32 = 112.0;

/// Settings ▸ Pies: each pie's name, key and eight wedges, laid out as the
/// pie is. The user's own pies come after the built-in ones, with a button
/// to add one, and the two that fill themselves come last.
fn settings_pies(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::input::pie::{PieId, CUSTOM_PIES, WEDGES};
    help_line(
        ui,
        "Hold a pie's key to open it at the pen, aim and let go",
        "Hold a pie's key to open it at the pen, aim and let go. A quick tap leaves it open for a \
         click.\n\nClick a pie's name to rename it. A mouse or pen button can open one too, under \
         Input.",
    );
    let mut pies: Vec<PieId> = PieId::EDITABLE.into_iter().filter(|&p| state.shortcuts.pie_exists(p)).collect();
    pies.extend(state.shortcuts.custom_pies());
    for pie in pies {
        ui.add_space(8.0);
        pie_header(state, ui, pie);
        egui::Grid::new(("pie_grid", pie.key())).num_columns(3).spacing([6.0, 4.0]).show(ui, |ui| {
            for row in PIE_COMPASS {
                for cell in row {
                    match cell {
                        Some(i) => wedge_picker(state, ui, pie, i),
                        None => {
                            ui.label("");
                        }
                    }
                }
                ui.end_row();
            }
        });
    }
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let free = state.shortcuts.custom_pies().len() < CUSTOM_PIES;
        let add = ui
            .add_enabled(free, egui::Button::new(theme::icon_text(ic::PLUS, "New pie")))
            .on_hover_text("A pie of your own: eight empty wedges, a name and a key to set")
            .on_disabled_hover_text(format!("All {CUSTOM_PIES} of your own pies are in use"));
        if add.clicked() {
            if let Some(p) = state.shortcuts.add_pie([None; WEDGES], None) {
                crate::input::shortcuts::save(&state.shortcuts);
                state.pie_name_focus = Some(p);
            }
        }
        let removed = state.shortcuts.removed_pies();
        if !removed.is_empty() {
            ui.menu_button(theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Add back"), |ui| {
                for p in removed {
                    if ui.button(p.label()).on_hover_text("Back as it came; set its key again").clicked() {
                        state.shortcuts.add_back_pie(p);
                        crate::input::shortcuts::save(&state.shortcuts);
                        ui.close_menu();
                    }
                }
            })
            .response
            .on_hover_text("A built-in pie you removed, back as it came");
        }
    });
    let filled: Vec<(PieId, &str)> = [
        (PieId::ToolOptions, "The tool in hand's modes and switches: shape kinds, selection shapes, fill modes, smoothing, guides to add."),
        (PieId::Sizes, "The brush's pinned sizes, then the ones drawn at lately, smallest at N."),
    ]
    .into_iter()
    .filter(|&(p, _)| state.shortcuts.pie_exists(p))
    .collect();
    if filled.is_empty() {
        return;
    }
    ui.add_space(8.0);
    theme::section_header(ui, ic::SPARKLE, "Filled for you");
    for (pie, what) in filled {
        pie_header(state, ui, pie);
        ui.label(egui::RichText::new(what).color(theme::text_muted()).size(11.0));
    }
}

/// The width of a pie's name field in Settings ▸ Pies.
const PIE_NAME_W: f32 = 150.0;

/// A pie's row in Settings ▸ Pies: its name to edit and its key; then for
/// an action pie Duplicate, Reset for a built-in one, and Remove for any
/// but the last pie left.
fn pie_header(state: &mut AppState, ui: &mut egui::Ui, pie: crate::input::pie::PieId) {
    use crate::input::pie::CUSTOM_PIES;
    ui.horizontal(|ui| {
        pie_name_field(state, ui, pie);
        pie_key_button(state, ui, pie.action());
        if pie.editable() {
            let free = state.shortcuts.custom_pies().len() < CUSTOM_PIES;
            let dup = ui
                .add_enabled(free, egui::Button::new(ic::COPY).small())
                .on_hover_text("Duplicate: a pie of your own with these wedges, to change from there")
                .on_disabled_hover_text(format!("All {CUSTOM_PIES} of your own pies are in use"));
            if dup.clicked() {
                let (wedges, name) = (state.shortcuts.pie(pie), format!("{} copy", state.shortcuts.pie_name(pie)));
                if let Some(p) = state.shortcuts.add_pie(wedges, Some(&name)) {
                    crate::input::shortcuts::save(&state.shortcuts);
                    state.pie_name_focus = Some(p);
                }
            }
        }
        if !pie.is_custom() {
            let changed = state.shortcuts.pie(pie) != pie.defaults() || state.shortcuts.pie_names.contains_key(&pie);
            ui.add_enabled_ui(changed, |ui| {
                if ui
                    .small_button(ic::ARROW_COUNTER_CLOCKWISE)
                    .on_hover_text("This pie's wedges and name back as they came")
                    .clicked()
                {
                    state.shortcuts.reset_pie(pie);
                    crate::input::shortcuts::save(&state.shortcuts);
                }
            });
        }
        let hint = if pie.is_custom() {
            "Remove this pie, and its key with it"
        } else {
            "Remove this pie, and its key with it. Add back, under the pies, brings it back as it came."
        };
        let others = state.shortcuts.pie_count() > 1;
        let remove = ui
            .add_enabled(others, egui::Button::new(ic::TRASH).small())
            .on_hover_text(hint)
            .on_disabled_hover_text("The last pie left stays");
        if remove.clicked() {
            state.remove_pie(pie);
            crate::input::shortcuts::save(&state.shortcuts);
        }
    });
}

/// A pie's name, edited in place. What is typed is kept aside until the
/// field lets go, so clearing it to type a new one doesn't bring the old
/// name back mid-word; an empty name then means the pie's own.
fn pie_name_field(state: &mut AppState, ui: &mut egui::Ui, pie: crate::input::pie::PieId) {
    use crate::input::pie::PIE_NAME_MAX;
    let editing = matches!(&state.pie_name_edit, Some((p, _)) if *p == pie);
    let mut text = match &state.pie_name_edit {
        Some((p, t)) if *p == pie => t.clone(),
        _ => state.shortcuts.pie_name(pie),
    };
    let resp = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .id(egui::Id::new(("pie_name", pie.key())))
                .char_limit(PIE_NAME_MAX)
                .desired_width(PIE_NAME_W),
        )
        .on_hover_text("Click to rename this pie");
    if state.pie_name_focus == Some(pie) {
        state.pie_name_focus = None;
        resp.request_focus();
        resp.scroll_to_me(None);
    }
    if resp.has_focus() {
        state.pie_name_edit = Some((pie, text));
    } else if editing {
        state.shortcuts.set_pie_name(pie, &text);
        crate::input::shortcuts::save(&state.shortcuts);
        state.pie_name_edit = None;
    }
}

/// A pie's key, as a button that takes a new one: click, then press it, as
/// in the Keys tab.
fn pie_key_button(state: &mut AppState, ui: &mut egui::Ui, action: Action) {
    let text = if state.rebinding == Some(action) {
        egui::RichText::new("Press key\u{2026}")
    } else {
        match state.shortcuts.get(action) {
            Some(c) => egui::RichText::new(c.display()),
            None => egui::RichText::new("Set key").color(theme::text_muted()),
        }
    };
    if ui.small_button(text).on_hover_text("Click, then press the key that opens this pie. Esc = cancel.").clicked() {
        state.rebinding = if state.rebinding == Some(action) { None } else { Some(action) };
        state.hold_capture = Default::default();
    }
}

/// The picker for wedge `i` of `pie`: a menu of every action that may sit
/// on a wedge, under the Keys tab's groups, and Empty.
fn wedge_picker(state: &mut AppState, ui: &mut egui::Ui, pie: crate::input::pie::PieId, i: usize) {
    use crate::input::pie::{wedge_action, WEDGE_NAMES};
    use crate::input::shortcuts::KeyGroup;
    let current = state.shortcuts.pie(pie)[i];
    let text = current.map_or("\u{2014}", |a| a.short_label());
    let hover = format!("{}: {}", WEDGE_NAMES[i], current.map_or("empty", |a| a.label()));
    let mut pick: Option<Option<Action>> = None;
    ui.scope(|ui| {
        ui.set_max_width(PIE_PICKER_W);
        let button = egui::Button::new(text).truncate().min_size(egui::vec2(PIE_PICKER_W, 0.0));
        egui::menu::menu_custom_button(ui, button, |ui| {
            if ui.button("Empty").clicked() {
                pick = Some(None);
                ui.close_menu();
            }
            ui.separator();
            for group in KeyGroup::ALL {
                let actions: Vec<Action> =
                    Action::ALL.iter().copied().filter(|&a| a.group() == group && wedge_action(a)).collect();
                if actions.is_empty() {
                    continue;
                }
                ui.menu_button(group.label(), |ui| {
                    for a in actions {
                        if ui.selectable_label(current == Some(a), a.label()).clicked() {
                            pick = Some(Some(a));
                            ui.close_menu();
                        }
                    }
                });
            }
        })
        .response
        .on_hover_text(hover);
    });
    if let Some(p) = pick {
        state.shortcuts.set_wedge(pie, i, p);
        crate::input::shortcuts::save(&state.shortcuts);
    }
}

/// Settings ▸ Keys: the bindings, under their groups, narrowed by the
/// search box and the clash filter.
fn settings_keys(
    state: &mut AppState,
    ui: &mut egui::Ui,
    shortfall: f32,
    clashes: &std::collections::BTreeMap<Action, Vec<Clash>>,
    n_conflicts: usize,
) {
    use crate::input::shortcuts::{search_matches, KeyGroup};
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(
                "Click a binding, then press a new key combo. Esc = cancel.",
            )
            .color(theme::text_muted())
            .size(11.0),
        );
    });
    if let Some(action) = state.rebinding {
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(format!(
                "{}  Rebinding: {} — press any key…",
                ic::KEYBOARD,
                action.label()
            ))
            .color(theme::text())
            .strong(),
        );
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        if ui
            .button(theme::icon_text(
                ic::ARROW_COUNTER_CLOCKWISE,
                "Reset to defaults",
            ))
            .on_hover_text("Every key binding back to its default. The wheel (Input) and the pies keep theirs.")
            .clicked()
        {
            let was = std::mem::take(&mut state.shortcuts);
            state.shortcuts = crate::input::shortcuts::ShortcutMap {
                wheel: was.wheel,
                pies: was.pies,
                pie_names: was.pie_names,
                pies_removed: was.pies_removed,
                ..Default::default()
            };
            crate::input::shortcuts::save(&state.shortcuts);
        }
        if ui
            .button(theme::icon_text(ic::FILE_TEXT, "Open shortcuts file"))
            .on_hover_text(
                "Opens shortcuts.toml in your editor, writing it out first if it \
                 isn't there yet. Save your edits there, then Reload. Changes made \
                 here go into the file in place, your comments and lines kept.",
            )
            .clicked()
        {
            use crate::input::shortcuts::{ensure_file, open_file};
            state.shortcuts_file_note = Some(
                ensure_file(&state.shortcuts)
                    .and_then(|p| open_file(&p).map(|()| p))
                    .map(|p| format!("opened {}", p.display()))
                    .map_err(|e| format!("couldn't open shortcuts.toml: {e}")),
            );
        }
        if ui
            .button(theme::icon_text(ic::ARROWS_CLOCKWISE, "Reload"))
            .on_hover_text(
                "Load shortcuts.toml as it is saved now, without restarting. A file \
                 with a mistake in it is reported and nothing changes.",
            )
            .clicked()
        {
            state.reload_shortcuts_file();
        }
    });
    match &state.shortcuts_file_note {
        Some(Ok(note)) => {
            ui.label(egui::RichText::new(note).color(theme::text_muted()).size(11.0));
        }
        Some(Err(e)) => {
            ui.label(egui::RichText::new(e).color(theme::warn()).size(11.0));
        }
        None => {}
    }
    if !state.shortcuts.unread.is_empty() {
        let lines: Vec<String> =
            state.shortcuts.unread.iter().map(|(k, v)| format!("{k} = {v:?}")).collect();
        ui.label(
            egui::RichText::new(format!(
                "shortcuts.toml lines that don't read, left in the file as you wrote \
                 them (defaults stand in): {}",
                lines.join(", ")
            ))
            .color(theme::warn())
            .size(11.0),
        );
    }
    if n_conflicts > 0 {
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            let what = if n_conflicts == 1 {
                "1 shortcut clashes".to_string()
            } else {
                format!("{n_conflicts} shortcuts clash")
            };
            ui.label(
                egui::RichText::new(theme::icon_text(ic::WARNING, &what))
                    .color(theme::warn())
                    .strong(),
            );
            ui.checkbox(&mut state.shortcut_clashes_only, "Show only these");
        });
    }
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(ic::MAGNIFYING_GLASS).color(theme::text_muted()));
        ui.add(
            egui::TextEdit::singleline(&mut state.shortcut_filter)
                .hint_text("Search actions or keys")
                .desired_width(220.0),
        )
        .on_hover_text("Shows the bindings whose name, group or key contains this, e.g. layer or Shift+G");
        if !state.shortcut_filter.is_empty()
            && ui
                .small_button(theme::icon_text(ic::X, ""))
                .on_hover_text("Clear the search")
                .clicked()
        {
            state.shortcut_filter.clear();
        }
    });
    // Nothing to filter down to once the last clash is fixed.
    let only_clashes = state.shortcut_clashes_only && n_conflicts > 0;
    ui.separator();

    let query = state.shortcut_filter.clone();
    let is_bad = |a: Action| clashes.get(&a).is_some_and(|v| v.iter().any(|c| c.is_conflict()));
    let rows = |group: KeyGroup, map: &crate::input::shortcuts::ShortcutMap| -> Vec<Action> {
        Action::ALL
            .iter()
            .copied()
            .filter(|&a| a.group() == group)
            .filter(|&a| !only_clashes || is_bad(a))
            .filter(|&a| crate::input::pie::PieId::of_action(a).map_or(true, |p| map.pie_exists(p)))
            .filter(|&a| search_matches(a, &map.action_label(a), map.get(a), &query))
            .collect()
    };
    egui::ScrollArea::vertical()
        .id_salt(("settings_page", SettingsTab::Keys.key()))
        .auto_shrink([false, false])
        .max_height((ui.available_height() - shortfall).max(0.0))
        .show(ui, |ui| {
            let mut shown = 0;
            // Pressed: one grid for every group, so the columns line up
            // from group to group, each group's name a row of its own.
            let pressed: Vec<(KeyGroup, Vec<Action>)> = KeyGroup::ALL
                .into_iter()
                .filter(|&g| g != KeyGroup::Held)
                .map(|g| (g, rows(g, &state.shortcuts)))
                .filter(|(_, r)| !r.is_empty())
                .collect();
            if !pressed.is_empty() {
                egui::Grid::new("shortcuts_grid")
                    .num_columns(4)
                    .striped(true)
                    .min_col_width(SHORTCUT_COL_MIN)
                    .show(ui, |ui| {
                        for (group, actions) in &pressed {
                            ui.label(egui::RichText::new(group.label()).color(theme::accent()).strong());
                            ui.end_row();
                            for &action in actions {
                                let flags = clashes.get(&action);
                                shortcut_row(state, ui, action, flags, is_bad(action));
                                shown += 1;
                            }
                        }
                    });
            }
            // Held: read while a canvas drag starts, and can be bare
            // modifiers, so they come last with a note of their own.
            let held = rows(KeyGroup::Held, &state.shortcuts);
            if !held.is_empty() {
                ui.add_space(8.0);
                theme::section_header(ui, ic::HAND_GRABBING, KeyGroup::Held.label());
                help_line(
                    ui,
                    "Hold these while a drag on the canvas starts",
                    "Hold one while a drag on the canvas starts; letting go ends the gesture. It can \
                     be a key, a combo, or bare Shift, Ctrl or Alt.",
                );
                egui::Grid::new("holds_grid")
                    .num_columns(4)
                    .striped(true)
                    .min_col_width(SHORTCUT_COL_MIN)
                    .show(ui, |ui| {
                        for &action in &held {
                            let flags = clashes.get(&action);
                            shortcut_row(state, ui, action, flags, is_bad(action));
                            shown += 1;
                        }
                    });
            }
            if shown == 0 {
                ui.label(
                    egui::RichText::new(format!("No bindings match \u{201c}{query}\u{201d}."))
                        .color(theme::text_muted()),
                );
            }
        });
}

/// Settings > Appearance: the colour scheme, and the five colours of a
/// custom one. Changes show at once.
fn appearance_section(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::ui::theme::Palette;
    theme::section_header(ui, ic::PALETTE, "Colours");
    let mut changed = false;
    ui.horizontal_wrapped(|ui| {
        for s in Scheme::ALL {
            let p = s.palette(state.custom_colors);
            if scheme_card(ui, s, &p, state.color_scheme == s).clicked() && state.color_scheme != s {
                state.color_scheme = s;
                changed = true;
            }
        }
    });
    if state.color_scheme == Scheme::Custom {
        ui.add_space(4.0);
        egui::Grid::new("custom_colors")
            .num_columns(2)
            .spacing([12.0, 6.0])
            .show(ui, |ui| {
                let c = &mut state.custom_colors;
                for (label, rgb) in [
                    ("Background", &mut c.bg),
                    ("Panels", &mut c.panel),
                    ("Buttons and fields", &mut c.widget),
                    ("Text", &mut c.text),
                    ("Accent", &mut c.accent),
                ] {
                    ui.label(label);
                    changed |= color_wheel::hsl_edit_button(ui, rgb).changed();
                    ui.end_row();
                }
            });
        ui.menu_button(theme::icon_text(ic::COPY, "Start from…"), |ui| {
            for s in Scheme::PRESETS {
                if ui.button(s.label()).clicked() {
                    state.custom_colors = s.palette(state.custom_colors).base();
                    changed = true;
                    ui.close_menu();
                }
            }
        })
        .response
        .on_hover_text("Replace the five colours with a preset's, to tweak from there");
        // Only says something when there is something wrong.
        let p = Palette::derive(state.custom_colors);
        let c = theme::contrast(p.text, Color32::from_rgb(
            state.custom_colors.panel[0],
            state.custom_colors.panel[1],
            state.custom_colors.panel[2],
        ));
        if c < 4.5 {
            ui.label(
                egui::RichText::new(theme::icon_text(
                    ic::WARNING,
                    &format!("Text is hard to read on these panels ({c:.1}:1, 4.5 reads well)"),
                ))
                .color(theme::warn())
                .size(11.0),
            );
        }
    }
    if changed {
        state.apply_scheme(ui.ctx());
    }
    ui.add_space(4.0);
    ui.horizontal(|ui| {
        ui.label("Show colours as").on_hover_text(
            "How colours are written everywhere: the fields under the wheel, the text over \
             a swatch, the eyedropper, and what Copy puts on the clipboard. Paste reads all \
             three whichever is picked.",
        );
        for f in ColorFormat::ALL {
            ui.selectable_value(&mut state.color_format, f, f.label());
        }
    });
    ui.add_space(6.0);
    theme::section_header(ui, ic::LAYOUT, "Panels");
    ui.horizontal(|ui| {
        ui.label("Panel padding");
        ui.add(
            egui::DragValue::new(&mut state.panel_padding)
                .range(0..=crate::app::MAX_PANEL_PADDING)
                .suffix(" px"),
        )
        .on_hover_text(
            "How far the panels and the top bar keep from the window's edges. A panel \
             can't go nearer, and one let go close to an edge settles exactly this far \
             in from it — or from the top bar, under it.",
        );
    });
}

/// A clickable preview of a scheme: its panel on its background, a line of
/// its text and a dab of its accent, with the name under it.
fn scheme_card(ui: &mut egui::Ui, s: Scheme, p: &crate::ui::theme::Palette, selected: bool) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(80.0, 54.0), Sense::click());
    let painter = ui.painter();
    let card = Rect::from_min_size(rect.min, egui::vec2(rect.width(), 36.0));
    painter.rect_filled(card, 6.0, p.bg_base);
    let panel = card.shrink(5.0);
    painter.rect_filled(panel, 4.0, p.bg_panel);
    painter.text(
        panel.left_center() + egui::vec2(7.0, 0.0),
        egui::Align2::LEFT_CENTER,
        "Aa",
        egui::FontId::proportional(13.0),
        p.text,
    );
    let dab = Rect::from_center_size(panel.right_center() - egui::vec2(15.0, 0.0), egui::vec2(18.0, 8.0));
    painter.rect_filled(dab, 4.0, p.accent);
    let stroke = if selected {
        Stroke::new(2.0, theme::accent())
    } else if resp.hovered() {
        Stroke::new(1.0, theme::accent_hover())
    } else {
        Stroke::new(1.0, theme::stroke_thin())
    };
    painter.rect_stroke(card, 6.0, stroke);
    painter.text(
        egui::pos2(card.center().x, card.max.y + 9.0),
        egui::Align2::CENTER_CENTER,
        s.label(),
        egui::FontId::proportional(11.5),
        if selected { theme::text() } else { theme::text_muted() },
    );
    resp
}

/// The tool adjust map in Settings: per tool, what each way of the drag
/// moves. A pick the other way already has swaps the two over.
fn tool_adjust_rows(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::input::button_drag::{AdjustMap, AdjustTool};
    ui.add_space(8.0);
    theme::section_header(ui, ic::SLIDERS, "Tool adjust");
    help_line(
        ui,
        "What an Adjust tool drag moves, for each tool",
        "What an Adjust tool drag moves, for each tool. That is a drag with a mouse button set to \
         Adjust tool, or while the Canvas: adjust tool key is held.",
    );
    egui::Grid::new("tool_adjust_grid")
        .num_columns(3)
        .striped(true)
        .min_col_width(100.0)
        .show(ui, |ui| {
            ui.label("");
            ui.label(egui::RichText::new("Sideways").color(theme::text_muted()));
            ui.label(egui::RichText::new("Up / down").color(theme::text_muted()));
            ui.end_row();
            for t in AdjustTool::ALL {
                ui.label(t.label()).on_hover_text(t.hint());
                for sideways in [true, false] {
                    let was = state.tool_adjust.axis(t, sideways);
                    let mut pick = was;
                    egui::ComboBox::from_id_salt(("tool_adjust", t.label(), sideways))
                        .selected_text(pick.label())
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for &v in t.values() {
                                ui.selectable_value(&mut pick, v, v.label()).on_hover_text(v.hint());
                            }
                        })
                        .response
                        .on_hover_text(pick.hint());
                    if pick != was {
                        state.tool_adjust.set(t, sideways, pick);
                    }
                }
                ui.end_row();
            }
        });
    ui.add_enabled_ui(state.tool_adjust != AdjustMap::default(), |ui| {
        if ui
            .button(theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Reset tool adjust"))
            .on_hover_text("Back to size and opacity for brushes, and each tool's own pair.")
            .clicked()
        {
            state.tool_adjust = AdjustMap::default();
        }
    });
}

/// The wheel map in Settings: a picker per modifier. A change goes into
/// shortcuts.toml in place, like a rebind.
fn wheel_rows(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::input::shortcuts::{WheelAction, WheelSlot};
    ui.add_space(8.0);
    theme::section_header(ui, ic::MOUSE_SCROLL, "Mouse wheel");
    help_line(
        ui,
        "Over the canvas and the timelines",
        "What the wheel does over the canvas, the Timeline and the mini timeline. With two \
         modifiers held at once it does nothing.",
    );
    egui::Grid::new("wheel_grid")
        .num_columns(2)
        .striped(true)
        .min_col_width(100.0)
        .show(ui, |ui| {
            for slot in WheelSlot::ALL {
                let was = state.shortcuts.wheel.get(&slot).copied().unwrap_or(WheelAction::Nothing);
                let mut pick = was;
                ui.label(slot.label());
                egui::ComboBox::from_id_salt(("wheel_slot", slot.key()))
                    .selected_text(pick.label())
                    .width(160.0)
                    .show_ui(ui, |ui| {
                        for a in WheelAction::ALL {
                            ui.selectable_value(&mut pick, a, a.label()).on_hover_text(a.hint());
                        }
                    })
                    .response
                    .on_hover_text(pick.hint());
                if pick != was {
                    state.shortcuts.set_wheel(slot, pick);
                    crate::input::shortcuts::save(&state.shortcuts);
                }
                ui.end_row();
            }
        });
}

/// One binding in Settings: its name, the combo as a press-to-rebind button,
/// an unbind button, and the clash flag.
fn shortcut_row(
    state: &mut AppState,
    ui: &mut egui::Ui,
    action: Action,
    flags: Option<&Vec<Clash>>,
    bad: bool,
) {
    let tint = |t: String| {
        let t = egui::RichText::new(t);
        if bad {
            t.color(theme::warn())
        } else {
            t
        }
    };
    // Long names wrap rather than widen the window: every Settings tab
    // shares its width, and the longest name alone is wider than the rest.
    ui.scope(|ui| {
        ui.set_max_width(SHORTCUT_NAME_W);
        ui.add(egui::Label::new(state.shortcuts.action_label(action)).wrap());
    });
    let combo_text = state
        .shortcuts
        .get(action)
        .map(|c| c.display())
        .unwrap_or_else(|| "—".to_string());
    let is_active = state.rebinding == Some(action);
    let prompt = if action.is_hold() {
        "Press a key, or tap Shift / Ctrl / Alt…"
    } else {
        "Press key…"
    };
    let btn = egui::Button::new(if is_active {
        egui::RichText::new(prompt)
    } else {
        tint(combo_text)
    })
    .min_size(egui::vec2(140.0, 22.0));
    if ui.add(btn).clicked() {
        state.rebinding = if is_active { None } else { Some(action) };
        state.hold_capture = Default::default();
    }
    if ui
        .small_button(theme::icon_text(ic::X, ""))
        .on_hover_text("Unbind")
        .clicked()
    {
        state.shortcuts.clear(action);
        crate::input::shortcuts::save(&state.shortcuts);
    }
    clash_cell(ui, action, flags);
    ui.end_row();
}

/// The last cell of a shortcut row: ⚠ when the binding clashes, a muted ⓘ
/// when it only shares its combo on purpose, with the details on hover.
fn clash_cell(ui: &mut egui::Ui, action: Action, flags: Option<&Vec<Clash>>) {
    let Some(flags) = flags else {
        ui.label("");
        return;
    };
    let lines: Vec<String> = flags
        .iter()
        .map(|c| match *c {
            Clash::Action(b) if action.is_hold() => {
                format!("Also held for: {} — only one of them can start a drag", b.label())
            }
            Clash::Action(b) => format!("Also bound to: {} — both fire", b.label()),
            Clash::Builtin(why) => why.to_string(),
            Clash::Shared(b, why) => format!("Shared with {} on purpose: {why}", b.label()),
        })
        .collect();
    let (icon, color) = if flags.iter().any(|c| c.is_conflict()) {
        (ic::WARNING, theme::warn())
    } else {
        (ic::INFO, theme::text_muted())
    };
    ui.label(egui::RichText::new(icon).color(color))
        .on_hover_text(lines.join("\n"));
}

fn color_picker_u8(ui: &mut egui::Ui, label: &str, c: &mut [u8; 3]) {
    ui.horizontal(|ui| {
        color_wheel::hsl_edit_button(ui, c);
        ui.label(label);
    });
}

pub(crate) fn floating_frame() -> Frame {
    Frame::window(&egui::Style::default())
        .fill(theme::bg_panel())
        .stroke(Stroke::new(1.0, theme::stroke_thin()))
        .inner_margin(Margin::same(8.0))
        .rounding(egui::Rounding::same(theme::WINDOW_ROUNDING))
        .shadow(theme::window_shadow())
}

/// How to handle the active guide on the canvas, in its own terms.
fn guide_hint(kind: Option<crate::tools::perspective::GridKind>) -> &'static str {
    use crate::tools::perspective::GridKind;
    match kind {
        Some(GridKind::Ruler | GridKind::Parallel) => {
            "Drag an end to turn or stretch it, the line to move it. Hold Shift once \
             dragging: it turns in 15° steps."
        }
        Some(GridKind::Point) => {
            "Drag the point to move it, a helper line's end to fit it to a line in your \
             reference — the point goes where the two helpers meet — or a helper to move \
             it all. Hold Shift once dragging: a helper turns in 15° steps."
        }
        Some(GridKind::Ellipse) => {
            "Drag a corner to reshape — a floor-like shape makes a circle in perspective — \
             just outside a corner to rotate, inside to move. Hold Shift once dragging: \
             turns go in 15° steps."
        }
        Some(GridKind::PanHorizontal) => {
            "Level lines bow through the side points, lines going away bend through the \
             centre point, verticals stay straight. Drag the centre point to move it, the \
             horizon to turn it, a side point to stretch it — Shift scales it whole — and \
             the diamond to make the curves fuller or flatter."
        }
        Some(GridKind::PanVertical) => {
            "Verticals bow through the points above and below, lines going away bend \
             through the centre point, horizontals stay straight. Drag the centre point to \
             move it, the horizon to turn it, a side point to stretch it — Shift scales it \
             whole — and the diamond to make the curves fuller or flatter."
        }
        Some(GridKind::PanLoop) => {
            "One whole turn: the box's two ends face the same way, so the background loops, \
             with a point every quarter turn. Drag the centre point to move it, the horizon \
             to turn it, a point to stretch the turn — Shift scales it whole — and the \
             diamond to make the curves fuller or flatter."
        }
        Some(GridKind::Fisheye) => {
            "Horizontals arc through the side points, verticals through the top and bottom \
             ones, lines going away run straight to the centre. Drag the centre point to \
             move it, the horizon to turn it, a point to stretch it that way — farther out, \
             gentler curves; Shift scales it whole."
        }
        _ => {
            "Drag a corner to reshape, a vanishing point to re-aim, the horizon to raise \
             the eye level or its round knobs to tilt it, just outside a corner to rotate, \
             inside to move. Hold Shift once dragging: turns go in 15° steps, the rest \
             straight across or down."
        }
    }
}

/// Perspective tool options: the switches every grid shares, and the grid
/// list. A grid's own settings open in a window from its row — see
/// [`grid_settings_window`] — so the list stays short enough to work from.
fn perspective_options(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::tools::perspective::{GridKind, PerspectiveGrid, Preset};

    let hint = guide_hint(state.perspective.active_grid().map(|g| g.kind));
    help_line(ui, "How to move and shape it", hint);
    let show = combo_text(state, Action::TogglePerspectiveGrid);
    let snap = combo_text(state, Action::TogglePerspectiveSnap);
    ui.checkbox(&mut state.perspective.show, format!("Show grids with every tool ({show})"));
    ui.add_enabled(
        state.perspective.show,
        egui::Checkbox::new(&mut state.perspective.snap, format!("Snap strokes ({snap})")),
    )
    .on_hover_text(
        "Pencil, ink, eraser and shape lines lock to the guides: toward whichever \
         vanishing point — or along whichever curve — the stroke starts out heading for, \
         on any visible guide whose magnet is on. Rectangles and ellipses lie on the active grid; hold Shift once \
         dragging for a square or circle.",
    );
    let snapping = state.perspective.show && state.perspective.snap;
    ui.add_enabled_ui(snapping, |ui| {
        ui.horizontal(|ui| {
            ui.label("Strength");
            let mut pct = (state.perspective.snap_strength * 100.0).round();
            let r = ui.add(
                egui::Slider::new(&mut pct, 0.0..=100.0)
                    .suffix("%")
                    .integer(),
            );
            if r.changed() {
                state.perspective.snap_strength = pct / 100.0;
            }
            r.on_hover_text(
                "How hard a stroke is pulled onto its line. Below 100% some of the \
                 hand's wobble stays in it.",
            );
        });
    });
    ui.add_enabled(
        snapping,
        egui::Checkbox::new(&mut state.perspective.snap_eraser, "Eraser snaps too"),
    )
    .on_hover_text("Off, the eraser always goes where the pen goes");
    ui.add_enabled(
        snapping,
        egui::Checkbox::new(&mut state.perspective.snap_vertical, "Vertical lines too"),
    )
    .on_hover_text(
        "Also snap to the vertical (square to the horizon) — for building edges. \
         Near the middle of a one-point grid it competes with the columns.",
    );
    ui.add_enabled(
        state.perspective.show,
        egui::Checkbox::new(&mut state.perspective.cursor_guides, "Cursor guides"),
    )
    .on_hover_text(
        "Faint lines from the cursor along every way a stroke could go, and the one it \
         took while you draw. With Snap off this is freehand perspective: the line \
         shows, the stroke stays yours.",
    );

    ui.checkbox(&mut state.perspective.auto_key, "Auto-key").on_hover_text(
        "Once a grid has keys, moving it — on the canvas or in its settings — keys \
         this frame",
    );
    ui.checkbox(&mut state.perspective.ghosts, "Ghost neighbour keys")
        .on_hover_text("Faint outlines where the keys either side put the active grid");

    ui.add_space(4.0);
    let cfg = &mut state.perspective;
    let mut open_settings = false;
    let mut remove = None;
    // Export (false) or import (true), once the list lets go of the state.
    let mut file_op: Option<bool> = None;
    for i in 0..cfg.grids.len() {
        let selected = i == cfg.active;
        let parent_no = cfg.grids[i]
            .wall
            .and_then(|w| cfg.index_of(w.parent))
            .map(|p| p + 1);
        Frame::none()
            .fill(if selected { theme::accent_dim() } else { Color32::TRANSPARENT })
            .rounding(egui::Rounding::same(6.0))
            .inner_margin(Margin::symmetric(6.0, 2.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    // Close-set, so the name keeps the room.
                    ui.spacing_mut().item_spacing.x = 4.0;
                    let g = &mut cfg.grids[i];
                    let eye = if g.visible { ic::EYE } else { ic::EYE_SLASH };
                    if theme::quiet_icon_button(ui, eye, "Toggle visibility").clicked() {
                        g.visible = !g.visible;
                    }
                    let lock = if g.locked { ic::LOCK_SIMPLE } else { ic::LOCK_SIMPLE_OPEN };
                    if theme::quiet_icon_button(ui, lock, "Toggle lock").clicked() {
                        g.locked = !g.locked;
                    }
                    let tip = if g.magnet {
                        "Strokes snap to this guide — click to leave it out"
                    } else {
                        "Strokes ignore this guide — click to let them snap to it"
                    };
                    let magnet = theme::quiet_icon_button(ui, ic::MAGNET, tip);
                    if !g.magnet {
                        // Struck through, so an off magnet reads at a glance.
                        let r = magnet.rect.shrink(3.0);
                        ui.painter().line_segment(
                            [r.left_bottom(), r.right_top()],
                            Stroke::new(1.5, theme::text_muted()),
                        );
                    }
                    if magnet.clicked() {
                        g.magnet = !g.magnet;
                    }
                    let [r, gr, b] = g.color;
                    let kind = match (g.kind, parent_no) {
                        (_, Some(p)) => format!(" · wall on {p}"),
                        _ if g.from_blender => " · Blender".to_string(),
                        (GridKind::Flat | GridKind::Isometric, None) => {
                            format!(" · {}", g.kind.label().to_lowercase())
                        }
                        (GridKind::PanHorizontal, None) => " · horizontal".to_string(),
                        (GridKind::PanVertical, None) => " · vertical".to_string(),
                        _ => String::new(),
                    };
                    let keyed = if g.keys.is_empty() { String::new() } else { format!(" {}", ic::DIAMOND) };
                    let label = format!("{} {}{kind}{keyed}", g.kind.row_name(), i + 1);
                    // The buttons on the right first, then the name in what is
                    // left between: cut short with an ellipsis rather than run
                    // under them, and whole in its tooltip.
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::quiet_icon_button(ui, ic::TRASH, "Delete grid").clicked() {
                            remove = Some(i);
                        }
                        if theme::quiet_icon_button(ui, ic::GEAR, "Grid settings").clicked() {
                            cfg.active = i;
                            open_settings = true;
                        }
                        // Colour swatch, so grids on the canvas can be matched
                        // to their rows here.
                        let (rect, _) =
                            ui.allocate_exact_size(egui::vec2(14.0, 14.0), Sense::hover());
                        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(r, gr, b));
                        ui.painter().rect_stroke(
                            rect,
                            3.0,
                            Stroke::new(1.0, Color32::from_black_alpha(120)),
                        );
                        // A plain label, not a framed one: the row itself
                        // shows which is active, and the name gets the room.
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            let text = egui::RichText::new(label.as_str()).color(theme::text());
                            let name = ui
                                .add(egui::Label::new(text).truncate().sense(Sense::click()))
                                .on_hover_cursor(egui::CursorIcon::PointingHand)
                                .on_hover_text(format!("{label}\nDouble-click for its settings"));
                            if name.clicked() {
                                cfg.active = i;
                            }
                            if name.double_clicked() {
                                cfg.active = i;
                                open_settings = true;
                            }
                        });
                    });
                });
            });
    }
    if let Some(i) = remove {
        cfg.remove(i);
        cfg.relink();
    }
    ui.horizontal(|ui| {
        ui.menu_button(theme::icon_text(ic::PLUS, "Add"), |ui| {
            ui.set_min_width(170.0);
            let heading = |ui: &mut egui::Ui, text: &str| {
                ui.label(egui::RichText::new(text).size(11.0).color(theme::text_muted()));
            };
            let mut add = |ui: &mut egui::Ui, g: PerspectiveGrid, icon: &str, label: &str, tip: &str| {
                if ui.button(theme::icon_text(icon, label)).on_hover_text(tip).clicked() {
                    cfg.push(g);
                    ui.close_menu();
                }
            };
            heading(ui, "Perspective");
            add(
                ui,
                PerspectiveGrid::preset(Preset::OnePoint),
                ic::PERSPECTIVE,
                "1-point",
                "A floor facing you: its lines run to one point on the horizon",
            );
            add(
                ui,
                PerspectiveGrid::preset(Preset::TwoPoint),
                ic::PERSPECTIVE,
                "2-point",
                "A floor turned toward you: two points out on the horizon, past the \
                 sides of the frame. Hold Alt while dragging one to move both evenly",
            );
            add(
                ui,
                PerspectiveGrid::preset(Preset::BirdsEye),
                ic::PERSPECTIVE,
                "3-point · bird's-eye",
                "Looking down: two points on a high horizon, and verticals running \
                 down to a third below the frame",
            );
            add(
                ui,
                PerspectiveGrid::preset(Preset::WormsEye),
                ic::PERSPECTIVE,
                "3-point · worm's-eye",
                "Looking up: two points on a low horizon, and verticals running up to \
                 a third above the frame",
            );
            ui.separator();
            heading(ui, "Flat");
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Flat),
                ic::GRID_FOUR,
                "Square grid",
                "A square grid over the whole canvas",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Isometric),
                ic::CUBE,
                "Isometric",
                "An isometric grid over the whole canvas",
            );
            ui.separator();
            heading(ui, "Rulers and curves");
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Ruler),
                ic::RULER,
                "Ruler",
                "A straight edge: press on it and the stroke runs along it",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Parallel),
                ic::ROWS,
                "Parallel lines",
                "Strokes anywhere run parallel to its line",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Point),
                ic::CROSSHAIR,
                "Vanishing point",
                "A point strokes run to. Lay its two helper lines along lines in a \
                 reference and it finds where they meet",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Ellipse),
                ic::CIRCLE_DASHED,
                "Ellipse",
                "A circle, in perspective once you pull its corners: press on it and \
                 the stroke runs round it",
            );
            ui.separator();
            heading(ui, "Curved");
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::PanHorizontal),
                ic::PANORAMA,
                "3-point · horizontal pan",
                "For a background the camera pans across: level lines bow into arches \
                 through a point at each side, so the pan reads as the camera turning. \
                 Lines going away bend through the centre; verticals stay straight",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::PanVertical),
                ic::ARROWS_DOWN_UP,
                "3-point · vertical pan",
                "For a tilt: verticals bow through a point above and one below; \
                 horizontals stay straight",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::PanLoop),
                ic::ARROWS_CLOCKWISE,
                "4-point · 360° pan",
                "A pan all the way round: its box is one whole turn with a point every \
                 quarter, and its curves run on past it so the background loops",
            );
            add(
                ui,
                PerspectiveGrid::fresh(GridKind::Fisheye),
                ic::GLOBE_SIMPLE,
                "5-point · fisheye",
                "Curved both ways: horizontals arc through points at the sides, verticals \
                 through points above and below, and lines going away run straight to \
                 the centre",
            );
        });
        ui.menu_button(theme::icon_text(ic::DOTS_THREE, ""), |ui| {
            if ui
                .button(theme::icon_text(ic::EXPORT, "Export guides…"))
                .on_hover_text("Save every guide here to a .guides file, to bring into another project")
                .clicked()
            {
                file_op = Some(false);
                ui.close_menu();
            }
            if ui
                .button(theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import guides…"))
                .on_hover_text("Add the guides from a .guides file to this project's")
                .clicked()
            {
                file_op = Some(true);
                ui.close_menu();
            }
        })
        .response
        .on_hover_text("More: export or import guides");
        let dup = cfg.active_grid().cloned();
        if ui
            .add_enabled(dup.is_some(), egui::Button::new(theme::icon_text(ic::COPY, "Duplicate")))
            .clicked()
        {
            if let Some(mut g) = dup {
                // Nudged so the copy doesn't sit invisibly on the original,
                // and free: a second wall on the same edge would be the same
                // wall.
                g.translate([0.03, 0.03]);
                for k in &mut g.keys {
                    k.pose.corners = k.pose.corners.map(|c| [c[0] + 0.03, c[1] + 0.03]);
                }
                g.locked = false;
                g.wall = None;
                cfg.push(g);
            }
        }
    });

    if open_settings {
        state.show_grid_settings = true;
    }
    match file_op {
        Some(false) => state.export_guides(),
        Some(true) => state.import_guides(),
        None => {}
    }
    if let Some(note) = &state.guide_file_note {
        ui.label(egui::RichText::new(note).color(theme::text_muted()).size(11.0));
    }
}

/// The active grid's own settings: its shape and pose, its lines, what
/// strokes snap to on it, its vanishing points and walls, and how it moves
/// over the shot. A floating window opened from the grid's row, and like the
/// brush settings it stays up while you draw. It follows the active grid, so
/// picking another row — or Alt+G — switches what it shows.
fn grid_settings_window(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_grid_settings {
        return;
    }
    let Some(_) = state.perspective.active_grid() else {
        // Nothing left to show: the last grid went.
        state.show_grid_settings = false;
        return;
    };
    let name = state.perspective.active_grid().map_or("Grid", |g| g.kind.row_name());
    let title = format!("{name} {} settings", state.perspective.active + 1);
    let mut open = true;
    let title = theme::icon_text(ic::GEAR, &title);
    let shortfall = title_shortfall(ctx, &title);
    // Pinned: egui keys a window's remembered position on its title, and
    // this one's changes with the grid.
    let id = egui::Id::new("window_grid_settings");
    egui::Window::new(title.as_str())
        .id(id)
        .open(&mut open)
        .default_pos([260.0, 140.0])
        .default_width(300.0)
        .resizable(true)
        .collapsible(true)
        .frame(floating_frame())
        .show_resizing(ctx, Resizing::new(id, &title), |ui| {
            drag_by_title_only(ui);
            // Taller than the window, the body fills it; see `title_shortfall`.
            egui::ScrollArea::vertical()
                .max_height((ui.available_height() - shortfall).max(0.0))
                .show(ui, |ui| grid_settings(state, ui));
        });
    state.show_grid_settings &= open;
}

/// The body of [`grid_settings_window`], for the active grid. One page in a
/// fixed order: the guide's own controls, where it sits, how it looks, then
/// for a plane its lines and what strokes snap to; folded away below, what
/// is reached for less — extra vanishing points, walls, motion. Every row
/// puts its label in one column the width of the window, so controls line
/// up from section to section, with units in the fields; a switch is a
/// whole row. What a kind doesn't have isn't there, and what can't apply
/// right now is hidden rather than greyed.
fn grid_settings(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::tools::guides::BEND;
    use crate::tools::perspective::{
        Follow, GridKind, PerspectiveGrid, CEILING, EDGE_NAMES, FAN_RAYS, MAX_DIVISIONS,
        MAX_EXTRA_VPS,
    };

    /// The label column every row shares.
    const LABEL_W: f32 = 104.0;
    /// One row: `label` in the label column — set in a little when `sub`,
    /// for a row that belongs to the one above, and explained by `tip` if it
    /// has one — then what `control` adds.
    fn row<R>(ui: &mut egui::Ui, label: &str, tip: &str, sub: bool, control: impl FnOnce(&mut egui::Ui) -> R) -> R {
        ui.horizontal(|ui| {
            let size = egui::vec2(LABEL_W, ui.spacing().interact_size.y);
            ui.allocate_ui_with_layout(size, egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.set_min_width(LABEL_W);
                if sub {
                    ui.add_space(14.0);
                }
                let l = ui.add(egui::Label::new(label).truncate());
                if !tip.is_empty() {
                    l.on_hover_text(tip);
                }
            });
            control(ui)
        })
        .inner
    }
    /// A count's field.
    fn counts(v: &mut u32, range: std::ops::RangeInclusive<u32>) -> egui::DragValue<'_> {
        egui::DragValue::new(v).range(range)
    }
    /// A field in document pixels.
    fn px(v: &mut f32) -> egui::DragValue<'_> {
        egui::DragValue::new(v).speed(1.0).max_decimals(1).suffix(" px")
    }
    /// A section's heading, a little apart from what is above it.
    fn heading(ui: &mut egui::Ui, icon: &str, title: &str) {
        ui.add_space(8.0);
        theme::section_header(ui, icon, title);
    }
    /// A folding section, headed like the open ones. `title` may change
    /// with what it holds; `id` keeps it the same section.
    fn folded(ui: &mut egui::Ui, id: &str, icon: &str, title: &str, body: impl FnOnce(&mut egui::Ui)) {
        ui.add_space(4.0);
        let text = egui::RichText::new(format!("{icon}  {title}"))
            .color(theme::text_muted())
            .strong()
            .size(11.0);
        egui::CollapsingHeader::new(text)
            .id_salt(id)
            .default_open(false)
            .show(ui, body);
    }

    // Grids are stored in frame heights; the centre fields show document px.
    let frame_h = (state.project.height as f32).max(1.0);
    let frame = state.project.current_frame;
    let space = state
        .perspective
        .active_grid()
        .map(|g| state.grid_space(g, frame));
    let layer_names: Vec<String> = state.project.layers.iter().map(|l| l.name.clone()).collect();
    // Edits that need the whole state, made once the grid lets go of it.
    let mut pose_edited = false;
    let mut follow_to: Option<Follow> = None;
    let mut wall_on: Option<u8> = None;
    let mut key_add = false;
    let mut key_del = false;
    let mut ease_to: Option<Ease> = None;

    let cfg = &mut state.perspective;
    let active = cfg.active;
    let parent_no = cfg
        .active_grid()
        .and_then(|g| g.wall)
        .and_then(|w| cfg.index_of(w.parent))
        .map(|p| p + 1);
    let Some(g) = cfg.active_grid_mut() else {
        return;
    };
    let wall = g.is_wall();
    let perspective = g.kind == GridKind::Perspective;
    let plane = g.kind.is_plane();
    let what = match (g.kind, parent_no) {
        (_, Some(_)) => "A wall".to_string(),
        (k, None) if k.is_plane() => format!("{} grid", k.label()),
        (k, None) => k.label().to_string(),
    };
    let icon = match g.kind {
        GridKind::Ruler => ic::RULER,
        GridKind::Parallel => ic::ROWS,
        GridKind::Point => ic::CROSSHAIR,
        GridKind::Ellipse => ic::CIRCLE_DASHED,
        GridKind::PanHorizontal => ic::PANORAMA,
        GridKind::PanVertical => ic::ARROWS_DOWN_UP,
        GridKind::PanLoop => ic::ARROWS_CLOCKWISE,
        GridKind::Fisheye => ic::GLOBE_SIMPLE,
        _ => ic::PERSPECTIVE,
    };

    // --- The guide itself: what its kind has ---
    theme::section_header(ui, icon, &what);
    if let (Some(link), Some(p)) = (g.wall, parent_no) {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!(
                    "Stands on grid {p}'s {} edge, and moves with it",
                    EDGE_NAMES[link.edge as usize & 3].to_lowercase()
                ))
                .color(theme::text_muted())
                .size(11.0),
            );
            let unlink = theme::icon_button(ui, ic::LINK_BREAK, "Unlink: a free grid from here on");
            if unlink.clicked() {
                g.wall = None;
            }
        });
    }
    match g.kind {
        GridKind::Ruler => {
            row(ui, "Divisions", "", false, |ui| {
                ui.add(counts(&mut g.divisions, 0..=MAX_DIVISIONS))
                    .on_hover_text("Ticks splitting the ruler into equal parts. 0: none.")
            });
            if g.divisions > 0 {
                row(ui, "Subdivisions", "", true, |ui| {
                    ui.add(counts(&mut g.subdivisions, 1..=MAX_DIVISIONS))
                        .on_hover_text("Smaller ticks splitting each division into this many parts. 1: none.")
                });
            }
            ui.checkbox(&mut g.infinite_ruler, "Infinite").on_hover_text(
                "Carry the line on past its ends, across the canvas: a press anywhere along it \
                 draws along it, and its ticks run on at the same spacing",
            );
        }
        GridKind::Parallel => {
            row(ui, "Lines", "Guide lines to a frame height", false, |ui| {
                ui.add(counts(&mut g.rows, 1..=MAX_DIVISIONS))
            });
        }
        GridKind::Point => {
            row(ui, "Rays", "Guide rays all the way round the point", false, |ui| {
                ui.add(egui::DragValue::new(&mut g.fan_rays).range(FAN_RAYS))
            });
        }
        GridKind::Ellipse => {
            ui.checkbox(&mut g.rings, "Rings").on_hover_text(
                "Strokes that start inside it go round its centre, on the ring through where \
                 they start",
            );
            ui.checkbox(&mut g.centre_lines, "Axes");
        }
        GridKind::PanHorizontal | GridKind::PanVertical | GridKind::PanLoop => {
            let tip = "Arches either side of the horizon inside the box; more run on past it, fainter";
            row(ui, "Curves", tip, false, |ui| ui.add(counts(&mut g.rows, 1..=MAX_DIVISIONS)));
            let tip = "Lower: flatter curves, closing in on their points at a shallow angle. \
                       Higher: fuller, square-shouldered ones that close in steeply. Or drag the \
                       diamond on the outer curve.";
            let locked = g.locked;
            row(ui, "Curve shape", tip, false, |ui| {
                ui.add_enabled(!locked, egui::Slider::new(&mut g.bend, BEND).fixed_decimals(2))
            });
        }
        GridKind::Fisheye => {
            row(ui, "Arcs", "Arcs either side of the middle, each way", false, |ui| {
                ui.add(counts(&mut g.rows, 1..=MAX_DIVISIONS))
            });
            row(ui, "Rays", "Depth lines all the way round the centre", false, |ui| {
                ui.add(egui::DragValue::new(&mut g.fan_rays).range(FAN_RAYS))
            });
        }
        GridKind::Perspective | GridKind::Flat | GridKind::Isometric => {
            row(ui, "Columns", "", false, |ui| ui.add(counts(&mut g.cols, 1..=MAX_DIVISIONS)));
            row(ui, "Rows", "", false, |ui| ui.add(counts(&mut g.rows, 1..=MAX_DIVISIONS)));
        }
    }
    if !plane {
        ui.checkbox(&mut g.magnet, "Snap strokes to this guide")
            .on_hover_text("The magnet on its row in the list");
    }

    // --- Where it sits ---
    // Read off the corners each frame, as a layer's transform reads; an edit
    // applies as the change from what was read. A wall's is its floor's.
    if !wall {
        heading(ui, ic::ARROWS_OUT, "Position");
        ui.add_enabled_ui(!g.locked, |ui| {
            let c = g.centre();
            let (mut x, mut y) = (c[0] * frame_h, c[1] * frame_h);
            let moved = row(ui, "Centre", "From the middle of the frame", false, |ui| {
                let rx = ui.add(px(&mut x).prefix("X "));
                let ry = ui.add(px(&mut y).prefix("Y "));
                rx.changed() || ry.changed()
            });
            if moved {
                g.translate([x / frame_h - c[0], y / frame_h - c[1]]);
                pose_edited = true;
            }
            let s0 = g.scale();
            let mut s = s0;
            let scaled = row(ui, "Scale", "Against a fresh one of its kind", false, |ui| {
                ui.add(egui::DragValue::new(&mut s).speed(0.01).max_decimals(2).suffix("×"))
                    .changed()
            });
            if scaled {
                // A scale at or below zero is refused by `scale_by`.
                g.scale_by(s / s0);
                pose_edited = true;
            }
            let d0 = g.angle().to_degrees();
            let mut d = d0;
            let step = std::f32::consts::PI / 12.0;
            let turn = row(ui, "Rotation", "", false, |ui| {
                let typed = ui
                    .add(egui::DragValue::new(&mut d).speed(0.5).max_decimals(1).suffix("°"))
                    .changed();
                let left = theme::quiet_icon_button(ui, ic::ARROW_COUNTER_CLOCKWISE, "Rotate 15° left").clicked();
                let right = theme::quiet_icon_button(ui, ic::ARROW_CLOCKWISE, "Rotate 15° right").clicked();
                match (typed, left, right) {
                    (true, _, _) => Some((d - d0).to_radians()),
                    (_, true, _) => Some(-step),
                    (_, _, true) => Some(step),
                    _ => None,
                }
            });
            if let Some(a) = turn {
                g.rotate(a);
                pose_edited = true;
            }
            if ui
                .button("Reset shape")
                .on_hover_text("Back to a fresh one's shape, keeping its counts and look")
                .clicked()
            {
                let fresh = PerspectiveGrid::fresh(g.kind);
                g.corners = fresh.corners;
                g.bend = fresh.bend;
                pose_edited = true;
            }
        });
    }

    // --- How it looks ---
    heading(ui, ic::PALETTE, "Look");
    row(ui, "Colour", "", false, |ui| color_wheel::hsl_edit_button(ui, &mut g.color));
    let mut pct = (g.opacity * 100.0).round();
    let faded = row(ui, "Opacity", "", false, |ui| {
        ui.add(egui::Slider::new(&mut pct, 5.0..=100.0).suffix("%").integer())
            .changed()
    });
    if faded {
        g.opacity = pct / 100.0;
        pose_edited = true;
    }
    row(ui, "Line weight", "In screen pixels, whatever the zoom", false, |ui| {
        ui.add(egui::Slider::new(&mut g.weight, 0.5..=4.0).max_decimals(1))
    });

    // --- A plane's lines, and which of them strokes snap to ---
    if plane {
        heading(ui, ic::LINE_SEGMENTS, "Lines");
        row(ui, "Major line every", "Draw every Nth line heavier. 0 or 1: none.", false, |ui| {
            ui.add(counts(&mut g.major_every, 0..=MAX_DIVISIONS))
        });
        if perspective {
            if !wall {
                ui.checkbox(&mut g.fill_canvas, "Fill canvas").on_hover_text(
                    "Cover the whole canvas: rays fanned evenly round each vanishing point, and the \
                     level lines of the floor and of a ceiling. Out of the Grid tool only the lines \
                     show.",
                );
            }
            if g.fill_canvas && !wall {
                row(ui, "Rays", "Rays in each fan, all the way round", true, |ui| {
                    ui.add(egui::DragValue::new(&mut g.fan_rays).range(FAN_RAYS))
                });
                let tip = "How far the ceiling sits above eye level, against how far the floor sits \
                           below it. 1: a mirror of the floor.";
                row(ui, "Ceiling height", tip, true, |ui| {
                    ui.add(egui::Slider::new(&mut g.ceiling, CEILING).logarithmic(true))
                });
            } else {
                ui.checkbox(&mut g.infinite, "Infinite floor")
                    .on_hover_text("Keep tiling rows and columns past the grid, out to the horizon");
                if !g.infinite {
                    ui.checkbox(&mut g.extend, "Extend lines to vanishing points");
                }
            }
            ui.checkbox(&mut g.diagonals, "Cell diagonals")
                .on_hover_text("Both diagonals of every cell, for finding centres in perspective");
            ui.checkbox(&mut g.centre_lines, "Centre lines");
            if !wall {
                ui.checkbox(&mut g.horizon, "Horizon and vanishing points");
            }
        }

        heading(ui, ic::MAGNET, "Snap strokes to");
        ui.horizontal_wrapped(|ui| {
            ui.checkbox(&mut g.snap_rows, "Rows");
            ui.checkbox(&mut g.snap_cols, "Columns");
            if g.kind == GridKind::Isometric {
                ui.checkbox(&mut g.snap_third, "Verticals");
            }
            for (k, v) in g.extra_vps.iter_mut().enumerate() {
                ui.checkbox(&mut v.snap, format!("VP {}", k + 3));
            }
        });
    }

    // --- Folded away: what is reached for less ---
    if perspective && !wall {
        ui.add_space(4.0);
        // Up to two more vanishing points, numbered after the plane's own two.
        let title = match g.extra_vps.len() {
            0 => "Vanishing points".to_string(),
            n => format!("Vanishing points · {n} more"),
        };
        folded(ui, "grid_section_vps", ic::CROSSHAIR, &title, |ui| {
            ui.add_enabled_ui(!g.locked, |ui| {
                if g.extra_vps.len() < MAX_EXTRA_VPS
                    && ui
                        .button(theme::icon_text(ic::PLUS, "Vanishing point"))
                        .on_hover_text(
                            "Another point strokes can snap toward. On the horizon it slides \
                             along it — for a box turned another way on the same floor. Pull it \
                             well off the horizon for a third, vertical vanishing point; bring it \
                             back and it sticks again. Walls rise toward the first one off the \
                             horizon.",
                        )
                        .clicked()
                {
                    if let Some(s) = &space {
                        g.add_extra_vp(s);
                    }
                }
                let shown = space.map(|s| g.extra_doc(&s)).unwrap_or_default();
                let mut drop = None;
                for (k, v) in g.extra_vps.iter_mut().enumerate() {
                    ui.horizontal(|ui| {
                        ui.label(format!("VP {}", k + 3));
                        let was = v.on_horizon;
                        ui.checkbox(&mut v.on_horizon, "On horizon");
                        // Letting go of the horizon keeps the point where it shows.
                        if was && !v.on_horizon {
                            if let (Some(s), Some(&at)) = (&space, shown.get(k)) {
                                v.pos = s.to_rel(at);
                            }
                        }
                        ui.checkbox(&mut v.rays, "Rays");
                        if theme::quiet_icon_button(ui, ic::TRASH, "Remove this vanishing point").clicked() {
                            drop = Some(k);
                        }
                    });
                }
                if let Some(k) = drop {
                    g.remove_extra_vp(k);
                }
            });
        });

        folded(ui, "grid_section_walls", ic::CUBE, "Walls", |ui| {
            ui.label(
                egui::RichText::new(
                    "Stand a grid on an edge of this one, rising to the first vanishing point off \
                     the horizon — or straight up without one. It stays on the edge as this grid \
                     moves; drag its top corners to set its height.",
                )
                .color(theme::text_muted())
                .size(11.0),
            );
            ui.horizontal_wrapped(|ui| {
                for (e, name) in EDGE_NAMES.iter().enumerate() {
                    if ui.small_button(*name).clicked() {
                        wall_on = Some(e as u8);
                    }
                }
            });
        });
    }

    // How it moves over the shot. A wall moves with its floor, as its note
    // at the top says.
    if !wall {
        let follow_name = match &g.follow {
            Follow::Document => "Document".to_string(),
            Follow::Camera => "Camera".to_string(),
            Follow::Layer { name, .. } => format!("Layer: {name}"),
        };
        let keys = match g.keys.len() {
            0 => "no keys".to_string(),
            1 => "1 key".to_string(),
            n => format!("{n} keys"),
        };
        let here = g.has_key(frame);
        let title = format!("Motion · {follow_name} · {keys}");
        folded(ui, "grid_section_motion", ic::FILM_STRIP, &title, |ui| {
            let tip = "What carries the grid along. Document: it stays on the drawing as the camera \
                       moves. Camera: it stays put in the shot. A layer: it moves with that layer's \
                       transform. Its own keys add on top.";
            row(ui, "Follows", tip, false, |ui| {
                egui::ComboBox::from_id_salt("grid_follow")
                    .selected_text(follow_name.as_str())
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(g.follow == Follow::Document, "Document").clicked() {
                            follow_to = Some(Follow::Document);
                        }
                        if ui.selectable_label(g.follow == Follow::Camera, "Camera").clicked() {
                            follow_to = Some(Follow::Camera);
                        }
                        for (li, name) in layer_names.iter().enumerate().rev() {
                            let on = matches!(&g.follow, Follow::Layer { index, .. } if *index == li);
                            if ui.selectable_label(on, format!("Layer: {name}")).clicked() {
                                follow_to = Some(Follow::Layer {
                                    name: name.clone(),
                                    index: li,
                                    uid: 0,
                                });
                            }
                        }
                    });
            });
            // The ease of the key on this frame: it shapes the segment running
            // from it to the next, as on camera keys.
            if here {
                let mut ease = g.key_at(frame).map(|k| k.ease).unwrap_or_default();
                row(ui, "Ease out of key", "", false, |ui| {
                    egui::ComboBox::from_id_salt("grid_ease")
                        .selected_text(ease.label())
                        .show_ui(ui, |ui| {
                            for e in Ease::ALL {
                                if ui.selectable_value(&mut ease, e, e.label()).changed() {
                                    ease_to = Some(e);
                                }
                            }
                        });
                });
            }
            let status = match g.keys.len() {
                0 => "No keys: it holds still".to_string(),
                n => format!("{n} key(s){}", if here { " — keyed on this frame" } else { "" }),
            };
            ui.label(egui::RichText::new(status).color(theme::text_muted()).size(10.5));
            ui.horizontal(|ui| {
                key_add = ui
                    .button(theme::icon_text(ic::PLUS_SQUARE, "Add key"))
                    .on_hover_text("Key it where it is now, on this frame")
                    .clicked();
                if here {
                    key_del = ui.button(theme::icon_text(ic::X, "Del key")).clicked();
                }
            });
        });
    }
    if pose_edited {
        state.grid_pose_edited(active);
    }
    if let Some(mut f) = follow_to {
        if let Follow::Layer { index, .. } = f {
            f = state.follow_layer(index).unwrap_or(Follow::Document);
        }
        state.set_grid_follow(active, f);
    }
    if let Some(e) = wall_on {
        state.perspective.add_wall(active, e);
    }
    if let Some(e) = ease_to {
        state.set_grid_key_ease(e);
    }
    if key_add {
        state.add_grid_key();
    }
    if key_del {
        state.delete_grid_key();
    }
}

/// Liquify's options: push or smooth, the brush, how soft the selection's
/// edge is, and applying or throwing away the warp in hand.
fn liquify_options(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::tools::liquify::{LiquifyMode, MIN_RADIUS};
    ui.horizontal(|ui| {
        for (mode, icon, text) in [
            (LiquifyMode::Push, ic::HAND_POINTING, "Push: drag the pixels along with the pen"),
            (LiquifyMode::Smooth, ic::WAVE_SINE, "Smooth: ease kinks out of the warp"),
        ] {
            if theme::icon_toggle(ui, icon, text, state.brush.liquify_mode == mode).clicked() {
                state.brush.liquify_mode = mode;
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::Slider::new(&mut state.brush.radius, MIN_RADIUS..=1000.0)
                .logarithmic(true)
                .text("Size"),
        );
        brush_size_lock(state, ui);
    });
    let mut pct = state.brush.liquify_strength * 100.0;
    if ui
        .add(egui::Slider::new(&mut pct, 1.0..=100.0).suffix("%").text("Strength"))
        .on_hover_text("How far the pixels follow the pen at full pressure")
        .changed()
    {
        state.brush.liquify_strength = pct / 100.0;
    }
    let bounded = state.sel_mask.as_ref().is_some_and(|m| !m.is_all());
    ui.add_enabled(
        bounded,
        egui::Slider::new(&mut state.brush.liquify_edge, 0.0..=200.0)
            .suffix(" px")
            .text("Edge falloff"),
    )
    .on_hover_text(
        "How far in from the selection's edge the warp eases out, so it never \
         tears at the edge. Needs a selection; without one the whole drawing warps.",
    );
    ui.checkbox(&mut state.brush.liquify_mesh, "Show mesh");
    reach_row(state, ui, "The warp shows on this frame as you push. The rest take it when it is applied.");
    ui.horizontal(|ui| {
        let live = state.liquify.is_some();
        if ui.add_enabled(live, egui::Button::new("Apply (Enter)")).clicked() {
            state.land_float();
        }
        if ui.add_enabled(live, egui::Button::new("Cancel (Esc)")).clicked() {
            state.cancel_liquify();
        }
    });
    help_line(
        ui,
        "Drag on the drawing to push it",
        "Drag on the drawing to push its pixels, inside the selection if there is one. Every pass \
         reads the drawing as it was, so lines stay sharp.\n\nWith several layers picked, all of \
         them follow. With symmetry on, every copy pushes too.\n\nCtrl+Z takes back a stroke. The \
         warp lands when you press Enter or change tool, frame or layer.",
    );
}

/// The Lasso's options: what a drag draws, how it combines with the
/// selection already there, and the commands that act on the selection.
fn selection_options(state: &mut AppState, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        for (shape, icon) in [
            (SelShape::Freehand, ic::LASSO),
            (SelShape::Rect, ic::RECTANGLE_DASHED),
            (SelShape::Ellipse, ic::CIRCLE_DASHED),
            (SelShape::Wand, ic::MAGIC_WAND),
        ] {
            let tip = match shape {
                SelShape::Rect | SelShape::Ellipse => with_mid_drag_hint(
                    state,
                    &format!("{} — once dragging: Shift squares it", shape.label()),
                ),
                _ => shape.label().to_owned(),
            };
            if theme::icon_toggle(ui, icon, &tip, state.sel_shape == shape).clicked() {
                // A half-placed polygon means nothing to the other shapes.
                if shape != state.sel_shape {
                    state.cancel_gesture();
                }
                state.sel_shape = shape;
            }
        }
    });
    if state.sel_shape == SelShape::Wand {
        wand_options(state, ui);
    }
    ui.horizontal(|ui| {
        for (op, icon, bind) in [
            (SelOp::Replace, ic::SELECTION, None),
            (SelOp::Add, ic::UNITE, Some(Action::SelModeAdd)),
            (SelOp::Subtract, ic::SUBTRACT, Some(Action::SelModeSubtract)),
            (SelOp::Intersect, ic::INTERSECT, Some(Action::SelModeIntersect)),
        ] {
            let held = bind
                .and_then(|a| state.shortcuts.get(a))
                .map(|c| format!(" — or hold {} as you drag", c.display()))
                .unwrap_or_default();
            let tip = format!("{}{held}", op.label());
            if theme::icon_toggle(ui, icon, &tip, state.sel_op == op).clicked() {
                state.sel_op = op;
            }
        }
    });
    reach_row(
        state,
        ui,
        "Moving, scaling, turning or flipping the selection lands on each of them, through the \
         same selection: draw it round the object's whole path. Onion skin shows where it goes.",
    );
    ui.horizontal(|ui| {
        let all = tip(state, Action::SelectAll, "Select all");
        if theme::icon_button(ui, ic::SELECTION_ALL, &all).clicked() {
            state.select_all();
        }
        let inv = tip(state, Action::SelectInvert, "Invert selection");
        if theme::icon_button(ui, ic::SELECTION_INVERSE, &inv).clicked() {
            state.select_invert();
        }
        let off = tip(state, Action::SelectionDeselect, "Deselect (Esc)");
        if ui
            .add_enabled(
                state.sel_mask.is_some(),
                egui::Button::new(egui::RichText::new(ic::SELECTION_SLASH).size(15.0))
                    .min_size(egui::vec2(28.0, 22.0)),
            )
            .on_hover_text(off)
            .clicked()
        {
            state.deselect();
        }
        let fill = tip(state, Action::SelectionFill, "Fill with brush colour at the Fill tool's opacity");
        if ui
            .add_enabled(
                state.sel_mask.is_some(),
                egui::Button::new(egui::RichText::new(ic::PAINT_BUCKET).size(15.0))
                    .min_size(egui::vec2(28.0, 22.0)),
            )
            .on_hover_text(fill)
            .clicked()
        {
            state.fill_selection();
        }
    });
    ui.add(egui::Slider::new(state.fill_opacity_mut(), 0.0..=1.0).text("Fill opacity"))
        .on_hover_text("Shared with the Fill tool.");
    ui.horizontal(|ui| {
        let on = state.sel_mask.is_some();
        ui.add(
            egui::DragValue::new(&mut state.sel_amount)
                .range(1..=200)
                .suffix(" px"),
        );
        if ui.add_enabled(on, egui::Button::new("Grow")).clicked() {
            state.grow_selection();
        }
        if ui.add_enabled(on, egui::Button::new("Shrink")).clicked() {
            state.shrink_selection();
        }
        if ui.add_enabled(on, egui::Button::new("Feather")).clicked() {
            state.feather_selection();
        }
    });
    // Flip and turn the pixels — the view flip leaves them alone.
    ui.horizontal(|ui| {
        let scope = orient_scope(state);
        for (o, action, icon, name) in ORIENT_ART {
            let text = tip(state, action, &format!("{name}: {scope}"));
            if theme::icon_button(ui, icon, &text).clicked() {
                state.orient_art(o);
            }
        }
    });
    ui.checkbox(&mut state.tint_outside, "Tint outside selection");
    let del = combo_text(state, Action::SelectionDelete);
    let cut = combo_text(state, Action::SelectionCut);
    let copy = combo_text(state, Action::SelectionCopy);
    let paste = combo_text(state, Action::SelectionPaste);
    help_line(
        ui,
        "Drag inside it to move the pixels",
        &format!(
            "Every stroke and fill stays inside the selection.\n\n\
             Drag inside it to move the pixels (Shift once dragging: straight across or down), or \
             nudge with the arrow keys; Enter puts them down. On a handle, Shift keeps proportions \
             and Alt scales from the centre.\n\n\
             {del} erases inside it. {cut} / {copy} / {paste} move it between frames and layers. With \
             several layers picked, all of it works on each of them.",
        ),
    );
}

/// The magic select's settings, under the Lasso's shapes while it is the one
/// picked.
fn wand_options(state: &mut AppState, ui: &mut egui::Ui) {
    use crate::tools::wand::MAX_TOLERANCE;
    let w = &mut state.wand;
    ui.add(egui::Slider::new(&mut w.tolerance, 0..=MAX_TOLERANCE).text("Tolerance"))
        .on_hover_text(
            "How far a colour may stray from the one clicked and still be picked. \
             A click on bare canvas takes the bare canvas whatever this is.\n\n\
             Or keep the pen down after the click and drag left / right.",
        );
    ui.add_enabled(
        w.contiguous,
        // Logarithmic, as the Fill tool's, so small gaps keep most of the track.
        egui::Slider::new(&mut w.gap, 0..=fill::MAX_GAP)
            .logarithmic(true)
            .smallest_positive(1.0)
            .text("Gap (px)"),
    )
    .on_hover_text(
        "Treat breaks in the lines up to this wide as closed, so a click inside \
         a shape stops at them, as a fill would.\n\nOr keep the pen down after \
         the click and drag up / down.",
    );
    ui.add(egui::Slider::new(&mut w.expand, 0..=fill::MAX_EXPAND).text("Expand (px)"))
        .on_hover_text(
            "Grow each pick by this many pixels, so a flat colour's selection \
             reaches under its anti-aliased lines.",
        );
    ui.checkbox(&mut w.any_paint, "Any paint").on_hover_text(
        "A click on paint takes every painted pixel touching it, whatever its \
         colour: lines and the fills against them, as one piece.",
    );
    ui.checkbox(&mut w.contiguous, "Contiguous").on_hover_text(
        "Only pixels joined to the one clicked. Off, every pixel like it anywhere \
         on the drawing.",
    );
    ui.checkbox(&mut w.all_visible, "Read all visible layers").on_hover_text(
        "Pick by what every visible layer shows together, not only this layer: \
         on a colour layer, select a region walled in by the line layer.",
    );
}

/// The art flips and turns, as the Lasso panel, the Edit menu and the Layers
/// panel's toolbar list them: what it does, its shortcut, its icon and its
/// name.
const ORIENT_ART: [(crate::doc::orient::Orient, Action, &str, &str); 5] = {
    use crate::doc::orient::Orient;
    [
        (Orient::FLIP_H, Action::ArtFlipH, ic::FLIP_HORIZONTAL, "Flip horizontally"),
        (Orient::FLIP_V, Action::ArtFlipV, ic::FLIP_VERTICAL, "Flip vertically"),
        (Orient::CW, Action::ArtRotateCw, ic::ARROW_CLOCKWISE, "Rotate 90° clockwise"),
        (
            Orient::CCW,
            Action::ArtRotateCcw,
            ic::ARROW_COUNTER_CLOCKWISE,
            "Rotate 90° anticlockwise",
        ),
        (Orient::HALF, Action::ArtRotate180, ic::ARROWS_CLOCKWISE, "Rotate 180°"),
    ]
};

/// What the art flips and turns act on right now, for their tooltips.
fn orient_scope(state: &AppState) -> &'static str {
    let bounded = state.sel_mask.as_ref().is_some_and(|m| m.outside == 0 && !m.is_all());
    if state.selection.is_some() || bounded {
        return "the selection, about its centre";
    }
    match state.reach {
        Reach::This => "this drawing, about the canvas centre",
        Reach::Picked => "this drawing and the picked ones, about the canvas centre",
        Reach::All => "every drawing on this layer, about the canvas centre",
    }
}

/// The line under the choice of drawings: how many an edit changes now, and
/// whether that needs a second look.
fn reach_line(n: &crate::app::reach::ReachCount, reach: Reach) -> (String, bool) {
    if reach == Reach::Picked && n.picked == 0 {
        return ("None picked in the Timeline yet".into(), false);
    }
    let drawings = match n.drawings {
        0 => return ("No drawing here".into(), false),
        1 => "1 drawing".to_owned(),
        k => format!("{k} drawings"),
    };
    if n.reused > 0 {
        return (format!("Applies to {drawings}, {} used elsewhere", n.reused), true);
    }
    match n.layers {
        0 | 1 => (format!("Applies to {drawings}"), false),
        k => (format!("Applies to {drawings} on {k} layers"), false),
    }
}

/// Which drawings an edit lands on: this frame's, the ones picked in the
/// Timeline with it, or every one on the layer. And how many that comes to,
/// on one line whatever it has to say, so nothing under it moves. `note` is
/// what the edit in question does with them.
fn reach_row(state: &mut AppState, ui: &mut egui::Ui, note: &str) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        ui.label("Apply to").on_hover_text(note);
        for (reach, text, tip) in [
            (Reach::This, "This", "The drawing on this frame, on each layer picked in the Layers panel"),
            (
                Reach::Picked,
                "Picked",
                "This drawing and the ones picked in the Timeline, on any layer: click one there, \
                 Shift+click for a run, Ctrl+click to add or drop one, or drag a box over them. They stay \
                 picked while you work here.",
            ),
            (Reach::All, "All", "Every drawing on this layer, or on each layer picked in the Layers panel"),
        ] {
            if ui
                .selectable_label(state.reach == reach, text)
                .on_hover_text(format!("{tip}.\n\n{note}"))
                .clicked()
            {
                state.reach = reach;
            }
        }
    });
    let n = state.reach_count();
    let (text, warn) = reach_line(&n, state.reach);
    let color = if warn { theme::warn() } else { theme::text_muted() };
    let line = ui.add(egui::Label::new(egui::RichText::new(text).color(color).size(11.0)).truncate());
    if warn {
        line.on_hover_text(
            "A picked drawing is also used on frames you didn't pick, and it changes there too: \
             they are one drawing. To change it here alone, right-click it in the Timeline and \
             choose Make independent first.",
        );
    }
}

fn tool_toggle(
    ui: &mut egui::Ui,
    state: &mut AppState,
    target: ActiveTool,
    icon: &str,
    label: &str,
) -> egui::Response {
    let selected = state.tool == target;
    let stabilized = state.smoothing_for(target).is_some_and(|o| o.kind == Smoothing::Stabilizer);
    let label = if stabilized { format!("{label}\nStabilizer on") } else { label.to_owned() };
    let resp = theme::icon_toggle(ui, icon, &label, selected);
    // A pen that will draw stabilized says so on its button, the key that
    // turns it on being easy to hit without looking.
    if stabilized {
        let r = resp.rect;
        ui.painter()
            .circle_filled(egui::pos2(r.right() - 5.0, r.top() + 5.0), STABILIZED_DOT_R, theme::accent());
    }
    if resp.clicked() && !selected {
        state.set_tool(target);
    }
    resp
}

/// What a pen slot's menu asks of the row, done once the row is drawn.
enum PenOp {
    Duplicate(usize),
    Remove(usize),
}

/// The popup id of pen slot `i`'s menu. Not tied to a `Ui`, so the "+" can
/// open the menu of the slot it adds before that slot's button is drawn.
fn pen_menu_id(i: usize) -> egui::Id {
    egui::Id::new(("pen-slot-menu", i))
}

/// Open slot `i`'s menu, under its button, and close any other.
fn open_pen_menu(state: &mut AppState, ctx: &egui::Context, i: usize) {
    state.pen_remove_armed = None;
    ctx.memory_mut(|m| m.open_popup(pen_menu_id(i)));
}

/// The pen slots' buttons, in order, then while there is room for another,
/// a "+" that adds one at the end and opens its menu. Right-click a slot for
/// the same menu: its name, icon and brush, a copy of it, or removing it.
fn pen_row(state: &mut AppState, ui: &mut egui::Ui) {
    let mut op = None;
    for i in 0..state.pens.len() {
        let name = state.pen_name(i);
        let named = pen_action(i).map_or_else(|| name.clone(), |a| tip(state, a, &name));
        let label = format!("{named}\nRight-click: name, icon, brush, copy or remove");
        let glyph = state.pens[i].glyph();
        let resp = tool_toggle(ui, state, ActiveTool::Pen(i as u8), glyph, &label);
        if resp.secondary_clicked() {
            open_pen_menu(state, ui.ctx(), i);
        }
        let close = egui::PopupCloseBehavior::CloseOnClickOutside;
        egui::popup_below_widget(ui, pen_menu_id(i), &resp, close, |ui| pen_slot_menu(state, ui, i, &mut op));
    }
    if state.pens.len() < MAX_PENS {
        let add = format!("Add a pen slot ({} at most)", MAX_PENS);
        if theme::icon_toggle(ui, ic::PLUS, &add, false).clicked() {
            if let Some(at) = state.add_pen() {
                open_pen_menu(state, ui.ctx(), at);
            }
        }
    }
    match op {
        Some(PenOp::Duplicate(i)) => {
            if let Some(at) = state.duplicate_pen(i) {
                open_pen_menu(state, ui.ctx(), at);
            }
        }
        Some(PenOp::Remove(i)) => {
            ui.memory_mut(|m| m.close_popup());
            state.pen_remove_armed = None;
            state.remove_pen(i);
        }
        None => {}
    }
}

/// Wide enough for the icons two rows of eight, and three brushes a row.
const PEN_MENU_W: f32 = 290.0;

/// A pen slot's menu, from a right-click on it or the "+" that added it:
/// its name, its icon, the brush it holds, a copy of it, and removing it —
/// which asks for a second click, there being no undo for it.
fn pen_slot_menu(state: &mut AppState, ui: &mut egui::Ui, i: usize, op: &mut Option<PenOp>) {
    if i >= state.pens.len() {
        ui.memory_mut(|m| m.close_popup());
        return;
    }
    ui.set_min_width(PEN_MENU_W);
    ui.set_max_width(PEN_MENU_W);
    ui.horizontal(|ui| {
        ui.label("Name");
        let hint = format!("Pen {}", i + 1);
        ui.add(egui::TextEdit::singleline(&mut state.pens[i].name).hint_text(hint).desired_width(f32::INFINITY));
    });
    ui.label(egui::RichText::new("Icon").color(theme::text_muted()).size(11.0));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = Vec2::splat(2.0);
        for (key, glyph, what) in PEN_ICONS {
            let on = state.pens[i].icon == key;
            if theme::icon_toggle(ui, glyph, what, on).clicked() {
                state.pens[i].icon = key.to_owned();
            }
        }
    });
    ui.label(egui::RichText::new("Brush").color(theme::text_muted()).size(11.0));
    crate::ui::brush_picker::pen_brush_grid(state, ui, i);
    ui.separator();
    ui.horizontal(|ui| {
        let full = state.pens.len() >= MAX_PENS;
        if ui
            .add_enabled(!full, egui::Button::new(theme::icon_text(ic::COPY, "Duplicate")))
            .on_hover_text("A new slot right after this one, with its brush, sizes and smoothing")
            .on_disabled_hover_text(format!("{MAX_PENS} pen slots at most"))
            .clicked()
        {
            *op = Some(PenOp::Duplicate(i));
        }
        let armed = state.pen_remove_armed == Some(i);
        let text = if armed {
            egui::RichText::new(theme::icon_text(ic::TRASH, "Click again to remove")).color(theme::warn())
        } else {
            egui::RichText::new(theme::icon_text(ic::TRASH, "Remove slot"))
        };
        let last = state.pens.len() <= 1;
        if ui
            .add_enabled(!last, egui::Button::new(text))
            .on_hover_text("Its brush and sizes go with it, with no undo")
            .on_disabled_hover_text("The last pen slot stays")
            .clicked()
        {
            if armed {
                *op = Some(PenOp::Remove(i));
            } else {
                state.pen_remove_armed = Some(i);
            }
        }
    });
}

/// The radius of the dot on a stabilized pen's tool button.
const STABILIZED_DOT_R: f32 = 2.5;

fn shape_kind_toggle(
    ui: &mut egui::Ui,
    state: &mut AppState,
    kind: ShapeKind,
    icon: &str,
    label: &str,
) {
    let selected = state.brush.shape_kind == kind;
    if theme::icon_toggle(ui, icon, label, selected).clicked() {
        state.brush.shape_kind = kind;
    }
}

/// Returns where the live stroke's tail goes in the stack, for `live_tail`.
fn paint_canvas(state: &AppState, ui: &mut egui::Ui, rect: Rect) -> egui::layers::ShapeIdx {
    let painter = ui.painter_at(rect);

    let xf = Xform::new(state, rect);
    let scale = xf.scale;
    let corners = xf.corners();

    let cur_frame = state.project.current_frame;
    let cur_layer = state.project.current_layer;
    let (pw, ph) = (xf.cw, xf.ch);

    // Corners for the resolved cell of `layer_idx` at the current frame, or None
    // if the cell is missing.
    let cell_corners = |layer_idx: usize, id: usize| -> Option<[egui::Pos2; 4]> {
        let cell = state.project.cell(id)?;
        Some(layer_screen_corners(
            &xf,
            state.display_transform(layer_idx, cur_frame),
            cell.width as f32,
            cell.height as f32,
            pw,
            ph,
        ))
    };
    // Corners for a texture holding `r` of layer `layer_idx`'s cell `id` (see
    // `CellTex`), or None for a blank one, which draws nothing.
    let tex_corners = |layer_idx: usize, id: usize, r: DirtyRect| -> Option<[egui::Pos2; 4]> {
        if r.max_x <= r.min_x || r.max_y <= r.min_y {
            return None;
        }
        let cell = state.project.cell(id)?;
        Some(cell_rect_screen_corners(
            &xf,
            state.display_transform(layer_idx, cur_frame),
            cell.width as f32,
            cell.height as f32,
            pw,
            ph,
            [r.min_x as f32, r.min_y as f32, r.max_x as f32, r.max_y as f32],
        ))
    };

    // Onion ghosts of a layer at nearby frames: the active layer's, and those
    // of every layer with its onion on. Drawn inside the layer loop so they
    // sit at their layer's depth, all of them just behind its cell — never
    // over the lines being drawn.
    // Ghosts come from `ghost_textures` — silhouettes already baked in the
    // tint colour. The vertex colour only fades them: multiplying a tint over
    // the plain cell texture leaves black line art black.
    // Every quad of artwork below goes through this, bottom first.
    let art = Art::new(&painter, state);
    let onion_layers = state.onion_layers();
    let draw_ghost = |li: usize, id: CellId, frame: usize, a: u8| {
        let Some((_, tex)) = state.ghost_textures.get(&id) else {
            return;
        };
        let Some(cell) = state.project.cell(id) else {
            return;
        };
        let t = state.display_transform(li, frame);
        let lc = layer_screen_corners(&xf, t, cell.width as f32, cell.height as f32, pw, ph);
        art.quad(tex.id(), lc, theme::white_alpha(a), BlendMode::Normal);
    };
    let draw_onion = |li: usize| {
        // Pins at the bottom: they're references, usually far off. Then the
        // range ghosts of both sides, farthest first, so the nearest ones — the
        // most opaque, and what the user is comparing against — sit right
        // under the drawing.
        for (pin, id) in state.onion_pin_ghosts(li) {
            draw_ghost(li, id, pin.frame, pin.alpha());
        }
        let dirs = [OnionDirection::Prev, OnionDirection::Next];
        let mut steps: Vec<(OnionStep, OnionDirection)> = dirs
            .into_iter()
            .flat_map(|dir| state.onion_steps(li, dir).into_iter().map(move |s| (s, dir)))
            .collect();
        steps.sort_by_key(|(s, _)| std::cmp::Reverse(s.k));
        for (step, dir) in steps {
            draw_ghost(li, step.cell, step.frame, state.onion.alpha_for(step.k, dir));
        }
    };

    for (li, layer) in state.project.layers.iter().enumerate() {
        if !state.project.shows(li) || !layer.reference {
            continue;
        }
        if onion_layers.contains(&li) {
            draw_onion(li);
        }
        if let Some(id) = layer.resolve(cur_frame) {
            let tex = state.cell_textures.get(&id);
            if let Some((t, lc)) = tex.and_then(|t| Some((t, tex_corners(li, id, t.rect)?))) {
                let dim = (layer.opacity * 0.45).clamp(0.0, 1.0);
                let a = (dim * 255.0) as u8;
                art.quad(t.tex.id(), lc, theme::white_alpha(a), BlendMode::Normal);
            }
        }
    }

    // Floating pixels — the float and its followers on the other picked
    // layers — each drawn just over its own layer at that layer's opacity, so
    // lifted lines stay under the layers above them. The pose moves the
    // quad's corners rather than the texture, so the GPU does the scaling and
    // rotation and the lifted pixels are never resampled until they land.
    let floats: Vec<(usize, &crate::tools::selection::Selection, egui::TextureId)> = state
        .selection
        .iter()
        .filter_map(|s| Some((state.float_layer, s, state.selection_tex.as_ref()?.id())))
        .chain(state.sel_followers.iter().filter_map(|fl| Some((fl.li, &fl.sel, fl.tex.as_ref()?.id()))))
        .collect();
    let mut float_drawn = vec![false; floats.len()];
    let mut draw_floats = |on: &dyn Fn(usize) -> bool, a: u8| {
        for (i, &(li, sel, tex)) in floats.iter().enumerate() {
            if float_drawn[i] || !on(li) {
                continue;
            }
            float_drawn[i] = true;
            let p = sel.placement;
            let q = sel.corners().map(|(x, y)| {
                let (dx, dy) = p.xf.cell_to_doc(x, y, p.cw as f32, p.ch as f32, p.pw, p.ph);
                xf.doc_to_screen(dx, dy)
            });
            // Lifted pixels are the layer's, and blend as it does — unless
            // its group's merged image holds them.
            let blend = if state.in_group_image(li) { BlendMode::Normal } else { state.project.layers[li].blend };
            art.quad(tex, q, theme::white_alpha(a), blend);
        }
    };

    for (li, layer) in state.project.layers.iter().enumerate() {
        if !state.project.shows(li) || layer.reference {
            continue;
        }
        if layer.is_group() {
            // Below full opacity a group draws as one merged image, centred
            // on the document — group space — at its own opacity. Its
            // layers' ghosts go just under it.
            if state.group_drawn_whole(li) {
                for &ol in &onion_layers {
                    if state.project.group_of(ol) == Some(li) {
                        draw_onion(ol);
                    }
                }
                if let Some((tex, (gw, gh))) = state.group_texture(li) {
                    let (pw, ph) = (state.project.width as f32, state.project.height as f32);
                    let (x0, y0) = ((pw - gw as f32) / 2.0, (ph - gh as f32) / 2.0);
                    let (x1, y1) = (x0 + gw as f32, y0 + gh as f32);
                    let q = [
                        xf.doc_to_screen(x0, y0),
                        xf.doc_to_screen(x1, y0),
                        xf.doc_to_screen(x1, y1),
                        xf.doc_to_screen(x0, y1),
                    ];
                    let op = layer.opacity * state.layer_view_alpha(li);
                    // Its layers' blend modes are in the image already.
                    art.quad(tex.id(), q, theme::white_alpha((op.clamp(0.0, 1.0) * 255.0) as u8), BlendMode::Normal);
                    draw_floats(&|fl| state.project.group_of(fl) == Some(li), (op.clamp(0.0, 1.0) * 255.0) as u8);
                }
            }
            continue;
        }
        if state.in_group_image(li) {
            continue;
        }
        // Onion ghosts render at their layer's depth, just behind its
        // current cell.
        if onion_layers.contains(&li) {
            draw_onion(li);
        }
        // A layer of a group below full opacity that isn't drawn merged —
        // "fade other layers" is fading around it — carries the group's
        // opacity itself.
        let group_op = state
            .project
            .group_of(li)
            .map_or(1.0, |g| state.project.layers[g].opacity);
        // A clipped layer draws its drawing cut to its base.
        let op = layer.opacity * group_op * state.layer_view_alpha(li);
        let a = (op.clamp(0.0, 1.0) * 255.0) as u8;
        if let Some((id, tex, rect)) = state.layer_texture(li) {
            if let Some(lc) = tex_corners(li, id, rect) {
                art.quad(tex.id(), lc, theme::white_alpha(a), layer.blend);
            }
        }
        draw_floats(&|fl| fl == li, a);
    }
    // A float its layer didn't draw — the active layer hidden — goes on top.
    draw_floats(&|_| true, 255);
    art.finish();

    // Dim what is not selected. Over the artwork, under every overlay — but
    // not while pixels are lifted: they float at their layers' depths, under
    // it, and would dim wherever they moved past where they were picked up.
    let lifted = state.selection.as_ref().is_some_and(|s| s.lifted);
    if state.tint_outside && state.sel_mask.is_some() && !lifted {
        if let Some(t) = &state.sel_tint {
            let (x0, y0, x1, y1) = t.rect;
            let q = [
                xf.doc_to_screen(x0, y0),
                xf.doc_to_screen(x1, y0),
                xf.doc_to_screen(x1, y1),
                xf.doc_to_screen(x0, y1),
            ];
            image_quad(&painter, t.tex.id(), q, Color32::WHITE);
        }
    }

    // Tracker markers: the active layer's points for the current frame, plus a
    // dimmed ghost of the previous frame's point so the user can re-click the
    // same feature. Doc-space points map straight through the view transform.
    if state.tool == crate::tools::ActiveTool::Tracker {
        if let Some(layer) = state.project.layers.get(cur_layer) {
            let a_col = theme::accent();
            let b_col = Color32::from_rgb(255, 170, 60);
            let draw_marker = |p: [f32; 2], col: Color32, alpha: u8, label: &str| {
                let col = theme::premul(col.r(), col.g(), col.b(), alpha);
                let pos = xf.doc_to_screen(p[0], p[1]);
                let arm = 7.0;
                painter.line_segment(
                    [egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x + arm, pos.y)],
                    Stroke::new(1.5, col),
                );
                painter.line_segment(
                    [egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y + arm)],
                    Stroke::new(1.5, col),
                );
                painter.circle_stroke(pos, 4.0, Stroke::new(1.5, col));
                painter.text(
                    pos + egui::vec2(6.0, -6.0),
                    egui::Align2::LEFT_BOTTOM,
                    label,
                    egui::FontId::proportional(10.0),
                    col,
                );
            };
            if cur_frame > 0 {
                if let Some(s) = layer.track_points.get(cur_frame - 1) {
                    if let Some(p) = s.a {
                        draw_marker(p, a_col, 90, "");
                    }
                    if let Some(p) = s.b {
                        draw_marker(p, b_col, 90, "");
                    }
                }
            }
            if let Some(s) = layer.track_points.get(cur_frame) {
                if let Some(p) = s.a {
                    draw_marker(p, a_col, 255, "A");
                }
                if let Some(p) = s.b {
                    draw_marker(p, b_col, 255, "B");
                }
            }
        }
    }

    // Stroke/shape previews are captured in active-cell pixel space (the same
    // space they're rasterised into). Map them through the layer transform into
    // document space before going to screen, so previews line up with the
    // committed pixels on moved / scaled / rotated layers.
    let preview_xf = state.display_transform(cur_layer, cur_frame);
    // Falls back to the active layer's cell size, not the project size: with
    // no stroke under way, a layer with an expanded canvas would otherwise
    // have its previews mapped through the wrong dimensions.
    let (preview_cw, preview_ch) = state
        .stroke_target
        .and_then(|id| state.project.cell(id))
        .map(|c| (c.width as f32, c.height as f32))
        .unwrap_or_else(|| {
            let (w, h) = state.project.draw_cell_size(cur_layer, cur_frame);
            (w as f32, h as f32)
        });
    let cell_to_screen = |u: f32, v: f32| -> egui::Pos2 {
        let (dx, dy) = preview_xf.cell_to_doc(u, v, preview_cw, preview_ch, pw, ph);
        xf.doc_to_screen(dx, dy)
    };
    // On-screen pixel size scales with both the view zoom and the layer scale.
    let layer_scale = preview_xf.scale.abs();

    // Liquify's mesh: the warp's grid, bent the way the drawing is. A point
    // of the drawing at `s` now shows at about `s − D(s)`. Lines at least 12
    // screen points apart, and never more than 200 of them each way.
    if let Some(f) = state
        .liquify
        .as_ref()
        .filter(|_| state.tool == ActiveTool::Liquify && state.brush.liquify_mesh)
    {
        // On the drawing the warp is painted on, which another picked layer's
        // can be.
        let (f, on) = (&f.field, f.placement);
        let cell_to_screen = |u: f32, v: f32| -> egui::Pos2 {
            let (dx, dy) = on.xf.cell_to_doc(u, v, on.cw as f32, on.ch as f32, on.pw, on.ph);
            xf.doc_to_screen(dx, dy)
        };
        let step = crate::tools::liquify::STEP as f32;
        let span = (cell_to_screen(step, 0.0) - cell_to_screen(0.0, 0.0)).length().max(1e-3);
        let every = ((12.0 / span).ceil() as usize)
            .max(f.nw.max(f.nh).div_ceil(200))
            .max(1);
        let at = |i: usize, j: usize| {
            let (x, y) = f.point(i, j);
            let d = f.at(x, y);
            cell_to_screen(x - d[0], y - d[1])
        };
        let stroke = Stroke::new(1.0, theme::premul(90, 200, 255, 150));
        for j in (0..f.nh).step_by(every) {
            let line: Vec<egui::Pos2> = (0..f.nw).step_by(every).map(|i| at(i, j)).collect();
            painter.add(egui::Shape::line(line, stroke));
        }
        for i in (0..f.nw).step_by(every) {
            let line: Vec<egui::Pos2> = (0..f.nh).step_by(every).map(|j| at(i, j)).collect();
            painter.add(egui::Shape::line(line, stroke));
        }
    }

    // Live-tail overlay: its place in the stack, kept here and filled once
    // this frame's pen samples are in. See `live_tail`.
    let tail_slot = painter.add(egui::Shape::Noop);

    // Krita's stabilizer delay circle, around the line's end while drawing.
    if let Some(b) = &state.stroke {
        if let (Some((x, y)), Some(r)) = (b.stabilizer_end(), b.stabilizer_delay()) {
            delay_circle(&painter, cell_to_screen(x, y), r);
        }
    }

    // Shape-tool preview: drawn as egui shapes while dragging; the real pixels
    // are rasterised into the cell on pointer-up. Mirrors the freehand preview.
    if let Some(drag) = state.shape_drag {
        // Geometry is in active-cell pixel space; map every point through the
        // layer transform (cell_to_screen) so the preview follows zoom / pan /
        // rotation and the layer transform, matching the rasterised result.
        let c = state.brush.color;
        let col = Color32::from_rgb(c[0], c[1], c[2]);
        let thick = (state.effective_radius() * 2.0 * scale * layer_scale).max(1.0);
        let stroke = Stroke::new(thick, col);
        // The same outline pointer-up rasterises, grid and Shift included,
        // and each symmetry copy of it.
        let outline = state.shape_outline(&drag);
        let mut maps = vec![Affine::IDENTITY];
        maps.extend(state.cell_copies());
        for m in &maps {
            let mut pts: Vec<egui::Pos2> = outline
                .iter()
                .map(|&p| {
                    let (x, y) = m.apply(p);
                    cell_to_screen(x, y)
                })
                .collect();
            match (drag.kind, pts.len()) {
                (_, 0) => {}
                (_, 1) => {
                    painter.circle_filled(pts[0], thick * 0.5, col);
                }
                (ShapeKind::Line, _) => {
                    painter.add(egui::Shape::line(pts, stroke));
                }
                (ShapeKind::Rect | ShapeKind::Ellipse, _) => {
                    // Closed outlines repeat their first point; `closed_line`
                    // joins the ends itself.
                    pts.pop();
                    painter.add(egui::Shape::closed_line(pts, stroke));
                }
            }
        }
    }

    paint_symmetry_axis(state, &painter, &xf, rect);

    // Marching ants: animated dashes, which is what tells a selection outline
    // apart from an inked line. Only repainted a few times a second — a
    // selection can stay up for as long as the user likes.
    let phase = (ui.input(|i| i.time) * 24.0) as f32 % 12.0;
    let mut ants_shown = false;

    // Floating selection: the lifted pixels as a quad under their pose, plus
    // marching ants around the mask so it reads as "selected", not "drawn",
    // and the transform box that scales and rotates it.
    if let Some(sel) = &state.selection {
        // The float's quad went in with its layer; here it is boxed. All of it
        // in the float's own drawing's pixels: the active layer's, unless
        // another picked layer leads.
        let p = sel.placement;
        let cell_to_screen = |u: f32, v: f32| -> egui::Pos2 {
            let (dx, dy) = p.xf.cell_to_doc(u, v, p.cw as f32, p.ch as f32, p.pw, p.ph);
            xf.doc_to_screen(dx, dy)
        };
        let corners = sel.corners();
        let box_pts: Vec<egui::Pos2> = corners
            .iter()
            .map(|&(x, y)| cell_to_screen(x, y))
            .collect();
        for outline in &sel.outline {
            let pts: Vec<egui::Pos2> = outline
                .iter()
                .map(|&(x, y)| {
                    let (cx, cy) = sel.path_point(x, y);
                    cell_to_screen(cx, cy)
                })
                .collect();
            marching_ants(&painter, &pts, phase);
        }
        ants_shown = true;

        // Transform box: a thin outline plus the eight handles, drawn at a
        // fixed *screen* size so they stay grabbable however far out the view
        // is zoomed — which is the same size `grab_at` tests against.
        painter.add(egui::Shape::closed_line(
            box_pts,
            Stroke::new(1.0, Color32::from_black_alpha(120)),
        ));
        let r = crate::tools::selection::HANDLE_PX;
        for (hu, hv) in SelGrab::handle_positions(sel.mask.w as f32, sel.mask.h as f32) {
            let (cx, cy) = sel.buf_to_cell(hu, hv);
            let rect = egui::Rect::from_center_size(
                cell_to_screen(cx, cy),
                egui::vec2(r * 2.0, r * 2.0),
            );
            painter.rect_filled(rect, 1.0, Color32::WHITE);
            painter.rect_stroke(rect, 1.0, Stroke::new(1.0, Color32::from_black_alpha(200)));
        }
    } else if let Some(mask) = &state.sel_mask {
        // The selection itself, in document space. Past a couple of hundred
        // thousand vertices the outline costs more than it tells; its box
        // says where it is instead.
        let total: usize = state.sel_outline.iter().map(Vec::len).sum();
        if total <= 200_000 {
            for outline in &state.sel_outline {
                let pts: Vec<egui::Pos2> = outline
                    .iter()
                    .map(|&(x, y)| xf.doc_to_screen(x, y))
                    .collect();
                marching_ants(&painter, &pts, phase);
            }
        } else if let Some((x0, y0, x1, y1)) = mask.bounds() {
            let (x0, y0, x1, y1) = (x0 as f32, y0 as f32, x1 as f32, y1 as f32);
            let pts = [
                xf.doc_to_screen(x0, y0),
                xf.doc_to_screen(x1, y0),
                xf.doc_to_screen(x1, y1),
                xf.doc_to_screen(x0, y1),
            ];
            marching_ants(&painter, &pts, phase);
        }
        // Everything beyond the outline is selected too (Select All, or an
        // inverted selection): the frame edge says so.
        if mask.outside == 255 {
            marching_ants(&painter, &corners, phase);
        }
        ants_shown = true;

        // The transform box a plain drag would pick up — the handles that
        // scale and rotate the selected pixels before any have moved.
        let boxed = state.tool == crate::tools::ActiveTool::Lasso
            && state.sel_op == SelOp::Replace
            && state.sel_gesture.is_none()
            && state.mask_is_grabbable();
        if let Some(m) = state.cached_cell_mask().filter(|m| boxed && m.w > 0 && m.h > 0) {
            let p = state.lead_placement();
            let cell_to_screen = |u: f32, v: f32| -> egui::Pos2 {
                let (dx, dy) = p.xf.cell_to_doc(u, v, p.cw as f32, p.ch as f32, p.pw, p.ph);
                xf.doc_to_screen(dx, dy)
            };
            let (mx, my) = (m.x as f32, m.y as f32);
            let (w, h) = (m.w as f32, m.h as f32);
            let box_pts = vec![
                cell_to_screen(mx, my),
                cell_to_screen(mx + w, my),
                cell_to_screen(mx + w, my + h),
                cell_to_screen(mx, my + h),
            ];
            painter.add(egui::Shape::closed_line(
                box_pts,
                Stroke::new(1.0, Color32::from_black_alpha(120)),
            ));
            let r = crate::tools::selection::HANDLE_PX;
            for (hu, hv) in SelGrab::handle_positions(w, h) {
                let rect = egui::Rect::from_center_size(
                    cell_to_screen(mx + hu, my + hv),
                    egui::vec2(r * 2.0, r * 2.0),
                );
                painter.rect_filled(rect, 1.0, theme::white_alpha(200));
                painter.rect_stroke(rect, 1.0, Stroke::new(1.0, Color32::from_black_alpha(160)));
            }
        }
    }
    if ants_shown {
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_millis(60));
    }

    // The selection being drawn, in document space like the selection itself,
    // and a lasso fill the same way.
    let hover = ui.input(|i| i.pointer.hover_pos()).filter(|p| rect.contains(*p));
    match &state.sel_gesture {
        Some(SelGesture::Drag { shape, start, end, .. }) => {
            let path = state.sel_drag_path(*shape, *start, *end);
            let path: Vec<egui::Pos2> = path.iter().map(|&(x, y)| xf.doc_to_screen(x, y)).collect();
            gesture_path(&painter, &path, true);
        }
        Some(SelGesture::Lasso { lasso, .. }) => draw_tap_lasso(&painter, &xf, lasso, hover, hover),
        None => {}
    }
    if let Some(l) = state.fill_lasso() {
        // The next edge turns to its 15° step while that is held.
        let next = hover.map(|h| {
            let snap = ui.input(|i| held_lasso(state, i).snap);
            let (x, y) = xf.screen_to_doc(h);
            let (x, y) = state.fill_corner_at((x, y), snap);
            xf.doc_to_screen(x, y)
        });
        draw_tap_lasso(&painter, &xf, &l.lasso, hover, next);
    }

    // --- Camera guide + layer bounds ---
    //
    // The document rect is no longer "the drawable area" — it is just where a
    // resting camera looks. Layers can sit anywhere in doc space, so the guide
    // is what tells the user which slab of their world the export will contain.
    let cam = state.display_camera(cur_frame);
    let (ow, oh) = state.project.output_size();
    let cam_corners =
        layer_screen_corners(&xf, cam.as_frame_transform(), ow as f32, oh as f32, pw, ph);

    // Faint doc-rect outline. Skipped when the bright guide would land on the
    // exact same pixels.
    let outline_a = (state.bg_opacity * 180.0) as u8;
    let on_canvas = cam.is_identity() && state.project.camera_opts.size.is_none();
    if outline_a > 0 && !(state.show_camera_guide && on_canvas) {
        painter.add(egui::Shape::closed_line(
            corners.to_vec(),
            Stroke::new(1.0, theme::premul(80, 80, 80, outline_a)),
        ));
    }

    // Active layer's cell bounds. Strokes past this edge are silently dropped
    // by the rasterizer, so without an outline they just vanish. Only worth
    // drawing once the layer has moved or grown away from the doc rect.
    if state.show_layer_bounds {
        let interesting = state
            .project
            .layers
            .get(cur_layer)
            .map(|l| {
                (l.cell_w, l.cell_h) != (0, 0) || !state.display_transform(cur_layer, cur_frame).is_identity()
            })
            .unwrap_or(false);
        let resolved = state
            .project
            .layers
            .get(cur_layer)
            .and_then(|l| l.resolve(cur_frame));
        if interesting {
            if let Some(c) = resolved.and_then(|id| cell_corners(cur_layer, id)) {
                painter.add(egui::Shape::closed_line(
                    c.to_vec(),
                    Stroke::new(1.0, theme::premul(120, 160, 220, 110)),
                ));
            }
        }
    }

    // A mirrored view is easy to forget and expensive to forget: you can draw a
    // whole scene backwards. Say so, always. And on a hold, whose drawing a
    // stroke changes: an earlier frame's, which nothing else shows.
    let mut chips: Vec<(String, Color32, Color32)> = Vec::new();
    if state.view.flip_x || state.view.flip_y {
        let axes = match (state.view.flip_x, state.view.flip_y) {
            (true, true) => "FLIPPED H+V",
            (true, false) => "FLIPPED H",
            _ => "FLIPPED V",
        };
        chips.push((axes.to_owned(), Color32::from_rgb(255, 190, 90), Color32::from_rgb(20, 20, 24)));
    }
    if let Some(note) = state.stroke_note() {
        chips.push((note, theme::premul(0, 0, 0, 170), Color32::WHITE));
    }
    canvas_chips(&painter, rect, chips);

    if state.show_camera_guide {
        if state.dim_outside_camera {
            fill_outside_quad(&painter, rect, cam_corners, Color32::from_black_alpha(110));
        }
        let accent = if state.camera_edit || state.camera_box {
            Color32::from_rgb(255, 190, 90)
        } else {
            Color32::from_rgb(235, 235, 245)
        };
        // Two-tone, like the lasso preview: readable over ink and over empty
        // canvas alike.
        painter.add(egui::Shape::closed_line(
            cam_corners.to_vec(),
            Stroke::new(2.6, Color32::from_black_alpha(150)),
        ));
        painter.add(egui::Shape::closed_line(
            cam_corners.to_vec(),
            Stroke::new(1.2, accent),
        ));
        // Corner ticks, so the quad reads as a camera frame against busy art.
        let edge = |a: egui::Pos2, b: egui::Pos2| (b - a).length();
        let tick = (edge(cam_corners[0], cam_corners[1]).min(edge(cam_corners[1], cam_corners[2]))
            * 0.08)
            .clamp(4.0, 28.0);
        for i in 0..4 {
            let c = cam_corners[i];
            for n in [cam_corners[(i + 1) % 4], cam_corners[(i + 3) % 4]] {
                let d = n - c;
                let len = d.length();
                if len > 1e-3 {
                    painter.line_segment([c, c + d / len * tick], Stroke::new(2.6, accent));
                }
            }
        }
    }

    // The frame's handles while it can be dragged: the same squares, at the
    // same fixed screen size, as a selection's — the size `grab_at` tests.
    if state.camera_edit {
        let r = crate::tools::selection::HANDLE_PX;
        for c in cam_corners {
            let handle = egui::Rect::from_center_size(c, egui::vec2(r * 2.0, r * 2.0));
            painter.rect_filled(handle, 1.0, Color32::from_rgb(255, 190, 90));
            painter.rect_stroke(handle, 1.0, Stroke::new(1.0, Color32::from_black_alpha(200)));
        }
    }

    // Draw camera mode: where the camera comes from — its frame on the key
    // before this one — faint, and the box being dragged out, bright.
    if state.camera_box {
        let frame_corners = |c: Camera| {
            layer_screen_corners(&xf, c.as_frame_transform(), ow as f32, oh as f32, pw, ph)
        };
        if let Some(ghost) = state.camera_ghost() {
            let q = frame_corners(ghost);
            let ring = [q[0], q[1], q[2], q[3], q[0]];
            painter.extend(egui::Shape::dashed_line(
                &ring,
                Stroke::new(1.0, theme::white_alpha(130)),
                6.0,
                4.0,
            ));
        }
        if let Some((c, (bw, bh))) = state.camera_box_frame() {
            let q = layer_screen_corners(&xf, c.as_frame_transform(), bw as f32, bh as f32, pw, ph).to_vec();
            let (under, over) = (Color32::from_black_alpha(150), Color32::from_rgb(255, 190, 90));
            painter.add(egui::Shape::closed_line(q.clone(), Stroke::new(2.6, under)));
            painter.add(egui::Shape::closed_line(q, Stroke::new(1.2, over)));
        }
    }

    if state.camera_overlay {
        for line in camera_overlay_lines(cam_corners) {
            // Two-tone, like the frame: readable over ink and over paper.
            painter.line_segment(line, Stroke::new(2.0, Color32::from_black_alpha(70)));
            painter.line_segment(line, Stroke::new(1.0, theme::white_alpha(150)));
        }
    }

    draw_perspective_grids(state, &painter, &xf, rect);
    tail_slot
}

/// The live stroke's uncommitted tail, as an overlay: the span between the
/// last rasterized spine node and the pen, which the cell texture doesn't
/// hold yet. Built after the frame's pen samples are in, like the texture
/// patch `AppState::stream_stroke` sends, so the two agree; drawn into the
/// slot `paint_canvas` kept for it. Not for a Krita brush: a solid band
/// would be nothing like its dabs, and Krita shows no tail.
fn live_tail(state: &AppState, rect: Rect) -> Option<egui::Shape> {
    let builder = state.stroke.as_ref().filter(|b| b.brush.mode != BrushMode::Krita)?;
    let (tail, _) = builder.live_tail()?;
    let cur = builder.current_node()?;
    let c = state.project.cell(state.stroke_target?)?;
    let xf = Xform::new(state, rect);
    let p = &state.project;
    // Mapped as `paint_canvas` maps its previews: active-cell pixels,
    // through the layer transform, to the screen.
    let layer = state.display_transform(p.current_layer, p.current_frame);
    let (cw, ch) = (c.width as f32, c.height as f32);
    let cell_to_screen = |u: f32, v: f32| {
        let (dx, dy) = layer.cell_to_doc(u, v, cw, ch, xf.cw, xf.ch);
        xf.doc_to_screen(dx, dy)
    };
    let scale = xf.scale * layer.scale.abs();
    let a = builder.brush.opacity.clamp(0.0, 1.0);
    // Premultiplied in gamma space to match the CPU compositor (see
    // `theme::premul`).
    let fill = if builder.tool == ActiveTool::Eraser {
        // Translucent cool-grey — reads as "lifting", not painting.
        theme::premul(150, 158, 172, (a * 80.0) as u8)
    } else {
        let c = builder.brush.color;
        theme::premul(c[0], c[1], c[2], (a * 255.0) as u8)
    };
    let r0 = (tail.radius * scale).max(0.5);
    let r1 = (cur.radius * scale).max(0.5);
    // The stroke's, and each symmetry copy's: a copy's tail would lag too.
    let mut shapes = Vec::with_capacity(3 * (builder.copies().len() + 1));
    for m in std::iter::once(&Affine::IDENTITY).chain(builder.copies()) {
        let (ax, ay) = m.apply((tail.x, tail.y));
        let (bx, by) = m.apply((cur.x, cur.y));
        let p0 = cell_to_screen(ax, ay);
        let p1 = cell_to_screen(bx, by);
        shapes.push(egui::Shape::line_segment([p0, p1], Stroke::new(r0.min(r1) * 2.0, fill)));
        shapes.push(egui::Shape::circle_filled(p0, r0, fill));
        shapes.push(egui::Shape::circle_filled(p1, r1, fill));
    }
    Some(egui::Shape::Vec(shapes))
}

/// Screen distance from a handle's centre within which a press takes it.
const SYM_HANDLE_PX: f32 = 10.0;
/// How far along the axis the turning ring sits from the centre dot.
const SYM_RING_PX: f32 = 56.0;

/// Where the axis's handles are on screen: the centre dot, then the ring
/// that turns it. `None` while the axis isn't shown. With the centre off
/// screen, the dot comes to the nearest point of the axis in view, so the
/// axis can always be taken: dragging it anywhere slides the axis the same.
fn symmetry_handles(state: &AppState, xf: &Xform, rect: Rect) -> Option<(egui::Pos2, egui::Pos2)> {
    if !state.symmetry_shown() {
        return None;
    }
    let (cx, cy) = state.symmetry_centre();
    let s = &state.symmetry;
    // Along the axis the ring turns: the upright one unless only the level
    // one is on.
    let along = if s.top_bottom && !s.left_right && !s.radial_on { s.angle } else { s.up_angle() };
    let centre = xf.doc_to_screen(cx, cy);
    let ahead = xf.doc_to_screen(cx + 100.0 * along.cos(), cy + 100.0 * along.sin());
    let dir = (ahead - centre).normalized();
    if !dir.x.is_finite() || !dir.y.is_finite() {
        return None;
    }
    let inner = rect.shrink(24.0);
    let dot = if inner.contains(centre) {
        centre
    } else {
        let t = (inner.center() - centre).dot(dir);
        inner.clamp(centre + dir * t)
    };
    Some((dot, dot + dir * SYM_RING_PX))
}

/// The axis handle under screen point `p`, if any.
fn symmetry_grab_at(state: &AppState, rect: Rect, p: egui::Pos2) -> Option<SymGrab> {
    let (dot, ring) = symmetry_handles(state, &Xform::new(state, rect), rect)?;
    if p.distance(dot) <= SYM_HANDLE_PX {
        Some(SymGrab::Move)
    } else if p.distance(ring) <= SYM_HANDLE_PX {
        Some(SymGrab::Turn)
    } else {
        None
    }
}

/// The symmetry axis over the canvas: each mirror line (or, for radial
/// alone, each slice's edge) as a dashed line, two-tone so it reads over
/// ink and paper alike, and the handles that move and turn it. With only
/// the Symmetrize window open, both axes it can mirror across.
fn paint_symmetry_axis(state: &AppState, painter: &egui::Painter, xf: &Xform, rect: Rect) {
    let Some((dot, ring)) = symmetry_handles(state, xf, rect) else {
        return;
    };
    let s = &state.symmetry;
    let (cx, cy) = state.symmetry_centre();
    let centre = xf.doc_to_screen(cx, cy);
    let reach = rect.size().length() * 2.0 + centre.distance(rect.center());
    let towards = |a: f32| {
        let ahead = xf.doc_to_screen(cx + 100.0 * a.cos(), cy + 100.0 * a.sin());
        (ahead - centre).normalized()
    };
    let mut segs: Vec<[egui::Pos2; 2]> = Vec::new();
    if s.on() {
        for a in s.mirror_lines(state.symmetry_canvas()) {
            let d = towards(a);
            segs.push([centre - d * reach, centre + d * reach]);
        }
        for a in s.spokes() {
            segs.push([centre, centre + towards(a) * reach]);
        }
    } else {
        for a in [s.up_angle(), s.angle] {
            let d = towards(a);
            segs.push([centre - d * reach, centre + d * reach]);
        }
    }
    let under = Stroke::new(3.0, Color32::from_black_alpha(110));
    let over = Stroke::new(1.2, Color32::from_rgb(120, 205, 255));
    for seg in &segs {
        painter.line_segment(*seg, under);
        painter.extend(egui::Shape::dashed_line(seg, over, 8.0, 5.0));
    }
    let held = state.sym_drag.map(|d| d.grab);
    let lit = |g: SymGrab| held == Some(g);
    painter.line_segment([dot, ring], Stroke::new(1.0, Color32::from_black_alpha(140)));
    let r = 6.0;
    painter.circle_filled(dot, r + 1.0, Color32::from_black_alpha(160));
    painter.circle_filled(dot, r, if lit(SymGrab::Move) { Color32::from_rgb(255, 190, 90) } else { Color32::WHITE });
    painter.circle_stroke(ring, r, Stroke::new(3.0, Color32::from_black_alpha(160)));
    let ring_col = if lit(SymGrab::Turn) { Color32::from_rgb(255, 190, 90) } else { Color32::WHITE };
    painter.circle_stroke(ring, r, Stroke::new(1.5, ring_col));
}

/// The composition guides inside a camera frame `q` (TL, TR, BR, BL on
/// screen): thirds, the action-safe (90%) and title-safe (80%) boxes, and a
/// cross on the centre. Placed by fractions of the frame, so they turn and
/// scale with it.
fn camera_overlay_lines(q: [egui::Pos2; 4]) -> Vec<[egui::Pos2; 2]> {
    let at = |u: f32, v: f32| {
        let top = q[0] + (q[1] - q[0]) * u;
        let bottom = q[3] + (q[2] - q[3]) * u;
        top + (bottom - top) * v
    };
    let mut lines = Vec::with_capacity(14);
    for t in [1.0 / 3.0, 2.0 / 3.0] {
        lines.push([at(t, 0.0), at(t, 1.0)]);
        lines.push([at(0.0, t), at(1.0, t)]);
    }
    for inset in [0.05, 0.10] {
        let (a, b) = (inset, 1.0 - inset);
        let c = [at(a, a), at(b, a), at(b, b), at(a, b)];
        for i in 0..4 {
            lines.push([c[i], c[(i + 1) % 4]]);
        }
    }
    // The cross's arms are the same length on screen both ways, however
    // wide the frame is.
    let (across, down) = (q[1] - q[0], q[3] - q[0]);
    let arm = (across.length().min(down.length()) * 0.03).clamp(3.0, 14.0);
    let centre = at(0.5, 0.5);
    for dir in [across, down] {
        let len = dir.length();
        if len > 1e-3 {
            let d = dir / len * arm;
            lines.push([centre - d, centre + d]);
        }
    }
    lines
}

/// The perspective grids, over everything else: guides, not artwork.
///
/// Shown while the perspective tool is active, or everywhere once "Show
/// grids" is on. The active grid also gets its handles while the tool is
/// active — sized in screen pixels like the selection's, which is the size
/// `grab_at` tests against — and faint outlines where its keys either side
/// put it.
fn draw_perspective_grids(state: &AppState, painter: &egui::Painter, xf: &Xform, clip: Rect) {
    use crate::tools::perspective::{
        clip_line, fade_pieces, fan, tile_family, tilt_knobs, vp_rays, Family, Plane, Vp,
    };

    let editing = state.tool == ActiveTool::Perspective;
    if !editing && !state.perspective.show {
        return;
    }
    let frame = state.project.current_frame;
    let to_screen = |p: [f32; 2]| xf.doc_to_screen(p[0], p[1]);
    let to_screen_p = |p: [f32; 2]| {
        let s = xf.doc_to_screen(p[0], p[1]);
        [s.x, s.y]
    };
    let pos = |p: [f32; 2]| egui::pos2(p[0], p[1]);
    let lo = [clip.min.x, clip.min.y];
    let hi = [clip.max.x, clip.max.y];
    let at = |a: egui::Pos2, b: egui::Pos2, t: f32| a + (b - a) * t;
    let handle = crate::tools::selection::HANDLE_PX;

    for (i, g) in state.perspective.grids.iter().enumerate() {
        if !g.visible {
            continue;
        }
        let active = i == state.perspective.active;
        let space = state.grid_space(g, frame);
        let corners = g.doc_corners(&space);
        if !g.kind.is_plane() {
            draw_guide(state, painter, xf, clip, g, &space, corners, active, editing);
            continue;
        }
        let Some(plane) = Plane::new(corners) else {
            continue;
        };
        // Inactive grids recede while one is being edited, and — while strokes
        // snap — so do the ones whose magnet is off, so the guides they snap
        // to are the ones that stand out.
        let fade = if (editing && !active) || (!editing && state.perspective.snap && !g.magnet) {
            0.45
        } else {
            1.0
        };
        let alpha = (g.opacity.clamp(0.0, 1.0) * fade * 255.0) as u8;
        let tint = |a: u8| theme::premul(g.color[0], g.color[1], g.color[2], a);
        let color = tint(alpha);
        let weight = g.weight.max(0.25);
        let thin = Stroke::new(weight, color);
        let faint = Stroke::new(weight * 0.8, tint(alpha / 3));
        let major = |k: i32| g.major_every > 1 && k.rem_euclid(g.major_every as i32) == 0;
        let heavy = Stroke::new(weight + 0.8, color);
        let heavy_faint = Stroke::new(weight * 0.8 + 0.6, tint(alpha / 2));
        // A grid that covers the canvas is, out of the Grid tool, only its
        // lines: its quad is something to take hold of, so it shows while
        // editing, when the lines step back behind it.
        let fill = g.fill_canvas && !g.kind.rigid() && !g.is_wall();
        let bare = fill && !editing;
        let (fill_line, fill_major) = if bare { (thin, heavy) } else { (faint, heavy_faint) };
        // Which way a fan's first ray points: along the horizon, so the
        // level and the vertical are among its rays.
        let fan_base = plane.horizon().map_or([1.0, 0.0], |hz| {
            let (a, b) = (to_screen(hz.p), to_screen([hz.p[0] + hz.d[0] * 100.0, hz.p[1] + hz.d[1] * 100.0]));
            [b.x - a.x, b.y - a.y]
        });
        // Rays evenly all the way round `v`, out to the canvas edge, fading
        // in where they crowd together at the point.
        let draw_fan = |v: egui::Pos2, line: Stroke, line_major: Stroke| {
            for (i, a, b) in fan([v.x, v.y], fan_base, g.fan_rays, lo, hi) {
                let s = if major(i as i32) { line_major } else { line };
                let (a, b) = (pos(a), pos(b));
                let u = (b - v).normalized();
                for (r0, r1, k) in fade_pieces((a - v).length(), (b - v).length(), g.fan_rays) {
                    painter.line_segment([v + u * r0, v + u * r1], Stroke::new(s.width, s.color.gamma_multiply(k)));
                }
            }
        };

        // Where the keys either side put it: a dashed outline and the key's
        // frame, so a tween can be seen coming.
        if editing && active && state.perspective.ghosts {
            let (prev, next) = g.neighbour_keys(frame);
            for k in [prev, next].into_iter().flatten() {
                let s = state.grid_space(g, k.frame);
                let mut ring: Vec<egui::Pos2> =
                    k.pose.corners.iter().map(|&n| to_screen(s.to_doc(n))).collect();
                ring.push(ring[0]);
                painter.extend(egui::Shape::dashed_line(
                    &ring,
                    Stroke::new(1.0, tint(alpha / 2)),
                    6.0,
                    4.0,
                ));
                painter.text(
                    ring[0] + egui::vec2(-4.0, -4.0),
                    egui::Align2::RIGHT_BOTTOM,
                    format!("{}", k.frame),
                    egui::FontId::proportional(10.5),
                    tint(alpha.max(120)),
                );
            }
        }

        let quad: Vec<egui::Pos2> = corners.iter().map(|&c| to_screen(c)).collect();
        if g.kind.rigid() {
            // A flat or isometric grid covers the canvas; its quad is just
            // the home cell, outlined so there is something to take hold of.
            let gap = 6.0;
            for fam in g.families() {
                for t in tile_family(&plane, fam, &to_screen_p, lo, hi, gap) {
                    let s = if major(t.k) { heavy } else { thin };
                    painter.line_segment([pos(t.a), pos(t.b)], s);
                }
            }
            painter.add(egui::Shape::closed_line(quad.clone(), Stroke::new(weight + 1.0, color)));
        } else {
            let lines = plane.grid_lines(g.rows, g.cols);
            if fill {
                // A family that runs to a point fans round it; one that stays
                // parallel — the level lines of a one-point grid — is tiled
                // over the floor and the ceiling above it.
                let ceiling = g.ceiling_doc(&space).and_then(Plane::new);
                for (fam, vp) in [(Family::rows(g.rows), plane.vp_rows), (Family::cols(g.cols), plane.vp_cols)] {
                    match vp {
                        Vp::Point(v) => draw_fan(to_screen(v), fill_line, fill_major),
                        Vp::Dir(_) => {
                            for p in std::iter::once(&plane).chain(&ceiling) {
                                for t in tile_family(p, fam, &to_screen_p, lo, hi, 4.0) {
                                    let s = if major(t.k) { fill_major } else { fill_line };
                                    painter.line_segment([pos(t.a), pos(t.b)], s);
                                }
                            }
                        }
                    }
                }
            } else if g.infinite {
                // The whole floor, out to the horizon and the canvas edge,
                // under the quad's own lines.
                for fam in [Family::rows(g.rows), Family::cols(g.cols)] {
                    for t in tile_family(&plane, fam, &to_screen_p, lo, hi, 4.0) {
                        let s = if major(t.k) { heavy_faint } else { faint };
                        painter.line_segment([pos(t.a), pos(t.b)], s);
                    }
                }
            } else if g.extend {
                // Carry each line out to its vanishing point — and no
                // further, so the rays converge rather than crossing — or to
                // the canvas edge when it has none.
                let vp_screen = |vp: Vp| match vp {
                    Vp::Point(p) => Some(to_screen(p)),
                    Vp::Dir(_) => None,
                };
                for &(a, b, vp, _) in &lines {
                    let (sa, sb) = (to_screen(a), to_screen(b));
                    let Some((mut t0, mut t1)) = clip_line([sa.x, sa.y], [sb.x, sb.y], lo, hi)
                    else {
                        continue;
                    };
                    if let Some(v) = vp_screen(vp) {
                        let d = sb - sa;
                        let dd = d.length_sq();
                        if dd > 1e-6 {
                            let tv = (v - sa).dot(d) / dd;
                            if tv > 1.0 {
                                t1 = t1.min(tv);
                            } else if tv < 0.0 {
                                t0 = t0.max(tv);
                            }
                        }
                    }
                    if t0 < 0.0 {
                        painter.line_segment([at(sa, sb, t0), sa], faint);
                    }
                    if t1 > 1.0 {
                        painter.line_segment([sb, at(sa, sb, t1)], faint);
                    }
                }
            }
            if !bare {
                if g.diagonals {
                    for fam in [Family::diag(g.rows, g.cols), Family::anti_diag(g.rows, g.cols)] {
                        for (_, a, b) in plane.quad_family(fam) {
                            painter.line_segment([to_screen(a), to_screen(b)], faint);
                        }
                    }
                }
                for &(a, b, _, k) in &lines {
                    let s = if major(k as i32) { heavy } else { thin };
                    painter.line_segment([to_screen(a), to_screen(b)], s);
                }
                if g.centre_lines {
                    for (a, b) in [((0.5, 0.0), (0.5, 1.0)), ((0.0, 0.5), (1.0, 0.5))] {
                        let ends = [to_screen(plane.h.map(a.0, a.1)), to_screen(plane.h.map(b.0, b.1))];
                        painter.extend(egui::Shape::dashed_line(&ends, heavy, 8.0, 5.0));
                    }
                }
                painter.add(egui::Shape::closed_line(quad.clone(), Stroke::new(weight + 1.0, color)));
            }
        }

        let vp_screen = |vp: Vp| match vp {
            Vp::Point(p) => Some(to_screen(p)),
            Vp::Dir(_) => None,
        };
        let horizon = plane.horizon().filter(|_| g.horizon && !g.kind.rigid());
        if let Some(hz) = horizon {
            let a = to_screen(hz.p);
            // A second point a good way along, in document space: one pixel
            // apart, the direction would be at the mercy of rounding once the
            // view is zoomed in.
            let b = to_screen([hz.p[0] + hz.d[0] * 100.0, hz.p[1] + hz.d[1] * 100.0]);
            if let Some((t0, t1)) = clip_line([a.x, a.y], [b.x, b.y], lo, hi) {
                let line = Stroke::new(weight + 0.5, color);
                painter.line_segment([at(a, b, t0), at(a, b, t1)], line);
            }
            for v in [plane.vp_rows, plane.vp_cols].into_iter().filter_map(vp_screen) {
                if clip.contains(v) && !bare {
                    painter.circle_filled(v, 3.5, color);
                    painter.circle_stroke(v, 3.5, Stroke::new(1.0, Color32::from_black_alpha(160)));
                }
            }
        }

        // The extra vanishing points: their rays under everything they
        // mark, then a diamond each — round is taken by the plane's own.
        let extras = g.extra_doc(&space);
        let ray = Stroke::new(weight * 0.8, tint(alpha / 2));
        for (v, &at) in g.extra_vps.iter().zip(&extras) {
            if !v.rays {
                continue;
            }
            if fill {
                draw_fan(to_screen(at), ray, Stroke::new(ray.width + 0.6, ray.color));
            } else {
                for (a, b) in vp_rays(&corners, at, g.rows.max(g.cols)) {
                    painter.line_segment([to_screen(a), to_screen(b)], ray);
                }
            }
        }
        let handles = editing && active && !g.locked && !g.is_wall();
        for (k, &at) in extras.iter().enumerate() {
            let v = to_screen(at);
            if !clip.contains(v) || !(g.horizon || handles) || bare {
                continue;
            }
            let r = if handles { handle * 1.4 } else { 4.5 };
            let diamond = vec![
                v + egui::vec2(0.0, -r),
                v + egui::vec2(r, 0.0),
                v + egui::vec2(0.0, r),
                v + egui::vec2(-r, 0.0),
            ];
            let (fill, edge) = if handles {
                (Color32::WHITE, Color32::from_black_alpha(200))
            } else {
                (color, Color32::from_black_alpha(160))
            };
            painter.add(egui::Shape::convex_polygon(diamond, fill, Stroke::new(1.0, edge)));
            if handles {
                painter.circle_filled(v, 2.0, color);
                // Numbered after the plane's own two, as the panel lists them.
                painter.text(
                    v + egui::vec2(r + 3.0, -r),
                    egui::Align2::LEFT_BOTTOM,
                    format!("{}", k + 3),
                    egui::FontId::proportional(11.0),
                    Color32::WHITE,
                );
            }
        }

        if editing && active {
            let r = handle;
            for (k, &c) in quad.iter().enumerate() {
                let rect = egui::Rect::from_center_size(c, egui::vec2(r * 2.0, r * 2.0));
                // A wall's base belongs to its floor: only its top corners
                // take hold.
                let held = g.locked || (g.is_wall() && k >= 2);
                if held {
                    painter.rect_stroke(rect, 1.0, Stroke::new(1.0, color));
                } else {
                    painter.rect_filled(rect, 1.0, Color32::WHITE);
                    painter.rect_stroke(rect, 1.0, Stroke::new(1.0, Color32::from_black_alpha(200)));
                }
            }
            if handles && !g.kind.rigid() {
                // Vanishing-point handles: round, to tell them from the
                // corners. Sized to the 1.5x tolerance `grab_at` gives them.
                for v in [plane.vp_rows, plane.vp_cols].into_iter().filter_map(vp_screen) {
                    if clip.contains(v) {
                        painter.circle_filled(v, r * 1.3, Color32::WHITE);
                        painter.circle_stroke(v, r * 1.3, Stroke::new(1.0, Color32::from_black_alpha(200)));
                        painter.circle_filled(v, 2.0, color);
                    }
                }
                // The eye level: a tick where it turns, and a knob either
                // side to turn it by.
                if let Some(hz) = horizon {
                    let tol = r / state.view_scale.max(1e-6);
                    let p = to_screen(hz.p);
                    let n = egui::vec2(-hz.d[1], hz.d[0]) * 5.0;
                    painter.line_segment([p - n, p + n], Stroke::new(2.0, Color32::WHITE));
                    for k in tilt_knobs(hz, tol) {
                        let k = to_screen(k);
                        if clip.contains(k) {
                            painter.circle_filled(k, r, color);
                            painter.circle_stroke(k, r, Stroke::new(1.5, Color32::WHITE));
                        }
                    }
                }
            }
        }
    }
}

/// A guide that isn't a plane — a ruler, parallel lines, a vanishing point,
/// an ellipse, a pan or a fisheye — and, on the active one in the Grid tool,
/// its handles.
#[allow(clippy::too_many_arguments)]
fn draw_guide(
    state: &AppState,
    painter: &egui::Painter,
    xf: &Xform,
    clip: Rect,
    g: &crate::tools::perspective::PerspectiveGrid,
    space: &crate::tools::perspective::Space,
    c: [[f32; 2]; 4],
    active: bool,
    editing: bool,
) {
    use crate::tools::guides::{self, SnapCurve};
    use crate::tools::perspective::{clip_line, fade_pieces, fan, GridKind};

    // Recede as a plane would: see `draw_perspective_grids`.
    let fade = if (editing && !active) || (!editing && state.perspective.snap && !g.magnet) {
        0.45
    } else {
        1.0
    };
    let alpha = (g.opacity.clamp(0.0, 1.0) * fade * 255.0) as u8;
    let tint = |a: u8| theme::premul(g.color[0], g.color[1], g.color[2], a);
    let color = tint(alpha);
    let weight = g.weight.max(0.25);
    let main = Stroke::new(weight + 0.5, color);
    let thin = Stroke::new(weight, tint(alpha / 2));
    let faint = Stroke::new(weight * 0.8, tint(alpha / 3));
    let to_screen = |p: [f32; 2]| xf.doc_to_screen(p[0], p[1]);
    let pos = |p: [f32; 2]| egui::pos2(p[0], p[1]);
    let (lo, hi) = ([clip.min.x, clip.min.y], [clip.max.x, clip.max.y]);
    // The whole line through screen points `a` and `b`, out to the canvas.
    let across = |a: egui::Pos2, b: egui::Pos2, s: Stroke| {
        if (b - a).length() < 1e-3 {
            return;
        }
        if let Some((t0, t1)) = clip_line([a.x, a.y], [b.x, b.y], lo, hi) {
            painter.line_segment([a + (b - a) * t0, a + (b - a) * t1], s);
        }
    };
    let closed = |pts: Vec<egui::Pos2>, s: Stroke| {
        if pts.len() > 2 {
            painter.add(egui::Shape::closed_line(pts, s));
        }
    };
    let handles = editing && active;
    let mut knobs: Vec<egui::Pos2> = Vec::new();
    let mut round_knob = None;
    // A pan's curve-shape handle: a diamond, to tell it from the points.
    let mut bend_knob = None;
    match g.kind {
        GridKind::Ruler => {
            let (a, b) = (to_screen(c[0]), to_screen(c[1]));
            if g.infinite_ruler {
                across(a, b, thin);
            }
            painter.line_segment([a, b], main);
            // Ticked across at each end, so it reads as an edge with ends.
            let n = (b - a).normalized().rot90() * 5.0;
            for e in [a, b] {
                painter.line_segment([e - n, e + n], main);
            }
            // Its divisions, and their parts smaller — along the whole line
            // when it is infinite. Too close together to tell apart, the
            // parts go, then the divisions.
            let span = if g.infinite_ruler {
                clip_line([a.x, a.y], [b.x, b.y], lo, hi)
            } else {
                Some((0.0, 1.0))
            };
            let px = (b - a).length();
            let parts = g.subdivisions.max(1);
            let parts = if px / (g.divisions.max(1) * parts) as f32 >= 4.0 { parts } else { 1 };
            if let Some((t0, t1)) = span.filter(|_| px / g.divisions.max(1) as f32 >= 4.0) {
                for (t, major) in guides::ruler_ticks(g.divisions, parts, t0, t1, 2000) {
                    let e = a + (b - a) * t;
                    let (k, s) = if major { (0.7, main) } else { (0.4, thin) };
                    painter.line_segment([e - n * k, e + n * k], s);
                }
            }
            knobs = vec![a, b];
        }
        GridKind::Parallel => {
            let (a, b) = (c[0], c[1]);
            let d = [b[0] - a[0], b[1] - a[1]];
            let l = d[0].hypot(d[1]);
            if l > 1e-6 {
                let dir = [d[0] / l, d[1] / l];
                let n = [-dir[1], dir[0]];
                // `rows` lines to a frame height, as the frame is posed.
                let o = space.to_doc([0.0, 0.0]);
                let up = space.to_doc([0.0, 1.0]);
                let gap = (up[0] - o[0]).hypot(up[1] - o[1]) / g.rows.max(1) as f32;
                let reach: Vec<f32> = [clip.min, clip.right_top(), clip.max, clip.left_bottom()]
                    .iter()
                    .map(|&q| {
                        let (x, y) = xf.screen_to_doc(q);
                        ((x - a[0]) * n[0] + (y - a[1]) * n[1]) / gap
                    })
                    .collect();
                let k0 = reach.iter().copied().fold(f32::INFINITY, f32::min).floor() as i64;
                let k1 = reach.iter().copied().fold(f32::NEG_INFINITY, f32::max).ceil() as i64;
                if k1 - k0 <= 600 {
                    for k in k0..=k1 {
                        let p = [a[0] + n[0] * gap * k as f32, a[1] + n[1] * gap * k as f32];
                        let q = [p[0] + dir[0] * 100.0, p[1] + dir[1] * 100.0];
                        across(to_screen(p), to_screen(q), if k == 0 { thin } else { faint });
                    }
                }
            }
            painter.line_segment([to_screen(a), to_screen(b)], main);
            knobs = vec![to_screen(a), to_screen(b)];
        }
        GridKind::Point => {
            let v = guides::point_vp(&c).map(to_screen);
            if let Some(vs) = v {
                // Rays all the way round, fading in where they crowd.
                for (_, a, b) in fan([vs.x, vs.y], [1.0, 0.0], g.fan_rays, lo, hi) {
                    let (a, b) = (pos(a), pos(b));
                    let u = (b - vs).normalized();
                    for (r0, r1, k) in fade_pieces((a - vs).length(), (b - vs).length(), g.fan_rays) {
                        painter.line_segment([vs + u * r0, vs + u * r1], Stroke::new(faint.width, faint.color.gamma_multiply(k)));
                    }
                }
            }
            // The helper lines, solid, carried on to the point while editing.
            for (far, near) in [(3, 0), (2, 1)] {
                let (fs, ns) = (to_screen(c[far]), to_screen(c[near]));
                painter.line_segment([fs, ns], main);
                if let (true, Some(vs)) = (handles, v) {
                    painter.extend(egui::Shape::dashed_line(&[ns, vs], thin, 4.0, 3.0));
                }
            }
            if let Some(vs) = v.filter(|v| clip.contains(*v)) {
                painter.circle_filled(vs, 4.0, color);
                painter.circle_stroke(vs, 4.0, Stroke::new(1.0, Color32::from_black_alpha(160)));
            }
            knobs = c.iter().map(|&p| to_screen(p)).collect();
            round_knob = v;
        }
        GridKind::Ellipse => {
            let Some(SnapCurve::Conic { h, .. }) = guides::ellipse(&c) else {
                return;
            };
            let ring = |r: f32| -> Vec<egui::Pos2> {
                SnapCurve::Conic { h, r }.conic_points().into_iter().map(to_screen).collect()
            };
            if g.rings {
                for r in [0.125, 0.25, 0.375] {
                    closed(ring(r), faint);
                }
            }
            if g.centre_lines {
                for (u0, v0, u1, v1) in [(0.5, 0.0, 0.5, 1.0), (0.0, 0.5, 1.0, 0.5)] {
                    painter.line_segment([to_screen(h.map(u0, v0)), to_screen(h.map(u1, v1))], thin);
                }
            }
            closed(ring(0.5), main);
            if handles {
                closed(c.iter().map(|&p| to_screen(p)).collect(), faint);
            }
            knobs = c.iter().map(|&p| to_screen(p)).collect();
        }
        GridKind::PanHorizontal | GridKind::PanVertical | GridKind::PanLoop | GridKind::Fisheye => {
            let Some(f) = guides::Frame::of(&c) else {
                return;
            };
            let (dlo, dhi) = doc_bounds(xf, clip);
            // How far `q` lies from the centre point along unit `v`, and the
            // point `k` along `v` from `p`.
            let along = |q: [f32; 2], v: [f32; 2]| (q[0] - f.o[0]) * v[0] + (q[1] - f.o[1]) * v[1];
            let step = |p: [f32; 2], v: [f32; 2], k: f32| [p[0] + v[0] * k, p[1] + v[1] * k];
            let poly = |curve: SnapCurve, s: Stroke| {
                for run in curve.bend_points(dlo, dhi) {
                    painter.add(egui::Shape::line(run.into_iter().map(to_screen).collect(), s));
                }
            };
            // The horizon, right across: what turns the guide.
            across(to_screen(f.o), to_screen(f.at(100.0, 0.0)), main);
            if let Some(ax) = guides::pan_axis(g.kind, &f) {
                let rows = g.rows.max(1) as i32;
                let gap = ax.reach / rows as f32;
                let wave = |shift: f32, amp: f32| SnapCurve::Wave {
                    o: f.o,
                    u: ax.u,
                    n: ax.n,
                    a: ax.a,
                    shift,
                    amp,
                    bend: g.bend,
                    span: ax.span,
                };
                // Out to where the canvas ends, at the box's spacing: the
                // arches through the side points firm inside the box and
                // faint past it, the depth curves through the centre point
                // faint, inside it only.
                let corners_vis = [dlo, [dhi[0], dlo[1]], dhi, [dlo[0], dhi[1]]];
                let reach = corners_vis.iter().map(|&q| along(q, ax.n).abs()).fold(0.0f32, f32::max);
                let on_screen = (to_screen(f.o) - to_screen(step(f.o, ax.n, gap))).length();
                let k_max = if on_screen >= 3.0 { ((reach / gap).ceil() as i32).min(400) } else { rows };
                for k in 1..=k_max {
                    let amp = gap * k as f32;
                    for sign in [-1.0, 1.0] {
                        poly(wave(0.0, sign * amp), if k <= rows { thin } else { faint });
                        if k <= rows {
                            poly(wave(1.0, sign * amp), faint);
                        }
                    }
                }
                // Straight across the pan at each side point and the centre:
                // the quarter turns. A 360° pan's box ends are where it
                // loops, dashed.
                let xs: Vec<f32> = corners_vis.iter().map(|&q| along(q, ax.u)).collect();
                let (x0, x1) = (
                    xs.iter().copied().fold(f32::INFINITY, f32::min) / ax.a,
                    xs.iter().copied().fold(f32::NEG_INFINITY, f32::max) / ax.a,
                );
                let (j0, j1) = if ax.span.is_finite() {
                    (-1, 1)
                } else {
                    ((x0.floor() as i64).max(-400), (x1.ceil() as i64).min(400))
                };
                for j in j0..=j1 {
                    let p = step(f.o, ax.u, ax.a * j as f32);
                    let (a, b) = (to_screen(p), to_screen(step(p, ax.straight, 100.0)));
                    if !ax.span.is_finite() && j.rem_euclid(4) == 2 {
                        if let Some((t0, t1)) = clip_line([a.x, a.y], [b.x, b.y], lo, hi) {
                            painter.extend(egui::Shape::dashed_line(&[a + (b - a) * t0, a + (b - a) * t1], main, 8.0, 5.0));
                        }
                    } else if j != 0 || g.kind != GridKind::PanVertical {
                        across(a, b, faint);
                    }
                }
            } else {
                // A fisheye: its rim, the 180° ellipse through all four side
                // points; arcs each way inside it; the vertical through the
                // centre; and depth lines straight out from it.
                let rows = g.rows.max(1);
                let arc = |across: bool, apex: f32| {
                    if across {
                        SnapCurve::Arc { o: f.o, u: f.u, n: f.n, a: f.w, b: f.h, apex }
                    } else {
                        SnapCurve::Arc { o: f.o, u: f.n, n: f.u, a: f.h, b: f.w, apex }
                    }
                };
                let vs = to_screen(f.o);
                let n = g.fan_rays.max(4);
                for i in 0..n {
                    let th = std::f32::consts::TAU * i as f32 / n as f32;
                    let rim = to_screen(f.at(f.w * th.cos(), f.h * th.sin()));
                    let u = (rim - vs).normalized();
                    for (r0, r1, k) in fade_pieces(0.0, (rim - vs).length(), n) {
                        painter.line_segment([vs + u * r0, vs + u * r1], Stroke::new(faint.width, faint.color.gamma_multiply(k)));
                    }
                }
                for k in 1..rows {
                    let apex = k as f32 / rows as f32;
                    for sign in [-1.0, 1.0] {
                        poly(arc(true, sign * apex), thin);
                        poly(arc(false, sign * apex), thin);
                    }
                }
                painter.line_segment([to_screen(f.at(0.0, -f.h)), to_screen(f.at(0.0, f.h))], thin);
                for apex in [-1.0, 1.0] {
                    poly(arc(true, apex), main);
                }
            }
            let points: Vec<egui::Pos2> =
                guides::side_points(g.kind, &c).iter().map(|&(p, _)| to_screen(p)).collect();
            if handles {
                closed(c.iter().map(|&p| to_screen(p)).collect(), faint);
                knobs = points;
                bend_knob = guides::bend_handle(g.kind, g.bend, &c).map(to_screen);
            } else {
                for p in points.into_iter().chain([to_screen(f.o)]).filter(|p| clip.contains(*p)) {
                    painter.circle_filled(p, 3.5, color);
                    painter.circle_stroke(p, 3.5, Stroke::new(1.0, Color32::from_black_alpha(160)));
                }
            }
            round_knob = Some(to_screen(f.o));
        }
        GridKind::Perspective | GridKind::Flat | GridKind::Isometric => {}
    }
    if !handles {
        return;
    }
    let r = crate::tools::selection::HANDLE_PX;
    for k in knobs {
        let rect = egui::Rect::from_center_size(k, egui::vec2(r * 2.0, r * 2.0));
        if g.locked {
            painter.rect_stroke(rect, 1.0, Stroke::new(1.0, color));
        } else {
            painter.rect_filled(rect, 1.0, Color32::WHITE);
            painter.rect_stroke(rect, 1.0, Stroke::new(1.0, Color32::from_black_alpha(200)));
        }
    }
    if let Some(v) = round_knob.filter(|_| !g.locked) {
        painter.circle_filled(v, r * 1.3, Color32::WHITE);
        painter.circle_stroke(v, r * 1.3, Stroke::new(1.0, Color32::from_black_alpha(200)));
        painter.circle_filled(v, 2.0, color);
    }
    if let Some(v) = bend_knob.filter(|_| !g.locked) {
        let d = r * 1.4;
        let diamond = vec![v + egui::vec2(0.0, -d), v + egui::vec2(d, 0.0), v + egui::vec2(0.0, d), v + egui::vec2(-d, 0.0)];
        painter.add(egui::Shape::convex_polygon(diamond, Color32::WHITE, Stroke::new(1.0, Color32::from_black_alpha(200))));
        painter.circle_filled(v, 2.0, color);
    }
}

/// While a stroke would snap, faint dashed lines from the cursor along every
/// way it could go: through it to each vanishing point, right across the
/// canvas for a family that stays parallel, or along a curved guide's curve.
fn draw_cursor_guides(
    state: &AppState,
    painter: &egui::Painter,
    xf: &Xform,
    clip: Rect,
    cursor: egui::Pos2,
    drawing: bool,
) {
    let (x, y) = xf.screen_to_doc(cursor);
    for (c, bright) in cursor_guide_curves(state, [x, y], drawing) {
        if bright {
            draw_snap_curve(state, painter, xf, clip, &c, 230, 2.0);
        } else {
            draw_snap_curve(state, painter, xf, clip, &c, 150, 1.0);
        }
    }
}

/// The curves the cursor guides show, each with whether it is the bright
/// one. Before a stroke: every way it could go from the cursor, and — bright
/// — a ruler or an ellipse close enough for a press to take. While a stroke
/// is drawn (`drawing`): every way it could have gone, pinned where it
/// started so none of them vanish or wander, all alike — the way it took is
/// not singled out.
fn cursor_guide_curves(
    state: &AppState,
    cursor: [f32; 2],
    drawing: bool,
) -> Vec<(crate::tools::guides::Candidate, bool)> {
    use crate::tools::guides;

    let at = if drawing {
        match state.snap_start() {
            Some(start) => start,
            None => return Vec::new(),
        }
    } else {
        cursor
    };
    let cands = state.snap_candidates(at);
    let mut out: Vec<_> = cands.iter().filter(|c| !c.fixed).map(|&c| (c, false)).collect();
    if !drawing {
        let tol = crate::app::SNAP_CAPTURE_PX / state.view_scale.max(1e-6);
        out.extend(guides::nearest_fixed(&cands, at, tol).map(|c| (c, true)));
    }
    out
}

/// One of the curves a stroke can keep to, dashed in its guide's colour: a
/// line across the canvas (stopping at its vanishing point), a ruler's
/// segment, an ellipse's ring, or a pan's or a fisheye's curve.
fn draw_snap_curve(
    state: &AppState,
    painter: &egui::Painter,
    xf: &Xform,
    clip: Rect,
    c: &crate::tools::guides::Candidate,
    alpha: u8,
    width: f32,
) {
    use crate::tools::guides::SnapCurve;
    use crate::tools::perspective::clip_line;

    let rgb = state.perspective.grids.get(c.grid).map_or([255, 255, 255], |g| g.color);
    let stroke = Stroke::new(width, theme::premul(rgb[0], rgb[1], rgb[2], alpha));
    let to_screen = |p: [f32; 2]| xf.doc_to_screen(p[0], p[1]);
    let (lo, hi) = ([clip.min.x, clip.min.y], [clip.max.x, clip.max.y]);
    match c.curve {
        SnapCurve::Line { origin, dir, vp } => {
            let a = to_screen(origin);
            let b = match vp {
                Some(v) => to_screen(v),
                None => to_screen([origin[0] + dir[0] * 100.0, origin[1] + dir[1] * 100.0]),
            };
            if (b - a).length() < 1.0 {
                return;
            }
            let Some((t0, mut t1)) = clip_line([a.x, a.y], [b.x, b.y], lo, hi) else {
                return;
            };
            // Past its vanishing point a line means nothing.
            if vp.is_some() {
                t1 = t1.min(1.0);
            }
            if t1 > t0 {
                let ends = [a + (b - a) * t0, a + (b - a) * t1];
                painter.extend(egui::Shape::dashed_line(&ends, stroke, 6.0, 4.0));
            }
        }
        SnapCurve::Segment { a, b } => {
            painter.extend(egui::Shape::dashed_line(&[to_screen(a), to_screen(b)], stroke, 6.0, 4.0));
        }
        SnapCurve::Conic { .. } => {
            let mut pts: Vec<egui::Pos2> = c.curve.conic_points().into_iter().map(to_screen).collect();
            if let Some(&first) = pts.first() {
                pts.push(first);
                painter.extend(egui::Shape::dashed_line(&pts, stroke, 6.0, 4.0));
            }
        }
        SnapCurve::Wave { .. } | SnapCurve::Arc { .. } => {
            let (lo, hi) = doc_bounds(xf, clip);
            for run in c.curve.bend_points(lo, hi) {
                let pts: Vec<egui::Pos2> = run.into_iter().map(to_screen).collect();
                painter.extend(egui::Shape::dashed_line(&pts, stroke, 6.0, 4.0));
            }
        }
    }
}

/// The document-space box round what screen rect `clip` shows, however the
/// view is turned.
fn doc_bounds(xf: &Xform, clip: Rect) -> ([f32; 2], [f32; 2]) {
    let mut lo = [f32::INFINITY; 2];
    let mut hi = [f32::NEG_INFINITY; 2];
    for q in [clip.min, clip.right_top(), clip.max, clip.left_bottom()] {
        let (x, y) = xf.screen_to_doc(q);
        lo = [lo[0].min(x), lo[1].min(y)];
        hi = [hi[0].max(x), hi[1].max(y)];
    }
    (lo, hi)
}

/// Fill everything *outside* the convex quad `inner` (TL, TR, BR, BL) with
/// `color`, by triangulating the ring between it and a much larger outer quad.
///
/// The outer quad is built in the *inner quad's own frame*, not axis-aligned:
/// the ring is only well formed while corner `i` of the outer quad stays
/// angularly beside corner `i` of the inner one, and an axis-aligned outer
/// loses that pairing once the camera rolls past ~45°, folding the ring
/// segments into bowties that paint as dark diagonal bands. Sizing it along
/// the inner quad's axes keeps the pairing exact at every roll angle.
///
/// It is inflated past the clip rect, so the ring always properly contains
/// `inner` — however the camera is rotated, zoomed, or pushed off screen. The
/// painter's own clip trims the excess, and because it is one ring (not four
/// overlapping slabs) the corners don't double-darken.
fn fill_outside_quad(painter: &egui::Painter, clip: Rect, inner: [egui::Pos2; 4], color: Color32) {
    use egui::epaint::{Vertex, WHITE_UV};

    let center =
        ((inner[0].to_vec2() + inner[1].to_vec2() + inner[2].to_vec2() + inner[3].to_vec2()) / 4.0)
            .to_pos2();
    let (ax, ay) = (inner[1] - inner[0], inner[3] - inner[0]);
    let (lx, ly) = (ax.length(), ay.length());
    // A degenerate quad (zero-sized cell) has no axes to borrow; fall back to
    // screen axes, where any pairing is as good as any other.
    let (u, v) = if lx > 1e-3 && ly > 1e-3 {
        (ax / lx, ay / ly)
    } else {
        (Vec2::X, Vec2::Y)
    };

    // Extent along those axes of everything the ring must cover.
    let (mut min_u, mut max_u) = (f32::MAX, f32::MIN);
    let (mut min_v, mut max_v) = (f32::MAX, f32::MIN);
    for p in [
        clip.left_top(),
        clip.right_top(),
        clip.right_bottom(),
        clip.left_bottom(),
    ]
    .iter()
    .chain(inner.iter())
    {
        let d = *p - center;
        let (a, b) = (d.dot(u), d.dot(v));
        min_u = min_u.min(a);
        max_u = max_u.max(a);
        min_v = min_v.min(b);
        max_v = max_v.max(b);
    }
    let pad = clip.width() + clip.height() + 64.0;
    let (min_u, max_u) = (min_u - pad, max_u + pad);
    let (min_v, max_v) = (min_v - pad, max_v + pad);
    // Same corner order as `inner`: (−u,−v), (+u,−v), (+u,+v), (−u,+v).
    let c = |a: f32, b: f32| center + u * a + v * b;
    let outer = [
        c(min_u, min_v),
        c(max_u, min_v),
        c(max_u, max_v),
        c(min_u, max_v),
    ];

    let mut mesh = egui::Mesh::default();
    for p in outer.iter().chain(inner.iter()) {
        mesh.vertices.push(Vertex {
            pos: *p,
            uv: WHITE_UV,
            color,
        });
    }
    for i in 0..4u32 {
        let (a, b) = (i, (i + 1) % 4);
        // outer[a] outer[b] inner[b] / outer[a] inner[b] inner[a]
        mesh.indices
            .extend_from_slice(&[a, b, b + 4, a, b + 4, a + 4]);
    }
    painter.add(egui::Shape::mesh(mesh));
}

/// Canvas view transform: fit-to-window base scale combined with the user's
/// zoom / pan / rotation. Shared by rendering and input so they stay in sync.
#[derive(Clone, Copy)]
struct Xform {
    center: egui::Pos2,
    pan: Vec2,
    scale: f32,
    /// Mirror signs (±1), applied *before* the rotation. Kept out of `scale`
    /// deliberately: `scale` is clamped positive and is republished as
    /// `view_scale`, which sizes the brush — a negative there would be clamped
    /// away in one place and taken literally in another.
    fx: f32,
    fy: f32,
    rot_sin: f32,
    rot_cos: f32,
    dcx: f32,
    dcy: f32,
    cw: f32,
    ch: f32,
}

impl Xform {
    fn new(state: &AppState, rect: Rect) -> Self {
        let cw = state.project.width as f32;
        let ch = state.project.height as f32;
        let base = (rect.width() / cw).min(rect.height() / ch);
        // "Look through camera" is not a second render path: locking the view
        // to the camera collapses into this same (scale, rot, pan) triple,
        // because the camera is a similarity transform like the view is. That
        // keeps `screen_to_doc` an exact inverse, so drawing still works while
        // locked.
        let (scale, rotation, pan) = if state.camera_look_through {
            let cam = state.look_through_camera();
            // What fills the view is the camera's frame — the canvas's size
            // unless the camera has its own.
            let (ow, oh) = state.project.output_size();
            let fit = (rect.width() / ow as f32).min(rect.height() / oh as f32);
            let s = (fit * cam.zoom).max(1e-6);
            let (sn, cs) = (-cam.rot).sin_cos();
            let pan = Vec2::new(
                -(cam.tx * cs - cam.ty * sn) * s,
                -(cam.tx * sn + cam.ty * cs) * s,
            );
            // A flipped view mirrors about the camera's centre, the middle
            // of the screen here, as it does about the screen's own outside
            // the camera (`AppState::flip_view`).
            let pan = AppState::mirror_pan(pan, -cam.rot, (state.view.flip_x, state.view.flip_y));
            (s, -cam.rot, pan)
        } else {
            (
                (base * state.view.zoom).max(1e-6),
                state.view.rotation,
                state.view.pan,
            )
        };
        let sign = |on: bool| if on { -1.0 } else { 1.0 };
        Self::from_parts(
            rect.center(),
            pan,
            scale,
            sign(state.view.flip_x),
            sign(state.view.flip_y),
            rotation,
            cw,
            ch,
        )
    }

    /// The maths half of [`Xform::new`], without an `AppState` — so the
    /// screen/doc round trip can be unit-tested across flips and rotations.
    // The argument list *is* the transform: bundling it into a struct would
    // just be `Xform` with extra steps.
    #[allow(clippy::too_many_arguments)]
    fn from_parts(
        center: egui::Pos2,
        pan: Vec2,
        scale: f32,
        fx: f32,
        fy: f32,
        rotation: f32,
        cw: f32,
        ch: f32,
    ) -> Self {
        let (rot_sin, rot_cos) = rotation.sin_cos();
        Self {
            center,
            pan,
            scale,
            fx,
            fy,
            rot_sin,
            rot_cos,
            dcx: cw * 0.5,
            dcy: ch * 0.5,
            cw,
            ch,
        }
    }

    fn doc_to_screen(&self, x: f32, y: f32) -> egui::Pos2 {
        let ox = (x - self.dcx) * self.scale * self.fx;
        let oy = (y - self.dcy) * self.scale * self.fy;
        let rx = ox * self.rot_cos - oy * self.rot_sin;
        let ry = ox * self.rot_sin + oy * self.rot_cos;
        self.center + self.pan + Vec2::new(rx, ry)
    }

    /// A screen-space drag delta expressed in document pixels — the rotation,
    /// mirror and scale part of `screen_to_doc`, without the translation.
    fn screen_delta_to_doc(&self, d: Vec2) -> (f32, f32) {
        (
            (d.x * self.rot_cos + d.y * self.rot_sin) / (self.scale * self.fx),
            (-d.x * self.rot_sin + d.y * self.rot_cos) / (self.scale * self.fy),
        )
    }

    fn screen_to_doc(&self, p: egui::Pos2) -> (f32, f32) {
        let v = p - self.center - self.pan;
        let rx = v.x * self.rot_cos + v.y * self.rot_sin;
        let ry = -v.x * self.rot_sin + v.y * self.rot_cos;
        (
            rx / (self.scale * self.fx) + self.dcx,
            ry / (self.scale * self.fy) + self.dcy,
        )
    }

    fn corners(&self) -> [egui::Pos2; 4] {
        [
            self.doc_to_screen(0.0, 0.0),
            self.doc_to_screen(self.cw, 0.0),
            self.doc_to_screen(self.cw, self.ch),
            self.doc_to_screen(0.0, self.ch),
        ]
    }
}

/// Draw artwork — a cell, ghost, group or lifted selection — as
/// `image_quad` does, but through `ui::canvas_gpu` when there is one, which
/// mixes texels in gamma space: egui's own sampler mixes them in linear
/// light, and light ink gets a bright rim wherever a screen pixel falls
/// between two texels. A texture egui hasn't made yet, or re-filled whole
/// this frame, draws as before.
fn canvas_quad(painter: &egui::Painter, state: &AppState, tex: egui::TextureId, corners: [egui::Pos2; 4], tint: Color32) {
    let gpu = state.canvas_gpu.as_ref().filter(|_| !state.fresh_full.contains(&tex));
    match gpu.and_then(|g| g.quad(painter.clip_rect(), tex, corners, tint)) {
        Some(shape) => {
            painter.add(shape);
        }
        None => image_quad(painter, tex, corners, tint),
    }
}

/// Where the canvas's artwork goes: each quad straight onto the window, as
/// ever — or, while a layer on show has a blend mode, into one art stack laid
/// on the window once the art is done, so blends mix with the art alone and
/// never with the paper (see `canvas_gpu::Stack`).
struct Art<'a> {
    painter: &'a egui::Painter,
    state: &'a AppState,
    stack: Option<std::cell::RefCell<Vec<StackItem>>>,
}

impl<'a> Art<'a> {
    fn new(painter: &'a egui::Painter, state: &'a AppState) -> Self {
        let stack = state.art_blends().then(|| std::cell::RefCell::new(Vec::new()));
        Self { painter, state, stack }
    }

    /// One drawing's texture, in `blend`.
    fn quad(&self, tex: egui::TextureId, corners: [egui::Pos2; 4], tint: Color32, blend: BlendMode) {
        match &self.stack {
            Some(items) => items.borrow_mut().push(StackItem { tex, corners, tint, blend }),
            None => canvas_quad(self.painter, self.state, tex, corners, tint),
        }
    }

    /// Lay the stack down, if there is one: as plain quads, every blend shown
    /// as Normal, when the GPU has no stack.
    fn finish(self) {
        let Some(items) = self.stack.map(std::cell::RefCell::into_inner) else {
            return;
        };
        let stacked = self.state.canvas_gpu.as_ref().and_then(|g| g.stack(self.painter.clip_rect(), &items));
        match stacked {
            Some(shape) => {
                self.painter.add(shape);
            }
            None => {
                for it in items {
                    canvas_quad(self.painter, self.state, it.tex, it.corners, it.tint);
                }
            }
        }
    }
}

/// Draw a texture onto an arbitrary (possibly rotated) quad given its 4 screen
/// corners in TL, TR, BR, BL order. `tint` multiplies the sampled texels.
fn image_quad(painter: &egui::Painter, tex: egui::TextureId, corners: [egui::Pos2; 4], tint: Color32) {
    use egui::epaint::Vertex;
    let uv = [
        egui::pos2(0.0, 0.0),
        egui::pos2(1.0, 0.0),
        egui::pos2(1.0, 1.0),
        egui::pos2(0.0, 1.0),
    ];
    let mut mesh = egui::Mesh::with_texture(tex);
    for i in 0..4 {
        mesh.vertices.push(Vertex {
            pos: corners[i],
            uv: uv[i],
            color: tint,
        });
    }
    mesh.indices.extend_from_slice(&[0, 1, 2, 0, 2, 3]);
    painter.add(egui::Shape::mesh(mesh));
}

/// Two-tone animated dashes around a closed loop of screen points — the
/// marching ants. Black and white offset by one dash, so they read over any
/// artwork.
fn marching_ants(painter: &egui::Painter, pts: &[egui::Pos2], phase: f32) {
    if pts.len() < 2 {
        return;
    }
    let mut closed = pts.to_vec();
    closed.push(pts[0]);
    painter.add(egui::Shape::dashed_line_with_offset(
        &closed,
        Stroke::new(1.6, Color32::from_black_alpha(190)),
        &[6.0],
        &[6.0],
        phase,
    ));
    painter.add(egui::Shape::dashed_line_with_offset(
        &closed,
        Stroke::new(1.6, Color32::WHITE),
        &[6.0],
        &[6.0],
        phase + 6.0,
    ));
}

/// A selection shape being drawn: a two-tone line, readable over both ink and
/// empty canvas, plus a faint chord back to the start when `closing`, so it's
/// obvious the loop seals itself.
fn gesture_path(painter: &egui::Painter, pts: &[egui::Pos2], closing: bool) {
    if pts.len() < 2 {
        return;
    }
    painter.add(egui::Shape::line(
        pts.to_vec(),
        Stroke::new(2.2, Color32::from_black_alpha(180)),
    ));
    painter.add(egui::Shape::line(pts.to_vec(), Stroke::new(1.0, Color32::WHITE)));
    if closing {
        let (first, last) = (pts[0], pts[pts.len() - 1]);
        painter.line_segment([last, first], Stroke::new(2.2, Color32::from_black_alpha(120)));
        painter.line_segment([last, first], Stroke::new(1.0, theme::white_alpha(140)));
    }
}

/// What the Fill lasso's held combos ask for right now.
pub(crate) fn held_lasso(state: &AppState, i: &egui::InputState) -> LassoHeld {
    let on = |a| state.shortcuts.get(a).is_some_and(|c| c.held(i));
    LassoHeld {
        erase: on(Action::FillLassoErase),
        enclose: on(Action::FillLassoEnclose),
        snap: on(Action::FillPolygonSnap),
    }
}

/// A lasso outline being drawn: the line so far, closing back to its start.
/// On a polygon between presses, the next edge out to `next` (the pointer,
/// or where a snapped corner would go), its tapped corners as dots, and a
/// ring round the first one when the pointer is near enough for a tap there
/// to close it.
fn draw_tap_lasso(
    painter: &egui::Painter,
    xf: &Xform,
    l: &crate::tools::tap_lasso::TapLasso,
    hover: Option<egui::Pos2>,
    next: Option<egui::Pos2>,
) {
    let to_screen = |&(x, y): &(f32, f32)| xf.doc_to_screen(x, y);
    let mut path: Vec<egui::Pos2> = l.pts.iter().map(to_screen).collect();
    if let (true, false, Some(n)) = (l.polygon, l.pressed, next) {
        path.push(n);
    }
    gesture_path(painter, &path, true);
    if !l.polygon {
        return;
    }
    for p in l.corners.iter().map(|&i| to_screen(&l.pts[i])) {
        painter.circle_filled(p, 2.5, Color32::WHITE);
        painter.circle_stroke(p, 2.5, Stroke::new(1.0, Color32::from_black_alpha(200)));
    }
    let close = crate::tools::selection::HANDLE_PX * 1.5;
    if let (Some(first), Some(h)) = (l.pts.first().map(to_screen), hover) {
        if l.closable() && first.distance(h) <= close {
            painter.circle_stroke(first, close, Stroke::new(1.5, theme::accent()));
        }
    }
}

/// The selection mode a held combo asks for, if any.
pub(crate) fn held_sel_op(state: &AppState, i: &egui::InputState) -> Option<SelOp> {
    [
        (Action::SelModeAdd, SelOp::Add),
        (Action::SelModeSubtract, SelOp::Subtract),
        (Action::SelModeIntersect, SelOp::Intersect),
    ]
    .into_iter()
    .find(|(a, _)| state.shortcuts.get(*a).is_some_and(|c| c.held(i)))
    .map(|(_, op)| op)
}

/// End whatever the canvas drag was doing: the pen came up, or the combo
/// holding its gesture was let go.
fn finish_canvas_drag(state: &mut AppState) {
    if state.nav_to_layer {
        state.commit_layer_xform();
    } else if state.nav_to_camera {
        state.commit_camera_drag();
    } else if state.button_drag.is_some() {
        state.end_button_drag();
    } else if state.sym_drag.is_some() {
        state.sym_up();
    } else if state.cam_drag.is_some() {
        state.camera_frame_up();
    } else if state.cam_box.is_some() {
        state.camera_box_up();
    } else if state.nav_drag.is_none() {
        // All no-ops when idle, so a tool change mid-drag cannot strand
        // any of them.
        state.select_up();
        state.fill_lasso_up();
        state.pointer_up();
    }
    state.nav_drag = None;
    state.nav_to_layer = false;
    state.nav_to_camera = false;
}

/// Screen-space corners (TL, TR, BR, BL) of a cell of size `cw`×`ch` placed by
/// `t` on a `pw`×`ph` canvas, then mapped through the canvas view `xf`.
fn layer_screen_corners(
    xf: &Xform,
    t: crate::doc::transform::Transform,
    cw: f32,
    ch: f32,
    pw: f32,
    ph: f32,
) -> [egui::Pos2; 4] {
    cell_rect_screen_corners(xf, t, cw, ch, pw, ph, [0.0, 0.0, cw, ch])
}

/// The same for just the `[x0, y0, x1, y1]` part of the cell, in cell
/// pixels — where a texture cropped to its drawing goes.
// As with `Xform::from_parts`, the arguments are the mapping itself.
#[allow(clippy::too_many_arguments)]
fn cell_rect_screen_corners(
    xf: &Xform,
    t: crate::doc::transform::Transform,
    cw: f32,
    ch: f32,
    pw: f32,
    ph: f32,
    r: [f32; 4],
) -> [egui::Pos2; 4] {
    let [x0, y0, x1, y1] = r;
    let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
    let mut out = [egui::Pos2::ZERO; 4];
    for (i, (u, v)) in pts.iter().enumerate() {
        let (dx, dy) = t.cell_to_doc(*u, *v, cw, ch, pw, ph);
        out[i] = xf.doc_to_screen(dx, dy);
    }
    out
}

/// A small value readout beside the pen at `pos`: white text on a dark
/// backing, so it reads over any drawing.
fn draw_readout(painter: &egui::Painter, pos: egui::Pos2, text: String) {
    let galley = painter.layout_no_wrap(text, egui::FontId::proportional(12.0), Color32::WHITE);
    let at = pos + Vec2::new(14.0, 12.0);
    let back = Rect::from_min_size(at, galley.size()).expand2(Vec2::new(5.0, 2.0));
    painter.rect_filled(back, 3.0, theme::premul(0, 0, 0, 170));
    painter.galley(at, galley, Color32::WHITE);
}

/// Notes about the canvas, side by side at the middle of its top edge: the
/// menu bar and the panels cover the corners. Text, fill and ink of each.
fn canvas_chips(painter: &egui::Painter, rect: Rect, chips: Vec<(String, Color32, Color32)>) {
    const GAP: f32 = 6.0;
    let pad = Vec2::new(6.0, 3.0);
    let laid: Vec<_> = chips
        .into_iter()
        .map(|(text, fill, ink)| (painter.layout_no_wrap(text, egui::FontId::proportional(11.0), ink), fill, ink))
        .collect();
    let width: f32 = laid.iter().map(|(g, ..)| g.size().x + 2.0 * pad.x + GAP).sum::<f32>() - GAP;
    let mut at = egui::pos2(rect.center().x - width * 0.5, rect.top() + 8.0);
    for (galley, fill, ink) in laid {
        let chip = Rect::from_min_size(at, galley.size() + pad * 2.0);
        painter.rect_filled(chip, 3.0, fill);
        painter.galley(at + pad, galley, ink);
        at.x = chip.right() + GAP;
    }
}

/// The swatch pie around the press: the pinned swatches in two rings, the one
/// under the pen pulled out, and the current colour in the cancel spot, so
/// letting go there reads as "keep this one". On the foreground layer, above
/// any panel the pen wanders over.
fn draw_swatch_pie(
    ctx: &egui::Context,
    palette: &[[u8; 3]],
    cap: usize,
    d: &crate::app::ButtonDragState,
    current: [u8; 4],
) {
    use button_drag::{pie_rings, PIE_HOLE, PIE_OUTER, PIE_RING};
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new("swatch_pie"),
    ));
    let c = d.ring.centre;
    let (inner, outer) = pie_rings(palette.len(), cap);
    let edge = if outer > 0 { PIE_OUTER } else { PIE_RING };
    painter.circle_filled(c, edge + 4.0, theme::premul(20, 20, 22, 210));
    let quiet = Stroke::new(1.0, theme::premul(0, 0, 0, 160));
    let hot = Stroke::new(2.0, Color32::WHITE);
    // A hair of space between wedges, as an angle at each ring's middle.
    let spacing = |r: f32| 1.5 / r;
    for (first, count, r0, r1) in [
        (0, inner, PIE_HOLE + 3.0, PIE_RING - 1.5),
        (inner, outer, PIE_RING + 1.5, PIE_OUTER),
    ] {
        if count == 0 {
            continue;
        }
        let step = std::f32::consts::TAU / count as f32;
        let pad = spacing((r0 + r1) * 0.5);
        for k in 0..count {
            let i = first + k;
            let on = d.pie_hover == Some(i);
            let mid = k as f32 * step;
            let [r, g, b] = palette[i];
            pie_wedge(
                &painter,
                c,
                (r0, r1 + if on { 8.0 } else { 0.0 }),
                (mid - step * 0.5 + pad, mid + step * 0.5 - pad),
                Color32::from_rgb(r, g, b),
                if on { hot } else { quiet },
            );
        }
    }
    let [r, g, b, _] = current;
    let keep = if d.pie_hover.is_none() { hot } else { quiet };
    painter.circle_filled(c, PIE_HOLE - 4.0, Color32::from_rgb(r, g, b));
    painter.circle_stroke(c, PIE_HOLE - 4.0, keep);
    if palette.is_empty() {
        draw_readout(&painter, c + Vec2::new(PIE_HOLE, -8.0), "No pinned swatches".into());
    }
}

/// The pie menu, if one is open: opens one whose key just went down,
/// follows the pen, settles a let-go key, takes the click a tapped-open pie
/// waits for, and draws the ring over everything.
fn pie_menu(state: &mut AppState, ctx: &egui::Context) {
    state.take_pie_request(ctx);
    let Some(p) = state.pie else {
        return;
    };
    let (pos, now) = ctx.input(|i| (i.pointer.hover_pos().or(i.pointer.latest_pos()), i.time));
    // A button drag's pie follows the drag (`button_drag_to`); the others
    // follow the pen wherever it hovers.
    if p.via != PieVia::Button {
        if let Some(pos) = pos {
            state.pie_hover(pos);
        }
    }
    if let PieVia::Key { key, .. } = p.via {
        let held = ctx.input(|i| i.key_down(key));
        state.pie_key_held(held, now);
    }
    // Until it closes, a press anywhere is the pie's: over a wedge it picks,
    // in the middle it closes, and nothing under the pie sees it. A
    // right-click closes it.
    if state.pie.is_some_and(|p| p.via != PieVia::Button) {
        let screen = ctx.screen_rect();
        egui::Area::new(egui::Id::new("pie_catch"))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let resp = ui.allocate_rect(screen, Sense::click_and_drag());
                let (primary, secondary) =
                    ctx.input(|i| (i.pointer.primary_pressed(), i.pointer.secondary_pressed()));
                if secondary && resp.hovered() {
                    state.close_pie();
                } else if primary && resp.hovered() {
                    state.pie_release();
                }
            });
    }
    if let Some(p) = state.pie {
        draw_pie(state, ctx, &p);
    }
}

/// The pie's ring: eight wedges at the compass points, the one under the
/// pen raised, what is set now lit, what can't run faint, and under each
/// name the key it also has.
fn draw_pie(state: &AppState, ctx: &egui::Context, p: &crate::app::PieOpen) {
    use crate::input::pie::{wedge_dir, PIE_LABEL_R, PIE_RIM, WEDGES};
    use button_drag::PIE_HOLE;
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::new("pie_ring")));
    let c = p.aim.centre;
    let items = state.pie_items(p.id);
    let step = std::f32::consts::TAU / WEDGES as f32;
    painter.circle_filled(c, PIE_RIM, theme::bg_panel());
    painter.circle_stroke(c, PIE_RIM, Stroke::new(1.0, theme::stroke_thin()));
    // Only a wedge that would run something lights under the pen.
    let live = |item: Option<crate::app::PieItem>| match item {
        Some(crate::app::PieItem::Action(a)) => state.action_ready(a),
        Some(crate::app::PieItem::Size(_)) => true,
        None => false,
    };
    if let Some(w) = p.hover {
        if live(items[w]) {
            let mid = w as f32 * step;
            pie_wedge(
                &painter,
                c,
                (PIE_HOLE + 2.0, PIE_RIM - 2.0),
                (mid - step * 0.5 + 0.02, mid + step * 0.5 - 0.02),
                theme::accent_dim(),
                Stroke::new(1.5, theme::accent()),
            );
        }
    }
    painter.circle_stroke(
        c,
        PIE_HOLE - 4.0,
        Stroke::new(if p.hover.is_none() { 2.0 } else { 1.0 }, theme::text_muted()),
    );
    // The pie's name above the ring.
    let title = painter.layout_no_wrap(state.shortcuts.pie_name(p.id), egui::FontId::proportional(12.0), theme::text_muted());
    let at = c - Vec2::new(title.size().x * 0.5, PIE_RIM + 6.0 + title.size().y);
    let back = Rect::from_min_size(at, title.size()).expand2(Vec2::new(6.0, 2.0));
    painter.rect_filled(back, 4.0, theme::bg_panel());
    painter.galley(at, title, theme::text_muted());
    let mut any = false;
    for (k, item) in items.iter().enumerate() {
        let Some(item) = *item else { continue };
        any = true;
        let d = wedge_dir(k);
        let centre = c + Vec2::new(d[0], d[1]) * PIE_LABEL_R;
        let (name, key, ready) = match item {
            crate::app::PieItem::Action(a) => (
                a.short_label().to_string(),
                state.shortcuts.get(a).map(|c| c.display()),
                state.action_ready(a),
            ),
            crate::app::PieItem::Size(r) => (crate::app::brush_sizes::size_label(r), None, true),
        };
        let on = state.pie_item_on(item);
        let color = if !ready {
            theme::text_muted().gamma_multiply(0.6)
        } else if on {
            theme::accent()
        } else {
            theme::text()
        };
        let mut job = egui::text::LayoutJob::simple(name, egui::FontId::proportional(13.0), color, PIE_WEDGE_TEXT_W);
        job.wrap.max_rows = 2;
        job.halign = egui::Align::Center;
        let galley = painter.layout_job(job);
        let key_galley = key.map(|k| painter.layout_no_wrap(k, egui::FontId::proportional(10.5), theme::text_muted()));
        let h = galley.size().y + key_galley.as_ref().map_or(0.0, |g| g.size().y);
        let top = centre.y - h * 0.5;
        // A centred job lays out around x = 0.
        painter.galley(egui::pos2(centre.x, top), galley.clone(), color);
        if let Some(g) = key_galley {
            painter.galley(egui::pos2(centre.x - g.size().x * 0.5, top + galley.size().y), g, theme::text_muted());
        }
        if on {
            // A dot on the rim side: lit, whatever the theme's text colour.
            painter.circle_filled(c + Vec2::new(d[0], d[1]) * (PIE_RIM - 10.0), 3.0, theme::accent());
        }
    }
    if !any {
        let note = match p.id {
            crate::input::pie::PieId::Sizes => "No sizes yet: pin one, or draw",
            _ => "Nothing here for this tool",
        };
        let g = painter.layout_no_wrap(note.to_string(), egui::FontId::proportional(12.0), theme::text_muted());
        painter.galley(c + Vec2::new(-g.size().x * 0.5, PIE_HOLE + 6.0), g, theme::text_muted());
    }
}

/// The widest a wedge's name is before it wraps to a second line.
const PIE_WEDGE_TEXT_W: f32 = 76.0;

/// One ring wedge between radii `r.0..r.1` and headings `a.0..a.1` (0 up,
/// clockwise) around `c`. A mesh, since egui only fills convex paths.
fn pie_wedge(
    painter: &egui::Painter,
    c: egui::Pos2,
    r: (f32, f32),
    a: (f32, f32),
    fill: Color32,
    stroke: Stroke,
) {
    let n = (((a.1 - a.0) / 0.1).ceil() as usize).max(2);
    let at = |rad: f32, j: usize| {
        let h = a.0 + (a.1 - a.0) * j as f32 / n as f32;
        egui::pos2(c.x + rad * h.sin(), c.y - rad * h.cos())
    };
    let mut mesh = egui::Mesh::default();
    for j in 0..=n {
        mesh.colored_vertex(at(r.0, j), fill);
        mesh.colored_vertex(at(r.1, j), fill);
        if j > 0 {
            let v = 2 * j as u32;
            mesh.add_triangle(v - 2, v - 1, v);
            mesh.add_triangle(v - 1, v + 1, v);
        }
    }
    painter.add(egui::Shape::mesh(mesh));
    let mut edge: Vec<egui::Pos2> = (0..=n).map(|j| at(r.1, j)).collect();
    edge.extend((0..=n).rev().map(|j| at(r.0, j)));
    painter.add(egui::Shape::closed_line(edge, stroke));
}

/// A Krita preset's cursor: its tip's outline. For Pencil-5 that is the
/// bar, turned by the way the pen leans and grown as it tilts, exactly as the
/// next dab would be; for a picture tip, its visible ink, in as much detail
/// as its size on screen shows. Mid-stroke it is at the pen's own pressure.
/// Hovering, it is at the pressure the last stroke was drawn with, on
/// average, so it shows the size the pen has been painting at; before any
/// stroke, full pressure, as Krita draws it.
fn draw_krita_outline(state: &AppState, painter: &egui::Painter, canvas_rect: Rect, pos: egui::Pos2) {
    let xf = Xform::new(state, canvas_rect);
    let packet = state.pen.last_packet().filter(|_| state.pen.pen_active());
    let tilt = packet.map_or((0.0, 0.0), |p| (p.tilt_x, p.tilt_y));
    // (sum and count of this stroke's pressures, the last stroke's mean)
    let pressure_id = egui::Id::new("krita-outline-pressure");
    let (mut sum, mut count, mut typical): (f64, u32, f32) =
        painter.ctx().data(|d| d.get_temp(pressure_id)).unwrap_or((0.0, 0, 1.0));
    let pressure = match (state.stroke.is_some(), packet) {
        (true, Some(p)) => {
            // The pen's lightest touches at either end are not what it
            // paints at.
            if p.pressure > 0.05 {
                sum += p.pressure as f64;
                count += 1;
                typical = (sum / count as f64) as f32;
            }
            p.pressure
        }
        _ => {
            (sum, count) = (0.0, 0);
            typical
        }
    };
    painter.ctx().data_mut(|d| d.insert_temp(pressure_id, (sum, count, typical)));
    let (rotation, mirrored) = state.cell_screen_orientation();

    // The outline sits around the pointer in the cell's pixels: find the
    // cell point under it, then map each point back out through the layer
    // and the view, so zoom, rotation and flips all come along.
    let li = state.project.current_layer;
    let f = state.project.current_frame;
    let t = state.display_transform(li, f);
    let (cw, ch) = state.project.draw_cell_size(li, f);
    let (cw, ch) = (cw as f32, ch as f32);
    let (pw, ph) = (state.project.width as f32, state.project.height as f32);
    let doc = xf.screen_to_doc(pos);
    let (u, v) = t.doc_to_cell(doc.0, doc.1, cw, ch, pw, ph);
    let to_screen = |dx: f32, dy: f32| {
        let (x, y) = t.cell_to_doc(u + dx, v + dy, cw, ch, pw, ph);
        xf.doc_to_screen(x, y)
    };
    // Screen pixels per cell pixel, for how much detail the outline shows.
    let screen_scale = to_screen(0.0, 0.0).distance(to_screen(1.0, 0.0)) as f64;

    // Which way the pointer is going, in the cell's pixels, for a tip that
    // turns with the stroke: taken once it has moved a few screen pixels
    // from where the last reading was, and held while it rests.
    let way_id = egui::Id::new("krita-outline-way");
    let (from, from_screen, mut way): ((f32, f32), egui::Pos2, f64) =
        painter.ctx().data(|d| d.get_temp(way_id)).unwrap_or(((u, v), pos, 0.0));
    let mut anchor = (from, from_screen);
    if from_screen.distance(pos) >= 4.0 {
        way = ((v - from.1) as f64).atan2((u - from.0) as f64);
        anchor = ((u, v), pos);
    }
    painter.ctx().data_mut(|d| d.insert_temp(way_id, (anchor.0, anchor.1, way)));

    let loops = state.krita_brush().outline(
        state.effective_radius() as f64 * 2.0,
        pressure,
        tilt,
        rotation,
        mirrored,
        way,
        screen_scale,
    );

    // Black under white, so it shows on any drawing: every loop's black
    // first, so one island's never covers another's white.
    let white = theme::white_alpha(220);
    let black = theme::premul(0, 0, 0, 180);
    let outlines: Vec<Vec<egui::Pos2>> = loops
        .iter()
        .map(|l| l.iter().map(|&(dx, dy)| to_screen(dx as f32, dy as f32)).collect())
        .collect();
    for o in &outlines {
        painter.add(egui::Shape::closed_line(o.clone(), Stroke::new(2.5, black)));
    }
    for o in outlines {
        painter.add(egui::Shape::closed_line(o, Stroke::new(1.0, white)));
    }
    painter.circle_filled(pos, 1.2, white);
    painter.circle_stroke(pos, 1.2, Stroke::new(0.6, black));
}

/// The stabilizer's delay radius (screen pixels), as Krita adds it to the
/// brush outline: faint, so it reads as a guide rather than the brush.
fn delay_circle(painter: &egui::Painter, centre: egui::Pos2, radius: f32) {
    painter.circle_stroke(centre, radius + 0.5, Stroke::new(1.5, theme::premul(0, 0, 0, 90)));
    painter.circle_stroke(centre, radius, Stroke::new(1.0, theme::white_alpha(110)));
}

/// Paint the active tool's cursor preview on top of the canvas.
/// Pencil/Ink/Eraser → outline circle sized by brush radius (in doc px → screen
/// px via current canvas scale). Eraser shown with a dashed inner ring.
/// Fill → crosshair + small filled dot at the click point.
fn draw_tool_cursor(state: &AppState, ui: &egui::Ui, canvas_rect: Rect, pos: egui::Pos2) {
    let painter = ui.painter_at(canvas_rect);
    // Effective document-pixels → screen-pixels scale (includes zoom).
    let xf = Xform::new(state, canvas_rect);
    let scale = xf.scale;
    // Before a stroke picks its way, show the ways it could pick.
    let idle = state.stroke.is_none() && state.shape_drag.is_none();
    if state.perspective.cursor_guides && state.guiding() {
        // Every axis stays up while a stroke is drawn, pinned where it
        // started, all alike.
        draw_cursor_guides(state, &painter, &xf, canvas_rect, pos, !idle);
    }

    let white = theme::white_alpha(220);
    let black = theme::premul(0, 0, 0, 180);

    // Symmetry: a faint brush where each copy will land.
    let copies_paint = matches!(
        state.tool,
        ActiveTool::Pen(_) | ActiveTool::Eraser | ActiveTool::Shape | ActiveTool::Fill | ActiveTool::Liquify
    );
    if state.symmetry.on() && copies_paint {
        let layer_scale = state
            .display_transform(state.project.current_layer, state.project.current_frame)
            .scale
            .abs();
        let r = match state.tool {
            ActiveTool::Pen(_) | ActiveTool::Eraser => {
                let pressure = state.pen.current_pressure().unwrap_or(1.0);
                (state.effective_radius() * state.brush.size.apply(pressure) * scale * layer_scale).max(2.0)
            }
            ActiveTool::Liquify => (state.effective_radius() * scale * layer_scale).max(2.0),
            _ => 3.0,
        };
        let (dx, dy) = xf.screen_to_doc(pos);
        for (x, y) in state.symmetry_points((dx, dy)) {
            let g = xf.doc_to_screen(x, y);
            if !canvas_rect.expand(r).contains(g) {
                continue;
            }
            painter.circle_stroke(g, r + 0.6, Stroke::new(1.5, theme::premul(0, 0, 0, 70)));
            painter.circle_stroke(g, r, Stroke::new(1.0, theme::white_alpha(110)));
        }
    }

    // The stabilizer's string, around the pen until a stroke takes it over.
    if let Some(o) = state.smoothing().filter(|o| idle && o.kind == Smoothing::Stabilizer && o.use_delay) {
        delay_circle(&painter, pos, o.delay_distance);
    }

    match state.tool {
        ActiveTool::Pen(_) | ActiveTool::Eraser
            if state.brush.mode == BrushMode::Krita =>
        {
            draw_krita_outline(state, &painter, canvas_rect, pos);
        }
        ActiveTool::Pen(_) | ActiveTool::Eraser => {
            // Effective radius scales with pressure (mouse = 1.0 always).
            let pressure = state.pen.current_pressure().unwrap_or(1.0);
            let r_cell = (state.effective_radius() * state.brush.size.apply(pressure)).max(0.5);
            // `effective_radius` is in *cell* pixels, so the layer's own scale
            // belongs here too — otherwise the ring misreports the stroke width
            // on a scaled layer, and misses the point entirely under the
            // screen-size lock (which divides that same factor back out).
            let layer_scale = state
                .display_transform(state.project.current_layer, state.project.current_frame)
                .scale
                .abs();
            let r = (r_cell * scale * layer_scale).max(2.0);

            // Double-ring (black outside, white inside) so cursor stays visible
            // on any background.
            painter.circle_stroke(pos, r + 0.6, Stroke::new(1.5, black));
            painter.circle_stroke(pos, r, Stroke::new(1.0, white));

            // Eraser: dashed-looking second inner ring at ~70% radius.
            if matches!(state.tool, ActiveTool::Eraser) && r > 6.0 {
                painter.circle_stroke(pos, r * 0.6, Stroke::new(1.0, black));
            }

            // 1-px centre dot to mark exact hot-spot.
            painter.circle_filled(pos, 1.2, white);
            painter.circle_stroke(pos, 1.2, Stroke::new(0.6, black));
        }
        ActiveTool::Liquify => {
            // The brush's reach, and a dashed ring where it is half strength:
            // the falloff is steep, and the inner ring is what moves most.
            let layer_scale = state
                .display_transform(state.project.current_layer, state.project.current_frame)
                .scale
                .abs();
            let r = (state.effective_radius() * scale * layer_scale).max(4.0);
            painter.circle_stroke(pos, r + 0.6, Stroke::new(1.5, black));
            painter.circle_stroke(pos, r, Stroke::new(1.0, white));
            let inner = r * (1.0 - std::f32::consts::FRAC_1_SQRT_2).sqrt();
            let n = 24;
            for k in (0..n).step_by(2) {
                let a0 = k as f32 / n as f32 * std::f32::consts::TAU;
                let a1 = (k + 1) as f32 / n as f32 * std::f32::consts::TAU;
                let p = |a: f32| pos + egui::vec2(a.cos(), a.sin()) * inner;
                painter.line_segment([p(a0), p(a1)], Stroke::new(1.0, white));
            }
            painter.circle_filled(pos, 1.2, white);
            painter.circle_stroke(pos, 1.2, Stroke::new(0.6, black));
        }
        ActiveTool::Fill => {
            // Crosshair + filled centre dot. No radius — fill is a point op.
            let arm = 9.0;
            painter.line_segment(
                [
                    egui::pos2(pos.x - arm, pos.y),
                    egui::pos2(pos.x + arm, pos.y),
                ],
                Stroke::new(1.4, black),
            );
            painter.line_segment(
                [
                    egui::pos2(pos.x, pos.y - arm),
                    egui::pos2(pos.x, pos.y + arm),
                ],
                Stroke::new(1.4, black),
            );
            painter.line_segment(
                [
                    egui::pos2(pos.x - arm, pos.y),
                    egui::pos2(pos.x + arm, pos.y),
                ],
                Stroke::new(0.8, white),
            );
            painter.line_segment(
                [
                    egui::pos2(pos.x, pos.y - arm),
                    egui::pos2(pos.x, pos.y + arm),
                ],
                Stroke::new(0.8, white),
            );
            // Tiny preview of brush colour.
            let c = state.brush.color;
            painter.circle_filled(
                pos,
                2.8,
                Color32::from_rgb(c[0], c[1], c[2]),
            );
            painter.circle_stroke(pos, 2.8, Stroke::new(0.8, black));
            // What a press being dragged is set to — beside the pen, and only
            // while the drag lasts.
            if state.fill_dragging() {
                let text = format!(
                    "Gap {} · Expand {}",
                    state.brush.fill_gap, state.brush.fill_expand
                );
                draw_readout(&painter, pos, text);
            }
        }
        ActiveTool::Shape => {
            // Crosshair anchor; the live preview shows the actual geometry.
            let arm = 9.0;
            painter.line_segment(
                [egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x + arm, pos.y)],
                Stroke::new(1.4, black),
            );
            painter.line_segment(
                [egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y + arm)],
                Stroke::new(1.4, black),
            );
            painter.line_segment(
                [egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x + arm, pos.y)],
                Stroke::new(0.8, white),
            );
            painter.line_segment(
                [egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y + arm)],
                Stroke::new(0.8, white),
            );
            let c = state.brush.color;
            painter.circle_filled(
                pos,
                2.8,
                Color32::from_rgb(c[0], c[1], c[2]),
            );
            painter.circle_stroke(pos, 2.8, Stroke::new(0.8, black));
        }
        ActiveTool::Lasso => {
            // Small crosshair (the path is the real feedback) with an open
            // loop above-right, mirroring the tool icon.
            let arm = 7.0;
            for (w, col) in [(1.4, black), (0.8, white)] {
                painter.line_segment(
                    [egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x + arm, pos.y)],
                    Stroke::new(w, col),
                );
                painter.line_segment(
                    [egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y + arm)],
                    Stroke::new(w, col),
                );
            }
            let c = pos + egui::vec2(9.0, -9.0);
            if state.sel_shape == SelShape::Wand {
                // The magic select: a sparkle, the wand icon's tip.
                for (w, col) in [(1.6, black), (0.9, white)] {
                    for (a, b) in [((-5.0, 0.0), (5.0, 0.0)), ((0.0, -5.0), (0.0, 5.0))] {
                        let (a, b) = (c + egui::vec2(a.0, a.1), c + egui::vec2(b.0, b.1));
                        painter.line_segment([a, b], Stroke::new(w, col));
                    }
                    for (a, b) in [((-3.0, -3.0), (3.0, 3.0)), ((-3.0, 3.0), (3.0, -3.0))] {
                        let (a, b) = (c + egui::vec2(a.0, a.1), c + egui::vec2(b.0, b.1));
                        painter.line_segment([a, b], Stroke::new(w * 0.7, col));
                    }
                }
            } else {
                painter.circle_stroke(c, 5.0, Stroke::new(1.6, black));
                painter.circle_stroke(c, 5.0, Stroke::new(0.9, white));
            }
            // What the next drag does to the selection: add, remove or
            // intersect. Replace needs no badge.
            let op = ui.input(|i| held_sel_op(state, i)).unwrap_or(state.sel_op);
            let badge = match op {
                SelOp::Replace => None,
                SelOp::Add => Some("+"),
                SelOp::Subtract => Some("−"),
                SelOp::Intersect => Some(ic::INTERSECT),
            };
            if let Some(b) = badge {
                let at = pos + egui::vec2(9.0, 10.0);
                let font = egui::FontId::proportional(13.0);
                for (d, col) in [(egui::vec2(1.0, 1.0), black), (egui::Vec2::ZERO, white)] {
                    painter.text(at + d, egui::Align2::CENTER_CENTER, b, font.clone(), col);
                }
            }
            // What a magic select press being dragged is set to, as a Fill
            // press shows its own.
            if state.wand_dragging() {
                let text = format!("Tolerance {} · Gap {}", state.wand.tolerance, state.wand.gap);
                draw_readout(&painter, pos, text);
            }
        }
        ActiveTool::Perspective => {
            // Plain crosshair: the handles are the real feedback.
            let arm = 7.0;
            for (w, col) in [(1.4, black), (0.8, white)] {
                painter.line_segment(
                    [egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x + arm, pos.y)],
                    Stroke::new(w, col),
                );
                painter.line_segment(
                    [egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y + arm)],
                    Stroke::new(w, col),
                );
            }
        }
        ActiveTool::Tracker => {
            // Wide crosshair with an open centre — precise point placement.
            let arm = 12.0;
            let gap = 3.0;
            for (w, col) in [(1.4, black), (0.8, white)] {
                for (a, b) in [
                    (egui::pos2(pos.x - arm, pos.y), egui::pos2(pos.x - gap, pos.y)),
                    (egui::pos2(pos.x + gap, pos.y), egui::pos2(pos.x + arm, pos.y)),
                    (egui::pos2(pos.x, pos.y - arm), egui::pos2(pos.x, pos.y - gap)),
                    (egui::pos2(pos.x, pos.y + gap), egui::pos2(pos.x, pos.y + arm)),
                ] {
                    painter.line_segment([a, b], Stroke::new(w, col));
                }
            }
            painter.circle_stroke(pos, gap, Stroke::new(1.0, theme::accent()));
        }
    }
}

/// The colour on the clipboard, in any form [`parse_color`] reads.
pub(crate) fn clipboard_color() -> Option<[u8; 3]> {
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    parse_color(&text)
}

fn canvas_to_doc_mapping(state: &AppState, rect: Rect) -> impl Fn(egui::Pos2) -> (f32, f32) + Copy {
    let xf = Xform::new(state, rect);
    move |pos: egui::Pos2| -> (f32, f32) { xf.screen_to_doc(pos) }
}

/// A stroke point in document space, passed through a Shift axis lock or
/// perspective snap.
fn snapped(state: &mut AppState, doc: (f32, f32)) -> (f32, f32) {
    let [x, y] = state.stroke_point_doc([doc.0, doc.1]);
    (x, y)
}

/// Map a document point to the active layer's cell-local pixel space, inverting
/// the layer transform so drawing lands correctly on moved/scaled/rotated
/// layers. Sizes through `Project::draw_cell_size`, so an unkeyed frame maps
/// into the cell that is about to be allocated rather than a frame-sized one.
fn doc_to_active_cell(state: &AppState, doc: (f32, f32)) -> (f32, f32) {
    let li = state.project.current_layer;
    let f = state.project.current_frame;
    let t = state.display_transform(li, f);
    let (cw, ch) = state.project.draw_cell_size(li, f);
    let (pw, ph) = (state.project.width as f32, state.project.height as f32);
    t.doc_to_cell(doc.0, doc.1, cw as f32, ch as f32, pw, ph)
}

/// How far, in points, the OS cursor may sit from the pen's recent path
/// before the batch is disbelieved.
///
/// The path, not the newest packet: the driver moves the cursor from the
/// same packets, but later, so mid-stroke the cursor trails the pen by a few
/// milliseconds — which on a quick flick is far more than this. Measured
/// against the newest packet, every fast stroke failed and went to the
/// cursor for good, at one whole-pixel sample a frame: long straight chords,
/// and a speed sensor fed every repeat of the same point. A wrong mapping
/// puts the whole path somewhere else, so this still catches the bug it is
/// for, whose symptom is otherwise a stroke drawn confidently in the wrong
/// place.
const PEN_MOUSE_AGREEMENT: f32 = 20.0;

/// How far, in points, a packet may sit from the newest one in its own batch.
///
/// A batch is one frame's worth, so this bounds a frame of travel: 400 points
/// inside one 60 Hz frame is 24,000 points per second, which no hand produces.
/// What it catches is a packet that is not a position at all.
const MAX_PACKET_JUMP: f32 = 400.0;

/// This frame's tablet input, as far as a stroke is concerned.
#[derive(Debug)]
enum PenFrame {
    /// Packets as egui screen positions, oldest first, each paired with the
    /// packet it came from. Sub-pixel, and typically several per frame,
    /// against the one whole-pixel position egui reports — which is the
    /// entire reason this path exists.
    Points(Vec<(egui::Pos2, PenPacket)>),
    /// The pen is live and its mapping trusted, but it reported nothing new
    /// this frame. Common: a live stroke repaints as fast as it can, far
    /// faster than a pen reports.
    Empty,
    /// No pen to draw from: none at all, or a mapping that disagrees with the
    /// OS cursor.
    Untrusted,
}

/// A tablet packet as an egui screen position: virtual-desktop physical
/// pixels -> client physical pixels -> points.
fn pen_to_points(p: &PenPacket, (ox, oy): (f32, f32), ppp: f32) -> egui::Pos2 {
    egui::pos2((p.x - ox) / ppp, (p.y - oy) / ppp)
}

/// Whether the pen's recent path passes close enough to the OS cursor to
/// believe. Counts and logs (once per stroke) when it does not.
fn pen_agrees_with_cursor(
    state: &mut AppState,
    origin: (f32, f32),
    ppp: f32,
    cursor: egui::Pos2,
) -> bool {
    let path: Vec<egui::Pos2> = state.pen.trail().iter().map(|p| pen_to_points(p, origin, ppp)).collect();
    if path_passes_near(&path, cursor, PEN_MOUSE_AGREEMENT) {
        return true;
    }
    let pen = path.last();
    state.pen_batches_rejected = state.pen_batches_rejected.saturating_add(1);
    if !state.pen_outlier_logged {
        state.pen_outlier_logged = true;
        log::warn!(
            "tablet reports {pen:?} but the cursor is at {cursor:?}; \
             drawing this stroke from the cursor instead"
        );
    }
    false
}

/// Where a stroke pressed at `cursor` should start, if the pen is to draw
/// it: the newest packet, from this frame or an earlier one, in screen
/// points. `None` makes it a cursor stroke.
///
/// The newest packet rather than the cursor, because the cursor is that same
/// position rounded to a whole pixel — and because this frame's older
/// packets, which are skipped, lie at or behind it.
fn pen_stroke_start(
    state: &mut AppState,
    ppp: f32,
    cursor: egui::Pos2,
) -> Option<(egui::Pos2, PenPacket)> {
    if !state.pen.pen_active() {
        return None;
    }
    let origin = state.pen.client_origin()?;
    let packet = state.pen.last_packet()?;
    let at = pen_to_points(&packet, origin, ppp);
    pen_agrees_with_cursor(state, origin, ppp, cursor).then_some((at, packet))
}

/// Whether `at` lies within `reach` of the polyline through `path`.
fn path_passes_near(path: &[egui::Pos2], at: egui::Pos2, reach: f32) -> bool {
    let near = |a: egui::Pos2, b: egui::Pos2| {
        let ab = b - a;
        let t = ((at - a).dot(ab) / ab.length_sq().max(1e-6)).clamp(0.0, 1.0);
        (a + ab * t).distance(at) <= reach
    };
    match path {
        [] => false,
        [p] => p.distance(at) <= reach,
        _ => path.windows(2).any(|w| near(w[0], w[1])),
    }
}

/// This frame's tablet packets, for a stroke already being drawn by the pen.
fn pen_stroke_points(state: &mut AppState, ppp: f32, pointer: Option<egui::Pos2>) -> PenFrame {
    if !state.pen.pen_active() {
        return PenFrame::Untrusted;
    }
    let Some(origin) = state.pen.client_origin() else {
        return PenFrame::Untrusted;
    };
    let raw = state.pen.packets();
    let Some(last) = raw.last() else {
        return PenFrame::Empty;
    };
    let newest = pen_to_points(last, origin, ppp);

    // Checked every frame rather than latched once per stroke: holding the
    // decision made at pen-down meant a mapping that only looked right at the
    // moment of contact stayed trusted for the whole stroke. The newest
    // packet does outrun the cursor in fast motion, which is why the check
    // is against the path — see `PEN_MOUSE_AGREEMENT`.
    if let Some(pointer) = pointer {
        if !pen_agrees_with_cursor(state, origin, ppp, pointer) {
            return PenFrame::Untrusted;
        }
    }
    let raw = state.pen.packets();

    // Everything else in the batch is measured against the newest, not against
    // the cursor: the oldest is legitimately a frame of travel behind.
    let points: Vec<(egui::Pos2, PenPacket)> = raw
        .iter()
        .map(|p| (pen_to_points(p, origin, ppp), *p))
        .filter(|(at, _)| at.distance(newest) <= MAX_PACKET_JUMP)
        .collect();
    let dropped = raw.len() - points.len();
    state.pen_packets_dropped = state.pen_packets_dropped.saturating_add(dropped as u32);
    if dropped > 0 && !state.pen_outlier_logged {
        state.pen_outlier_logged = true;
        log::warn!(
            "dropped {} of {} tablet packets more than {MAX_PACKET_JUMP} points from the \
             newest in their own batch",
            raw.len() - points.len(),
            raw.len(),
        );
    }
    // Never empty — the newest packet is always within reach of itself.
    PenFrame::Points(points)
}

/// One frame's stroke samples, as screen positions paired with the packet
/// each came from (`None` for the cursor).
///
/// A stroke draws from one source. The cursor is the pen's own position
/// rounded to a whole pixel, so a pen stroke that took it on every frame
/// without a packet — most frames, since a live stroke repaints far faster
/// than a pen reports — zigzagged half a pixel either side of the line, which
/// is several canvas pixels once zoomed out. So a pen frame with nothing new
/// adds nothing. Only a mapping that stops agreeing with the cursor hands the
/// stroke over, and then for good: one switch rather than one per frame.
fn stroke_frame_samples(
    from_pen: &mut bool,
    pen: PenFrame,
    cursor: Option<egui::Pos2>,
) -> Vec<(egui::Pos2, Option<PenPacket>)> {
    if *from_pen {
        match pen {
            PenFrame::Points(points) => {
                return points.into_iter().map(|(at, p)| (at, Some(p))).collect();
            }
            PenFrame::Empty => return Vec::new(),
            PenFrame::Untrusted => *from_pen = false,
        }
    }
    cursor.map(|at| (at, None)).into_iter().collect()
}

/// A stroke sample at a cell-space position — from its own packet when the
/// pen drew it — counted against its source for the tablet readout.
fn stroke_sample(
    state: &mut AppState,
    x: f32,
    y: f32,
    t: f32,
    packet: Option<PenPacket>,
) -> crate::input::pointer::PointerSample {
    match packet {
        Some(p) => {
            state.stroke_pen_samples = state.stroke_pen_samples.saturating_add(1);
            state.make_pen_sample(x, y, t, &p)
        }
        None => {
            state.stroke_mouse_samples = state.stroke_mouse_samples.saturating_add(1);
            state.make_sample(x, y, t)
        }
    }
}

/// Small menu strip: File / Edit menus + a panel-visibility toggle. Pinned
/// to the top left: a drag on it never moves it, only its handle moves the
/// OS window. The OS window frame provides the border and window controls.
fn menu_window(state: &mut AppState, ctx: &egui::Context) {
    let pad = f32::from(state.panel_padding_laid);
    egui::Window::new("menu_bar")
        .title_bar(false)
        .resizable(false)
        .anchor(egui::Align2::LEFT_TOP, egui::vec2(pad, pad))
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                title_menu(state, ctx, ui);
                // The link with Krita works by itself, so it is easy to
                // forget it is on: while it is, the bar says so.
                if state.krita_linked() {
                    let mark = egui::RichText::new(theme::icon_text(ic::LINK_SIMPLE, "Krita")).color(theme::accent());
                    ui.menu_button(mark, |ui| krita_menu(state, ui))
                        .response
                        .on_hover_text("Linked to Krita: a save there comes back here");
                }
                ui.separator();
                let mt = tip(state, Action::TogglePanels, "Toggle panels");
                if theme::icon_button(ui, ic::SIDEBAR_SIMPLE, &mt).clicked() {
                    state.show_panels = !state.show_panels;
                }
                ui.separator();
                // Drag handle to move the borderless OS window (double-click =
                // maximize toggle), since there's no title bar.
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(40.0, 20.0), Sense::click_and_drag());
                if resp.is_pointer_button_down_on() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
                }
                if resp.double_clicked() {
                    let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!max));
                }
                ui.painter().text(
                    rect.center(),
                    egui::Align2::CENTER_CENTER,
                    ic::DOTS_SIX_VERTICAL,
                    egui::FontId::proportional(15.0),
                    theme::text_muted(),
                );
                if resp.hovered() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            });
        });
}

/// A line of a menu: its icon, its name, and `key`'s combo at the right edge.
fn menu_item(state: &AppState, icon: &str, label: &str, key: Option<Action>) -> egui::Button<'static> {
    let b = egui::Button::new(theme::icon_text(icon, label));
    match key.map(|a| combo_text(state, a)).filter(|t| !t.is_empty()) {
        Some(t) => b.shortcut_text(t),
        None => b,
    }
}

/// A line of a menu that runs `action`, greyed while it can't.
fn menu_action(state: &mut AppState, ui: &mut egui::Ui, icon: &str, label: &str, action: Action, tip: &str) {
    let ready = state.action_ready(action);
    let resp = ui.add_enabled(ready, menu_item(state, icon, label, Some(action)));
    let resp = if tip.is_empty() { resp } else { resp.on_hover_text(tip) };
    if resp.clicked() {
        state.dispatch(action);
        ui.close_menu();
    }
}

fn title_menu(state: &mut AppState, ctx: &egui::Context, ui: &mut egui::Ui) {
    let n_conflicts = state.shortcuts.conflict_count();
    let edit = ui.menu_button(theme::icon_text(ic::PENCIL_SIMPLE, "Edit"), |ui| edit_menu(state, ui, n_conflicts));
    // A clash is easy to make and hard to notice, so the menu that leads to
    // the list says so.
    if n_conflicts > 0 {
        let r = edit.response.rect;
        ui.painter()
            .circle_filled(r.right_top() + egui::vec2(-3.0, 3.0), 3.0, theme::warn());
    }
    ui.menu_button(theme::icon_text(ic::FOLDER, "File"), |ui| file_menu(state, ctx, ui));
    ui.menu_button(theme::icon_text(ic::SQUARES_FOUR, "Panels"), |ui| {
        for id in PanelId::ALL {
            let (icon, title) = panel_meta(id);
            let mut shown = state.panel_shown(id);
            if ui.checkbox(&mut shown, theme::icon_text(icon, title)).changed() {
                state.set_panel_shown(id, shown);
            }
        }
        ui.separator();
        ui.menu_button(theme::icon_text(ic::PALETTE, "Color scheme"), |ui| {
            for s in Scheme::ALL {
                if ui.radio(state.color_scheme == s, s.label()).clicked() {
                    state.color_scheme = s;
                    state.apply_scheme(ctx);
                    ui.close_menu();
                }
            }
        });
        if ui
            .button(theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Reset panel layout"))
            .on_hover_text("Every panel shown, back where it first opened and at its first size")
            .clicked()
        {
            state.reset_panel_layout();
            ui.close_menu();
        }
    });
}

/// The Edit menu. `n_conflicts`: shortcuts that clash, flagged on Settings.
fn edit_menu(state: &mut AppState, ui: &mut egui::Ui, n_conflicts: usize) {
    // One line an item: the menu widens rather than wraps.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    menu_action(state, ui, ic::ARROW_COUNTER_CLOCKWISE, "Undo", Action::Undo, "");
    menu_action(state, ui, ic::ARROW_CLOCKWISE, "Redo", Action::Redo, "");
    ui.separator();
    let pixels = "The pixels inside the selection";
    menu_action(state, ui, ic::SCISSORS, "Cut", Action::SelectionCut, pixels);
    menu_action(state, ui, ic::COPY, "Copy", Action::SelectionCopy, pixels);
    menu_action(state, ui, ic::CLIPBOARD, "Paste", Action::SelectionPaste, "What was last cut or copied, to place");
    let whole = "The active layer's whole drawing on this frame";
    menu_action(state, ui, ic::SCISSORS, "Cut drawing", Action::CellCut, whole);
    menu_action(state, ui, ic::COPY, "Copy drawing", Action::CellCopy, whole);
    menu_action(state, ui, ic::CLIPBOARD, "Paste drawing", Action::CellPaste, "As a new drawing on this frame");
    ui.separator();
    menu_action(state, ui, ic::SELECTION_ALL, "Select all", Action::SelectAll, "");
    menu_action(state, ui, ic::SELECTION_INVERSE, "Invert selection", Action::SelectInvert, "");
    menu_action(state, ui, ic::SELECTION_SLASH, "Deselect", Action::SelectionDeselect, "");
    ui.separator();
    menu_action(state, ui, ic::ERASER, "Clear drawing", Action::ClearCell, "Empty the active layer's drawing on this frame");
    ui.menu_button(theme::icon_text(ic::FLIP_HORIZONTAL, "Flip / rotate"), |ui| {
        let scope = orient_scope(state);
        for (o, action, icon, name) in ORIENT_ART {
            if ui
                .add(menu_item(state, icon, name, Some(action)))
                .on_hover_text(format!("Acts on {scope}"))
                .clicked()
            {
                state.orient_art(o);
                ui.close_menu();
            }
        }
    });
    ui.menu_button(theme::icon_text(ic::SQUARE_SPLIT_HORIZONTAL, "Symmetry"), |ui| {
        symmetry_menu(state, ui);
    });
    menu_action(
        state,
        ui,
        ic::PALETTE,
        "Replace color…",
        Action::ReplaceColor,
        "Swap one colour for another across drawings",
    );
    ui.separator();
    let settings = if n_conflicts > 0 {
        ui.button(egui::RichText::new(theme::icon_text(ic::WARNING, "Settings…")).color(theme::warn()))
            .on_hover_text("Some shortcuts clash. They are flagged in the list.")
    } else {
        ui.button(theme::icon_text(ic::GEAR, "Settings…"))
    };
    if settings.clicked() {
        state.show_settings = true;
        ui.close_menu();
    }
}

/// The File menu: the project first, then what comes in and goes out, each
/// in a submenu of its own.
fn file_menu(state: &mut AppState, ctx: &egui::Context, ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    if ui.button(theme::icon_text(ic::FILE_PLUS, "New project…")).clicked() {
        state.open_new_project();
        ui.close_menu();
    }
    menu_action(state, ui, ic::FOLDER_OPEN, "Open project…", Action::OpenProject, "");
    recent_menu(state, ui);
    ui.separator();
    // Name the file Save is about to overwrite — it no longer prompts, so
    // this is where you check what you are clobbering.
    // A long name is cut in the middle rather than wrapped: the menu
    // keeps its width and the shortcut stays on the line.
    let save_label = match state.project_path.as_ref().and_then(|p| p.file_name()) {
        Some(name) => format!("Save  {}", ellipsize_middle(&name.to_string_lossy(), 28)),
        None => "Save project…".to_string(),
    };
    let save_tip = state.project_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    menu_action(state, ui, ic::FLOPPY_DISK, &save_label, Action::SaveProject, &save_tip);
    menu_action(state, ui, ic::FLOPPY_DISK_BACK, "Save project as…", Action::SaveProjectAs, "");
    ui.separator();
    ui.menu_button(theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import"), |ui| import_menu(state, ui));
    ui.menu_button(theme::icon_text(ic::UPLOAD_SIMPLE, "Export"), |ui| export_menu(state, ui));
    menu_action(
        state,
        ui,
        ic::COPY,
        "Copy frame to clipboard",
        Action::CopyFrame,
        "The current frame as the camera shows it, to paste into another app",
    );
    ui.separator();
    ui.menu_button(theme::icon_text(ic::PAINT_BRUSH, "Krita"), |ui| krita_menu(state, ui));
    blender_menu(state, ui);
    ui.separator();
    if ui.button(theme::icon_text(ic::SIGN_OUT, "Quit")).clicked() {
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

/// File ▸ Open recent: the projects opened and saved lately, newest first,
/// each with the folder it is in. The open one is left out.
fn recent_menu(state: &mut AppState, ui: &mut egui::Ui) {
    let open = state.project_path.clone();
    let recent: Vec<std::path::PathBuf> =
        state.recent_projects.iter().filter(|p| Some(*p) != open.as_ref()).cloned().collect();
    ui.add_enabled_ui(!recent.is_empty(), |ui| {
        ui.menu_button(theme::icon_text(ic::CLOCK_COUNTER_CLOCKWISE, "Open recent"), |ui| {
            ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
            let part = |p: Option<&std::ffi::OsStr>, max| ellipsize_middle(&p.unwrap_or_default().to_string_lossy(), max);
            for path in recent {
                let folder = part(path.parent().and_then(|d| d.file_name()), 24);
                if ui
                    .add(egui::Button::new(part(path.file_name(), 36)).shortcut_text(folder))
                    .on_hover_text(path.display().to_string())
                    .clicked()
                {
                    state.request(Pending::OpenRecent(path));
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("Clear list").clicked() {
                state.recent_projects.clear();
                ui.close_menu();
            }
        });
    });
}

/// File ▸ Import: what comes in as a new layer.
fn import_menu(state: &mut AppState, ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    type Run = fn(&mut AppState);
    let items: [(&str, &str, Run); 5] = [
        (ic::IMAGE, "Image…", AppState::import_image),
        (ic::IMAGES, "PNG sequence…", AppState::import_png_sequence),
        (ic::FILM_REEL, "Video…", AppState::open_video_import),
        (ic::FILM_STRIP, "Animated GIF…", AppState::open_gif_import),
        (ic::FILE_IMAGE, "WebP…", AppState::open_webp_import),
    ];
    for (icon, label, run) in items {
        if ui.button(theme::icon_text(icon, label)).clicked() {
            run(state);
            ui.close_menu();
        }
    }
    if ui
        .button(theme::icon_text(ic::FILE_ARROW_DOWN, "Krita document (.kra)…"))
        .on_hover_text("Its paint layers, under the active layer")
        .clicked()
    {
        state.import_kra();
        ui.close_menu();
    }
    ui.separator();
    menu_action(
        state,
        ui,
        ic::CLIPBOARD,
        "Image from the clipboard",
        Action::PasteImage,
        "As a background layer under the active one",
    );
}

/// File ▸ Export: the frame on screen, and every format an animation goes
/// out in.
fn export_menu(state: &mut AppState, ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    if ui.button(theme::icon_text(ic::IMAGE, "This frame as a PNG…")).clicked() {
        state.save_frame_png();
        ui.close_menu();
    }
    ui.separator();
    for (icon, label, kind) in [
        (ic::IMAGES, "PNG sequence…", ExportKind::PngSequence),
        (ic::FILM_REEL, "Animated GIF…", ExportKind::Gif),
        (ic::FILE_IMAGE, "Animated WebP…", ExportKind::Webp),
        (ic::FILM_STRIP, "MP4…", ExportKind::Mp4),
        (ic::GRID_FOUR, "Sprite sheet…", ExportKind::SpriteSheet),
    ] {
        if ui.button(theme::icon_text(icon, label)).clicked() {
            open_export(state, kind);
            ui.close_menu();
        }
    }
    if ui.button(theme::icon_text(ic::FILE_ARROW_UP, "Krita document (.kra)…")).clicked() {
        state.export_kra();
        ui.close_menu();
    }
}

/// File ▸ Krita, and the mark on the menu bar while linked: how the link
/// stands, and what can be done about it.
fn krita_menu(state: &mut AppState, ui: &mut egui::Ui) {
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    let line = match state.krita_linked_layers() {
        None => "Not linked".to_string(),
        Some(names) => {
            const SHOWN: usize = 4;
            let more = names.len().saturating_sub(SHOWN);
            let mut list: Vec<String> = names.iter().take(SHOWN).map(|n| ellipsize_middle(n, 20)).collect();
            if more > 0 {
                list.push(format!("{more} more"));
            }
            format!("Linked: {}", list.join(", "))
        }
    };
    ui.label(egui::RichText::new(line).small().color(theme::text_muted()));
    ui.separator();
    if ui
        .add_enabled(
            state.krita_sending().is_none(),
            egui::Button::new(theme::icon_text(ic::PAINT_BRUSH, krita_menu_label(state, false))),
        )
        .on_hover_text(
            "Opens the project in Krita as an animation. Each time you save \
             there, the drawings, timing and layers you changed come back \
             here as one undo step.\n\nReference layers and layers named …-x \
             stay here; Krita layers named …-x stay in Krita.",
        )
        .clicked()
    {
        state.edit_in_krita(state.project.current_layer, None);
        ui.close_menu();
    }
    if state.krita_linked()
        && ui
            .button(theme::icon_text(ic::LINK_BREAK, "Stop Krita link"))
            .on_hover_text("Stop bringing Krita saves back here")
            .clicked()
    {
        state.stop_krita_link();
        ui.close_menu();
    }
    ui.separator();
    let helper_label = if !crate::krita_helper::installed() {
        "Install Krita helper…"
    } else if crate::krita_helper::outdated() {
        "Update Krita helper…"
    } else {
        "Reinstall Krita helper…"
    };
    if ui
        .button(theme::icon_text(ic::PUZZLE_PIECE, helper_label))
        .on_hover_text(
            "Puts a small plugin in Krita's plugin folder so Send to Krita again \
             reloads the file in Krita by itself — no closing and reopening. \
             Enable \u{201c}Animator Link\u{201d} in Krita afterwards.",
        )
        .clicked()
    {
        state.install_krita_helper();
        ui.close_menu();
    }
    if ui
        .button(theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import Krita brushes…"))
        .on_hover_text("Copy brushes from your Krita into this app's brush picker")
        .clicked()
    {
        state.open_krita_import();
        ui.close_menu();
    }
}

/// How tall the saved-preset list may grow before it scrolls, in points —
/// about six rows, so a long list never pushes Create off the screen.
const PRESET_LIST_MAX_H: f32 = 170.0;

/// One-click sizes, written landscape: a canvas in New project, a camera
/// frame in the Camera panel.
const SIZE_PRESETS: [(&str, u32, u32); 6] = [
    ("HD 720p", 1280, 720),
    ("Full HD", 1920, 1080),
    ("2K", 2048, 1080),
    ("4K UHD", 3840, 2160),
    ("6K", 6144, 3456),
    ("8K", 7680, 4320),
];

/// The longest side a camera frame may have: a canvas's limit, the largest
/// texture a GPU takes.
const MAX_SIDE: u32 = 16384;

/// The speeds a project plays at. New project and the Timeline share it: a
/// field clamps the value it shows, so a narrower one would slow a project
/// down just by being drawn.
const FPS_RANGE: std::ops::RangeInclusive<f32> = 1.0..=120.0;

/// Landscape / Portrait over a size, swapping the two when the other one is
/// picked. Returns whether it did.
///
/// Orientation is read back out of the numbers rather than stored, so the
/// toggle can never disagree with a size the user typed by hand. A square
/// reads as landscape.
fn orientation_toggle(ui: &mut egui::Ui, w: &mut u32, h: &mut u32) -> bool {
    let landscape = *w >= *h;
    let mut want = landscape;
    if ui
        .selectable_label(landscape, theme::icon_text(ic::MONITOR, "Landscape"))
        .clicked()
    {
        want = true;
    }
    if ui
        .selectable_label(!landscape, theme::icon_text(ic::DEVICE_MOBILE, "Portrait"))
        .clicked()
    {
        want = false;
    }
    if want != landscape {
        std::mem::swap(w, h);
    }
    want != landscape
}

/// `w`×`h` scaled down, aspect kept, until neither side passes `max`.
fn fit_side(w: u32, h: u32, max: u32) -> (u32, u32) {
    if w <= max && h <= max {
        return (w, h);
    }
    let s = max as f64 / w.max(h) as f64;
    let fit = |d: u32| ((d as f64 * s).round() as u32).clamp(1, max);
    (fit(w), fit(h))
}

fn new_project_dialog(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_new_project {
        return;
    }
    state.new_project_cfg.clipboard.poll();
    ctx.request_repaint_after(crate::io::image_import::CLIPBOARD_POLL);
    let mut open = true;
    let mut create = false;
    let mut cancel = false;
    // Saved-preset actions, applied after the window closure like the
    // create / cancel flags above.
    let mut apply = None;
    let mut star = None;
    let mut delete = None;
    let mut start_rename = None;
    let mut rename_commit = false;
    let mut rename_cancel = false;
    let mut save = false;
    egui::Window::new(theme::icon_text(ic::FILE_PLUS, "New project"))
        .open(&mut open)
        .default_pos([400.0, 200.0])
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label("Width:");
                ui.add(
                    egui::DragValue::new(&mut state.new_project_cfg.width)
                        .range(1..=16384)
                        .speed(1),
                );
                ui.label("Height:");
                ui.add(
                    egui::DragValue::new(&mut state.new_project_cfg.height)
                        .range(1..=16384)
                        .speed(1),
                );
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let cfg = &mut state.new_project_cfg;
                orientation_toggle(ui, &mut cfg.width, &mut cfg.height);
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.label("FPS:");
                ui.add(
                    egui::DragValue::new(&mut state.new_project_cfg.fps)
                        .range(FPS_RANGE)
                        .speed(0.5),
                );
            });

            ui.add_space(8.0);
            theme::section_header(ui, ic::RECTANGLE, "Presets");
            ui.horizontal(|ui| {
                // The table is written landscape; a preset is flipped to
                // whichever orientation is currently selected, so picking one
                // doesn't quietly undo the choice.
                let landscape = state.new_project_cfg.width >= state.new_project_cfg.height;
                for &(label, w, h) in &SIZE_PRESETS {
                    if ui.button(label).clicked() {
                        let (w, h) = if landscape { (w, h) } else { (h, w) };
                        state.new_project_cfg.width = w;
                        state.new_project_cfg.height = h;
                    }
                }
                // The clipboard image's size as it is: the point is to match
                // it, so the orientation above doesn't flip it.
                let clip = state
                    .new_project_cfg
                    .clipboard
                    .size
                    .map(|(w, h)| fit_side(w, h, MAX_SIDE));
                let label = match clip {
                    Some((w, h)) => format!("Clipboard {w}×{h}"),
                    None => "Clipboard".to_owned(),
                };
                if ui
                    .add_enabled(
                        clip.is_some(),
                        egui::Button::new(theme::icon_text(ic::CLIPBOARD, &label)),
                    )
                    .on_hover_text("The size of the image on the clipboard")
                    .on_disabled_hover_text("No image on the clipboard")
                    .clicked()
                {
                    if let Some((w, h)) = clip {
                        state.new_project_cfg.width = w;
                        state.new_project_cfg.height = h;
                    }
                }
            });

            ui.add_space(8.0);
            theme::section_header(ui, ic::BOOKMARK_SIMPLE, "My presets");
            let replacing = state.preset_named(&state.new_project_cfg.preset_name).is_some();
            let (presets, cfg) = (&state.project_presets, &mut state.new_project_cfg);
            if presets.is_empty() {
                ui.label(
                    egui::RichText::new("Name the size above and save it to reuse it.")
                        .color(theme::text_muted())
                        .size(11.0),
                );
            }
            egui::ScrollArea::vertical()
                .id_salt("project_presets")
                .max_height(PRESET_LIST_MAX_H)
                .show(ui, |ui| {
                    for (i, p) in presets.iter().enumerate() {
                        ui.horizontal(|ui| {
                            let star_color = if p.is_default {
                                theme::accent()
                            } else {
                                theme::text_muted()
                            };
                            let tip = if p.is_default {
                                "New project opens on this preset. Click to stop."
                            } else {
                                "Open New project on this preset"
                            };
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(ic::STAR).size(15.0).color(star_color),
                                    )
                                    .min_size(egui::vec2(28.0, 22.0)),
                                )
                                .on_hover_text(tip)
                                .clicked()
                            {
                                star = Some(i);
                            }
                            // Name: click applies, double-click renames inline.
                            let editing = matches!(cfg.preset_rename.as_ref(), Some(r) if r.index == i);
                            if editing {
                                let r = cfg.preset_rename.as_mut().unwrap();
                                let te = ui.add(
                                    egui::TextEdit::singleline(&mut r.buf).desired_width(160.0),
                                );
                                if !r.focused {
                                    te.request_focus();
                                    r.focused = true;
                                }
                                if ui.input(|inp| inp.key_pressed(egui::Key::Escape)) {
                                    rename_cancel = true;
                                } else if te.lost_focus() {
                                    // Covers Enter and clicking away.
                                    rename_commit = true;
                                }
                            } else {
                                let current =
                                    (cfg.width, cfg.height, cfg.fps) == (p.width, p.height, p.fps);
                                let resp = ui
                                    .selectable_label(
                                        current,
                                        format!("{}   {}×{} · {} fps", p.name, p.width, p.height, p.fps),
                                    )
                                    .on_hover_text("Click to use, double-click to rename");
                                if resp.double_clicked() {
                                    start_rename = Some(i);
                                } else if resp.clicked() {
                                    apply = Some(i);
                                }
                            }
                            if theme::icon_button(ui, ic::TRASH, "Delete preset").clicked() {
                                delete = Some(i);
                            }
                        });
                    }
                });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let te = ui.add(
                    egui::TextEdit::singleline(&mut cfg.preset_name)
                        .hint_text("Preset name")
                        .desired_width(160.0),
                );
                let entered = te.lost_focus() && ui.input(|inp| inp.key_pressed(egui::Key::Enter));
                let named = !cfg.preset_name.trim().is_empty();
                let (label, tip) = if replacing {
                    ("Replace preset", "Overwrite the saved preset with this name")
                } else {
                    ("Save preset", "Save the size and FPS above under this name")
                };
                if ui
                    .add_enabled(named, egui::Button::new(theme::icon_text(ic::FLOPPY_DISK, label)))
                    .on_hover_text(tip)
                    .on_disabled_hover_text("Type a name first")
                    .clicked()
                    || (named && entered)
                {
                    save = true;
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(theme::icon_text(ic::CHECK, "Create")).clicked() {
                    create = true;
                }
                if ui.button(theme::icon_text(ic::X, "Cancel")).clicked() {
                    cancel = true;
                }
            });
        });

    // Process the result outside the egui closure to avoid borrow conflicts.
    if rename_cancel {
        state.new_project_cfg.preset_rename = None;
    } else if rename_commit {
        if let Some(r) = state.new_project_cfg.preset_rename.take() {
            // A blank or clashing name keeps the old one, like a layer rename.
            state.rename_preset(r.index, &r.buf);
        }
    } else if let Some(i) = start_rename {
        state.new_project_cfg.preset_rename = Some(crate::app::LayerRename {
            index: i,
            buf: state.project_presets[i].name.clone(),
            focused: false,
        });
    }
    if let Some(i) = delete {
        state.delete_preset(i);
    } else if let Some(i) = star {
        state.toggle_default_preset(i);
    } else if let Some(i) = apply {
        state.apply_preset(i);
    }
    if save {
        state.save_preset();
    }
    if create {
        let (width, height, fps) = (
            state.new_project_cfg.width.max(1),
            state.new_project_cfg.height.max(1),
            state.new_project_cfg.fps.max(1.0),
        );
        state.show_new_project = false;
        state.request(Pending::New { width, height, fps });
    } else if cancel || !open {
        state.show_new_project = false;
    }
}

/// Open the shared export dialog for `kind`, on the whole timeline unless the
/// user narrowed the range on this project.
fn open_export(state: &mut AppState, kind: ExportKind) {
    state.export_cfg.kind = kind;
    state.export_cfg.offer_range(state.project.frame_count.saturating_sub(1));
    state.show_export = true;
}

/// Inclusive start/end frame picker: dual-knob slider plus exact inputs.
/// Shared by the export dialog and the import range dialog so the two cannot
/// drift apart.
fn frame_range_ui(ui: &mut egui::Ui, start: &mut usize, end: &mut usize, last: usize) {
    crate::ui::widgets::range_slider(ui, start, end, 0, last);
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.label("Start:");
        ui.add(egui::DragValue::new(start).range(0..=last).speed(1));
        ui.add_space(12.0);
        ui.label("End:");
        ui.add(egui::DragValue::new(end).range(0..=last).speed(1));
    });
    if start > end {
        *end = *start;
    }
}

/// One modal for every export format: the frame range applies to all of them,
/// and the format-specific controls are only a few widgets each.
fn export_dialog(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_export {
        return;
    }
    let kind = state.export_cfg.kind;
    let last = state.project.frame_count.saturating_sub(1);
    let loop_start = state.project.loop_start.min(last);
    let loop_end = state.project.loop_end.saturating_sub(1).min(last);

    let mut open = true;
    let mut export = false;
    let mut cancel = false;
    egui::Window::new(theme::icon_text(ic::FILM_STRIP, kind.title()))
        .open(&mut open)
        .default_pos([380.0, 180.0])
        .default_width(400.0)
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            let (out_w, out_h) = state.project.output_size();
            ui.label(format!(
                "{} x {} @ {:.0} fps - {} frames",
                out_w, out_h, state.project.fps, state.project.frame_count,
            ));
            ui.add_space(8.0);

            theme::section_header(ui, ic::FILM_REEL, "Frames");
            frame_range_ui(
                ui,
                &mut state.export_cfg.start,
                &mut state.export_cfg.end,
                last,
            );
            if ui
                .button("Use loop range")
                .on_hover_text("The frames playback goes round, as marked on the Timeline's frame numbers")
                .clicked()
            {
                state.export_cfg.start = loop_start;
                state.export_cfg.end = loop_end.max(loop_start);
            }

            let count = state.export_cfg.end.saturating_sub(state.export_cfg.start) + 1;

            if kind != ExportKind::SpriteSheet {
                ui.add_space(6.0);
                theme::section_header(ui, ic::REPEAT, "Playback");
                // A camera move stretched over loops says what the drawings
                // do under it; the tick here would be a second opinion.
                let stretched = state.project.camera_loops() > 1;
                if stretched {
                    ui.label(
                        egui::RichText::new(format!(
                            "The camera's move spans {} loops ({}) — set in the Camera panel.",
                            state.project.camera_loops(),
                            state.project.camera_opts.fill.label()
                        ))
                        .small()
                        .color(theme::text_muted()),
                    );
                }
                ui.add_enabled(
                    !stretched,
                    egui::Checkbox::new(
                        &mut state.export_cfg.ping_pong,
                        "Ping-pong (forward, then back)",
                    ),
                );
                // A GIF or WebP repeats by itself; only files with an end
                // need a length.
                if matches!(kind, ExportKind::Mp4 | ExportKind::PngSequence) {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut state.export_cfg.loop_on, "Loop to");
                        ui.add_enabled(
                            state.export_cfg.loop_on,
                            egui::DragValue::new(&mut state.export_cfg.loop_secs)
                                .range(0.1..=3600.0)
                                .speed(0.1)
                                .max_decimals(2)
                                .suffix(" s"),
                        );
                    });
                    ui.label(
                        egui::RichText::new("Rounds up to whole loops, so it repeats seamlessly.")
                            .small()
                            .color(theme::text_muted()),
                    );
                }
                if kind == ExportKind::Webp {
                    ui.horizontal(|ui| {
                        ui.checkbox(&mut state.export_cfg.webp_stop, "Stop after");
                        let plays = state.export_cfg.webp_plays;
                        ui.add_enabled(
                            state.export_cfg.webp_stop,
                            egui::DragValue::new(&mut state.export_cfg.webp_plays)
                                .range(1..=u16::MAX)
                                .speed(0.1)
                                .suffix(if plays == 1 { " play" } else { " plays" }),
                        );
                    });
                    ui.label(
                        egui::RichText::new("Off, it repeats forever, like a GIF.")
                            .small()
                            .color(theme::text_muted()),
                    );
                }
            }
            let order = state.export_info(kind);

            match kind {
                ExportKind::Mp4 => {
                    ui.add_space(6.0);
                    theme::section_header(ui, ic::SLIDERS, "Encoding");
                    ui.add(
                        egui::Slider::new(&mut state.export_cfg.mp4.crf, 0..=51)
                            .text("Quality (CRF)"),
                    );
                    ui.label(
                        egui::RichText::new(
                            "Lower = better quality, larger file. 18 is visually lossless.",
                        )
                        .small()
                        .color(theme::text_muted()),
                    );
                    ui.add_space(6.0);
                    egui::ComboBox::from_label("Preset")
                        .selected_text(
                            MP4_PRESETS[state.export_cfg.mp4.preset_idx.min(MP4_PRESETS.len() - 1)],
                        )
                        .show_ui(ui, |ui| {
                            for (i, preset) in MP4_PRESETS.iter().enumerate() {
                                ui.selectable_value(
                                    &mut state.export_cfg.mp4.preset_idx,
                                    i,
                                    *preset,
                                );
                            }
                        });
                    ui.label(
                        egui::RichText::new("Slower preset = smaller file, longer encode.")
                            .small()
                            .color(theme::text_muted()),
                    );
                }
                ExportKind::SpriteSheet => {
                    ui.add_space(6.0);
                    theme::section_header(ui, ic::GRID_FOUR, "Grid");
                    ui.horizontal(|ui| {
                        ui.label("Columns:");
                        ui.add(
                            egui::DragValue::new(&mut state.export_cfg.sheet_columns)
                                .range(0..=64)
                                .speed(1),
                        )
                        .on_hover_text("0 = auto (near-square)");
                        ui.add_space(12.0);
                        ui.label("Padding:");
                        ui.add(
                            egui::DragValue::new(&mut state.export_cfg.sheet_padding)
                                .range(0..=64)
                                .speed(1),
                        )
                        .on_hover_text("Transparent gutter between cells");
                    });
                }
                _ => {}
            }

            ui.add_space(6.0);
            theme::section_header(ui, ic::STACK, "Layers");
            ui.radio_value(&mut state.export_cfg.separate, false, "All visible layers as one");
            ui.radio_value(
                &mut state.export_cfg.separate,
                true,
                "Each group and loose layer on its own",
            );
            if state.export_cfg.separate {
                export_passes_ui(ui, state, kind);
            }

            ui.add_space(6.0);
            // Say how big this gets *before* the user waits for it: a long range
            // at 4K makes a sheet tens of thousands of pixels wide.
            let summary = match kind {
                ExportKind::SpriteSheet => {
                    let (cols, rows) =
                        crate::io::sprite_sheet::grid(count, state.export_cfg.sheet_columns);
                    let (sw, sh) = crate::io::sprite_sheet::sheet_size(
                        out_w,
                        out_h,
                        cols,
                        rows,
                        state.export_cfg.sheet_padding,
                    );
                    format!("{count} frames - {cols}x{rows} grid - {sw} x {sh} px")
                }
                // Same rule as `png_seq::export_to`: numbered by position once
                // any frame shows twice.
                ExportKind::PngSequence if order.frames > count => format!(
                    "{} files, frame_0000.png to frame_{:04}.png",
                    order.frames,
                    order.frames - 1
                ),
                ExportKind::PngSequence => format!(
                    "{count} files, frame_{:04}.png to frame_{:04}.png",
                    state.export_cfg.start, state.export_cfg.end
                ),
                _ if order.loops > 1 => format!(
                    "{} loops of {} frames - {} frames - {:.1}s at {:.0} fps",
                    order.loops,
                    order.cycle,
                    order.frames,
                    order.secs,
                    state.project.fps
                ),
                _ => format!(
                    "{} frames - {:.1}s at {:.0} fps",
                    order.frames,
                    order.secs,
                    state.project.fps
                ),
            };
            ui.label(
                egui::RichText::new(summary)
                    .color(theme::text_muted())
                    .size(11.0),
            );

            ui.add_space(8.0);
            ui.separator();
            let nothing = state.export_cfg.separate
                && !state.export_cfg.with_flat
                && state.export_passes().is_empty();
            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!nothing, egui::Button::new(theme::icon_text(ic::CHECK, "Export")))
                    .clicked()
                {
                    export = true;
                }
                if ui.button(theme::icon_text(ic::X, "Cancel")).clicked() {
                    cancel = true;
                }
            });
        });

    // Handle the result outside the closure to avoid borrowing `state` twice.
    if export {
        state.show_export = false;
        state.start_export();
    } else if cancel || !open {
        state.show_export = false;
    }
}

/// Longest layer name the export dialog's pass list shows whole; past it the
/// name is cut, so a long one can't widen the dialog for good.
const PASS_NAME_CHARS: usize = 32;

/// The export dialog's passes: a tick per group and loose layer (see
/// [`crate::io::passes`]), whether to write the flat export too, where the
/// passes go, and what won't come out as it looks.
fn export_passes_ui(ui: &mut egui::Ui, state: &mut AppState, kind: ExportKind) {
    let rows = crate::io::passes::rows(&state.project);
    if rows.is_empty() {
        ui.label(
            egui::RichText::new("Nothing visible to export.").small().color(theme::text_muted()),
        );
        return;
    }
    ui.indent("export_passes", |ui| export_pass_rows(ui, state, kind, &rows));
}

/// A layer name cut to [`PASS_NAME_CHARS`], marked where it was cut.
fn pass_label(name: &str) -> String {
    let mut short: String = name.chars().take(PASS_NAME_CHARS).collect();
    if name.chars().count() > PASS_NAME_CHARS {
        short.push('…');
    }
    short
}

/// [`export_passes_ui`]'s body, under the option it belongs to.
fn export_pass_rows(ui: &mut egui::Ui, state: &mut AppState, kind: ExportKind, rows: &[usize]) {
    let muted = |ui: &mut egui::Ui, text: String| {
        ui.label(egui::RichText::new(text).small().color(theme::text_muted()));
    };
    let warn = |ui: &mut egui::Ui, text: String| {
        ui.label(egui::RichText::new(text).small().color(theme::warn()));
    };
    egui::ScrollArea::vertical()
        .id_salt("export_pass_list")
        .max_height(150.0)
        .show(ui, |ui| {
            for &li in rows {
                let layer = &state.project.layers[li];
                let uid = layer.uid;
                let name = pass_label(&layer.name);
                let label = if layer.is_group() {
                    format!("{} {name}", ic::FOLDER_SIMPLE)
                } else {
                    name
                };
                let mut on = !state.export_cfg.skipped.contains(&uid);
                if ui.checkbox(&mut on, label).changed() {
                    if on {
                        state.export_cfg.skipped.remove(&uid);
                    } else {
                        state.export_cfg.skipped.insert(uid);
                    }
                }
            }
        });
    ui.checkbox(&mut state.export_cfg.with_flat, "Also export all of them as one");

    let passes = state.export_passes();
    // The bottom pass for the example: most often the background.
    let first = pass_label(passes.last().map_or("Background", |(_, n)| n.as_str()));
    let ext = match kind {
        ExportKind::PngSequence => "",
        ExportKind::Gif => "gif",
        ExportKind::Webp => "webp",
        ExportKind::Mp4 => "mp4",
        ExportKind::SpriteSheet => "png",
    };
    if kind == ExportKind::PngSequence {
        muted(ui, format!("A folder per pass in the folder you pick, as {first}/frame_….png"));
    } else {
        muted(ui, format!("A file per pass beside the one you pick, as …_{first}.{ext}"));
    }
    match kind {
        ExportKind::Gif => warn(ui, "GIF transparency is on or off: soft edges come out hard.".into()),
        ExportKind::Mp4 => warn(ui, "MP4 has no transparency: each pass is on black.".into()),
        _ => {}
    }
    let picked: Vec<usize> = passes.iter().map(|(li, _)| *li).collect();
    for li in crate::io::passes::mixes_outside(&state.project, rows, &picked) {
        let layer = &state.project.layers[li];
        let name = pass_label(&layer.name);
        warn(
            ui,
            format!("{name} is set to {}: on its own it has nothing under it to mix with.", layer.blend.label()),
        );
    }
}

/// Start/end frame-range picker for video / GIF / WebP import (dual-knob slider plus
/// exact numeric inputs, with live previews of the start/end frames). The active
/// layer is untouched; the chosen range is laid onto a new layer from frame 0.
fn import_range_dialog(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_import_range {
        return;
    }

    // Snapshot the range outside the window closure so the closure never borrows
    // `state` (lets us pull preview textures without borrow conflicts).
    let (total, mut start, mut end) = match &state.import_range {
        Some(st) => (st.total, st.start, st.end),
        None => return,
    };
    let last = total.saturating_sub(1);

    // Ensure previews for the two endpoints are loaded / loading, then grab the
    // (cheap, Arc-backed) texture handles to draw inside the closure.
    state.request_preview(ctx, start);
    state.request_preview(ctx, end);
    let start_tex = state.preview_tex.get(&start).cloned();
    let end_tex = state.preview_tex.get(&end).cloned();

    let mut open = true;
    let mut confirm = false;
    let mut cancel = false;
    egui::Window::new(theme::icon_text(ic::FILM_REEL, "Import frame range"))
        .open(&mut open)
        .default_pos([360.0, 140.0])
        .default_width(400.0)
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.label(
                egui::RichText::new(format!(
                    "{total} source frames. Pick the range — frames map onto the timeline starting at frame 0.",
                ))
                .color(theme::text_muted())
                .size(11.0),
            );
            ui.add_space(8.0);

            ui.horizontal_top(|ui| {
                preview_box(ui, "Start", start, &start_tex);
                ui.add_space(12.0);
                preview_box(ui, "End", end, &end_tex);
            });
            ui.add_space(10.0);

            frame_range_ui(ui, &mut start, &mut end, last);
            let count = end - start + 1;
            ui.add_space(4.0);
            ui.label(
                egui::RichText::new(format!("{count} frame(s) will be imported."))
                    .color(theme::text_muted())
                    .size(11.0),
            );

            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button(theme::icon_text(ic::CHECK, "Import")).clicked() {
                    confirm = true;
                }
                if ui.button(theme::icon_text(ic::X, "Cancel")).clicked() {
                    cancel = true;
                }
            });
        });

    // Write the adjusted range back.
    if let Some(st) = state.import_range.as_mut() {
        st.start = start.min(last);
        st.end = end.min(last);
    }

    if confirm {
        state.confirm_import_range();
    } else if cancel || !open {
        state.cancel_import_range();
    }
}

/// One labelled preview thumbnail (or a spinner while it loads).
fn preview_box(ui: &mut egui::Ui, label: &str, idx: usize, tex: &Option<egui::TextureHandle>) {
    ui.vertical(|ui| {
        ui.label(
            egui::RichText::new(format!("{label}: frame {idx}"))
                .color(theme::text_muted())
                .size(11.0),
        );
        let target_w = 170.0;
        match tex {
            Some(t) => {
                let s = t.size_vec2();
                let scale = (target_w / s.x.max(1.0)).min(1.0);
                ui.add(egui::Image::new(egui::load::SizedTexture::new(t.id(), s * scale)));
            }
            None => {
                ui.add_sized([target_w, target_w * 0.6], egui::Spinner::new());
            }
        }
    });
}

/// Modal "busy" overlay shown while a background import job runs.
/// Transient "saved" confirmation. Ctrl+S no longer opens a dialog, so this is
/// the only sign the write happened at all.
fn save_toast(state: &mut AppState, ctx: &egui::Context) {
    // A write runs on a worker thread, so without this there would be no sign
    // at all between pressing Save and the toast arriving.
    if state.save_job.is_some() {
        egui::Area::new(egui::Id::new("save_toast"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -28.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style())
                    .fill(theme::bg_panel())
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.add(egui::Spinner::new().size(14.0));
                            ui.label(egui::RichText::new("Saving…").color(theme::text()));
                        });
                    });
            });
        return;
    }
    let Some((msg, deadline)) = state.save_toast.clone() else {
        return;
    };
    let now = std::time::Instant::now();
    let Some(left) = deadline.checked_duration_since(now) else {
        state.save_toast = None;
        return;
    };
    // Keep the frames coming, or the toast lingers until the next mouse move.
    ctx.request_repaint_after(left);
    // Fade over the last half second.
    let a = (left.as_secs_f32() / 0.5).clamp(0.0, 1.0);
    let fade = |c: Color32| c.gamma_multiply(a);

    egui::Area::new(egui::Id::new("save_toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -28.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(fade(theme::bg_panel()))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(ic::CHECK_CIRCLE)
                                .color(fade(theme::accent()))
                                .size(15.0),
                        );
                        ui.label(
                            egui::RichText::new(msg).color(fade(theme::text())),
                        );
                    });
                });
        });
}

/// `name` cut to `max` characters by dropping the middle of its stem, so the
/// start and the end — the extension, and a version or shot number before
/// it — still show.
fn ellipsize_middle(name: &str, max: usize) -> String {
    if name.chars().count() <= max {
        return name.to_string();
    }
    let (stem, ext) = match name.rfind('.') {
        Some(i) if i > 0 && name.len() - i <= 8 => name.split_at(i),
        _ => (name, ""),
    };
    let keep = max.saturating_sub(ext.chars().count() + 1);
    let tail = keep / 3;
    let head = keep - tail;
    let n = stem.chars().count();
    let mut out: String = stem.chars().take(head).collect();
    out.push('…');
    out.extend(stem.chars().skip(n - tail));
    out.push_str(ext);
    out
}

/// How the Blender link stands, in a line, and whether it is a problem.
fn blender_status_line(state: &AppState) -> (String, bool) {
    match state.blender.status() {
        BlenderStatus::Linked(p) => (
            format!("Linked: {} (Blender {})", ellipsize_middle(&p.file, 32), p.blender),
            false,
        ),
        BlenderStatus::Waiting(port) => (format!("Waiting for Blender on port {port}"), false),
        BlenderStatus::Outdated(p) => (format!("The add-on in Blender {} is out of date", p.blender), true),
        BlenderStatus::Off => ("Off — Settings › Blender".to_string(), false),
        BlenderStatus::Failed(e) => (e.to_string(), true),
    }
}

/// File ▸ Blender: how the link stands, then its actions — each one job.
fn blender_menu(state: &mut AppState, ui: &mut egui::Ui) {
    ui.menu_button(theme::icon_text(ic::CUBE, "Blender"), |ui| {
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        let (line, warn) = blender_status_line(state);
        let color = if warn { theme::warn() } else { theme::text_muted() };
        ui.label(egui::RichText::new(line).small().color(color));
        ui.separator();
        let ready = state.blender.ready();
        let why = if state.blender.busy() {
            "Blender is busy with the last request"
        } else {
            "No Blender is linked — see the line above"
        };
        if ui
            .add_enabled(ready, egui::Button::new(theme::icon_text(ic::PERSPECTIVE, "Get perspective from camera")))
            .on_hover_text(
                "A floor grid as Blender's scene camera sees it: the floor at the 3D cursor's \
                 height, in one-unit cells. Keyed on every frame when the camera moves. Run it \
                 again to update the same grid.",
            )
            .on_disabled_hover_text(why)
            .clicked()
        {
            state.blender_get_perspective();
            ui.close_menu();
        }
        if ui
            .add_enabled(ready, egui::Button::new(theme::icon_text(ic::VIDEO_CAMERA, "Camera view to background")))
            .on_hover_text(
                "Blender's camera view on this frame, drawn the way its 3D Viewport shows it \
                 (overlays too, when they're on), onto the \u{201c}Blender camera\u{201d} layer at the bottom — in place of the \
                 drawing this frame shows there.",
            )
            .on_disabled_hover_text(why)
            .clicked()
        {
            state.blender_grab_frame();
            ui.close_menu();
        }
        if ui
            .add_enabled(ready, egui::Button::new(theme::icon_text(ic::FILM_STRIP, "Camera frames to background…")))
            .on_hover_text("Blender's camera view on a range of frames, onto the \u{201c}Blender camera\u{201d} layer")
            .on_disabled_hover_text(why)
            .clicked()
        {
            state.open_blender_grab_dialog();
            ui.close_menu();
        }
        let again = format!("Grab again ({})", state.blender.grab_again_text());
        let key = Some(Action::BlenderGrabAgain);
        if ui
            .add_enabled(ready, menu_item(state, ic::ARROWS_CLOCKWISE, &again, key))
            .on_hover_text("The last grab once more, for what has changed in Blender since")
            .on_disabled_hover_text(why)
            .clicked()
        {
            state.blender_grab_again();
            ui.close_menu();
        }
        ui.separator();
        let key = Some(Action::BlenderSendPerspective);
        if ui
            .add_enabled(ready, menu_item(state, ic::PAPER_PLANE_TILT, "Send perspective to Blender", key))
            .on_hover_text(
                "Makes a camera in Blender that sees the active grid as it shows here, and looks \
                 through it: the grid's floor at Blender's 3D cursor. It is a camera of its own, \
                 \u{201c}Animator camera\u{201d}, updated each time; yours are left alone. The render size \
                 changes only if its shape isn't this project's.",
            )
            .on_disabled_hover_text(why)
            .clicked()
        {
            state.blender_send_perspective();
            ui.close_menu();
        }
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("One cell is").color(theme::text_muted()));
            ui.add(
                egui::DragValue::new(&mut state.blender.cell_size)
                    .range(0.001..=1000.0)
                    .speed(0.01)
                    .max_decimals(3)
                    .suffix(" units"),
            )
            .on_hover_text("How big a cell of the grid is in Blender. A unit there is a metre unless you changed it.");
        });
        ui.separator();
        if ui
            .button(theme::icon_text(ic::PUZZLE_PIECE, "Save Blender add-on…"))
            .on_hover_text(
                "The Animator Link add-on, to install in Blender once: Edit › Preferences › \
                 Add-ons › Install from Disk. Blender then connects by itself whenever both are open.",
            )
            .clicked()
        {
            state.save_blender_addon();
            ui.close_menu();
        }
    });
}

/// Settings ▸ Blender: listen or not, and on which port.
fn blender_settings(state: &mut AppState, ui: &mut egui::Ui) {
    let mut changed = ui
        .checkbox(&mut state.blender.listen, "Let Blender connect")
        .on_hover_text(
            "Animator listens on this computer only (127.0.0.1) for the Animator Link add-on \
             in Blender. File › Blender has its actions, and the add-on.",
        )
        .changed();
    ui.horizontal(|ui| {
        ui.label("Port");
        changed |= ui
            .add_enabled(
                state.blender.listen,
                egui::DragValue::new(&mut state.blender.port)
                    .range(1024..=65535)
                    .speed(0.0)
                    .update_while_editing(false),
            )
            .on_hover_text(
                "The port Animator tries first. If Windows won't allow it, Animator listens on a free \
                 one instead; the add-on finds it either way.",
            )
            .changed();
    });
    let (line, warn) = blender_status_line(state);
    let color = if warn { theme::warn() } else { theme::text_muted() };
    ui.label(egui::RichText::new(line).small().color(color));
    if changed {
        state.restart_blender_link();
    }
}

/// File ▸ Blender ▸ Camera frames to background…
fn blender_grab_dialog(state: &mut AppState, ctx: &egui::Context) {
    let Some(mut d) = state.blender.dialog else {
        return;
    };
    let last = state.project.frame_count.saturating_sub(1);
    let full = state.project.output_size();
    let mut open = true;
    let mut grab = false;
    let mut cancel = false;
    egui::Window::new(theme::icon_text(ic::FILM_STRIP, "Camera frames to background"))
        .id(egui::Id::new("window_blender_grab"))
        .open(&mut open)
        .default_pos([380.0, 180.0])
        .default_width(360.0)
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.add(
                egui::Label::new(
                    egui::RichText::new(
                        "Blender's camera view on each frame, drawn the way its 3D Viewport shows \
                         it (overlays too, when they're on), onto the \u{201c}Blender camera\u{201d} \
                         layer. It keeps the shape of \
                         Blender's camera, fitted inside the camera frame. Frames are matched by time \
                         from Blender's start frame.",
                    )
                    .small()
                    .color(theme::text_muted()),
                )
                .wrap(),
            );
            ui.add_space(8.0);
            theme::section_header(ui, ic::FILM_REEL, "Frames");
            egui::Grid::new("blender_grab_frames")
                .num_columns(2)
                .spacing([10.0, 6.0])
                .show(ui, |ui| {
                    ui.label("From frame");
                    let from_max = if d.to_end { last } else { d.to };
                    ui.add(egui::DragValue::new(&mut d.from).range(0..=from_max).speed(1));
                    ui.end_row();
                    ui.label("To");
                    ui.radio_value(&mut d.to_end, true, format!("The end of the timeline ({last})"));
                    ui.end_row();
                    ui.label("");
                    ui.horizontal(|ui| {
                        ui.radio_value(&mut d.to_end, false, "Frame");
                        let r = ui.add(
                            egui::DragValue::new(&mut d.to)
                                .range(d.from..=crate::app::blender::MAX_GRAB_FRAME)
                                .speed(1),
                        );
                        // Setting a number picks it.
                        if r.changed() || r.gained_focus() || r.drag_started() {
                            d.to_end = false;
                        }
                    });
                    ui.end_row();
                });
            d = d.settled(last);
            if !d.to_end && d.to > last {
                ui.label(
                    egui::RichText::new(format!(
                        "The timeline grows to {} frames (it has {}).",
                        d.to + 1,
                        last + 1
                    ))
                    .small()
                    .color(theme::text_muted()),
                );
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                for (n, label) in [(1, "Every frame"), (2, "On twos"), (3, "On threes")] {
                    ui.selectable_value(&mut d.every, n, label);
                }
            });
            ui.add_space(6.0);
            theme::section_header(ui, ic::IMAGE, "Size");
            ui.checkbox(&mut d.half, "Half size").on_hover_text(
                "Each frame at half the width and height, shown twice as big: a quarter of \
                 the memory.",
            );
            let size = crate::app::blender::grab_size(full, d.half, state.max_tex);
            let (from, to) = d.frames(last);
            let n = (from..=to).step_by(d.every.max(1)).count();
            let mb = n as f64 * size.0 as f64 * size.1 as f64 * 4.0 / (1024.0 * 1024.0);
            let memory = if mb >= 1024.0 { format!("{:.1} GB", mb / 1024.0) } else { format!("{mb:.0} MB") };
            ui.label(
                egui::RichText::new(format!(
                    "{n} frame(s), each up to {} × {} — up to {memory} in memory",
                    size.0, size.1
                ))
                .small()
                .color(theme::text_muted()),
            );
            ui.add_space(8.0);
            ui.separator();
            ui.horizontal(|ui| {
                let ready = state.blender.ready();
                if ui
                    .add_enabled(ready, egui::Button::new(theme::icon_text(ic::CHECK, "Grab")))
                    .on_disabled_hover_text("No Blender is linked, or it is busy")
                    .clicked()
                {
                    grab = true;
                }
                if ui.button(theme::icon_text(ic::X, "Cancel")).clicked() {
                    cancel = true;
                }
            });
        });
    state.blender.remember_dialog(d);
    if grab {
        state.blender.dialog = None;
        state.blender_grab_range(d);
    } else if cancel || !open {
        state.blender.dialog = None;
    } else {
        state.blender.dialog = Some(d);
    }
}

/// A strip at the bottom of the window for work under way: `label`, how far
/// along it is when that can be told, and Stop. `up` is how far off the
/// bottom, so two can show at once. Whether Stop was clicked.
fn progress_strip(ctx: &egui::Context, id: &str, up: f32, label: &str, done: Option<f32>, tip: &str) -> bool {
    let mut stop = false;
    egui::Area::new(egui::Id::new(id))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -up))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style()).fill(theme::bg_panel()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    match done {
                        // The bar moves, so nothing else has to.
                        Some(f) => {
                            ui.label(egui::RichText::new(label).color(theme::text()));
                            ui.add(egui::ProgressBar::new(f).desired_width(120.0));
                        }
                        None => {
                            ui.add(egui::Spinner::new());
                            ui.label(egui::RichText::new(label).color(theme::text()));
                        }
                    }
                    stop = ui.button(theme::icon_text(ic::STOP, "Stop")).on_hover_text(tip).clicked();
                });
            });
        });
    stop
}

/// The export under way. Esc is left out of it: it is for what is under the
/// pen, and drawing goes on.
fn export_progress(state: &mut AppState, ctx: &egui::Context) {
    if let Some((label, done)) = state.export_progress() {
        let tip = "Stop the export. Nothing of it is kept, and a file already there stays as it was";
        if progress_strip(ctx, "export_progress", 160.0, &label, done, tip) {
            state.stop_export();
        }
    }
}

/// A Blender request in flight: what it is doing, how far, and Stop (Esc).
fn blender_progress(state: &mut AppState, ctx: &egui::Context) {
    let Some((label, done)) = state.blender.progress() else {
        return;
    };
    let mut stop = ctx.input(|i| i.key_pressed(egui::Key::Escape));
    stop |= progress_strip(ctx, "blender_progress", 112.0, &label, done, "Stop it (Esc): nothing changes");
    if stop {
        state.cancel_blender_job();
    }
}

/// "Edit in Krita" until a link is live, then what the click does instead.
/// `layer`: the layer menu's, which sends that layer alone.
fn krita_menu_label(state: &AppState, layer: bool) -> &'static str {
    match (state.krita_linked(), layer) {
        (true, false) => "Send to Krita again",
        (false, false) => "Edit in Krita",
        (true, true) => "Send layer to Krita again",
        (false, true) => "Edit layer in Krita",
    }
}

/// Krita-link messages: a send under way, a pull landing, or what a Krita
/// save held that couldn't come across. Sits above the save toast so both can
/// show.
fn krita_toast(state: &mut AppState, ctx: &egui::Context) {
    // Writing the file and waiting on Krita take seconds on a long scene,
    // with nothing else to show for the click.
    if let Some(msg) = state.krita_sending() {
        egui::Area::new(egui::Id::new("krita_toast"))
            .order(egui::Order::Foreground)
            .interactable(false)
            .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0))
            .show(ctx, |ui| {
                egui::Frame::popup(ui.style()).fill(theme::bg_panel()).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new().size(14.0));
                        ui.label(egui::RichText::new(msg).color(theme::text()));
                    });
                });
            });
        return;
    }
    let Some((msg, warn, deadline)) = state.krita_toast.clone() else {
        return;
    };
    let Some(left) = deadline.checked_duration_since(std::time::Instant::now()) else {
        state.krita_toast = None;
        return;
    };
    ctx.request_repaint_after(left);
    let a = (left.as_secs_f32() / 0.5).clamp(0.0, 1.0);
    let fade = |c: Color32| c.gamma_multiply(a);
    let (icon, tint) = if warn {
        (ic::WARNING, Color32::from_rgb(232, 176, 72))
    } else {
        (ic::PAINT_BRUSH, theme::accent())
    };
    egui::Area::new(egui::Id::new("krita_toast"))
        .order(egui::Order::Foreground)
        .interactable(false)
        .anchor(egui::Align2::CENTER_BOTTOM, egui::vec2(0.0, -64.0))
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(fade(theme::bg_panel()))
                .show(ui, |ui| {
                    ui.set_max_width(520.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(icon).color(fade(tint)).size(15.0));
                        ui.add(
                            egui::Label::new(egui::RichText::new(msg).color(fade(theme::text()))).wrap(),
                        );
                    });
                });
        });
}

/// "Save changes before …?" — held up by a close, an Open, a New or a
/// recovery that would drop unsaved work (see `app::autosave`).
/// What a colour replace would go over, in words: how many drawings, on
/// which layers.
fn recolor_scope(state: &AppState) -> String {
    let drawings = match state.recolor_targets().len() {
        0 => "No drawings".to_string(),
        1 => "1 drawing".to_string(),
        n => format!("{n} drawings"),
    };
    if state.recolor.span == RecolorSpan::Picked {
        return format!("{drawings}, as picked in the timeline");
    }
    let layers = state.recolor_layers();
    let on = match layers.as_slice() {
        [] => "no layer that shows and can be edited".to_string(),
        [li] => format!("“{}”", state.project.layers[*li].name),
        many => format!("{} layers", many.len()),
    };
    format!("{drawings} on {on}")
}

/// Replace color: one colour swapped for another across drawings — this
/// frame, the drawings picked in the timeline, a range of frames, or all of
/// them, on the selected layers. See `app/recolor.rs`.
/// Edit ▸ Symmetry: the switches, the radial count, and the axis.
fn symmetry_menu(state: &mut AppState, ui: &mut egui::Ui) {
    // One line an item, keys and all: the menu widens rather than wraps.
    ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
    let label = |text: &str, a: Action| format!("{text}    {}", combo_text(state, a)).trim_end().to_owned();
    let lr = label("Mirror left ↔ right", Action::SymmetryLeftRight);
    let tb = label("Mirror top ↕ bottom", Action::SymmetryTopBottom);
    let radial = label("Radial copies", Action::SymmetryRadial);
    let reset = label("Reset axis", Action::SymmetryReset);
    let open = label("Symmetrize…", Action::Symmetrize);
    let mut on = state.symmetry.left_right;
    if ui.checkbox(&mut on, lr).on_hover_text("Strokes paint their mirror image across the upright axis").changed() {
        state.toggle_mirror_left_right();
    }
    let mut on = state.symmetry.top_bottom;
    if ui.checkbox(&mut on, tb).on_hover_text("Strokes paint their mirror image across the level axis").changed() {
        state.toggle_mirror_top_bottom();
    }
    ui.horizontal(|ui| {
        let mut on = state.symmetry.radial_on;
        let tip = "Strokes paint turned copies round the axis centre. With a mirror on too, \
                   each slice is mirrored: a kaleidoscope.";
        if ui.checkbox(&mut on, radial).on_hover_text(tip).changed() {
            state.toggle_radial();
        }
        let mut n = state.symmetry.radial;
        let r = ui.add(egui::DragValue::new(&mut n).range(RADIAL_MIN..=RADIAL_MAX).speed(0.1).suffix(" slices"));
        if r.on_hover_text("How many slices: drag, or click to type").changed() {
            state.set_radial(n);
        }
    });
    ui.separator();
    let tip = "Back on the canvas centre, upright. Double-clicking the axis's centre dot does the same.";
    if ui.button(reset).on_hover_text(tip).clicked() {
        state.reset_symmetry_axis();
        ui.close_menu();
    }
    if ui.button(open).on_hover_text("Mirror one side of the axis onto the other").clicked() {
        state.show_symmetrize = true;
        ui.close_menu();
    }
}

/// The Symmetrize window: mirror one side of the axis onto the other in the
/// current drawing. While it is open the axis shows, so it can be placed.
fn symmetrize_window(state: &mut AppState, ctx: &egui::Context) {
    if !state.show_symmetrize {
        return;
    }
    let bounded = state.sel_mask.as_ref().is_some_and(|m| !m.is_all());
    let mut open = true;
    let mut go = None;
    egui::Window::new(theme::icon_text(ic::SQUARE_SPLIT_HORIZONTAL, "Symmetrize"))
        .id(egui::Id::new("window_symmetrize"))
        .open(&mut open)
        .default_pos([360.0, 140.0])
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            egui::Grid::new("symmetrize_dirs").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                for (i, d) in SymmetrizeDir::ALL.into_iter().enumerate() {
                    let tip = match d {
                        SymmetrizeDir::LeftToRight => "Clear right of the axis and mirror the left onto it",
                        SymmetrizeDir::RightToLeft => "Clear left of the axis and mirror the right onto it",
                        SymmetrizeDir::TopToBottom => "Clear below the axis and mirror the top onto it",
                        SymmetrizeDir::BottomToTop => "Clear above the axis and mirror the bottom onto it",
                    };
                    // The icon font's arrow: the text font has none.
                    let (from, to) = d.sides();
                    let text = format!("{from} {} {to}", ic::ARROW_RIGHT);
                    if ui.button(text).on_hover_text(tip).clicked() {
                        go = Some(d);
                    }
                    if i % 2 == 1 {
                        ui.end_row();
                    }
                }
            });
            ui.add_space(4.0);
            reach_row(state, ui, "Each is mirrored across the same axis.");
            if bounded {
                ui.label(egui::RichText::new("Inside the selection only.").small().weak());
            }
            ui.label(egui::RichText::new("Drag the axis's dot to place it, its ring to turn it.").small().weak());
        });
    if let Some(d) = go {
        state.symmetrize(d);
    }
    if !open {
        state.show_symmetrize = false;
    }
}

fn recolor_window(state: &mut AppState, ctx: &egui::Context) {
    if !state.recolor.show {
        return;
    }
    let last = state.project.frame_count.saturating_sub(1);
    let has_picked = !state.track_sel.is_empty();
    let bounded = state.sel_mask.as_ref().is_some_and(|m| !m.is_all());
    let scope = recolor_scope(state);
    let any = !state.recolor_targets().is_empty();
    let mut open = true;
    let mut apply = false;
    let mut pick = None;
    egui::Window::new(theme::icon_text(ic::PALETTE, "Replace color"))
        .id(egui::Id::new("window_recolor"))
        .open(&mut open)
        .default_pos([360.0, 140.0])
        .resizable(false)
        .collapsible(false)
        .frame(floating_frame())
        .show(ctx, |ui| {
            let c = &mut state.recolor;
            egui::Grid::new("recolor_wells").num_columns(3).spacing([8.0, 6.0]).show(ui, |ui| {
                ui.label("Replace");
                crate::ui::color_wheel::hsl_edit_button(ui, &mut c.from);
                if theme::icon_button(ui, ic::EYEDROPPER, "Pick the colour to replace from the screen").clicked() {
                    pick = Some(Well::From);
                }
                ui.end_row();
                ui.label("With");
                crate::ui::color_wheel::hsl_edit_button(ui, &mut c.to);
                if theme::icon_button(ui, ic::EYEDROPPER, "Pick the new colour from the screen").clicked() {
                    pick = Some(Well::To);
                }
                ui.end_row();
            });
            ui.add_space(4.0);
            ui.add(egui::Slider::new(&mut c.tolerance, 0..=crate::tools::recolor::MAX_TOLERANCE).text("Tolerance"))
                .on_hover_text(
                    "How far a pixel's red, green and blue may each be from the colour to replace \
                     and still count as it. Grain and noise inside the tolerance are kept.",
                );
            ui.add_space(6.0);
            ui.separator();
            ui.radio_value(&mut c.span, RecolorSpan::Here, "This frame");
            ui.add_enabled_ui(has_picked, |ui| {
                ui.radio_value(&mut c.span, RecolorSpan::Picked, "Drawings selected in the timeline")
            })
            .response
            .on_disabled_hover_text("Select drawings in the timeline first");
            ui.horizontal(|ui| {
                ui.radio_value(&mut c.span, RecolorSpan::Range, "Frames");
                // Numbered from 1, as the frame counter is.
                let (mut a, mut b) = (c.start.min(last) + 1, c.end.min(last) + 1);
                let ra = ui.add(egui::DragValue::new(&mut a).range(1..=last + 1).speed(0.2));
                ui.label("to");
                let rb = ui.add(egui::DragValue::new(&mut b).range(1..=last + 1).speed(0.2));
                if ra.changed() || rb.changed() {
                    c.span = RecolorSpan::Range;
                }
                if ra.changed() && a > b {
                    b = a;
                } else if b < a {
                    a = b;
                }
                (c.start, c.end) = (a - 1, b - 1);
            });
            ui.radio_value(&mut c.span, RecolorSpan::All, "All frames");
            ui.add_space(4.0);
            // One line, whatever the layer is called: a name that wrapped
            // would grow the window.
            let note = if bounded { format!("{scope}, inside the selection") } else { scope };
            ui.add(egui::Label::new(egui::RichText::new(&note).color(theme::text_muted()).size(11.0)).truncate())
                .on_hover_text(note);
            ui.add_space(6.0);
            ui.separator();
            ui.horizontal(|ui| {
                let ready = any && c.from != c.to;
                let replace = ui
                    .add_enabled(ready, egui::Button::new(theme::icon_text(ic::CHECK, "Replace")))
                    .on_hover_text("One undo step")
                    .on_disabled_hover_text(if any {
                        "The two colours are the same"
                    } else {
                        "Nothing to change: select a layer that shows and can be edited"
                    });
                if replace.clicked() {
                    apply = true;
                }
            });
        });
    if let Some(well) = pick {
        state.pick_recolor_well(well);
    }
    if apply {
        state.replace_color();
    }
    if !open {
        state.recolor.show = false;
    }
}

fn unsaved_dialog(state: &mut AppState, ctx: &egui::Context) {
    let Some(pending) = state.unsaved_prompt.clone() else {
        return;
    };
    let name = match state.project_path.as_ref().and_then(|p| p.file_name()) {
        Some(n) => format!("“{}”", n.to_string_lossy()),
        None => "this untitled project".to_string(),
    };
    let mut answer = None;
    egui::Window::new(theme::icon_text(ic::FLOPPY_DISK, "Unsaved changes"))
        .id(egui::Id::new("window_unsaved"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.set_max_width(380.0);
            ui.label(
                egui::RichText::new(format!("Save changes to {name} before {}?", pending.verb()))
                    .color(theme::text()),
            );
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() {
                    answer = Some(Unsaved::Save);
                }
                if ui.button("Don't save").clicked() {
                    answer = Some(Unsaved::Discard);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(Unsaved::Cancel);
                }
            });
        });
    if answer.is_none() && ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
        answer = Some(Unsaved::Cancel);
    }
    if let Some(a) = answer {
        state.answer_unsaved(a);
    }
}

/// How long ago `t` was, in words.
fn ago(t: std::time::SystemTime) -> String {
    let s = std::time::SystemTime::now().duration_since(t).map_or(0, |d| d.as_secs());
    match s {
        0..=59 => "just now".to_string(),
        60..=3599 => format!("{} min ago", s / 60),
        3600..=86_399 => format!("{} h ago", s / 3600),
        _ => match s / 86_400 {
            1 => "yesterday".to_string(),
            d => format!("{d} days ago"),
        },
    }
}

/// Offered at launch: work an earlier run autosaved and never saved,
/// because it crashed or was shut down without asking.
fn recovery_dialog(state: &mut AppState, ctx: &egui::Context) {
    // Out of the way while the unsaved-changes prompt it raised is up: both
    // sit in the middle of the window.
    if !state.autosave.show_recovery || state.autosave.orphans.is_empty() || state.unsaved_prompt.is_some() {
        return;
    }
    let mut recover = None;
    let mut discard = None;
    let mut later = false;
    egui::Window::new(theme::icon_text(ic::CLOCK_COUNTER_CLOCKWISE, "Recover unsaved work"))
        .id(egui::Id::new("window_recovery"))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.label(
                egui::RichText::new(
                    "Animator closed before this work was saved. It was autosaved, \
                     and can be opened again:",
                )
                .color(theme::text()),
            );
            ui.add_space(8.0);
            for o in &state.autosave.orphans {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(o.name()).color(theme::text()).strong());
                        let detail = format!(
                            "autosaved {}  ·  {:.1} MB",
                            ago(o.saved),
                            o.bytes as f64 / (1024.0 * 1024.0)
                        );
                        let detail = ui.label(egui::RichText::new(detail).color(theme::text_muted()).size(11.0));
                        if let Some(src) = &o.source {
                            detail.on_hover_text(src.display().to_string());
                        }
                        if o.source_saved().is_some_and(|f| f > o.saved) {
                            ui.label(
                                egui::RichText::new("The file was saved after this autosave.")
                                    .color(theme::warn())
                                    .size(11.0),
                            );
                        }
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let armed = state.autosave.discard_armed.as_deref() == Some(o.dir.as_path());
                        let label = if armed {
                            egui::RichText::new("Delete for good?").color(theme::warn())
                        } else {
                            egui::RichText::new("Discard")
                        };
                        let d = ui.button(label);
                        let d = if armed {
                            d.on_hover_text("Click again to delete this autosave. It can't be undone.")
                        } else {
                            d
                        };
                        if d.clicked() {
                            discard = Some(o.dir.clone());
                        }
                        if ui.button("Recover").clicked() {
                            recover = Some(o.dir.clone());
                        }
                    });
                });
                ui.add_space(6.0);
            }
            if let Some(e) = &state.autosave.error {
                ui.label(egui::RichText::new(e).color(theme::warn()).size(11.0));
                ui.add_space(4.0);
            }
            ui.separator();
            if ui
                .button("Later")
                .on_hover_text("Keep these for the next time Animator starts.")
                .clicked()
            {
                later = true;
            }
        });
    if let Some(dir) = recover {
        state.autosave.discard_armed = None;
        state.request(Pending::Recover(dir));
    } else if let Some(dir) = discard {
        state.discard_orphan(&dir);
    } else if later {
        state.autosave.discard_armed = None;
        state.autosave.show_recovery = false;
    }
}

/// Modal report for a failed write. Blocking on purpose: a save that silently
/// failed leaves you believing your work is on disk when it isn't.
fn save_error_dialog(state: &mut AppState, ctx: &egui::Context) {
    let Some(msg) = state.save_error.clone() else {
        return;
    };
    let mut save_as = false;
    let dismiss = error_window(ctx, "Save failed", &msg, |ui| {
        save_as = ui.button("Save As…").clicked();
    });

    // Resolve outside the closure so `state` isn't borrowed twice.
    if save_as {
        state.save_error = None;
        state.save_project_as();
    } else if dismiss {
        state.save_error = None;
    }
}

/// An export that failed. Not [`save_error_dialog`], whose Save As would
/// save the project rather than export it.
fn export_error_dialog(state: &mut AppState, ctx: &egui::Context) {
    let Some(msg) = state.export_error.clone() else {
        return;
    };
    if error_window(ctx, "Export failed", &msg, |_| {}) {
        state.export_error = None;
    }
}

/// A centred window saying what failed and why, up until it is answered:
/// whatever buttons `more` adds, then OK. Whether OK was clicked.
fn error_window(ctx: &egui::Context, title: &str, msg: &str, more: impl FnOnce(&mut egui::Ui)) -> bool {
    let mut ok = false;
    egui::Window::new(theme::icon_text(ic::WARNING, title))
        .collapsible(false)
        .resizable(false)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .frame(floating_frame())
        .show(ctx, |ui| {
            ui.set_max_width(420.0);
            ui.label(egui::RichText::new(msg).color(theme::text()));
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                more(ui);
                ok = ui.button("OK").clicked();
            });
        });
    ok
}

fn busy_overlay(ctx: &egui::Context, label: &str) {
    egui::Area::new(egui::Id::new("import_busy"))
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::popup(ui.style())
                .fill(theme::bg_panel())
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.add_space(8.0);
                        ui.label(egui::RichText::new(label).color(theme::text()));
                    });
                });
        });
}

#[cfg(test)]
mod tests {
    use super::Xform;

    /// `screen_to_doc` is a hand-written inverse of `doc_to_screen`, so the two
    /// can silently disagree — and a mirror is exactly the kind of term that
    /// gets applied on the wrong side of the rotation. Round-trip every flip
    /// combination through a rotated, zoomed, panned view.
    #[test]
    fn xform_round_trips_under_every_flip() {
        for (fx, fy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let xf = Xform::from_parts(
                egui::pos2(640.0, 360.0),
                egui::vec2(37.0, -19.0),
                2.5,
                fx,
                fy,
                0.7,
                1280.0,
                720.0,
            );
            for (x, y) in [(0.0, 0.0), (1280.0, 720.0), (100.0, 640.0), (933.0, 12.0)] {
                let (rx, ry) = xf.screen_to_doc(xf.doc_to_screen(x, y));
                assert!(
                    (rx - x).abs() < 0.01 && (ry - y).abs() < 0.01,
                    "flip ({fx},{fy}): ({x},{y}) -> ({rx},{ry})"
                );
            }
        }
    }

    /// A drag delta must map to document space with the same handedness as a
    /// position, or panning a layer under a mirrored view runs backwards.
    #[test]
    fn screen_delta_matches_position_mapping_under_flip() {
        for (fx, fy) in [(1.0, 1.0), (-1.0, 1.0), (1.0, -1.0), (-1.0, -1.0)] {
            let xf = Xform::from_parts(
                egui::pos2(300.0, 200.0),
                egui::Vec2::ZERO,
                3.0,
                fx,
                fy,
                -0.4,
                800.0,
                600.0,
            );
            let d = egui::vec2(21.0, -13.0);
            let a = xf.screen_to_doc(egui::pos2(100.0, 100.0));
            let b = xf.screen_to_doc(egui::pos2(100.0, 100.0) + d);
            let (dx, dy) = xf.screen_delta_to_doc(d);
            assert!((dx - (b.0 - a.0)).abs() < 0.01, "flip ({fx},{fy}) dx");
            assert!((dy - (b.1 - a.1)).abs() < 0.01, "flip ({fx},{fy}) dy");
        }
    }

    use super::restick_axis;

    /// The un-maximized default layout, and the maximized window it grows into.
    const SMALL: (f32, f32) = (0.0, 1280.0);
    const WIDE: (f32, f32) = (0.0, 2560.0);

    fn restick(lo: f32, len: f32, old: (f32, f32), new: (f32, f32)) -> f32 {
        restick_axis(lo, lo + len, len, old.0, old.1, new.0, new.1)
    }

    #[test]
    fn right_hand_column_tracks_the_right_edge() {
        // Layers/Onion/X-sheet default: x=1004, width 252 → 24px from the right.
        // That gap is what must survive, not the absolute x.
        assert_eq!(restick(1004.0, 252.0, SMALL, WIDE), 2560.0 - 24.0 - 252.0);
    }

    #[test]
    fn left_hand_column_stays_put() {
        // Tools/Brush default: x=12, width 232.
        assert_eq!(restick(12.0, 232.0, SMALL, WIDE), 12.0);
    }

    #[test]
    fn centred_panel_recentres_instead_of_drifting() {
        // Timeline default: x=320, width 640 → equal 320px gaps either side.
        // Nearest-edge alone would tie and pin it left; it should re-centre.
        assert_eq!(restick(320.0, 640.0, SMALL, WIDE), (2560.0 - 640.0) / 2.0);
    }

    #[test]
    fn bottom_anchored_panel_tracks_the_bottom() {
        // Timeline vertically: y=600, height 180 on an 800-tall window → 20px up
        // from the bottom.
        let tall = (0.0, 1400.0);
        assert_eq!(restick(600.0, 180.0, (0.0, 800.0), tall), 1400.0 - 20.0 - 180.0);
    }

    #[test]
    fn shrinking_keeps_the_panel_on_screen() {
        // Right-anchored panel, window shrinks: still 24px from the new right
        // edge, not hanging off it.
        assert_eq!(restick(1004.0, 252.0, SMALL, (0.0, 700.0)), 700.0 - 24.0 - 252.0);
    }

    #[test]
    fn panel_wider_than_the_window_clamps_to_the_left() {
        // Clamp range would invert here; must not produce a negative position.
        assert_eq!(restick(1004.0, 252.0, SMALL, (0.0, 100.0)), 0.0);
    }

    #[test]
    fn no_resize_is_a_no_op() {
        for lo in [12.0, 320.0, 1004.0] {
            assert_eq!(restick(lo, 252.0, SMALL, SMALL), lo, "lo={lo}");
        }
    }
}

/// The perspective tool through the real canvas: egui events in, grid out.
#[cfg(test)]
mod perspective_tests {
    #[test]
    fn every_cursor_guide_stays_up_while_a_stroke_is_drawn() {
        let mut state = state();
        state.dispatch(Action::ToolPencil);
        state.perspective.show = true;
        state.perspective.cursor_guides = true;
        state.view_scale = 1.0;
        for snap in [true, false] {
            state.perspective.snap = snap;
            let before = super::cursor_guide_curves(&state, [500.0, 600.0], false);
            assert!(before.len() >= 2, "a floor shows at least two axes: {}", before.len());
            assert!(before.iter().all(|(_, bright)| !bright));
            state.snap_begin([500.0, 600.0]);
            // Down, before the stroke shows its way: every axis still there.
            let held = super::cursor_guide_curves(&state, [503.0, 601.0], true);
            assert_eq!(held.len(), before.len(), "snap {snap}: none vanish at pen-down");
            // On its way: every axis, pinned at the start, all alike — the
            // one it took is not singled out.
            state.snap_doc([560.0, 602.0]);
            assert!(state.snap_curve().is_some(), "snap {snap}: it has picked its way");
            let held = super::cursor_guide_curves(&state, [560.0, 640.0], true);
            assert_eq!(held.len(), before.len(), "snap {snap}");
            assert!(held.iter().all(|(_, bright)| !bright), "snap {snap}: none highlighted");
            for (c, _) in &held {
                if let crate::tools::guides::SnapCurve::Line { origin, .. } = c.curve {
                    assert_eq!(origin, [500.0, 600.0], "pinned where the pen went down");
                }
            }
            state.pointer_up();
        }
    }

    use super::*;
    use crate::tools::perspective::Space;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    fn state() -> AppState {
        let mut state = AppState::for_test();
        // Floating panels would sit over the canvas and take the press.
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolPerspective);
        let g = &mut state.perspective.grids[0];
        g.extend = true;
        g.horizon = true;
        state
    }

    /// A Shift lock on the screen's axes: its horizontal shows level on
    /// screen under every turn and mirror of the view, and through a rolled
    /// camera.
    #[test]
    fn a_screen_lock_is_level_on_screen() {
        let mut state = AppState::for_test();
        state.lock_screen_axes = true;
        let level = |state: &AppState, what: &str| {
            let a = state.lock_basis_doc();
            let xf = Xform::new(state, SCREEN);
            let p = xf.doc_to_screen(300.0, 200.0);
            let q = xf.doc_to_screen(300.0 + 100.0 * a.cos(), 200.0 + 100.0 * a.sin());
            assert!((q.y - p.y).abs() < 1e-3 && (q.x - p.x).abs() > 1.0, "{what}: {p:?} -> {q:?}");
        };
        for rot in [0.0f32, 0.6, -2.2] {
            for (fx, fy) in [(false, false), (true, false), (false, true), (true, true)] {
                state.view.rotation = rot;
                state.view.flip_x = fx;
                state.view.flip_y = fy;
                level(&state, &format!("turned {rot}, flipped {fx} {fy}"));
            }
        }
        state.view.rotation = 0.0;
        state.project.camera.rot = 0.5;
        state.camera_look_through = true;
        level(&state, "through the camera");
        state.lock_screen_axes = false;
        assert_eq!(state.lock_basis_doc(), 0.0, "the canvas's own, however it shows");
    }

    /// Flipping the view keeps what is in the middle of the screen there and
    /// mirrors the rest round it, wherever the canvas is panned or turned,
    /// and through the camera; flipping back puts it all where it was.
    #[test]
    fn the_view_flips_about_the_middle_of_the_screen() {
        let mut state = AppState::for_test();
        let mid = SCREEN.center();
        let near = |a: egui::Pos2, b: egui::Pos2| (a - b).length() < 0.01;
        for (rot, action) in [(0.0f32, Action::FlipHorizontal), (0.7, Action::FlipHorizontal), (-1.9, Action::FlipVertical)] {
            state.view.rotation = rot;
            state.view.pan = egui::vec2(-300.0, 80.0);
            state.view.zoom = 1.7;
            let before = Xform::new(&state, SCREEN);
            let centre = before.screen_to_doc(mid);
            let aside = before.doc_to_screen(centre.0 + 40.0, centre.1 + 25.0);
            state.dispatch(action);
            let after = Xform::new(&state, SCREEN);
            let (x, y) = centre;
            assert!(near(after.doc_to_screen(x, y), mid), "turned {rot}: the middle stays");
            if rot == 0.0 {
                // Mirrored across the screen's vertical through the middle.
                let moved = after.doc_to_screen(centre.0 + 40.0, centre.1 + 25.0);
                assert!(near(moved, egui::pos2(2.0 * mid.x - aside.x, aside.y)), "{aside:?} -> {moved:?}");
            }
            state.dispatch(action);
            assert!((state.view.pan - egui::vec2(-300.0, 80.0)).length() < 1e-3, "back where it was");
            assert!(!state.view.flip_x && !state.view.flip_y);
        }
        // Reset unflips about the middle too.
        state.view.rotation = 0.0;
        state.dispatch(Action::FlipHorizontal);
        let centre = Xform::new(&state, SCREEN).screen_to_doc(mid);
        state.dispatch(Action::RotateReset);
        assert!(!state.view.flip_x);
        assert!(near(Xform::new(&state, SCREEN).doc_to_screen(centre.0, centre.1), mid));
        // Through an off-centre, rolled camera: its middle stays.
        state.project.camera.tx = 150.0;
        state.project.camera.ty = -60.0;
        state.project.camera.rot = 0.3;
        state.camera_look_through = true;
        let centre = Xform::new(&state, SCREEN).screen_to_doc(mid);
        state.dispatch(Action::FlipHorizontal);
        assert!(near(Xform::new(&state, SCREEN).doc_to_screen(centre.0, centre.1), mid), "through the camera");
    }

    #[test]
    fn dragging_a_corner_on_the_canvas_reshapes_the_grid() {
        let mut state = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let cells = state.project.cells.len();
        let (w, h) = (state.project.width as f32, state.project.height as f32);
        let before = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
        let xf = Xform::new(&state, SCREEN);
        let from = xf.doc_to_screen(before[1][0], before[1][1]);
        let to = from + vec2(40.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        frame(&ctx, &mut state, vec![]);

        let after = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
        let moved = xf.screen_to_doc(to);
        assert!((after[1][0] - moved.0).abs() < 0.5, "{:?} vs {moved:?}", after[1]);
        assert!((after[1][1] - moved.1).abs() < 0.5);
        assert_eq!(after[0], before[0], "the other corners stay put");
        // Grids are guides: nothing was drawn, so no cell was allocated.
        assert_eq!(state.project.cells.len(), cells);
        assert!(state.stroke.is_none());
    }

    #[test]
    fn grids_paint_with_every_option_and_tool() {
        let mut state = state();
        state.show_panels = true;
        state.show_grid_settings = true;
        state.perspective.show = true;
        state.perspective.grids.push(Default::default());
        // A two-point grid, so both rays and the horizon have finite ends.
        let (w, h) = (state.project.width as f32, state.project.height as f32);
        state.perspective.grids[1].set_doc_corners(
            [[300.0, 200.0], [700.0, 260.0], [650.0, 500.0], [250.0, 560.0]],
            &Space::flat(w, h),
        );
        // Both extra points on the two-point grid, one pulled off the
        // horizon; and one sitting right in the middle of the first grid,
        // where its rays go all the way round.
        let g = &mut state.perspective.grids[1];
        g.add_extra_vp(&Space::flat(w, h));
        g.add_extra_vp(&Space::flat(w, h));
        g.extra_vps[1].on_horizon = false;
        g.extra_vps[1].pos[1] -= 0.5;
        let c = state.perspective.grids[0].centre();
        state.perspective.grids[0].extra_vps.push(crate::tools::perspective::ExtraVp {
            pos: c,
            on_horizon: false,
            rays: true,
            snap: true,
        });
        let ctx = egui::Context::default();
        for active in [0, 1] {
            state.perspective.active = active;
            for tool in [Action::ToolPerspective, Action::ToolPencil] {
                state.dispatch(tool);
                frame(&ctx, &mut state, vec![]);
                frame(&ctx, &mut state, vec![]);
            }
        }
    }

    /// Every painted text in `shapes` that `keep` accepts, with where it is.
    fn texts(
        shapes: &[egui::epaint::ClippedShape],
        keep: &dyn Fn(&str) -> bool,
    ) -> Vec<(String, Rect)> {
        fn find(
            shape: &egui::Shape,
            keep: &dyn Fn(&str) -> bool,
            out: &mut Vec<(String, Rect)>,
        ) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, keep, out)),
                egui::Shape::Text(t) if keep(t.galley.text()) => {
                    out.push((t.galley.text().to_string(), t.visual_bounding_rect()));
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            find(&s.shape, keep, &mut out);
        }
        out
    }

    #[test]
    fn a_curved_guides_settings_show_only_what_it_has() {
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        for kind in [GridKind::PanHorizontal, GridKind::PanVertical, GridKind::PanLoop, GridKind::Fisheye] {
            let mut state = state();
            state.show_panels = true;
            state.perspective.grids = vec![PerspectiveGrid::fresh(kind)];
            state.perspective.ensure_ids();
            state.dispatch(Action::ToolPerspective);
            state.show_grid_settings = true;
            let ctx = egui::Context::default();
            crate::ui::theme::install(&ctx);
            let mut shapes = Vec::new();
            for _ in 0..3 {
                let raw = egui::RawInput {
                    screen_rect: Some(SCREEN),
                    ..Default::default()
                };
                shapes = ctx.run(raw, |ctx| draw(&mut state, ctx)).shapes;
            }
            let shown = |text: &str| !texts(&shapes, &|t| t.contains(text)).is_empty();
            assert!(shown(kind.label()), "{kind:?}: its own heading");
            let pan = kind != GridKind::Fisheye;
            assert_eq!(shown("Curve shape"), pan, "{kind:?}");
            assert_eq!(shown("Curves"), pan, "{kind:?}");
            assert_eq!(shown("Arcs"), !pan, "{kind:?}");
            assert!(shown("Snap strokes to this guide") && shown("Scale"), "{kind:?}: magnet and pose like any guide");
            for plane_only in ["Columns", "Major line every", "Fill canvas", "Walls", "Horizon and vanishing points"] {
                assert!(!shown(plane_only), "{kind:?} has no {plane_only}");
            }
            // The Grid tool's help says how to handle it.
            assert!(shown("How to move and shape it"), "{kind:?}");
            let hint = guide_hint(Some(kind));
            assert!(hint.contains("centre point to move it") || hint.contains("centre point to"), "{kind:?}");
            assert_eq!(hint.contains("diamond"), pan, "{kind:?}");
        }
    }

    #[test]
    fn a_ruler_ticks_its_divisions_and_runs_them_on_when_infinite() {
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        let mut state = state();
        state.perspective.show = true;
        let segments = |state: &AppState| {
            grid_shapes(state).iter().filter(|s| matches!(s, egui::Shape::LineSegment { .. })).count()
        };
        let mut ruler = PerspectiveGrid::fresh(GridKind::Ruler);
        ruler.divisions = 0;
        state.perspective.grids = vec![ruler];
        state.perspective.ensure_ids();
        let bare = segments(&state);
        // Four divisions of three parts: 3 big ticks and 8 small ones.
        state.perspective.grids[0].divisions = 4;
        state.perspective.grids[0].subdivisions = 3;
        assert_eq!(segments(&state), bare + 11);
        // Infinite, the ticks run on along the line past the ends.
        state.perspective.grids[0].infinite_ruler = true;
        assert!(segments(&state) > bare + 11 + 10);
        // Its settings offer both counts.
        state.show_panels = true;
        state.dispatch(Action::ToolPerspective);
        state.show_grid_settings = true;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                ..Default::default()
            };
            shapes = ctx.run(raw, |ctx| draw(&mut state, ctx)).shapes;
        }
        let shown = |text: &str| !texts(&shapes, &|t| t == text).is_empty();
        assert!(shown("Divisions") && shown("Subdivisions") && shown("Infinite"));
    }

    #[test]
    fn the_add_menu_lists_the_curved_guides_under_their_own_heading() {
        let mut state = state();
        state.show_panels = true;
        state.dispatch(Action::ToolPerspective);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            ctx.run(raw, |ctx| draw(state, ctx)).shapes
        };
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = run(&mut state, vec![]);
        }
        ctx.move_to_top(egui::LayerId::new(egui::Order::Middle, egui::Id::new(panel_key(PanelId::Tools))));
        run(&mut state, vec![]);
        let add = texts(&shapes, &|t| t.ends_with("Add")).first().expect("the Add button").1.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: add,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&mut state, vec![egui::Event::PointerMoved(add), button(true)]);
        run(&mut state, vec![button(false)]);
        let shapes = run(&mut state, vec![]);
        let at = |text: &str| texts(&shapes, &|t| t.ends_with(text)).first().map(|(_, r)| r.top());
        let heading = at("Curved").expect("a Curved heading");
        for item in ["horizontal pan", "vertical pan", "360° pan", "fisheye"] {
            let y = at(item).unwrap_or_else(|| panic!("{item} listed"));
            assert!(y > heading, "{item} under the heading");
        }
        assert!(at("Ellipse").unwrap() < heading, "after the rulers and curves");
    }

    #[test]
    fn a_long_guide_name_is_cut_short_before_its_rows_buttons() {
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        let mut state = state();
        state.show_panels = true;
        state.dispatch(Action::ToolPerspective);
        for kind in [GridKind::Isometric, GridKind::PanVertical, GridKind::PanHorizontal] {
            state.perspective.push(PerspectiveGrid::fresh(kind));
        }
        for i in 0..state.perspective.grids.len() {
            state.perspective.grids[i].keys.push(Default::default());
        }
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        // The list on its own, as narrow as a panel squeezed small.
        let mut shapes = Vec::new();
        for _ in 0..3 {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                ..Default::default()
            };
            shapes = ctx
                .run(raw, |ctx| {
                    egui::Area::new(egui::Id::new("narrow_list")).fixed_pos([20.0, 20.0]).show(ctx, |ui| {
                        ui.set_width(210.0);
                        perspective_options(&mut state, ui);
                    });
                })
                .shapes;
        }
        let gears: Vec<Rect> = texts(&shapes, &|t| t == ic::GEAR).into_iter().map(|(_, r)| r).collect();
        let names = texts(&shapes, &|t| t.starts_with("Grid ") || t.starts_with("Pan "));
        assert_eq!(names.len(), 4);
        for (text, r) in &names {
            let gear = gears
                .iter()
                .find(|g| (g.center().y - r.center().y).abs() < 6.0)
                .expect("a gear on the row");
            // Clear of the colour swatch, which sits just left of the gear.
            assert!(r.max.x <= gear.min.x - 14.0, "{text:?} at {r:?} runs under the buttons at {gear:?}");
        }
        // The long ones end in an ellipsis where they are cut.
        fn last_glyphs(shape: &egui::Shape, out: &mut Vec<(String, char)>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| last_glyphs(s, out)),
                egui::Shape::Text(t) => {
                    if let Some(g) = t.galley.rows.iter().flat_map(|r| r.glyphs.iter()).last() {
                        out.push((t.galley.text().to_string(), g.chr));
                    }
                }
                _ => {}
            }
        }
        let mut ends = Vec::new();
        shapes.iter().for_each(|s| last_glyphs(&s.shape, &mut ends));
        let long = ends.iter().find(|(t, _)| t.starts_with("Pan 4 · horizontal")).expect("drawn");
        assert_eq!(long.1, '…', "{long:?}");
    }

    #[test]
    fn a_grids_gear_opens_its_settings_which_follow_the_active_grid() {
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        let mut state = state();
        state.show_panels = true;
        state.perspective.push(PerspectiveGrid::fresh(GridKind::Flat));
        state.perspective.active = 0;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            ctx.run(raw, |ctx| draw(state, ctx)).shapes
        };
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = run(&mut state, vec![]);
        }
        let shown = |shapes: &[egui::epaint::ClippedShape], text: &str| {
            !texts(shapes, &|t| t.contains(text)).is_empty()
        };
        // The panel lists the grids; their own settings are not in it.
        assert!(shown(&shapes, "Grid 2"));
        assert!(!shown(&shapes, "Columns") && !shown(&shapes, "Snap strokes to"));
        let tools = egui::AreaState::load(&ctx, egui::Id::new(panel_key(PanelId::Tools)))
            .expect("Tools panel laid out")
            .rect();
        let gears: Vec<Rect> = texts(&shapes, &|t| t == ic::GEAR)
            .into_iter()
            .map(|(_, r)| r)
            .filter(|r| tools.contains_rect(*r))
            .collect();
        assert_eq!(gears.len(), 2, "one gear a row");

        // The test screen is small enough for the Timeline panel's default
        // spot to overlap the Tools panel; bring Tools to the front, as a
        // click on it would (egui reorders at the end of the next frame),
        // and press the gear's left end.
        ctx.move_to_top(egui::LayerId::new(
            egui::Order::Middle,
            egui::Id::new(panel_key(PanelId::Tools)),
        ));
        run(&mut state, vec![]);
        let at = gears[1].left_center() - vec2(3.0, 0.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&mut state, vec![egui::Event::PointerMoved(at), button(true)]);
        run(&mut state, vec![button(false)]);
        assert!(state.show_grid_settings);
        assert_eq!(state.perspective.active, 1, "the gear picks its grid");
        run(&mut state, vec![]);
        let shapes = run(&mut state, vec![]);
        assert!(shown(&shapes, "Grid 2 settings") && shown(&shapes, "Flat grid"));
        assert!(shown(&shapes, "Columns"));

        // Picking another grid switches what the window shows.
        state.perspective.active = 0;
        run(&mut state, vec![]);
        let shapes = run(&mut state, vec![]);
        assert!(shown(&shapes, "Grid 1 settings") && shown(&shapes, "Perspective grid"));

        // With no grid left it closes itself.
        state.perspective.grids.clear();
        run(&mut state, vec![]);
        assert!(!state.show_grid_settings);
    }

    #[test]
    fn every_grid_kind_line_option_and_guide_paints() {
        use crate::tools::perspective::{Follow, GridKind, PerspectiveGrid};
        let mut state = state();
        state.show_panels = true;
        state.show_grid_settings = true;
        state.perspective.show = true;
        state.perspective.snap = true;
        state.project.ensure_frame_count(20);
        let (w, h) = (state.project.width as f32, state.project.height as f32);
        let s = Space::flat(w, h);
        {
            let g = &mut state.perspective.grids[0];
            g.infinite = true;
            g.diagonals = true;
            g.centre_lines = true;
            g.major_every = 2;
            g.add_extra_vp(&s);
            g.extra_vps[0].on_horizon = false;
            g.extra_vps[0].pos[1] -= 1.0;
        }
        assert!(state.perspective.add_wall(0, 0).is_some());
        assert!(state.perspective.add_wall(0, 1).is_some());
        state.perspective.push(PerspectiveGrid::fresh(GridKind::Flat));
        let iso = state.perspective.push(PerspectiveGrid::fresh(GridKind::Isometric));
        state.set_grid_follow(iso, Follow::Camera);
        // A room over the whole canvas, its verticals running to a third
        // point, so its ceiling and the extra point's fan show too.
        let mut room = PerspectiveGrid::fresh(GridKind::Perspective);
        room.fill_canvas = true;
        room.major_every = 4;
        room.add_extra_vp(&s);
        room.extra_vps[0].on_horizon = false;
        room.extra_vps[0].pos[1] -= 1.0;
        state.perspective.push(room);
        // A guide of every other kind, with its options on.
        let mut ruler = PerspectiveGrid::fresh(GridKind::Ruler);
        ruler.infinite_ruler = true;
        state.perspective.push(ruler);
        state.perspective.push(PerspectiveGrid::fresh(GridKind::Parallel));
        state.perspective.push(PerspectiveGrid::fresh(GridKind::Point));
        let mut ring = PerspectiveGrid::fresh(GridKind::Ellipse);
        ring.rings = true;
        ring.centre_lines = true;
        state.perspective.push(ring);
        // Keys either side of the frame, so the ghosts show.
        state.perspective.active = 0;
        state.add_grid_key();
        state.project.goto(10);
        state.perspective.grids[0].translate([0.05, 0.0]);
        state.add_grid_key();
        state.project.goto(5);
        let ctx = egui::Context::default();
        let hover = vec![egui::Event::PointerMoved(SCREEN.center())];
        for active in 0..state.perspective.grids.len() {
            state.perspective.active = active;
            for tool in [Action::ToolPerspective, Action::ToolPencil] {
                state.dispatch(tool);
                frame(&ctx, &mut state, hover.clone());
                frame(&ctx, &mut state, hover.clone());
            }
        }
        assert_eq!(state.perspective.grids.iter().filter(|g| g.is_wall()).count(), 2);
    }

    #[test]
    fn every_guide_kind_paints_and_drags_on_the_canvas() {
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        for kind in [GridKind::Ruler, GridKind::Parallel, GridKind::Point, GridKind::Ellipse] {
            let mut state = state();
            state.perspective.grids = vec![PerspectiveGrid::fresh(kind)];
            state.perspective.ensure_ids();
            state.perspective.show = true;
            assert!(!grid_shapes(&state).is_empty(), "{kind:?} paints");
            // Its first corner, dragged on the canvas, goes where the pen goes.
            let ctx = egui::Context::default();
            frame(&ctx, &mut state, vec![]);
            let (w, h) = (state.project.width as f32, state.project.height as f32);
            let before = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
            let xf = Xform::new(&state, SCREEN);
            let from = xf.doc_to_screen(before[0][0], before[0][1]);
            let to = from + vec2(-30.0, 12.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
            for i in 1..=4 {
                let p = from + (to - from) * (i as f32 / 4.0);
                frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
            }
            frame(&ctx, &mut state, vec![button(to, false)]);
            frame(&ctx, &mut state, vec![]);
            let after = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
            let moved = xf.screen_to_doc(to);
            assert!((after[0][0] - moved.0).abs() < 0.5 && (after[0][1] - moved.1).abs() < 0.5, "{kind:?}: {:?} vs {moved:?}", after[0]);
            assert_eq!(after[1], before[1], "{kind:?}: the other end stays");
            // One drag, one undo step.
            state.undo();
            let back = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
            assert_eq!(back, before, "{kind:?} undoes");
        }
    }

    #[test]
    fn every_curved_guide_paints_and_moves_by_its_centre_point() {
        use crate::tools::guides::Frame;
        use crate::tools::perspective::{GridKind, PerspectiveGrid};
        for kind in [GridKind::PanHorizontal, GridKind::PanVertical, GridKind::PanLoop, GridKind::Fisheye] {
            let mut state = state();
            state.perspective.grids = vec![PerspectiveGrid::fresh(kind)];
            state.perspective.ensure_ids();
            state.perspective.show = true;
            let lines = |state: &AppState| {
                grid_shapes(state)
                    .iter()
                    .filter(|s| matches!(s, egui::Shape::Path(p) if !p.closed && p.points.len() > 8))
                    .count()
            };
            assert!(lines(&state) >= 6, "{kind:?} paints its curves");
            // While edited: its handles, one of them a diamond for a pan's
            // curve shape.
            state.dispatch(Action::ToolPerspective);
            let diamond = grid_shapes(&state)
                .iter()
                .any(|s| matches!(s, egui::Shape::Path(p) if p.closed && p.points.len() == 4 && p.fill == Color32::WHITE));
            assert_eq!(diamond, kind != GridKind::Fisheye, "{kind:?}");
            // Its centre point, dragged on the canvas, takes it along.
            let ctx = egui::Context::default();
            frame(&ctx, &mut state, vec![]);
            let (w, h) = (state.project.width as f32, state.project.height as f32);
            let before = state.perspective.grids[0].doc_corners(&Space::flat(w, h));
            let o = Frame::of(&before).unwrap().o;
            let xf = Xform::new(&state, SCREEN);
            let from = xf.doc_to_screen(o[0], o[1]);
            let to = from + vec2(40.0, -25.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
            for i in 1..=4 {
                let p = from + (to - from) * (i as f32 / 4.0);
                frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
            }
            frame(&ctx, &mut state, vec![button(to, false)]);
            frame(&ctx, &mut state, vec![]);
            let after = Frame::of(&state.perspective.grids[0].doc_corners(&Space::flat(w, h))).unwrap();
            let moved = xf.screen_to_doc(to);
            assert!((after.o[0] - moved.0).abs() < 0.5 && (after.o[1] - moved.1).abs() < 0.5, "{kind:?}");
            state.undo();
            assert_eq!(state.perspective.grids[0].doc_corners(&Space::flat(w, h)), before, "{kind:?} undoes");
        }
    }

    /// What the grids paint over `SCREEN`, on their own.
    fn grid_shapes(state: &AppState) -> Vec<egui::Shape> {
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            draw_perspective_grids(state, &painter, &Xform::new(state, SCREEN), SCREEN);
        });
        out.shapes.into_iter().map(|c| c.shape).collect()
    }

    #[test]
    fn a_grid_that_fills_the_canvas_is_only_its_lines_out_of_the_grid_tool() {
        let mut state = state();
        state.perspective.show = true;
        {
            // One-point, vanishing at the middle of the frame.
            let g = &mut state.perspective.grids[0];
            g.corners = [[-0.1, 0.1], [0.1, 0.1], [0.3, 0.3], [-0.3, 0.3]];
            g.fill_canvas = true;
        }
        let quad = |shapes: &[egui::Shape]| {
            shapes.iter().any(|s| matches!(s, egui::Shape::Path(p) if p.closed && p.points.len() == 4))
        };
        assert!(quad(&grid_shapes(&state)), "in the Grid tool the quad is there to take hold of");
        state.dispatch(Action::ToolPencil);
        let shapes = grid_shapes(&state);
        assert!(!quad(&shapes), "out of it, only lines");

        let (w, h) = (state.project.width as f32, state.project.height as f32);
        let vp = Xform::new(&state, SCREEN).doc_to_screen(w / 2.0, h / 2.0);
        let segs: Vec<[Pos2; 2]> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points, .. } => Some(*points),
                _ => None,
            })
            .collect();
        // Level lines on the floor below the horizon and the ceiling above.
        let level = |above: bool| {
            segs.iter().any(|p| {
                (p[0].y - p[1].y).abs() < 0.01 && (p[0].y - vp.y).abs() > 2.0 && (p[0].y < vp.y) == above
            })
        };
        assert!(level(false) && level(true), "floor and ceiling");
        // An even fan, one ray every 7.5°, that fades out short of the point.
        let mut dirs = std::collections::BTreeSet::new();
        for p in &segs {
            let d = p[1] - p[0];
            let off = (p[0] - vp).x * d.y - (p[0] - vp).y * d.x;
            if off.abs() > 0.5 * d.length() || d.y.abs() < 0.01 {
                continue;
            }
            dirs.insert((d.y.atan2(d.x).to_degrees().rem_euclid(360.0) * 10.0).round() as i32);
            let near = (p[0] - vp).length().min((p[1] - vp).length());
            assert!(near > 10.0, "a ray reaches {near} px from the point");
        }
        // The two level rays, along the horizon, were skipped.
        assert_eq!(dirs.len(), 46, "{dirs:?}");
        assert!(dirs.iter().all(|a| a % 75 == 0), "{dirs:?}");
    }

    #[test]
    fn an_extra_vanishing_point_drags_along_the_horizon_on_the_canvas() {
        let mut state = state();
        let (w, h) = (state.project.width as f32, state.project.height as f32);
        // One-point floor with a level horizon at y = 66.7.
        state.perspective.grids[0].set_doc_corners(
            [[140.0, 100.0], [160.0, 100.0], [250.0, 400.0], [50.0, 400.0]],
            &Space::flat(w, h),
        );
        state.perspective.grids[0].add_extra_vp(&Space::flat(w, h));
        let v0 = state.perspective.grids[0].extra_doc(&Space::flat(w, h))[0];
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let xf = Xform::new(&state, SCREEN);
        let from = xf.doc_to_screen(v0[0], v0[1]);
        // Along, and a little off: it stays on the horizon.
        let to = from + vec2(-40.0, 12.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        let v1 = state.perspective.grids[0].extra_doc(&Space::flat(w, h))[0];
        let want = xf.screen_to_doc(to);
        assert!((v1[0] - want.0).abs() < 0.5, "{v1:?} vs {want:?}");
        assert!((v1[1] - 200.0 / 3.0).abs() < 0.1, "still on the horizon: {v1:?}");
        assert!(state.perspective.grids[0].extra_vps[0].on_horizon);
        // The grid itself never moved.
        let tl = state.perspective.grids[0].doc_corners(&Space::flat(w, h))[0];
        assert!((tl[0] - 140.0).abs() < 1e-3);
    }

    #[test]
    fn a_rect_dragged_on_the_canvas_lies_on_the_grid() {
        let mut state = state();
        let (w, h) = (state.project.width as f32, state.project.height as f32);
        // One-point floor whose columns meet at (150, 66.7).
        state.perspective.grids[0].set_doc_corners(
            [[140.0, 100.0], [160.0, 100.0], [250.0, 400.0], [50.0, 400.0]],
            &Space::flat(w, h),
        );
        state.perspective.show = true;
        state.perspective.snap = true;
        state.dispatch(Action::ToolShape);
        state.brush.shape_kind = ShapeKind::Rect;
        state.brush.radius = 3.0;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let xf = Xform::new(&state, SCREEN);
        let from = xf.doc_to_screen(120.0, 380.0);
        let to = xf.doc_to_screen(180.0, 200.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        // Mid-drag, the preview paints from the grid outline.
        assert!(state.shape_drag.is_some_and(|d| d.plane.is_some()));
        frame(&ctx, &mut state, vec![button(to, false)]);
        frame(&ctx, &mut state, vec![]);

        let id = state.project.resolved_current().expect("the shape drew a cell");
        let c = state.project.cell(id).unwrap();
        let alpha = |x: u32, y: u32| c.pixels()[((y * c.width + x) * 4 + 3) as usize];
        // Near edge out to the leaning column (x ≈ 220), flat corner bare.
        assert!(alpha(210, 380) > 200);
        assert_eq!(alpha(120, 200), 0);
    }
}

#[cfg(test)]
mod onion_tests {
    use super::*;
    use crate::timeline::onion::OnionPin;
    use egui::{pos2, Pos2};

    #[test]
    fn a_pin_gets_a_ghost_in_its_own_colour_and_everything_paints() {
        let mut state = AppState::for_test();
        state.onion.enabled = true;
        state.onion.light(3, 2);
        state.onion.toggle_shown(1, OnionDirection::Prev);
        for _ in 0..4 {
            state.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
        }
        // Playhead on 4: −1 is frame 3, −2 frame 2, −3 frame 1.
        let green = [0, 200, 0];
        let li = state.project.current_layer;
        state.project.layers[li].onion_pins = vec![
            OnionPin { frame: 1, tint: green, visible: true, opacity: 0.75 },
            OnionPin { frame: 3, tint: [9, 9, 9], visible: false, opacity: 0.75 },
        ];
        let cell_on = |f| state.project.layers[li].resolve(f).unwrap();
        let (pinned, plain, hidden) = (cell_on(1), cell_on(2), cell_on(3));

        let ctx = egui::Context::default();
        // Two passes, the second past `GHOST_REST`, so ghosts get built.
        for time in [0.0, 1.0] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0))),
                time: Some(time),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                state.sync_textures(ctx);
                draw(&mut state, ctx);
                egui::Window::new("onion").show(ctx, |ui| onion_content(&mut state, ui));
            });
        }
        let tint = |id| state.ghost_textures.get(&id).map(|(t, _)| *t);
        assert_eq!(tint(pinned), Some(green), "pin colour, not the prev tint");
        assert_eq!(tint(plain), Some(state.onion.prev_tint));
        // −1 is a hidden offset, and its pin is switched off.
        assert_eq!(tint(hidden), None);
    }

    /// Every ghost — past, future and pinned — paints before the current
    /// drawing, so none of them lands on top of the lines being drawn.
    #[test]
    fn the_current_drawing_paints_over_every_ghost() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.onion.enabled = true;
        state.onion.light(1, 1);
        for _ in 0..4 {
            state.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
        }
        let li = state.project.current_layer;
        state.project.layers[li].onion_pins =
            vec![OnionPin { frame: 4, tint: [0, 200, 0], visible: true, opacity: 0.4 }];
        state.project.goto(2);
        let cell_on = |f| state.project.layers[li].resolve(f).unwrap();
        let (past, current, future, pinned) = (cell_on(1), cell_on(2), cell_on(3), cell_on(4));
        // A blank drawing paints nothing; give the current one a dot of ink.
        state.project.cell_mut(current).unwrap().pixels_mut()[3] = 255;

        let ctx = egui::Context::default();
        let mut meshes = Vec::new();
        for time in [0.0, 1.0] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0))),
                time: Some(time),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                state.sync_textures(ctx);
                draw(&mut state, ctx);
            });
            meshes = out
                .shapes
                .into_iter()
                .filter_map(|c| match c.shape {
                    egui::Shape::Mesh(m) => Some((m.texture_id, m.vertices[0].color.a())),
                    _ => None,
                })
                .collect();
        }
        let at = |tex: Option<egui::TextureId>| {
            let tex = tex.expect("texture built");
            meshes.iter().position(|&(t, _)| t == tex).expect("painted")
        };
        let cell = at(state.cell_textures.get(&current).map(|t| t.tex.id()));
        for (name, id) in [("past", past), ("future", future), ("pinned", pinned)] {
            let ghost = at(state.ghost_textures.get(&id).map(|(_, t)| t.id()));
            assert!(ghost < cell, "{name} ghost painted over the drawing");
        }
        // The pin at its own opacity, not the bars'.
        let pin_mesh = at(state.ghost_textures.get(&pinned).map(|(_, t)| t.id()));
        assert_eq!(meshes[pin_mesh].1, 102);
    }

    /// The strip alone in a default-width panel (232px inside), fed `events`
    /// with Alt held or not. Its rect.
    fn strip_frame(
        ctx: &egui::Context,
        onion: &mut OnionConfig,
        events: Vec<egui::Event>,
        alt: bool,
    ) -> Rect {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0))),
            modifiers: if alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE },
            events,
            ..Default::default()
        };
        let mut rect = Rect::NOTHING;
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.allocate_ui(egui::vec2(232.0, 400.0), |ui| {
                    onion_strip(onion, None, STRIP_BAR_H, ui);
                    rect = ui.min_rect();
                });
            });
        });
        rect
    }

    /// Drives the strip with presses, drags and releases.
    struct Strip {
        ctx: egui::Context,
        onion: OnionConfig,
        rect: Rect,
    }

    impl Strip {
        fn new() -> Self {
            let ctx = egui::Context::default();
            let mut onion = OnionConfig::default();
            let rect = strip_frame(&ctx, &mut onion, vec![], false);
            Self { ctx, onion, rect }
        }

        fn col_x(&self, i: usize) -> f32 {
            let n = 2 * usize::from(ONION_RANGE) + 1;
            self.rect.min.x + (i as f32 + 0.5) * self.rect.width() / n as f32
        }

        /// The number at column `i`.
        fn num(&self, i: usize) -> Pos2 {
            pos2(self.col_x(i), self.rect.min.y + STRIP_NUM_H / 2.0)
        }

        /// Column `i`'s bar at height `v`.
        fn bar(&self, i: usize, v: f32) -> Pos2 {
            pos2(self.col_x(i), self.rect.max.y - v * STRIP_BAR_H)
        }

        fn frame(&mut self, events: Vec<egui::Event>, alt: bool) {
            self.rect = strip_frame(&self.ctx, &mut self.onion, events, alt);
        }

        fn button(pos: Pos2, pressed: bool, alt: bool) -> egui::Event {
            egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: if alt { egui::Modifiers::ALT } else { egui::Modifiers::NONE },
            }
        }

        /// Press at the first point, move through the rest, release at the
        /// last.
        fn stroke(&mut self, path: &[Pos2], alt: bool) {
            let (first, last) = (path[0], path[path.len() - 1]);
            self.frame(vec![egui::Event::PointerMoved(first), Self::button(first, true, alt)], alt);
            for &p in &path[1..] {
                self.frame(vec![egui::Event::PointerMoved(p)], alt);
            }
            self.frame(vec![Self::button(last, false, alt)], alt);
            self.frame(vec![], alt);
        }

        fn click(&mut self, at: Pos2, alt: bool) {
            self.stroke(&[at], alt);
        }
    }

    /// Column of an offset: −8 is 0, 0 is 8, +8 is 16.
    fn col(k: i32) -> usize {
        (k + i32::from(ONION_RANGE)) as usize
    }

    #[test]
    fn the_strip_fits_the_default_panel() {
        let s = Strip::new();
        assert!(s.rect.width() <= 232.0, "{:?}", s.rect);
        assert_eq!(s.rect.height(), STRIP_NUM_H + STRIP_GAP + STRIP_BAR_H);
    }

    #[test]
    fn numbers_light_offsets_and_zero_switches_the_skin() {
        let mut s = Strip::new();
        assert!(!s.onion.enabled);
        s.click(s.num(col(0)), false);
        assert!(s.onion.enabled, "0 turns the onion skin on");
        s.click(s.num(col(-5)), false);
        assert!(s.onion.is_shown(5, OnionDirection::Prev));
        s.click(s.num(col(1)), false);
        assert!(!s.onion.is_shown(1, OnionDirection::Next));
        // Nothing else moved.
        assert!(s.onion.is_shown(1, OnionDirection::Prev) && s.onion.is_shown(2, OnionDirection::Next));
        s.click(s.num(col(0)), false);
        assert!(!s.onion.enabled, "and off again");
    }

    #[test]
    fn alt_click_shows_one_offset_and_again_brings_the_rest_back() {
        let mut s = Strip::new();
        let before = (s.onion.prev_shown, s.onion.next_shown);
        s.click(s.num(col(2)), true);
        assert_eq!((s.onion.prev_shown, s.onion.next_shown), (0, 0b10));
        s.click(s.num(col(2)), true);
        assert_eq!((s.onion.prev_shown, s.onion.next_shown), before);
    }

    #[test]
    fn a_press_sets_a_bar_and_a_sweep_sets_every_bar_it_crosses() {
        let mut s = Strip::new();
        let prev_before = s.onion.prev_opacity;
        s.click(s.bar(col(-1), 0.25), false);
        assert!((s.onion.opacity(1, OnionDirection::Prev) - 0.25).abs() < 0.03, "{:?}", s.onion);
        // One fast move from +1 high to +8 low: every bar between takes the
        // line's height there, none skipped.
        let (from, to) = (s.bar(col(1), 0.9), s.bar(col(8), 0.2));
        s.stroke(&[from, to], false);
        let next: Vec<f32> = (1..=ONION_RANGE).map(|k| s.onion.opacity(k, OnionDirection::Next)).collect();
        assert!((next[0] - 0.9).abs() < 0.03, "{next:?}");
        assert!((next[7] - 0.2).abs() < 0.03, "{next:?}");
        assert!(next.windows(2).all(|w| w[0] > w[1]), "a straight falling line: {next:?}");
        // The sweep didn't touch the other side.
        assert_eq!(s.onion.prev_opacity[1..], prev_before[1..]);
    }

    /// A layer with its onion on ghosts while another layer is active, just
    /// under its own drawing; a layer without it doesn't.
    #[test]
    fn a_layer_with_its_onion_on_ghosts_under_its_own_drawing() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        while state.project.layers.len() < 3 {
            state.project.add_layer();
        }
        for _ in 0..4 {
            state.structural_edit(false, |p| p.add_frame());
        }
        for li in 0..3 {
            state.project.current_layer = li;
            for f in 0..5 {
                state.project.goto(f);
                state.structural_edit(false, |p| {
                    p.insert_blank_key_here();
                });
            }
        }
        state.onion.enabled = true;
        state.onion.light(1, 1);
        state.project.layers[0].onion = true;
        state.project.current_layer = 1;
        state.project.goto(2);
        let cells: Vec<Vec<CellId>> = (0..3)
            .map(|li| (0..5).map(|f| state.project.layers[li].resolve(f).unwrap()).collect())
            .collect();
        let cell = |li: usize, f: usize| cells[li][f];
        // A blank drawing paints nothing: a dot of ink in each current one.
        for li in 0..3 {
            let id = cell(li, 2);
            state.project.cell_mut(id).unwrap().pixels_mut()[3] = 255;
        }

        let ctx = egui::Context::default();
        let mut meshes = Vec::new();
        for time in [0.0, 1.0] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0))),
                time: Some(time),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                state.sync_textures(ctx);
                draw(&mut state, ctx);
            });
            meshes = out
                .shapes
                .into_iter()
                .filter_map(|c| match c.shape {
                    egui::Shape::Mesh(m) => Some(m.texture_id),
                    _ => None,
                })
                .collect();
        }
        let at = |tex: Option<egui::TextureId>| {
            let tex = tex.expect("texture built");
            meshes.iter().position(|&t| t == tex).expect("painted")
        };
        let ghost = |li, f| at(state.ghost_textures.get(&cell(li, f)).map(|(_, t)| t.id()));
        let drawing = |li| at(state.cell_textures.get(&cell(li, 2)).map(|t| t.tex.id()));
        for f in [1, 3] {
            assert!(ghost(0, f) < drawing(0), "layer 0's ghost of {f} under its drawing");
            assert!(drawing(0) < ghost(1, f), "the active layer's ghosts sit above layer 0");
            assert!(ghost(1, f) < drawing(1));
            assert!(state.ghost_textures.get(&cell(2, f)).is_none(), "layer 2's onion is off");
        }
    }
}

/// "Fade other layers" through the real canvas: the quad each layer paints.
#[cfg(test)]
mod fade_tests {
    use super::*;
    use egui::{pos2, Pos2};

    #[test]
    fn other_layers_paint_at_their_fade_and_the_active_one_at_full() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        // Three layers, each with a drawing on frame 0.
        while state.project.layers.len() < 3 {
            state.project.add_layer();
        }
        for li in 0..3 {
            state.project.current_layer = li;
            if state.project.layers[li].resolve(0).is_none() {
                state.structural_edit(false, |p| {
                    p.insert_blank_key_here();
                });
            }
        }
        state.project.current_layer = 1;
        state.fade = crate::app::FadeOthers { above: 0.25, below: 0.5 };
        state.fade_others = true;
        let cell_of = |li: usize| state.project.layers[li].resolve(0).unwrap();
        let (below, active, above) = (cell_of(0), cell_of(1), cell_of(2));
        // A blank drawing paints nothing: a dot of ink in each.
        for id in [below, active, above] {
            state.project.cell_mut(id).unwrap().pixels_mut()[3] = 255;
        }

        let ctx = egui::Context::default();
        let mut meshes = Vec::new();
        for time in [0.0, 1.0] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0))),
                time: Some(time),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                state.sync_textures(ctx);
                draw(&mut state, ctx);
            });
            meshes = out
                .shapes
                .into_iter()
                .filter_map(|c| match c.shape {
                    egui::Shape::Mesh(m) => Some((m.texture_id, m.vertices[0].color.a())),
                    _ => None,
                })
                .collect();
        }
        let alpha = |id: CellId| {
            let tex = state.cell_textures.get(&id).expect("texture built").tex.id();
            meshes.iter().find(|&&(t, _)| t == tex).expect("painted").1
        };
        assert_eq!(alpha(active), 255);
        assert_eq!(alpha(above), (0.25f32 * 255.0) as u8);
        assert_eq!(alpha(below), (0.5f32 * 255.0) as u8);
    }
}

#[cfg(test)]
mod panel_drag_tests {
    use super::*;
    use crate::timeline::onion::OnionPin;
    use egui::{pos2, vec2, Pos2};

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        frame_shapes(ctx, state, events);
    }

    fn frame_shapes(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            panel_window(state, ctx, PanelId::Onion, [300.0, 200.0], 252.0, true, None, None);
        })
        .shapes
    }

    /// Where the Onion panel's Reset button sits — right under the strip,
    /// so it moves with the bars' height.
    fn reset_y(ctx: &egui::Context, state: &mut AppState) -> f32 {
        frame_shapes(ctx, state, vec![])
            .into_iter()
            .find_map(|c| match c.shape {
                egui::Shape::Text(t) if t.galley.text() == "Reset" => Some(t.pos.y),
                _ => None,
            })
            .expect("Reset painted")
    }

    /// The Onion bars take the panel's height: a taller panel, taller bars,
    /// and pins added to a tall panel squeeze them rather than growing it.
    #[test]
    fn the_onion_bars_grow_with_the_panel_and_pins_squeeze_them() {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let before = panel_rect(&ctx);
        let reset_before = reset_y(&ctx, &mut state);
        // Drag the bottom edge 80 down.
        let from = pos2(before.center().x, before.bottom() - 1.0);
        let to = from + vec2(0.0, 80.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=4 {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let tall = panel_rect(&ctx);
        let grew = tall.height() - before.height();
        assert!((grew - 80.0).abs() < 2.0, "{before:?} → {tall:?}");
        let reset_tall = reset_y(&ctx, &mut state);
        assert!((reset_tall - reset_before - grew).abs() < 1.0, "the bars took the height");
        // At rest it stays put.
        for _ in 0..5 {
            frame(&ctx, &mut state, vec![]);
        }
        assert_eq!(panel_rect(&ctx), tall, "creep");

        // Two pins: the panel keeps its height, the bars give up the room.
        let li = state.project.current_layer;
        state.project.layers[li].onion_pins =
            vec![OnionPin { frame: 0, tint: [0, 200, 0], visible: true, opacity: 0.5 }; 2];
        for _ in 0..5 {
            frame(&ctx, &mut state, vec![]);
        }
        assert_eq!(panel_rect(&ctx).height(), tall.height(), "pins grew the panel");
        assert!(reset_y(&ctx, &mut state) < reset_tall - 40.0, "the bars shrank for the pins");
    }

    fn panel_rect(ctx: &egui::Context) -> Rect {
        egui::AreaState::load(ctx, egui::Id::new(panel_key(PanelId::Onion)))
            .expect("panel laid out")
            .rect()
    }

    /// Press at `from`, drag 40px by `dir`, release; the panel's rect after.
    fn drag(from: Pos2, dir: Vec2) -> (Rect, Rect) {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let before = panel_rect(&ctx);
        let from = before.min + from.to_vec2();
        let to = from + dir * 40.0;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        frame(&ctx, &mut state, vec![]);
        (before, panel_rect(&ctx))
    }

    #[test]
    fn dragging_the_body_leaves_the_panel_where_it_is() {
        // Offsets from the panel's top-left: the bottom margin, clear of any
        // control, and a hair above the onion strip's numbers.
        for at in [pos2(40.0, -8.0), pos2(200.0, 50.0)] {
            let mut state = AppState::for_test();
            let ctx = egui::Context::default();
            frame(&ctx, &mut state, vec![]);
            let h = panel_rect(&ctx).height();
            let at = if at.y < 0.0 { pos2(at.x, h + at.y) } else { at };
            let (before, after) = drag(at, vec2(1.0, 1.0));
            assert_eq!(after.min, before.min, "grabbed at {at:?}");
        }
    }

    #[test]
    fn dragging_the_title_bar_moves_the_panel() {
        let (before, after) = drag(pos2(120.0, 14.0), vec2(1.0, 1.0));
        assert_eq!(after.min - before.min, vec2(40.0, 40.0));
    }

    #[test]
    fn controls_under_the_catcher_still_work() {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let at = panel_rect(&ctx).min + vec2(24.0, 50.0);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let was = format!("{:?}", state.onion);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at), button(true)]);
        frame(&ctx, &mut state, vec![button(false)]);
        assert_ne!(format!("{:?}", state.onion), was, "the onion strip took the click");
    }

    #[test]
    fn the_edges_still_resize() {
        let (before, after) = drag(pos2(1.0, 150.0), vec2(-1.0, 0.0));
        assert!(after.left() < before.left() - 30.0, "{before:?} → {after:?}");
        assert_eq!(after.right(), before.right());
    }

    /// The menu strip stays pinned at the top left: a drag on its margin, or
    /// on the gap between its menus, leaves it where it is.
    #[test]
    fn dragging_the_menu_strip_leaves_it_where_it_is() {
        let run = |ctx: &egui::Context, state: &mut AppState, events| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| menu_window(state, ctx));
        };
        let rect = |ctx: &egui::Context| {
            egui::AreaState::load(ctx, egui::Id::new("menu_bar")).expect("menu laid out").rect()
        };
        for at in [vec2(2.0, 2.0), vec2(3.0, 12.0)] {
            let mut state = AppState::for_test();
            let ctx = egui::Context::default();
            for _ in 0..3 {
                run(&ctx, &mut state, vec![]);
            }
            let before = rect(&ctx);
            let pad = f32::from(state.panel_padding);
            assert_eq!(before.min, pos2(pad, pad));
            let from = before.min + at;
            let to = from + vec2(60.0, 40.0);
            let button = |pos, pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
            for i in 1..=4 {
                let p = from + (to - from) * (i as f32 / 4.0);
                run(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
            }
            run(&ctx, &mut state, vec![button(to, false)]);
            run(&ctx, &mut state, vec![]);
            assert_eq!(rect(&ctx).min, before.min, "grabbed at {at:?}");
        }
    }
}

/// Panels and the top bar keeping the padding from the window's edges.
#[cfg(test)]
mod panel_padding_tests {
    use super::*;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0));
    const BAR: Rect = Rect::from_min_max(pos2(8.0, 8.0), pos2(300.0, 53.0));

    fn edges(was: Option<f32>) -> PanelEdges {
        PanelEdges { screen: SCREEN, pad: 8.0, was, bar: Some(BAR) }
    }

    fn panel(x: f32, y: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(272.0, 300.0))
    }

    fn padded_pos_alone(rect: Rect, e: PanelEdges) -> Option<Pos2> {
        padded_pos(rect, e, &[])
    }

    /// Panels settle a padding from each other as from the window's edge:
    /// let go near one, or overlapping it a little — not right on top.
    #[test]
    fn a_panel_near_another_settles_a_padding_from_it() {
        let tools = Rect::from_min_max(pos2(8.0, 61.0), pos2(240.0, 301.0));
        let near = |x, y| padded_pos(panel(x, y), edges(None), &[tools]);
        assert_eq!(near(8.0, 320.0), Some(pos2(8.0, 309.0)), "under it, near");
        assert_eq!(near(8.0, 295.0), Some(pos2(8.0, 309.0)), "under it, overlapping a little");
        assert_eq!(near(8.0, 200.0), None, "right on top of it is left be");
        assert_eq!(near(8.0, 400.0), None, "well clear");
        // Held both under one panel and over another, it hangs from the one
        // above; the window's edge beats either.
        let on_bottom = panel(8.0, 900.0 - 300.0 - 14.0);
        let above = Rect::from_min_max(pos2(8.0, 400.0), pos2(240.0, on_bottom.top() - 18.0));
        assert_eq!(padded_pos(on_bottom, edges(None), &[above]), Some(pos2(8.0, 592.0)), "the bottom edge");
        let below = Rect::from_min_max(pos2(8.0, 628.0), pos2(240.0, 700.0));
        assert_eq!(
            padded_pos(panel(8.0, 320.0), edges(None), &[tools, below]),
            Some(pos2(8.0, 309.0)),
            "under Tools, not resting on the one below"
        );
        assert_eq!(near(260.0, 100.0), Some(pos2(248.0, 100.0)), "beside it");
        assert_eq!(near(240.0, 100.0), Some(pos2(248.0, 100.0)), "beside it, overlapping");
        // A place outside the padded window doesn't pull.
        let at_edge = Rect::from_min_max(pos2(8.0, 400.0), pos2(240.0, 600.0));
        assert_eq!(padded_pos(panel(15.0, 450.0), edges(None), &[at_edge]), Some(pos2(8.0, 450.0)));
    }

    #[test]
    fn a_panel_near_an_edge_settles_at_the_padding() {
        assert_eq!(padded_pos_alone(panel(1600.0 - 272.0 - 20.0, 200.0), edges(None)), Some(pos2(1320.0, 200.0)));
        assert_eq!(padded_pos_alone(panel(500.0, 900.0 - 300.0 - 15.0), edges(None)), Some(pos2(500.0, 592.0)));
        assert_eq!(padded_pos_alone(panel(1320.0, 25.0), edges(None)), Some(pos2(1320.0, 8.0)), "clear of the bar");
        assert_eq!(padded_pos_alone(panel(500.0, 200.0), edges(None)), None, "out in the open");
        assert_eq!(padded_pos_alone(panel(8.0, 200.0), edges(None)), None, "already there");
        assert_eq!(padded_pos_alone(panel(1320.0 - 21.0, 200.0), edges(None)), None, "too far to pull");
    }

    #[test]
    fn under_the_top_bar_the_bar_is_the_edge() {
        assert_eq!(padded_pos_alone(panel(20.0, 70.0), edges(None)), Some(pos2(8.0, 61.0)));
        assert_eq!(padded_pos_alone(panel(8.0, 30.0), edges(None)), Some(pos2(8.0, 61.0)), "off the bar");
        assert_eq!(padded_pos_alone(panel(8.0, 300.0), edges(None)), None);
    }

    /// A new padding moves the panels the old one held, however far.
    #[test]
    fn a_new_padding_moves_the_panels_it_held() {
        let e = PanelEdges { pad: 40.0, bar: Some(BAR.translate(vec2(32.0, 32.0))), ..edges(Some(8.0)) };
        assert_eq!(padded_pos_alone(panel(8.0, 300.0), e), Some(pos2(40.0, 300.0)));
        assert_eq!(padded_pos_alone(panel(1320.0, 300.0), e), Some(pos2(1288.0, 300.0)));
        assert_eq!(padded_pos_alone(panel(8.0, 61.0), e), Some(pos2(40.0, 125.0)), "under the bar, which moved");
        assert_eq!(padded_pos_alone(panel(500.0, 300.0), e), None);
    }

    fn run(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    fn rect(ctx: &egui::Context, id: egui::Id) -> Rect {
        egui::AreaState::load(ctx, id).expect("laid out").rect()
    }

    fn setup() -> (egui::Context, AppState) {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut state = AppState::for_test();
        state.show_panels = true;
        for _ in 0..4 {
            run(&ctx, &mut state, vec![]);
        }
        (ctx, state)
    }

    fn layers(state: &AppState) -> egui::Id {
        panel_area(state, PanelId::Layers)
    }

    /// As they first open, the top bar, the left column and the right one
    /// all keep the padding from the edges, and the left one from the bar.
    #[test]
    fn the_first_layout_keeps_the_padding() {
        let (ctx, state) = setup();
        let bar = rect(&ctx, egui::Id::new("menu_bar"));
        let tools = rect(&ctx, panel_area(&state, PanelId::Tools));
        let right = rect(&ctx, layers(&state));
        assert_eq!(bar.min, pos2(8.0, 8.0));
        assert_eq!(tools.min, pos2(8.0, bar.bottom() + 8.0));
        assert_eq!((right.right(), right.top()), (SCREEN.right() - 8.0, 8.0));
    }

    /// Drag a panel by its title bar to `to`, its top-left; the panel's
    /// rect while still held, and after letting go.
    fn drag_to(ctx: &egui::Context, state: &mut AppState, id: egui::Id, to: Pos2) -> (Rect, Rect) {
        let from = rect(ctx, id).min + vec2(60.0, 14.0);
        let at = to + vec2(60.0, 14.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(ctx, state, vec![egui::Event::PointerMoved(from)]);
        run(ctx, state, vec![button(from, true)]);
        for i in 1..=6 {
            run(ctx, state, vec![egui::Event::PointerMoved(from + (at - from) * (i as f32 / 6.0))]);
        }
        let held = rect(ctx, id);
        run(ctx, state, vec![button(at, false)]);
        run(ctx, state, vec![]);
        run(ctx, state, vec![]);
        (held, rect(ctx, id))
    }

    #[test]
    fn a_panel_let_go_near_an_edge_settles_at_the_padding_and_no_nearer() {
        let (ctx, mut state) = setup();
        let id = layers(&state);
        let w = rect(&ctx, id).width();
        // egui's drag threshold leaves a drag a point or two short of its aim.
        // High enough that the bottom edge is nowhere near the screen's.
        let (held, after) = drag_to(&ctx, &mut state, id, pos2(SCREEN.right() - w - 25.0, 250.0));
        assert!((held.right() - (SCREEN.right() - 25.0)).abs() < 4.0, "not while held: {held:?}");
        assert_eq!((after.right(), after.top()), (SCREEN.right() - 8.0, held.top()));

        let (_, out) = drag_to(&ctx, &mut state, id, pos2(SCREEN.right() - w + 100.0, 250.0));
        assert_eq!(out.right(), SCREEN.right() - 8.0, "dragged past the edge");

        let (held, free) = drag_to(&ctx, &mut state, id, pos2(700.0, 250.0));
        assert!((free.left() - 700.0).abs() < 4.0, "{free:?}");
        assert_eq!(free, held, "out in the open it stays put");
    }

    #[test]
    fn changing_the_padding_moves_the_bar_and_the_panels_it_held() {
        let (ctx, mut state) = setup();
        state.panel_padding = 30;
        // A few points a frame, then a frame to settle.
        for _ in 0..8 {
            run(&ctx, &mut state, vec![]);
        }
        assert_eq!(state.panel_padding_laid, 30);
        let brush = rect(&ctx, panel_area(&state, PanelId::Brush));
        let bar = rect(&ctx, egui::Id::new("menu_bar"));
        let tools = rect(&ctx, panel_area(&state, PanelId::Tools));
        let right = rect(&ctx, layers(&state));
        assert_eq!(bar.min, pos2(30.0, 30.0));
        assert_eq!(tools.min, pos2(30.0, bar.bottom() + 30.0));
        assert_eq!((right.right(), right.top()), (SCREEN.right() - 30.0, 30.0));
        assert_eq!(brush.min, pos2(30.0, tools.bottom() + 30.0), "the one under Tools came along");
    }

    /// As they first open, the panels stacked in a column sit a padding
    /// apart, and no two panels overlap.
    #[test]
    fn the_first_layout_stacks_the_panels_a_padding_apart() {
        let (ctx, state) = setup();
        let at = |id| rect(&ctx, panel_area(&state, id));
        for pair in [
            [PanelId::Tools, PanelId::Brush],
            [PanelId::Layers, PanelId::Onion],
            [PanelId::Onion, PanelId::Camera],
            [PanelId::Camera, PanelId::Xsheet],
        ] {
            let (a, b) = (at(pair[0]), at(pair[1]));
            assert_eq!(b.top(), a.bottom() + 8.0, "{pair:?}: {a:?} {b:?}");
        }
        let all: Vec<Rect> = PanelId::ALL.into_iter().filter(|&id| state.panel_shown(id)).map(at).collect();
        assert_eq!(all.len(), PanelId::ALL.len() - 1, "all but Color mix, which starts closed");
        for (i, a) in all.iter().enumerate() {
            for b in &all[i + 1..] {
                assert!(!a.intersects(*b), "{a:?} overlaps {b:?}");
            }
        }
    }

    /// Opened, the Color mix panel is a padding to the right of the Brush
    /// panel, or of the Tools panel where it is level with that, and over no
    /// other; so it is after Reset panel layout, which opens every panel.
    /// With the Brush panel at the window's right it opens to its left.
    #[test]
    fn the_color_mix_panel_opens_beside_the_brush_panel() {
        let check = |ctx: &egui::Context, state: &AppState, when: &str| {
            let at = |id| rect(ctx, panel_area(state, id));
            let mix = at(PanelId::Mix);
            for id in PanelId::ALL.into_iter().filter(|&id| id != PanelId::Mix) {
                assert!(!mix.intersects(at(id)), "{when}: {mix:?} over {id:?} {:?}", at(id));
            }
            let column = [PanelId::Tools, PanelId::Brush]
                .into_iter()
                .map(at)
                .filter(|r| r.y_range().intersects(mix.y_range()))
                .fold(0.0, |x, r| r.right().max(x));
            assert_eq!(mix.left(), column + 8.0, "{when}: {mix:?}");
        };
        let (ctx, mut state) = setup();
        assert!(!state.panel_shown(PanelId::Mix));
        state.set_panel_shown(PanelId::Mix, true);
        for _ in 0..4 {
            run(&ctx, &mut state, vec![]);
        }
        check(&ctx, &state, "opened");

        state.reset_panel_layout();
        for _ in 0..4 {
            run(&ctx, &mut state, vec![]);
        }
        check(&ctx, &state, "after a reset");

        let (ctx, mut state) = setup();
        state.set_panel_shown(PanelId::Layers, false);
        let id = panel_area(&state, PanelId::Brush);
        let w = rect(&ctx, id).width();
        drag_to(&ctx, &mut state, id, pos2(SCREEN.right() - w - 8.0, 60.0));
        state.set_panel_shown(PanelId::Mix, true);
        for _ in 0..4 {
            run(&ctx, &mut state, vec![]);
        }
        let mix = rect(&ctx, panel_area(&state, PanelId::Mix));
        assert_eq!(mix.right(), rect(&ctx, id).left() - 8.0);
    }

    /// Dragged to just under another panel and let go, a panel settles a
    /// padding under it.
    #[test]
    fn a_panel_let_go_under_another_settles_a_padding_below_it() {
        let (ctx, mut state) = setup();
        let tools = rect(&ctx, panel_area(&state, PanelId::Tools));
        let id = panel_area(&state, PanelId::Brush);
        let (_, after) = drag_to(&ctx, &mut state, id, pos2(8.0, tools.bottom() + 20.0));
        assert_eq!(after.min, pos2(8.0, tools.bottom() + 8.0));
    }

    /// Press at `from`, on a panel's resize handle, and drag `by`; the
    /// panel's rect after each frame of the drag, and once let go.
    fn drag_edge(ctx: &egui::Context, state: &mut AppState, id: egui::Id, from: Pos2, by: Vec2) -> (Vec<Rect>, Rect) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(ctx, state, vec![egui::Event::PointerMoved(from)]);
        run(ctx, state, vec![button(from, true)]);
        let mut held = vec![rect(ctx, id)];
        for i in 1..=12 {
            run(ctx, state, vec![egui::Event::PointerMoved(from + by * (i as f32 / 12.0))]);
            held.push(rect(ctx, id));
        }
        run(ctx, state, vec![button(from + by, false)]);
        for _ in 0..3 {
            run(ctx, state, vec![]);
        }
        (held, rect(ctx, id))
    }

    /// In the laid-out window, with the padding: an edge dragged past a
    /// panel's narrowest, its widest or the padding stops there, and the
    /// panel's other edges stay put, while held and once let go.
    #[test]
    fn a_panel_resized_past_its_limits_stays_put() {
        let (ctx, mut state) = setup();
        let near = |a: f32, b: f32| (a - b).abs() <= 0.5;
        let layers = layers(&state);
        let opened = rect(&ctx, layers);
        // The right column's left edge out, then back in past the
        // narrowest: its right edge stays at the padding throughout.
        for (by, wide) in [(-200.0, Some(opened.width() + 202.0)), (900.0, None)] {
            let start = rect(&ctx, layers);
            let (held, after) =
                drag_edge(&ctx, &mut state, layers, pos2(start.left() - 2.0, start.center().y), vec2(by, 0.0));
            for r in held.iter().chain([&after]) {
                assert!(near(r.right(), SCREEN.right() - 8.0) && near(r.top(), start.top()), "{start:?} → {r:?}");
            }
            match wide {
                Some(w) => assert!((after.width() - w).abs() <= 1.0, "{start:?} → {after:?}"),
                // At its narrowest, which its content sets: no wider than it
                // opened, and there it stays.
                None => assert!(after.width() <= opened.width() + 1.0 && after.width() > 150.0, "{start:?} → {after:?}"),
            }
        }
        // Its right edge out, past the padding: nowhere to go.
        let start = rect(&ctx, layers);
        let (held, after) =
            drag_edge(&ctx, &mut state, layers, pos2(start.right() + 2.0, start.center().y), vec2(400.0, 0.0));
        for r in held.iter().chain([&after]) {
            assert!(near(r.left(), start.left()) && near(r.right(), SCREEN.right() - 8.0), "{start:?} → {r:?}");
        }

        let tools = panel_area(&state, PanelId::Tools);
        let start = rect(&ctx, tools);
        // The left column's left edge out, past the padding: nowhere to go.
        let (held, after) =
            drag_edge(&ctx, &mut state, tools, pos2(start.left() - 2.0, start.center().y), vec2(-300.0, 0.0));
        for r in held.iter().chain([&after]) {
            assert!(near(r.left(), 8.0) && near(r.right(), start.right()), "{start:?} → {r:?}");
        }
        // Its right edge out, past the widest Tools goes.
        let (held, after) =
            drag_edge(&ctx, &mut state, tools, pos2(start.right() + 2.0, start.center().y), vec2(900.0, 0.0));
        for r in held.iter().chain([&after]) {
            assert!(near(r.left(), 8.0) && near(r.top(), start.top()), "{start:?} → {r:?}");
        }
        assert!(near(after.width(), TOOLS_MAX_W + floating_frame().inner_margin.sum().x), "{after:?}");
    }
}

/// The sizes under the Size slider, through the Tools panel.
#[cfg(test)]
mod size_strip_tests {
    use super::*;
    use egui::{pos2, Pos2};

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            panel_window(state, ctx, PanelId::Tools, [12.0, 48.0], 232.0, true, None, None);
        })
        .shapes
    }

    /// Where `text` was painted, exactly that, if it was.
    fn text_pos(shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<Pos2> {
        fn find(shape: &egui::Shape, text: &str, out: &mut Option<Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, out)),
                egui::Shape::Text(t) if t.galley.text() == text => *out = Some(t.visual_bounding_rect().center()),
                _ => {}
            }
        }
        let mut out = None;
        for s in shapes {
            find(&s.shape, text, &mut out);
        }
        out
    }

    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2, button: egui::PointerButton) -> Vec<egui::epaint::ClippedShape> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(at), press(true)]);
        frame(ctx, state, vec![press(false)]);
        frame(ctx, state, vec![])
    }

    /// Sizes drawn at show under the slider: a click draws at one, a
    /// right-click pins it, and a pinned size shows once, with its pin.
    #[test]
    fn the_strip_offers_sizes_drawn_at_pins_and_removes_them() {
        let mut state = AppState::for_test();
        state.dispatch(Action::ToolInk);
        for s in [7.5, 12.0] {
            state.brush.radius = s;
            state.pointer_down(state.make_sample(20.0, 20.0, 0.0));
            state.pointer_move(state.make_sample(60.0, 20.0, 0.1));
            state.pointer_up();
        }
        state.brush.radius = 30.0;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);

        let at = text_pos(&shapes, "7.5").expect("7.5 offered");
        let shapes = click(&ctx, &mut state, at, egui::PointerButton::Primary);
        assert_eq!(state.brush.radius, 7.5);

        // The pin keeps the size the brush is at.
        let at = text_pos(&shapes, "12").expect("12 offered");
        let shapes = click(&ctx, &mut state, at, egui::PointerButton::Primary);
        let pin = text_pos(&shapes, ic::PUSH_PIN_SIMPLE).expect("the pin");
        let shapes = click(&ctx, &mut state, pin, egui::PointerButton::Primary);
        assert_eq!(state.size_memory().pinned, vec![12.0]);
        // Pinned, it leads the row, and shows once.
        let twelve = text_pos(&shapes, "12").expect("still offered");
        let seven = text_pos(&shapes, "7.5").expect("still offered");
        assert!(twelve.x < seven.x, "pinned first");

        // Right-click takes a size off the strip, pinned or not.
        let shapes = click(&ctx, &mut state, twelve, egui::PointerButton::Secondary);
        assert!(state.size_memory().pinned.is_empty());
        assert!(!state.size_memory().recent.contains(&12.0));
        assert!(text_pos(&shapes, "12").is_none(), "gone from the strip");
        let at = text_pos(&shapes, "7.5").expect("7.5 still offered");
        let shapes = click(&ctx, &mut state, at, egui::PointerButton::Secondary);
        assert!(state.size_memory().recent.is_empty(), "{:?}", state.size_memory());
        assert!(text_pos(&shapes, "7.5").is_none());
        assert_eq!(state.brush.radius, 12.0, "removing leaves the size alone");
    }

    /// The lock to screen size is an icon at the end of the Size row, not a
    /// line of its own, and clicking it turns the lock on and off.
    #[test]
    fn the_screen_size_lock_sits_at_the_end_of_the_size_row() {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        assert!(text_pos(&shapes, "Lock brush to screen size").is_none(), "no text");
        let lock = text_pos(&shapes, ic::MONITOR).expect("the lock icon");
        let size = text_pos(&shapes, "Size").expect("the Size label");
        assert!((lock.y - size.y).abs() < 4.0 && lock.x > size.x, "{lock:?} after {size:?}");
        click(&ctx, &mut state, lock, egui::PointerButton::Primary);
        assert!(state.lock_brush_to_view);
        click(&ctx, &mut state, lock, egui::PointerButton::Primary);
        assert!(!state.lock_brush_to_view);
    }

    /// Every shape painted, flattened.
    fn all(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::Shape> {
        fn walk(s: &egui::Shape, out: &mut Vec<egui::Shape>) {
            match s {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                s => out.push(s.clone()),
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// The vertical lines drawn in `color`: their x and middle y.
    fn marks(shapes: &[egui::epaint::ClippedShape], color: Color32) -> Vec<Pos2> {
        all(shapes)
            .into_iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points: [a, b], stroke }
                    if stroke.color == egui::epaint::ColorMode::Solid(color)
                        && (a.x - b.x).abs() < 1e-3
                        && (a.y - b.y).abs() > 2.0 =>
                {
                    Some(egui::pos2(a.x, (a.y + b.y) * 0.5))
                }
                _ => None,
            })
            .collect()
    }

    /// The Size slider's handle: the upright block on the marks' row (the
    /// rail and its fill are flat).
    fn handle_x(shapes: &[egui::epaint::ClippedShape], y: f32) -> f32 {
        all(shapes)
            .into_iter()
            .find_map(|s| match s {
                egui::Shape::Rect(r) if (r.rect.center().y - y).abs() < 1.0 && r.rect.height() > r.rect.width() => {
                    Some(r.rect.center().x)
                }
                _ => None,
            })
            .expect("the Size handle")
    }

    /// The slider marks each pinned size, and more faintly each size drawn
    /// at lately, right where its handle sits at that size, over the slider.
    #[test]
    fn the_size_slider_marks_pinned_and_recent_sizes_where_the_handle_sits() {
        let mut state = AppState::for_test();
        state.dispatch(Action::ToolInk);
        *state.size_memory_mut() = crate::app::brush_sizes::SizeMemory {
            recent: vec![16.9, 77.4],
            pinned: vec![16.9],
        };
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        // No fade-in: the window would paint the marks dimmed while it opens.
        ctx.style_mut(|s| s.animation_time = 0.0);
        state.brush.radius = 16.9;
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        let pins = marks(&shapes, theme::accent());
        assert_eq!(pins.len(), 1, "one pin, marked once: {pins:?}");
        assert!((handle_x(&shapes, pins[0].y) - pins[0].x).abs() < 0.5, "under the handle at 16.9");
        let faint = marks(&shapes, theme::text_muted().gamma_multiply(0.6));
        assert_eq!(faint.len(), 1, "77.4 only; 16.9 is pinned: {faint:?}");

        state.brush.radius = 77.4;
        let shapes = frame(&ctx, &mut state, vec![]);
        assert!((handle_x(&shapes, faint[0].y) - faint[0].x).abs() < 0.5, "under the handle at 77.4");
        assert_eq!(marks(&shapes, theme::accent()), pins, "the marks stay put");

        // Drawn over the slider: after its handle.
        let all = all(&shapes);
        let handle = all
            .iter()
            .position(|s| {
                matches!(s, egui::Shape::Rect(r)
                    if (r.rect.center().y - pins[0].y).abs() < 1.0 && r.rect.height() > r.rect.width())
            })
            .expect("the handle");
        let pin = all
            .iter()
            .position(|s| matches!(s, egui::Shape::LineSegment { points: [a, _], .. } if (a.x - pins[0].x).abs() < 1e-3))
            .expect("the pin's line");
        assert!(pin > handle, "the line is drawn under the slider");
    }

    /// The slider is logarithmic: sizes up to 8 take half of it, where they
    /// used to share a sliver.
    #[test]
    fn half_the_size_slider_is_for_sizes_up_to_8() {
        let mut state = AppState::for_test();
        state.dispatch(Action::ToolInk);
        *state.size_memory_mut() =
            crate::app::brush_sizes::SizeMemory { recent: vec![], pinned: vec![0.5, 8.0, 128.0] };
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        frame(&ctx, &mut state, vec![]);
        let x: Vec<f32> = marks(&frame(&ctx, &mut state, vec![]), theme::accent()).iter().map(|p| p.x).collect();
        assert_eq!(x.len(), 3, "{x:?}");
        assert!(((x[0] + x[2]) * 0.5 - x[1]).abs() < 0.5 && x[2] - x[0] > 60.0, "{x:?}");
    }

    /// Values a drag leaves long (0.9225) don't widen the Tools panel: a
    /// filling slider would otherwise feed its own overflow back, a few
    /// points a frame, until the panel crossed the screen.
    #[test]
    fn long_values_leave_the_tools_panel_its_width() {
        let mut state = AppState::for_test();
        state.dispatch(Action::ToolPencil);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let area = panel_area(&state, PanelId::Tools);
        let width = || egui::AreaState::load(&ctx, area).unwrap().rect().width();
        let before = width();
        state.brush.radius = 16.892_37;
        state.brush.opacity = 0.922_54;
        for _ in 0..20 {
            frame(&ctx, &mut state, vec![]);
        }
        assert_eq!(width(), before);
    }

    /// The Tools panel goes no wider than its cap, dragged by its edge.
    /// egui holds a stored size to the cap every frame too, so a panel an
    /// older build stretched comes back on its own.
    #[test]
    fn the_tools_panel_goes_no_wider_than_its_cap() {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        for _ in 0..3 {
            frame(&ctx, &mut state, vec![]);
        }
        let area = panel_area(&state, PanelId::Tools);
        let rect = || egui::AreaState::load(&ctx, area).unwrap().rect();
        let from = pos2(rect().right() - 1.0, rect().center().y);
        let to = from + egui::vec2(1200.0, 0.0);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from)]);
        frame(&ctx, &mut state, vec![button(from, true)]);
        for i in 1..=8 {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 8.0))]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        frame(&ctx, &mut state, vec![]);
        let w = rect().width();
        assert!(w > 400.0, "the drag widened it: {w}");
        assert!(w <= TOOLS_MAX_W + 2.0 * 10.0 + 1.0, "{w}");
    }

    /// However many sizes there are, they keep to one row: the pinned all
    /// show, and recent ones as many as fit.
    #[test]
    fn the_strip_keeps_to_one_row() {
        let mut state = AppState::for_test();
        state.dispatch(Action::ToolInk);
        *state.size_memory_mut() = crate::app::brush_sizes::SizeMemory {
            recent: vec![0.5, 3.3, 12.5, 64.0, 127.9],
            pinned: vec![1.1, 2.5, 7.7, 100.1, 128.0],
        };
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        let ys: Vec<f32> = ["1.1", "2.5", "7.7", "100.1", "128"]
            .iter()
            .map(|t| text_pos(&shapes, t).unwrap_or_else(|| panic!("pinned {t} shows")).y)
            .collect();
        assert!(ys.iter().all(|&y| (y - ys[0]).abs() < 1.0), "one row: {ys:?}");
        for t in ["0.5", "3.3", "12.5", "64", "127.9"] {
            if let Some(p) = text_pos(&shapes, t) {
                assert!((p.y - ys[0]).abs() < 1.0, "{t} on the same row");
            }
        }
    }
}

/// Which source a stroke draws from, frame by frame.
#[cfg(test)]
mod stroke_source_tests {
    use super::{path_passes_near, stroke_frame_samples, PenFrame, PEN_MOUSE_AGREEMENT};
    use crate::input::tablet::PenPacket;
    use egui::pos2;

    fn packet(x: f32, y: f32) -> PenPacket {
        PenPacket {
            x,
            y,
            pressure: 0.5,
            tilt_x: 0.0,
            tilt_y: 0.0,
            time_ms: 0.0,
            rotation: 0.0,
            tangential: 0.0,
        }
    }

    /// The wobble regression. A pen stroke on a frame with no packet must add
    /// nothing — not the cursor, which is the same point rounded to a pixel.
    #[test]
    fn a_pen_frame_without_packets_adds_nothing() {
        let mut from_pen = true;
        let out = stroke_frame_samples(&mut from_pen, PenFrame::Empty, Some(pos2(10.0, 10.0)));
        assert!(out.is_empty(), "took {out:?} from the cursor");
        assert!(from_pen);
    }

    #[test]
    fn a_pen_frame_takes_every_packet_and_only_packets() {
        let mut from_pen = true;
        let points = vec![
            (pos2(10.25, 10.5), packet(10.25, 10.5)),
            (pos2(11.75, 10.5), packet(11.75, 10.5)),
        ];
        let out = stroke_frame_samples(&mut from_pen, PenFrame::Points(points), Some(pos2(12.0, 11.0)));
        let at: Vec<_> = out.iter().map(|(p, _)| *p).collect();
        assert_eq!(at, vec![pos2(10.25, 10.5), pos2(11.75, 10.5)]);
        assert!(out.iter().all(|(_, p)| p.is_some()));
    }

    /// A mapping that stops agreeing hands the stroke to the cursor once, and
    /// the stroke stays there: switching back and forth is the zigzag again.
    #[test]
    fn an_untrusted_pen_hands_over_to_the_cursor_for_good() {
        let mut from_pen = true;
        let out = stroke_frame_samples(&mut from_pen, PenFrame::Untrusted, Some(pos2(5.0, 6.0)));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, pos2(5.0, 6.0));
        assert!(out[0].1.is_none());
        assert!(!from_pen);

        let points = vec![(pos2(7.5, 6.0), packet(7.5, 6.0))];
        let out = stroke_frame_samples(&mut from_pen, PenFrame::Points(points), Some(pos2(8.0, 6.0)));
        assert_eq!(out.len(), 1);
        assert!(out[0].1.is_none(), "went back to the pen mid-stroke");
    }

    #[test]
    fn a_cursor_stroke_ignores_packets() {
        let mut from_pen = false;
        let points = vec![(pos2(7.5, 6.0), packet(7.5, 6.0))];
        let out = stroke_frame_samples(&mut from_pen, PenFrame::Points(points), Some(pos2(8.0, 6.0)));
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, pos2(8.0, 6.0));
        assert!(out[0].1.is_none());
    }

    /// A quick flick: a 200 Hz pen at 10 points a millisecond, so 50 points
    /// between packets, along a gentle curve.
    fn flick() -> Vec<egui::Pos2> {
        (0..32)
            .map(|i| {
                let x = 100.0 + 50.0 * i as f32;
                pos2(x, 600.0 - 0.0002 * (x - 100.0) * (x - 100.0))
            })
            .collect()
    }

    /// The fast-stroke regression. The cursor trails the newest packet by a
    /// few milliseconds, which on a flick is well past the tolerance; it
    /// still lies on the pen's path, so the pen keeps the stroke.
    #[test]
    fn a_cursor_trailing_a_fast_pen_still_agrees() {
        let path = flick();
        let newest = *path.last().unwrap();
        // 12 ms behind: between two packets, on the chord joining them.
        let lag = path[path.len() - 4].lerp(path[path.len() - 3], 0.5);
        assert!(lag.distance(newest) > 5.0 * PEN_MOUSE_AGREEMENT, "not a fast stroke");
        assert!(path_passes_near(&path, lag, PEN_MOUSE_AGREEMENT));
        // Rounded to a whole pixel, as the cursor is.
        assert!(path_passes_near(&path, pos2(lag.x.round(), lag.y.round()), PEN_MOUSE_AGREEMENT));
    }

    /// What the check is for: a mapping that puts the pen somewhere else.
    /// The driver that sent top-down Y into a bottom-up area put the pen
    /// 1440 pixels from the cursor; a smaller offset off to the side fails
    /// as well, however close it runs along the path.
    #[test]
    fn a_path_away_from_the_cursor_disagrees() {
        let path = flick();
        let cursor = path[20];
        let flipped: Vec<_> = path.iter().map(|p| pos2(p.x, 1440.0 - p.y)).collect();
        assert!(!path_passes_near(&flipped, cursor, PEN_MOUSE_AGREEMENT));
        let beside: Vec<_> = path.iter().map(|p| pos2(p.x, p.y + 1.5 * PEN_MOUSE_AGREEMENT)).collect();
        assert!(!path_passes_near(&beside, cursor, PEN_MOUSE_AGREEMENT));
        assert!(!path_passes_near(&[], cursor, PEN_MOUSE_AGREEMENT));
        assert!(path_passes_near(&[pos2(cursor.x + 3.0, cursor.y)], cursor, PEN_MOUSE_AGREEMENT));
    }
}

/// A stroke drawn through the real canvas shows on the frame its samples
/// arrive, not the frame after.
#[cfg(test)]
mod stroke_latency_tests {
    use super::*;
    use crate::app::Dirty;
    use egui::{pos2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));

    fn frame(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>) {
        let _ = run(ctx, st, events);
    }

    /// One frame as the app runs it: the texture sync, then the UI. What it
    /// sent to the GPU.
    fn run(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>) -> egui::TexturesDelta {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            max_texture_side: Some(8192),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            st.sync_textures(ctx);
            draw(st, ctx);
        })
        .textures_delta
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Press at `a`, move to `b` in `steps`, let go. `each` sees every move
    /// frame's state and uploads.
    fn stroke(
        ctx: &egui::Context,
        st: &mut AppState,
        a: Pos2,
        b: Pos2,
        steps: usize,
        mut each: impl FnMut(&AppState, &egui::TexturesDelta, usize),
    ) {
        frame(ctx, st, vec![egui::Event::PointerMoved(a), button(a, true)]);
        for i in 1..=steps {
            let delta = run(ctx, st, vec![egui::Event::PointerMoved(a + (b - a) * (i as f32 / steps as f32))]);
            each(st, &delta, i);
        }
        frame(ctx, st, vec![button(b, false)]);
        frame(ctx, st, vec![]);
    }

    /// Every brush engine: each move frame sends its own ink, and leaves
    /// nothing for the next frame to send. The regression this pins: the
    /// texture sync ran before the frame's samples were painted, so every
    /// stroke showed a frame behind the pen.
    #[test]
    fn a_stroke_s_ink_goes_up_on_the_frame_it_is_drawn() {
        for mode in [BrushMode::Ribbon, BrushMode::Dab, BrushMode::Krita] {
            let mut st = AppState::for_test();
            st.show_panels = false;
            st.show_mini_timeline = false;
            st.auto_key_draw = false;
            st.load_brush(ActiveTool::PENCIL);
            st.brush.mode = mode;
            st.brush.radius = 6.0;
            let ctx = egui::Context::default();
            for _ in 0..3 {
                frame(&ctx, &mut st, vec![]);
            }
            // The first stroke gives the frame its drawing and a texture.
            stroke(&ctx, &mut st, pos2(300.0, 300.0), pos2(500.0, 320.0), 3, |_, _, _| {});
            let mut sent = 0;
            stroke(&ctx, &mut st, pos2(400.0, 400.0), pos2(700.0, 440.0), 6, |st, delta, i| {
                let target = st.stroke_target.expect("a stroke under way");
                assert!(st.preview_upload_rect.is_none(), "{mode:?}, move {i}: ink left for the next frame");
                assert_eq!(st.cell_dirty.get(&target), Some(&Dirty::Clean), "{mode:?}, move {i}");
                let (_, tex, _) = st.layer_texture(st.project.current_layer).expect("drawn");
                if delta.set.iter().any(|(id, _)| *id == tex.id()) {
                    sent += 1;
                }
            });
            assert!(sent >= 5, "{mode:?}: only {sent} of 6 move frames sent ink");
        }
    }

    /// The live tail goes where `paint_canvas` kept its place — under the
    /// overlays painted after it, not on top of everything.
    #[test]
    fn the_live_tail_draws_in_its_slot() {
        let mut st = AppState::for_test();
        st.show_panels = false;
        st.show_mini_timeline = false;
        st.load_brush(ActiveTool::PENCIL);
        st.brush.mode = BrushMode::Ribbon;
        st.brush.radius = 8.0;
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        let (a, b) = (pos2(400.0, 400.0), pos2(600.0, 400.0));
        frame(&ctx, &mut st, vec![egui::Event::PointerMoved(a), button(a, true)]);
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            max_texture_side: Some(8192),
            events: vec![egui::Event::PointerMoved(b)],
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            st.sync_textures(ctx);
            draw(&mut st, ctx);
        });
        let (tail, _) = st.stroke.as_ref().and_then(|s| s.live_tail()).expect("a tail");
        assert!(tail.x > 0.0);
        // A filled circle the brush's size, at the pen, among the shapes.
        let near_pen = |s: &egui::Shape| match s {
            egui::Shape::Circle(c) => c.center.distance(b) < 2.0 && c.fill != Color32::TRANSPARENT,
            _ => false,
        };
        let found = out.shapes.iter().any(|c| match &c.shape {
            egui::Shape::Vec(v) => v.iter().any(near_pen),
            _ => false,
        });
        assert!(found, "no tail at the pen this frame");
    }
}

/// The New project dialog's saved presets, drawn headless.
#[cfg(test)]
mod new_project_tests {
    use super::*;
    use crate::app::{LayerRename, ProjectPreset};
    use egui::{Pos2, Rect};

    fn preset(name: &str, width: u32, height: u32, is_default: bool) -> ProjectPreset {
        ProjectPreset {
            name: name.into(),
            width,
            height,
            fps: 24.0,
            is_default,
        }
    }

    #[test]
    fn dialog_draws_saved_presets_and_a_rename_in_progress() {
        let mut state = AppState::for_test();
        state.project_presets = vec![
            preset("Phone", 1080, 1920, true),
            preset("Square", 1080, 1080, false),
            preset("Cinema", 2048, 858, false),
        ];
        state.open_new_project();
        state.new_project_cfg.preset_rename = Some(LayerRename {
            index: 1,
            buf: "Square".into(),
            focused: false,
        });
        let ctx = egui::Context::default();
        for _ in 0..2 {
            let _ = ctx.run(egui::RawInput::default(), |ctx| new_project_dialog(&mut state, ctx));
        }
        assert!(state.show_new_project);
        assert_eq!(state.project_presets.len(), 3);
        let r = state.new_project_cfg.preset_rename.as_ref().expect("rename still open");
        assert!(r.focused, "rename box took focus");
        // Opened on the starred preset, which the list shows as current.
        let cfg = &state.new_project_cfg;
        assert_eq!((cfg.width, cfg.height), (1080, 1920));
    }

    /// One frame of the dialog; the centre of the text that starts with
    /// `find`, if drawn.
    fn draw(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>, find: &str) -> Option<Pos2> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1600.0, 1000.0))),
            events,
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| new_project_dialog(state, ctx));
        out.shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text().contains(find) => {
                Some(t.pos + t.galley.rect.center().to_vec2())
            }
            _ => None,
        })
    }

    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2) {
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        draw(ctx, state, vec![egui::Event::PointerMoved(at)], "");
        draw(ctx, state, vec![button(true)], "");
        draw(ctx, state, vec![button(false)], "");
    }

    #[test]
    fn clipboard_button_takes_the_image_size_as_it_is() {
        let mut state = AppState::for_test();
        state.open_new_project();
        // Landscape now; a portrait image must not be flipped to match.
        state.new_project_cfg.width = 1920;
        state.new_project_cfg.height = 1080;
        state.new_project_cfg.clipboard.size = Some((1000, 2000));
        let ctx = egui::Context::default();
        draw(&ctx, &mut state, vec![], "");
        let at = draw(&ctx, &mut state, vec![], "Clipboard 1000×2000").expect("size on the button");
        click(&ctx, &mut state, at);
        let cfg = &state.new_project_cfg;
        assert_eq!((cfg.width, cfg.height), (1000, 2000));
    }

    #[test]
    fn clipboard_button_does_nothing_without_an_image() {
        let mut state = AppState::for_test();
        state.open_new_project();
        let before = (state.new_project_cfg.width, state.new_project_cfg.height);
        let ctx = egui::Context::default();
        draw(&ctx, &mut state, vec![], "");
        let at = draw(&ctx, &mut state, vec![], "Clipboard").expect("button drawn");
        click(&ctx, &mut state, at);
        let cfg = &state.new_project_cfg;
        assert_eq!((cfg.width, cfg.height), before);
    }

    #[test]
    fn an_oversized_clipboard_image_fits_the_side_limit() {
        assert_eq!(fit_side(1920, 1080, MAX_SIDE), (1920, 1080));
        assert_eq!(fit_side(32768, 16384, MAX_SIDE), (16384, 8192));
        assert_eq!(fit_side(100, 40000, MAX_SIDE), (41, 16384));
        assert_eq!(fit_side(1, 99999, MAX_SIDE), (1, 16384));
    }
}

/// The Timeline panel's edges through the real window, with the app's theme:
/// its tracks fill the panel, so any slack in egui's resize arithmetic shows.
#[cfg(test)]
mod timeline_panel_tests {
    use super::*;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    fn panel(ctx: &egui::Context) -> Rect {
        egui::AreaState::load(ctx, egui::Id::new(panel_key(PanelId::Timeline)))
            .unwrap()
            .rect()
    }

    /// Press at `from`, drag by `by` over several frames, release.
    fn drag(ctx: &egui::Context, state: &mut AppState, from: Pos2, by: egui::Vec2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(from)]);
        frame(ctx, state, vec![button(from, true)]);
        for i in 1..=12 {
            let p = from + by * (i as f32 / 12.0);
            frame(ctx, state, vec![egui::Event::PointerMoved(p)]);
        }
        frame(ctx, state, vec![button(from + by, false)]);
        frame(ctx, state, vec![]);
    }

    fn setup() -> (AppState, egui::Context) {
        let mut state = AppState::for_test();
        state.show_panels = true;
        let ctx = egui::Context::default();
        // The theme is what makes the title bar taller than egui budgets for.
        crate::ui::theme::install(&ctx);
        for _ in 0..4 {
            frame(&ctx, &mut state, vec![]);
        }
        (state, ctx)
    }

    /// New project offers up to 120 fps; the Timeline's field, clamping what
    /// it shows, used to bring that down to 60 by being drawn.
    #[test]
    fn the_fps_field_leaves_a_fast_project_alone() {
        let (mut state, ctx) = setup();
        state.project.fps = 120.0;
        frame(&ctx, &mut state, vec![]);
        assert_eq!(state.project.fps, 120.0);
    }

    #[test]
    fn dragging_a_side_edge_keeps_the_height() {
        let (mut state, ctx) = setup();
        let before = panel(&ctx);
        assert!(title_bar_shortfall(&ctx, PanelId::Timeline) > 0.0, "the case that grew");
        // Edges follow the pointer, wherever on the grab zone it pressed.
        let from = pos2(before.max.x - 1.0, before.center().y);
        drag(&ctx, &mut state, from, vec2(60.0, 0.0));
        let after = panel(&ctx);
        assert!((after.max.x - (from.x + 60.0)).abs() < 1.0, "{before:?} → {after:?}");
        assert!((after.height() - before.height()).abs() < 1.0, "{before:?} → {after:?}");
        let from = pos2(after.min.x + 1.0, after.center().y);
        drag(&ctx, &mut state, from, vec2(40.0, 0.0));
        let after = panel(&ctx);
        assert!((after.min.x - (from.x + 40.0)).abs() < 1.0, "{after:?}");
        assert!((after.height() - before.height()).abs() < 1.0, "left edge too: {after:?}");
    }

    #[test]
    fn dragging_the_top_or_bottom_edge_moves_just_that_edge() {
        let (mut state, ctx) = setup();
        // Alone: let go near another panel, it would settle a padding from
        // it, which is another test's business.
        for id in PanelId::ALL.into_iter().filter(|&p| p != PanelId::Timeline) {
            state.set_panel_shown(id, false);
        }
        for _ in 0..2 {
            frame(&ctx, &mut state, vec![]);
        }
        let before = panel(&ctx);
        let from = pos2(before.center().x, before.min.y + 1.0);
        drag(&ctx, &mut state, from, vec2(0.0, -30.0));
        let taller = panel(&ctx);
        assert!((taller.min.y - (from.y - 30.0)).abs() < 1.0, "{before:?} → {taller:?}");
        assert!((taller.max.y - before.max.y).abs() < 1.0, "the bottom stays put");
        let from = pos2(taller.center().x, taller.max.y - 1.0);
        drag(&ctx, &mut state, from, vec2(0.0, -50.0));
        let shorter = panel(&ctx);
        assert!((shorter.max.y - (from.y - 50.0)).abs() < 1.0, "{taller:?} → {shorter:?}");
        assert!((shorter.min.y - taller.min.y).abs() < 1.0, "the top stays put");
    }

    /// The toolbar's insert-before button puts the step size's worth of
    /// blank frames in front of the first drawing, on the selected layers
    /// only — here the active one — and the timeline grows by as many.
    #[test]
    fn the_insert_before_button_adds_frames_at_the_start() {
        let (mut state, ctx) = setup();
        state.project.add_layer();
        state.frame_step = 2;
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let shapes = ctx.run(raw, |ctx| draw(&mut state, ctx)).shapes;
        let timeline = panel(&ctx);
        let at = shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Text(t)
                    if t.galley.text() == ic::COLUMNS_PLUS_LEFT
                        && timeline.contains(t.visual_bounding_rect().center()) =>
                {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("the button is on the timeline's toolbar");
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let was: Vec<_> = state.project.layers.iter().map(|l| l.exposures[0]).collect();
        assert!(was[0].is_some());
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at), button(true)]);
        frame(&ctx, &mut state, vec![button(false)]);
        assert_eq!(state.project.frame_count, 3);
        assert_eq!(state.project.current_frame, 2);
        let active = state.project.current_layer;
        for (i, (l, was)) in state.project.layers.iter().zip(was).enumerate() {
            if i == active {
                assert_eq!(l.exposures[..], [None, None, was], "{}: blank in front, then what was first", l.name);
            } else {
                assert_eq!(l.exposures[..], [was, None, None], "{}: unselected, held to the new end", l.name);
            }
        }
    }
}

/// The Layers panel through the real window: drag-and-drop reordering, and
/// the sections folded into collapsing headers.
#[cfg(test)]
mod layers_panel_tests {
    use super::*;
    use egui::{pos2, Pos2};

    // Tall enough that the Timeline, which a fresh layout opens tall, sits
    // below the Layers panel instead of over its rows.
    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 1400.0));
    const NAMES: [&str; 3] = ["Alpha", "Bravo", "Charlie"];

    /// Run a frame; returns what it painted.
    fn frame(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| draw(state, ctx)).shapes
    }

    /// Alpha (bottom), Bravo, Charlie (top), with the panels up and themed.
    /// Returns the last frame's shapes too.
    fn setup() -> (AppState, egui::Context, Vec<egui::epaint::ClippedShape>) {
        let mut state = AppState::for_test();
        state.show_panels = true;
        state.project.layers[0].name = NAMES[0].into();
        for name in &NAMES[1..] {
            state.project.add_layer();
            let i = state.project.current_layer;
            state.project.layers[i].name = (*name).into();
        }
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        (state, ctx, shapes)
    }

    /// How many texts painted inside the Layers panel contain `glyph`.
    fn panel_count(
        ctx: &egui::Context,
        shapes: &[egui::epaint::ClippedShape],
        glyph: &str,
    ) -> usize {
        fn find(shape: &egui::Shape, glyph: &str, panel: Rect) -> usize {
            match shape {
                egui::Shape::Vec(v) => v.iter().map(|s| find(s, glyph, panel)).sum(),
                egui::Shape::Text(t) => {
                    usize::from(t.galley.text().contains(glyph) && panel.contains_rect(t.visual_bounding_rect()))
                }
                _ => 0,
            }
        }
        let panel = egui::AreaState::load(ctx, egui::Id::new(panel_key(PanelId::Layers)))
            .expect("Layers panel laid out")
            .rect();
        shapes.iter().map(|s| find(&s.shape, glyph, panel)).sum()
    }

    /// Whether any text painted inside the Layers panel contains `glyph`.
    fn panel_shows(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], glyph: &str) -> bool {
        panel_count(ctx, shapes, glyph) > 0
    }

    #[test]
    fn clipped_and_alpha_locked_layers_are_marked_in_the_panel() {
        // Once each in the toolbar, as the buttons; a row's mark adds one.
        let (mut state, ctx, shapes) = setup();
        assert_eq!(panel_count(&ctx, &shapes, ic::ARROW_BEND_LEFT_DOWN), 1);
        assert_eq!(panel_count(&ctx, &shapes, ic::CHECKERBOARD), 1);
        state.project.layers[1].clip = true;
        state.project.layers[2].alpha_lock = true;
        let mut shapes = Vec::new();
        for _ in 0..2 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert_eq!(panel_count(&ctx, &shapes, ic::ARROW_BEND_LEFT_DOWN), 2);
        assert_eq!(panel_count(&ctx, &shapes, ic::CHECKERBOARD), 2);
    }

    fn names(state: &AppState) -> Vec<&str> {
        state.project.layers.iter().map(|l| l.name.as_str()).collect()
    }

    /// Where `name` was painted inside the Layers panel — the layer's name
    /// label, which is also its drag handle. (The Timeline lists the names
    /// too, so the search is held to the panel.)
    fn name_rect(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], name: &str) -> Rect {
        fn find(shape: &egui::Shape, name: &str, panel: Rect, out: &mut Option<Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, name, panel, out)),
                egui::Shape::Text(t) if t.galley.text() == name => {
                    let r = t.visual_bounding_rect();
                    if panel.contains_rect(r) {
                        *out = Some(r);
                    }
                }
                _ => {}
            }
        }
        let panel = egui::AreaState::load(ctx, egui::Id::new(panel_key(PanelId::Layers)))
            .expect("Layers panel laid out")
            .rect();
        let mut out = None;
        for s in shapes {
            find(&s.shape, name, panel, &mut out);
        }
        out.unwrap_or_else(|| panic!("{name} not painted in the Layers panel"))
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    /// Ctrl-click picks a second layer, the Group button groups both, and
    /// folding the group takes its layers' rows away.
    #[test]
    fn ctrl_click_picks_and_a_group_folds() {
        let (mut state, ctx, shapes) = setup();
        assert_eq!(state.project.current_layer, 2, "Charlie active");
        let ctrl = egui::Modifiers {
            ctrl: true,
            command: true,
            ..Default::default()
        };
        let at = name_rect(&ctx, &shapes, "Alpha").center();
        let click = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: ctrl,
        };
        for events in [vec![egui::Event::PointerMoved(at), click(true)], vec![click(false)]] {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                modifiers: ctrl,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| draw(&mut state, ctx));
        }
        assert_eq!(state.project.current_layer, 0, "Alpha active");
        assert_eq!(state.selected_layer_indices(), [0, 2], "Charlie still picked");
        state.group_selected_layers();
        assert_eq!(names(&state), ["Bravo", "Alpha", "Charlie", "Group 1"]);
        let mut shapes = Vec::new();
        for _ in 0..2 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert!(panel_shows(&ctx, &shapes, ic::FOLDER_OPEN));
        let _ = name_rect(&ctx, &shapes, "Alpha");
        state.project.layers[3].collapsed = true;
        for _ in 0..2 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert!(panel_shows(&ctx, &shapes, ic::FOLDER_SIMPLE));
        assert!(!panel_shows(&ctx, &shapes, "Alpha"), "folded away");
        assert!(panel_shows(&ctx, &shapes, "Bravo"));
    }

    /// The layer keys walk the selection off the visible part of the list;
    /// the list follows it.
    #[test]
    fn the_list_scrolls_to_a_layer_selected_by_key() {
        let (mut state, ctx, _) = setup();
        for k in 0..20 {
            state.project.add_layer();
            let i = state.project.current_layer;
            state.project.layers[i].name = format!("Extra {k:02}");
        }
        let mut shapes = Vec::new();
        for _ in 0..3 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert!(
            panel_shows(&ctx, &shapes, "Extra 19"),
            "the selected top row is in view"
        );
        assert!(!panel_shows(&ctx, &shapes, "Alpha"), "the bottom row starts scrolled away");
        state.dispatch(Action::LayerSelectBottom);
        // egui animates the scroll: give it a second's worth of frames.
        for _ in 0..60 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert!(panel_shows(&ctx, &shapes, "Alpha"), "scrolled to the new selection");
    }

    /// With the panels hidden, the mini bar is the only place that says which
    /// layer the keys landed on.
    #[test]
    fn the_mini_bar_names_the_active_layer() {
        let (mut state, ctx, _) = setup();
        state.show_panels = false;
        state.show_mini_timeline = true;
        let painted = |shapes: &[egui::epaint::ClippedShape], want: &str| {
            fn find(shape: &egui::Shape, want: &str) -> bool {
                match shape {
                    egui::Shape::Vec(v) => v.iter().any(|s| find(s, want)),
                    egui::Shape::Text(t) => t.galley.text() == want,
                    _ => false,
                }
            }
            shapes.iter().any(|s| find(&s.shape, want))
        };
        let mut shapes = Vec::new();
        for _ in 0..2 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        assert!(painted(&shapes, &format!("{} Charlie", ic::STACK)));
        // Frames count from 0, as on the Timeline's ruler.
        let counter = format!("{:>4} / {:<4}", state.project.current_frame, state.project.frame_count);
        assert!(painted(&shapes, &counter), "{counter:?}");
        state.dispatch(Action::LayerSelectBelow);
        state.project.layers[1].name = "A name far too long for the bar".into();
        shapes = frame(&ctx, &mut state, vec![]);
        assert!(painted(
            &shapes,
            &format!("{} A name far too lo…", ic::STACK)
        ));
    }

    #[test]
    fn dragging_a_layer_name_onto_another_row_reorders_in_one_undo() {
        let (mut state, ctx, shapes) = setup();
        state.project.current_layer = 1;
        let from = name_rect(&ctx, &shapes, "Alpha").center();
        // The name sits in the top half of its row: drop Alpha above Charlie.
        let to = name_rect(&ctx, &shapes, "Charlie").center();
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from)]);
        frame(&ctx, &mut state, vec![button(from, true)]);
        for k in 1..=8 {
            let p = from + (to - from) * (k as f32 / 8.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        frame(&ctx, &mut state, vec![button(to, false)]);
        frame(&ctx, &mut state, vec![]);

        assert_eq!(names(&state), ["Bravo", "Charlie", "Alpha"]);
        assert_eq!(state.project.current_layer, 2, "the dropped layer is selected");
        state.undo();
        assert_eq!(names(&state), NAMES);
    }

    #[test]
    fn a_click_on_a_name_still_selects_and_a_double_click_renames() {
        let (mut state, ctx, shapes) = setup();
        state.project.current_layer = 2;
        let at = name_rect(&ctx, &shapes, "Alpha").center();
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(&ctx, &mut state, vec![button(at, false)]);
        frame(&ctx, &mut state, vec![]);
        assert_eq!(state.project.current_layer, 0);
        assert_eq!(names(&state), NAMES, "a click is not a drag");

        frame(&ctx, &mut state, vec![button(at, true)]);
        frame(&ctx, &mut state, vec![button(at, false), button(at, true)]);
        frame(&ctx, &mut state, vec![button(at, false)]);
        assert!(
            state.layer_rename.as_ref().is_some_and(|r| r.index == 0),
            "double-click opens the rename box"
        );
    }

    /// F2 through the real key handling: the hidden panel comes back, the
    /// whole name is picked, and what is typed replaces it.
    #[test]
    fn f2_renames_the_active_layer_typing_over_its_name() {
        let (mut state, ctx, _) = setup();
        state.project.current_layer = 1;
        state.set_panel_shown(PanelId::Layers, false);
        let keyed = |state: &mut AppState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                state.handle_keys(ctx);
                draw(state, ctx);
            });
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        keyed(&mut state, vec![key(egui::Key::F2)]);
        assert!(state.panel_shown(PanelId::Layers));
        for _ in 0..3 {
            keyed(&mut state, vec![]);
        }
        keyed(&mut state, vec![egui::Event::Text("Zulu".into())]);
        keyed(&mut state, vec![key(egui::Key::Enter)]);
        keyed(&mut state, vec![]);
        assert_eq!(names(&state), ["Alpha", "Zulu", "Charlie"]);
        assert!(state.layer_rename.is_none());
        state.undo();
        assert_eq!(names(&state), NAMES, "one undo step");
    }

    /// Every text painted anywhere containing `text`, top first.
    fn text_rects(shapes: &[egui::epaint::ClippedShape], text: &str) -> Vec<Rect> {
        fn find(shape: &egui::Shape, text: &str, clip: Rect, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, clip, out)),
                egui::Shape::Text(t) if t.galley.text().contains(text) => {
                    let r = t.visual_bounding_rect();
                    if clip.intersects(r) {
                        out.push(r);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            find(&s.shape, text, s.clip_rect, &mut out);
        }
        out.sort_by(|a, b| a.top().total_cmp(&b.top()));
        out
    }

    /// Press and let go at `at`, a frame each, then settle a frame.
    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2) -> Vec<egui::epaint::ClippedShape> {
        frame(ctx, state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(ctx, state, vec![button(at, false)]);
        frame(ctx, state, vec![])
    }

    /// The `glyph` painted on the same line as layer `name`'s label.
    fn on_row(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], name: &str, glyph: &str) -> Pos2 {
        let y = name_rect(ctx, shapes, name).center().y;
        text_rects(shapes, glyph)
            .into_iter()
            .find(|r| (r.center().y - y).abs() < 8.0)
            .unwrap_or_else(|| panic!("no {glyph:?} on {name}'s row"))
            .center()
    }

    /// Every text painted reading just `text` and not cut off, top first.
    fn exactly(shapes: &[egui::epaint::ClippedShape], text: &str) -> Vec<Rect> {
        fn find(shape: &egui::Shape, text: &str, clip: Rect, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, clip, out)),
                egui::Shape::Text(t) if t.galley.text() == text => {
                    let r = t.visual_bounding_rect();
                    if clip.contains_rect(r) {
                        out.push(r);
                    }
                }
                _ => {}
            }
        }
        let mut out = Vec::new();
        shapes.iter().for_each(|s| find(&s.shape, text, s.clip_rect, &mut out));
        out.sort_by(|a, b| a.top().total_cmp(&b.top()));
        out
    }

    /// In a window too short for the blend mode menu it stays on screen and
    /// scrolls, down to its last mode.
    #[test]
    fn the_blend_menu_scrolls_in_a_short_window() {
        let (mut state, ctx, _) = setup();
        let short = Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 420.0));
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(short),
                events,
                ..Default::default()
            };
            ctx.run(raw, |ctx| draw(state, ctx)).shapes
        };
        for _ in 0..4 {
            run(&mut state, vec![]);
        }
        let closed = theme::icon_text(blend_icon(BlendMode::Normal), "Normal");
        let at = exactly(&run(&mut state, vec![]), &closed)[0].center();
        run(&mut state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        run(&mut state, vec![button(at, false)]);
        for _ in 0..4 {
            run(&mut state, vec![]);
        }
        let popups: Vec<Rect> = ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Foreground)
                .collect::<Vec<_>>()
        })
        .into_iter()
        .filter_map(|l| egui::AreaState::load(&ctx, l.id).map(|s| s.rect()))
        .filter(|r| r.width() > 2.0 * BLEND_COLUMN_W)
        .collect();
        assert_eq!(popups.len(), 1, "{popups:?}");
        assert!(short.contains_rect(popups[0]), "{:?}", popups[0]);
        let over = popups[0].center();
        run(&mut state, vec![egui::Event::PointerMoved(over)]);
        assert!(exactly(&run(&mut state, vec![]), "Luminosity").is_empty(), "past the bottom");
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: egui::vec2(0.0, -2000.0),
            modifiers: egui::Modifiers::NONE,
        };
        run(&mut state, vec![wheel]);
        for _ in 0..60 {
            run(&mut state, vec![]);
        }
        let last = exactly(&run(&mut state, vec![]), "Luminosity")[0].center();
        run(&mut state, vec![egui::Event::PointerMoved(last), button(last, true)]);
        run(&mut state, vec![button(last, false)]);
        let current = state.project.current_layer;
        assert_eq!(state.project.layers[current].blend, BlendMode::Luminosity);
    }

    /// The blend mode menu: every mode under its group's heading, in two
    /// columns, all of it on screen at once; a click sets the mode, in one
    /// undo step.
    #[test]
    fn the_blend_menu_lists_every_mode_under_its_heading() {
        let (mut state, ctx, shapes) = setup();
        let closed = theme::icon_text(blend_icon(BlendMode::Normal), "Normal");
        let at = exactly(&shapes, &closed)[0].center();
        click(&ctx, &mut state, at);
        // Off the menu, so no hover text lies over it.
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(Pos2::ZERO)]);
        let shapes = frame(&ctx, &mut state, vec![]);
        let mut columns = Vec::new();
        for (k, (heading, modes)) in BlendMode::GROUPS.iter().enumerate() {
            // A heading can share its name with the group's first mode, which
            // is then the next one down.
            let head = exactly(&shapes, heading)[0];
            if k == 0 || k == BLEND_FIRST_COLUMN {
                columns.push(head.left());
            }
            let left = *columns.last().unwrap();
            assert!((head.left() - left).abs() < 2.0, "{heading} in its column");
            let mut above = head;
            for m in *modes {
                let r = *exactly(&shapes, m.label())
                    .iter()
                    .find(|r| r.top() > above.top())
                    .unwrap_or_else(|| panic!("{m:?} not under {heading}"));
                assert!((r.left() - left).abs() < 2.0, "{m:?} in its column: {r:?}, {left}");
                assert!(r.top() >= above.bottom() - 1.0, "{m:?} clear of what is over it");
                above = r;
            }
        }
        assert_eq!(columns.len(), 2);
        assert!(columns[1] > columns[0] + BLEND_COLUMN_W - 1.0, "side by side: {columns:?}");
        let at = exactly(&shapes, "Soft Light")[0].center();
        click(&ctx, &mut state, at);
        let current = state.project.current_layer;
        assert_eq!(state.project.layers[current].blend, BlendMode::SoftLight);
        let shapes = frame(&ctx, &mut state, vec![]);
        assert!(exactly(&shapes, "Hard Light").is_empty(), "closed by the pick");
        state.undo();
        assert_eq!(state.project.layers[current].blend, BlendMode::Normal, "one undo step");
    }

    /// The toolbar's clip button works on every picked layer, and turns
    /// them all the same way.
    #[test]
    fn the_toolbar_clips_every_picked_layer() {
        let (mut state, ctx, shapes) = setup();
        state.project.layers[1].clip = true;
        state.selected_layers.extend(state.project.layers.iter().map(|l| l.uid));
        let clip = text_rects(&shapes, ic::ARROW_BEND_LEFT_DOWN)[0].center();
        click(&ctx, &mut state, clip);
        assert!(state.project.layers.iter().all(|l| l.clip), "all on, from the active one being off");
        click(&ctx, &mut state, clip);
        assert!(state.project.layers.iter().all(|l| !l.clip));
    }

    /// A layer under full opacity says how far under, on its row.
    #[test]
    fn a_faded_layer_shows_its_opacity_on_its_row() {
        let (mut state, ctx, shapes) = setup();
        assert!(text_rects(&shapes, "40%").is_empty());
        state.project.layers[0].opacity = 0.4;
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        on_row(&ctx, &shapes, "Alpha", "40%");
    }

    /// The % on a faded layer's row drags like the backdrop's: that layer
    /// alone changes, picked with others or not, the whole drag is one undo,
    /// and the % stays on the row while it is dragged up to full.
    #[test]
    fn a_row_s_opacity_drags_that_layer_alone() {
        let (mut state, ctx, _) = setup();
        for l in &mut state.project.layers {
            l.opacity = 0.4;
        }
        state.selected_layers.extend(state.project.layers.iter().map(|l| l.uid));
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        let at = on_row(&ctx, &shapes, "Alpha", "40%");
        let undos = state.history.undo_len();

        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        // Half a percent a point: 160 points takes 40% past full.
        for k in 1..=8 {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at + egui::vec2(20.0 * k as f32, 0.0))]);
        }
        let shapes = frame(&ctx, &mut state, vec![]);
        assert_eq!(state.project.layers[0].opacity, 1.0);
        on_row(&ctx, &shapes, "Alpha", "100%");
        assert_eq!(state.history.undo_len(), undos, "nothing lands mid-drag");

        frame(&ctx, &mut state, vec![button(at + egui::vec2(160.0, 0.0), false)]);
        frame(&ctx, &mut state, vec![]);
        let shapes = frame(&ctx, &mut state, vec![]);
        assert!(state.project.layers[1..].iter().all(|l| l.opacity == 0.4), "the others stay");
        let y = name_rect(&ctx, &shapes, "Alpha").center().y;
        assert!(
            text_rects(&shapes, "100%").iter().all(|r| (r.center().y - y).abs() >= 8.0),
            "at full, the % goes once let go"
        );
        assert_eq!(state.history.undo_len(), undos + 1, "one undo for the drag");
        state.undo();
        assert_eq!(state.project.layers[0].opacity, 0.4);
    }

    /// The ⋮ on a row opens the layer's menu, and its Rename opens the
    /// rename box on that row.
    #[test]
    fn the_dots_open_the_layer_menu() {
        let (mut state, ctx, shapes) = setup();
        let dots = on_row(&ctx, &shapes, "Alpha", ic::DOTS_THREE_VERTICAL);
        let shapes = click(&ctx, &mut state, dots);
        let rename = text_rects(&shapes, "Rename").first().expect("the menu is open").center();
        click(&ctx, &mut state, rename);
        assert!(state.layer_rename.as_ref().is_some_and(|r| r.index == 0));
    }

    /// The layer menu's Duplicate layer copies that row's layer.
    #[test]
    fn the_layer_menu_duplicates_its_layer() {
        let (mut state, ctx, shapes) = setup();
        let n = state.project.layers.len();
        let dots = on_row(&ctx, &shapes, "Alpha", ic::DOTS_THREE_VERTICAL);
        let shapes = click(&ctx, &mut state, dots);
        let dup = text_rects(&shapes, "Duplicate layer").first().expect("the menu is open").center();
        click(&ctx, &mut state, dup);
        assert_eq!(state.project.layers.len(), n + 1);
        assert_eq!(state.project.layers[1].name, "Alpha copy");
        assert_eq!(state.project.current_layer, 1);
    }

    /// A Ctrl+wheel over `at`, `notches` up (negative: down).
    fn ctrl_wheel_at(ctx: &egui::Context, state: &mut AppState, at: Pos2, notches: f32, ctrl: bool) {
        let modifiers = if ctrl { egui::Modifiers::CTRL } else { egui::Modifiers::NONE };
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            modifiers,
            events: vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Line, delta: egui::vec2(0.0, notches), modifiers },
            ],
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    /// Ctrl and the wheel over a row: that layer's opacity, 5% a notch, as
    /// one undo step for the whole turn of the wheel. No other layer moves.
    #[test]
    fn ctrl_wheel_over_a_row_sets_its_opacity_in_one_undo_step() {
        let (mut state, ctx, shapes) = setup();
        let bravo = state.project.layers.iter().position(|l| l.name == "Bravo").unwrap();
        let at = name_rect(&ctx, &shapes, "Bravo").center();
        let steps = state.history.undo_len();
        ctrl_wheel_at(&ctx, &mut state, at, -1.0, true);
        ctrl_wheel_at(&ctx, &mut state, at, -1.0, true);
        assert!((state.project.layers[bravo].opacity - 0.9).abs() < 1e-4);
        ctrl_wheel_at(&ctx, &mut state, at, 1.0, true);
        assert!((state.project.layers[bravo].opacity - 0.95).abs() < 1e-4);
        assert!(state.project.layers.iter().enumerate().all(|(i, l)| i == bravo || l.opacity == 1.0));
        // Let go of Ctrl: the turn of the wheel lands as one step.
        frame(&ctx, &mut state, vec![]);
        frame(&ctx, &mut state, vec![]);
        assert_eq!(state.history.undo_len(), steps + 1);
        state.undo();
        assert_eq!(state.project.layers[bravo].opacity, 1.0);
    }

    /// The plain wheel over the rows still only scrolls the list.
    #[test]
    fn the_plain_wheel_over_a_row_leaves_its_opacity() {
        let (mut state, ctx, shapes) = setup();
        let at = name_rect(&ctx, &shapes, "Bravo").center();
        ctrl_wheel_at(&ctx, &mut state, at, -3.0, false);
        assert!(state.project.layers.iter().all(|l| l.opacity == 1.0));
    }

    #[test]
    fn wheel_steps_land_on_whole_fives_and_stay_in_range() {
        assert!((wheeled_opacity(0.37, 1.0, true) - 0.40).abs() < 1e-5);
        assert!((wheeled_opacity(0.40, 1.0, true) - 0.45).abs() < 1e-5);
        assert!((wheeled_opacity(0.40, -1.0, true) - 0.35).abs() < 1e-5);
        assert!((wheeled_opacity(0.95, -2.0, true) - 0.85).abs() < 1e-5);
        assert!((wheeled_opacity(0.37, -1.0, true) - 0.35).abs() < 1e-5);
        assert_eq!(wheeled_opacity(0.98, 2.0, true), 1.0);
        assert_eq!(wheeled_opacity(0.02, -3.0, true), 0.0);
        assert!((wheeled_opacity(0.5, 0.25, false) - 0.5125).abs() < 1e-5, "a trackpad glides");
    }

    /// The cleanup button adds the cleanup over the active layer, already
    /// following its keys. The new layer's row carries the link mark.
    #[test]
    fn the_cleanup_button_adds_a_linked_layer() {
        let (mut state, ctx, shapes) = setup();
        assert_eq!(text_rects(&shapes, "keys with").len(), 1, "one dropdown, the active layer's");
        assert_eq!(panel_count(&ctx, &shapes, ic::LINK_SIMPLE), 0);
        state.project.current_layer = 0;
        let alpha = state.project.layers[0].uid;
        let plus = text_rects(&shapes, ic::STACK_PLUS)[0].center();
        click(&ctx, &mut state, plus);
        let clean = state.project.layers.iter().position(|l| l.name == "Alpha clean").expect("added");
        assert_eq!(state.project.layers[clean].keys_from, Some(alpha));
        let shapes = frame(&ctx, &mut state, vec![]);
        assert_eq!(panel_count(&ctx, &shapes, ic::LINK_SIMPLE), 1);
    }

    /// Every row is one line, so a stack of them fits.
    #[test]
    fn layer_rows_are_one_line_each() {
        let (_, ctx, shapes) = setup();
        let y = |name: &str| name_rect(&ctx, &shapes, name).center().y;
        for (above, under) in [("Charlie", "Bravo"), ("Bravo", "Alpha")] {
            let step = y(under) - y(above);
            assert!((20.0..40.0).contains(&step), "{above} to {under}: {step}");
        }
    }

    /// The line layer picked for the fills is set on every picked layer but
    /// itself, and a group has no links to set.
    #[test]
    fn a_line_layer_is_set_on_every_picked_layer() {
        let (mut state, ctx, _) = setup();
        // Alpha and Charlie picked, Charlie active; Bravo is the line art.
        state.selected_layers = [0, 2].map(|i| state.project.layers[i].uid).into_iter().collect();
        let shapes = frame(&ctx, &mut state, vec![]);
        let caption = text_rects(&shapes, "lines from")[0];
        let shapes = click(&ctx, &mut state, caption.center() - egui::vec2(90.0, 0.0));
        let item = text_rects(&shapes, "Bravo")
            .into_iter()
            .filter(|r| r.top() > caption.bottom())
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("Bravo in the list");
        click(&ctx, &mut state, item.center());
        let lines: Vec<Option<usize>> = state.project.layers.iter().map(|l| l.lines_from).collect();
        assert_eq!(lines, [Some(1), None, Some(1)]);
    }

    /// The Layer canvas section says what a resize costs once there is one
    /// to make, going by what's drawn rather than by whole cells.
    #[test]
    fn the_layer_canvas_section_says_what_a_resize_costs() {
        let (mut state, ctx, _) = setup();
        let mut costs = |size: Option<(u32, u32)>| {
            let li = state.project.current_layer;
            state.expand_cfg = size.map(|(w, h)| (li, w, h));
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| layer_canvas_section(&mut state, ui));
            });
            let says = |t: &str| !text_rects(&out.shapes, t).is_empty();
            (says("resize costs"), says("resize costs about 1 MB"))
        };
        assert_eq!(costs(None), (false, false), "nothing to resize");
        let (w, h) = (1280, 720);
        assert_eq!(costs(Some((w, h + 1))), (true, true), "one more row, next to nothing");
    }

    #[test]
    fn the_folded_sections_still_draw() {
        let (mut state, ctx, _) = setup();
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(SCREEN),
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    layer_transform_section(&mut state, ui);
                    layer_canvas_section(&mut state, ui);
                });
            },
        );
    }
}

/// The strip for work under way.
#[cfg(test)]
mod progress_tests {
    use super::*;
    use egui::{pos2, Pos2};

    /// The label, the bar only while there is a count, and Stop, which says
    /// it was clicked.
    #[test]
    fn the_strip_shows_how_far_and_stops() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let frame = |done: Option<f32>, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(800.0, 600.0))),
                events,
                ..Default::default()
            };
            let mut stopped = false;
            let out = ctx.run(raw, |ctx| {
                stopped |= progress_strip(ctx, "strip", 160.0, "Exporting GIF  12 / 48", done, "Stop it");
            });
            let texts: Vec<(String, Pos2)> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0)),
                    _ => None,
                })
                .collect();
            (texts, stopped)
        };
        for _ in 0..3 {
            frame(Some(0.25), vec![]);
        }
        let (texts, _) = frame(Some(0.25), vec![]);
        assert!(texts.iter().any(|t| t.0 == "Exporting GIF  12 / 48"), "{texts:?}");
        let at = texts.iter().find(|t| t.0.ends_with("Stop")).expect("Stop").1;
        for d in [1.0, 0.0] {
            frame(Some(0.25), vec![egui::Event::PointerMoved(at + egui::vec2(d, 0.0))]);
        }
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        assert!(!frame(Some(0.25), vec![press(true)]).1);
        assert!(frame(Some(0.25), vec![press(false)]).1);
    }
}

/// The menu bar's menus, opened and clicked.
#[cfg(test)]
mod menu_tests {
    use super::*;
    use egui::{pos2, Pos2};

    /// One frame of the bar; every text drawn and where.
    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<(String, Pos2)> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 900.0))),
            events,
            ..Default::default()
        };
        let shapes = ctx.run(raw, |ctx| menu_window(state, ctx)).shapes;
        shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0)),
                _ => None,
            })
            .collect()
    }

    fn themed() -> egui::Context {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        ctx
    }

    /// Click the line that ends in `name`; what is drawn once it has.
    fn click(ctx: &egui::Context, state: &mut AppState, name: &str) -> Vec<String> {
        frame(ctx, state, vec![]);
        let texts = frame(ctx, state, vec![]);
        let at = texts.iter().find(|t| t.0.ends_with(name)).unwrap_or_else(|| panic!("no {name:?} in {texts:?}")).1;
        // Two moves: a pointer that has never moved counts as long at rest,
        // and a tooltip comes up at once and takes the press.
        for d in [1.0, 0.0] {
            frame(ctx, state, vec![egui::Event::PointerMoved(at + egui::vec2(d, 0.0))]);
        }
        for pressed in [true, false] {
            let modifiers = egui::Modifiers::NONE;
            let e = egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers };
            frame(ctx, state, vec![e]);
        }
        frame(ctx, state, vec![]);
        frame(ctx, state, vec![]).into_iter().map(|t| t.0).collect()
    }

    fn has(texts: &[String], name: &str) -> bool {
        texts.iter().any(|t| t.ends_with(name))
    }

    /// Imports, exports and Krita's commands each sit in a submenu, so the
    /// File menu itself is short.
    #[test]
    fn the_file_menu_keeps_imports_and_exports_in_submenus() {
        let ctx = themed();
        let mut state = AppState::for_test();
        let file = click(&ctx, &mut state, "File");
        for name in ["New project…", "Open recent", "Save project…", "Import", "Export", "Krita", "Blender", "Quit"] {
            assert!(has(&file, name), "{name}: {file:?}");
        }
        assert!(!has(&file, "Animated GIF…"));
        let export = click(&ctx, &mut state, "Export");
        for name in ["This frame as a PNG…", "PNG sequence…", "Animated GIF…", "MP4…", "Krita document (.kra)…"] {
            assert!(has(&export, name), "{name}: {export:?}");
        }
        click(&ctx, &mut state, "MP4…");
        assert!(state.show_export, "it opens the export window");
    }

    /// Open recent lists the other projects with the folder each is in, and
    /// picking one asks to open it.
    #[test]
    fn open_recent_lists_projects_and_opens_the_one_picked() {
        let ctx = themed();
        let mut state = AppState::for_test();
        let here = std::path::PathBuf::from("X:/shots/ep1/shot_010.anim");
        let other = std::path::PathBuf::from("X:/shots/ep2/shot_020.anim");
        state.project_path = Some(here.clone());
        state.recent_projects = vec![here, other.clone()];
        click(&ctx, &mut state, "File");
        let list = click(&ctx, &mut state, "Open recent");
        assert!(has(&list, "shot_020.anim") && has(&list, "ep2"), "{list:?}");
        assert!(!has(&list, "ep1"), "the open one isn't offered: {list:?}");
        // Something unsaved, so picking one asks first.
        state.project.add_frame();
        click(&ctx, &mut state, "shot_020.anim");
        assert_eq!(state.unsaved_prompt, Some(Pending::OpenRecent(other)));
    }

    /// Edit has the clipboard, greyed while there is nothing to act on.
    #[test]
    fn the_edit_menu_has_the_clipboard() {
        let ctx = themed();
        let mut state = AppState::for_test();
        let edit = click(&ctx, &mut state, "Edit");
        for name in ["Cut", "Copy", "Paste", "Cut drawing", "Select all", "Clear drawing", "Settings…"] {
            assert!(has(&edit, name), "{name}: {edit:?}");
        }
        click(&ctx, &mut state, "Cut");
        assert!(!state.action_ready(Action::SelectionCut), "nothing selected, so nothing to cut");
        click(&ctx, &mut state, "Select all");
        assert!(state.action_ready(Action::SelectionCut));
    }
}

/// The Lasso's options through the real window.
#[cfg(test)]
mod lasso_options_tests {
    use super::*;
    use egui::{pos2, Pos2};

    /// Every piece of text one frame painted.
    fn texts(ctx: &egui::Context, state: &mut AppState) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 1400.0))),
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    #[test]
    fn the_reach_is_offered_and_counts_the_drawings() {
        let mut state = AppState::for_test();
        state.show_panels = true;
        state.set_tool(ActiveTool::Lasso);
        state.project.ensure_active_cell();
        for _ in 0..2 {
            state.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
            state.project.ensure_active_cell();
        }
        // Something on each, or the Timeline takes them for gaps.
        for c in &mut state.project.cells {
            std::sync::Arc::make_mut(c).pixels_mut()[..4].fill(255);
        }
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        texts(&ctx, &mut state);
        let t = texts(&ctx, &mut state);
        assert!(["Apply to", "This", "Picked", "All"].iter().all(|w| t.iter().any(|s| s == w)), "{t:?}");
        assert!(t.iter().any(|s| s == "Applies to 1 drawing"), "{t:?}");

        state.reach = Reach::All;
        let t = texts(&ctx, &mut state);
        assert!(t.iter().any(|s| s == "Applies to 3 drawings"), "{t:?}");

        state.reach = Reach::Picked;
        let t = texts(&ctx, &mut state);
        assert!(t.iter().any(|s| s == "None picked in the Timeline yet"), "{t:?}");
        // The playhead is on the last one, which counts too.
        state.track_sel = [(0, 0), (0, 1)].into_iter().collect();
        let t = texts(&ctx, &mut state);
        assert!(t.iter().any(|s| s == "Applies to 3 drawings"), "{t:?}");
    }
}

/// A Fill press through the real canvas: egui events in, pixels out.
#[cfg(test)]
mod fill_tests {
    use super::*;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));
    const RED: [u8; 4] = [255, 0, 0, 255];

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn px(state: &AppState, x: u32, y: u32) -> [u8; 4] {
        let c = state.project.cell(state.project.resolved_current().unwrap()).unwrap();
        let k = ((y * c.width + x) * 4) as usize;
        [c.pixels()[k], c.pixels()[k + 1], c.pixels()[k + 2], c.pixels()[k + 3]]
    }

    #[test]
    fn dragging_a_fill_press_sideways_shuts_the_gap() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolFill);
        state.brush.color = RED;
        state.brush.fill_gap = 0;
        // A box with a 4-px hole in its top edge.
        let id = state.project.ensure_active_cell();
        let c = state.project.cell_mut(id).unwrap();
        for i in 100..=300u32 {
            for (x, y) in [(i, 100), (i, 300), (100, i), (300, i)] {
                if !(y == 100 && (190..194).contains(&x)) {
                    let k = ((y * c.width + x) * 4) as usize;
                    c.pixels_mut()[k..k + 4].copy_from_slice(&[0, 0, 0, 255]);
                }
            }
        }
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let from = Xform::new(&state, SCREEN).doc_to_screen(200.0, 200.0);

        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        // Past the dead zone and into the drag proper, in a few moves.
        for dx in [4.0, 30.0, 60.0] {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from + vec2(dx, 0.0))]);
        }
        assert!(state.fill_dragging());
        assert_eq!(state.brush.fill_gap, 4);
        assert_eq!(px(&state, 200, 200), RED);
        assert_eq!(px(&state, 20, 20)[3], 0, "held inside the box");
        frame(&ctx, &mut state, vec![button(from + vec2(60.0, 0.0), false)]);
        frame(&ctx, &mut state, vec![]);
        assert!(!state.fill_dragging());
        assert_eq!(state.history.undo_len(), 1);
    }

    /// Every piece of text a frame painted, and where.
    fn text_rects(ctx: &egui::Context, state: &mut AppState) -> Vec<(String, Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// The Grain slider through the real Tools panel: pressing it brings
    /// up the rest of the grain options, and the bucket then fills with
    /// specks of paper.
    #[test]
    fn the_grain_slider_brings_its_options_and_specks_the_bucket() {
        let mut state = AppState::for_test();
        state.show_panels = true;
        state.show_mini_timeline = false;
        // Off the right end of the Tools rows, where it would take the press.
        state.hidden_panels = vec![PanelId::Timeline];
        state.dispatch(Action::ToolFill);
        state.brush.color = RED;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        text_rects(&ctx, &mut state);
        let t = text_rects(&ctx, &mut state);
        let has = |t: &[(String, Rect)], s: &str| t.iter().any(|(x, _)| x == s);
        assert!(has(&t, "Grain"), "{:?}", t.iter().map(|x| &x.0).collect::<Vec<_>>());
        for s in ["Grain size", "Grain contrast", "Boil per drawing"] {
            assert!(!has(&t, s), "{s} hidden while there is no grain");
        }

        // The slider's value box sits between its rail and its label: press
        // the rail just left of the box, near its top end.
        let label = t.iter().find(|(s, _)| s == "Grain").unwrap().1;
        let value = t
            .iter()
            .map(|&(_, r)| r)
            .filter(|r| r.right() < label.left() && (r.center().y - label.center().y).abs() < 4.0)
            .max_by(|a, b| a.left().total_cmp(&b.left()))
            .expect("the slider's value");
        click(&ctx, &mut state, pos2(value.left() - 16.0, label.center().y));
        assert!(state.brush.fill_grain > 0.5, "grain {}", state.brush.fill_grain);
        let t = text_rects(&ctx, &mut state);
        for s in ["Grain size", "Grain contrast", "Boil per drawing"] {
            assert!(has(&t, s), "{s} shown once there is grain");
        }

        // Panels away, then the bucket on the bare canvas.
        state.show_panels = false;
        frame(&ctx, &mut state, vec![]);
        let p = at(&state, 200.0, 200.0);
        click(&ctx, &mut state, p);
        let row: Vec<[u8; 4]> = (150..250).map(|x| px(&state, x, 200)).collect();
        assert!(row.iter().all(|p| p[..3] == RED[..3] && p[3] > 0), "{row:?}");
        assert!(row.iter().any(|p| p[3] < 128) && row.iter().any(|p| p[3] > 200), "{row:?}");
    }

    /// The Fill tool in lasso mode, red, with the panels out of the way.
    fn lasso_state() -> (AppState, egui::Context) {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolFill);
        state.dispatch(Action::ToolFill);
        assert_eq!(state.fill_mode, FillMode::Lasso, "Fill again swaps to the lasso");
        state.brush.color = RED;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        (state, ctx)
    }

    fn at(state: &AppState, x: f32, y: f32) -> Pos2 {
        Xform::new(state, SCREEN).doc_to_screen(x, y)
    }

    /// A press and its release, a frame each.
    fn click(ctx: &egui::Context, state: &mut AppState, p: Pos2) {
        frame(ctx, state, vec![egui::Event::PointerMoved(p), button(p, true)]);
        frame(ctx, state, vec![button(p, false)]);
    }

    /// A click, then a second of frames (each a 60th): an unhurried tap,
    /// clear of egui's double- and triple-click times, 0.3 s and 0.6 s.
    fn tap(ctx: &egui::Context, state: &mut AppState, p: Pos2) {
        click(ctx, state, p);
        for _ in 0..60 {
            frame(ctx, state, vec![]);
        }
    }

    /// Corners tapped fast, under egui's double-click time, don't close the
    /// polygon: only two presses on one spot do.
    #[test]
    fn quick_taps_on_different_spots_are_not_a_double_click() {
        let (mut state, ctx) = lasso_state();
        for &(x, y) in &[(100.0, 100.0), (300.0, 100.0), (200.0, 300.0)] {
            let p = at(&state, x, y);
            click(&ctx, &mut state, p);
        }
        assert!(state.fill_polygon_active(), "still being tapped out");
        assert_eq!(state.fill_lasso().map(|l| l.lasso.pts.len()), Some(3));
    }

    #[test]
    fn a_lasso_drag_fills_what_it_goes_round() {
        let (mut state, ctx) = lasso_state();
        let pts = [(100.0, 100.0), (300.0, 100.0), (300.0, 300.0), (100.0, 300.0)];
        let first = at(&state, pts[0].0, pts[0].1);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(first), button(first, true)]);
        for &(x, y) in &pts[1..] {
            let p = at(&state, x, y);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)]);
        }
        let end = at(&state, 100.0, 300.0);
        frame(&ctx, &mut state, vec![button(end, false)]);
        frame(&ctx, &mut state, vec![]);
        assert_eq!(px(&state, 200, 200), RED);
        assert_eq!(px(&state, 50, 50)[3], 0, "nothing outside");
        assert_eq!(state.history.undo_len(), 1);
        assert!(state.fill_lasso().is_none());
    }

    #[test]
    fn taps_make_a_polygon_that_fills_on_the_first_corner() {
        let (mut state, ctx) = lasso_state();
        let corners = [(100.0, 100.0), (300.0, 100.0), (200.0, 300.0)];
        for &(x, y) in &corners {
            let p = at(&state, x, y);
            tap(&ctx, &mut state, p);
        }
        assert!(state.fill_polygon_active());
        assert_eq!(px(&state, 200, 150)[3], 0, "nothing yet");
        let first = at(&state, 100.0, 100.0);
        tap(&ctx, &mut state, first);
        frame(&ctx, &mut state, vec![]);
        assert!(!state.fill_polygon_active());
        assert_eq!(px(&state, 200, 150), RED, "inside the triangle");
        assert_eq!(px(&state, 120, 280)[3], 0, "outside it");
    }

    #[test]
    fn a_double_click_closes_a_polygon_fill() {
        let (mut state, ctx) = lasso_state();
        for &(x, y) in &[(100.0, 100.0), (300.0, 100.0)] {
            let p = at(&state, x, y);
            tap(&ctx, &mut state, p);
        }
        let last = at(&state, 200.0, 300.0);
        click(&ctx, &mut state, last);
        click(&ctx, &mut state, last);
        frame(&ctx, &mut state, vec![]);
        assert!(!state.fill_polygon_active());
        assert_eq!(px(&state, 200, 150), RED);
    }
}

/// The mouse wheel through the real UI, as the wheel map has it.
#[cfg(test)]
mod wheel_tests {
    use super::*;
    use crate::input::shortcuts::{WheelAction, WheelSlot};
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));
    const AT: Pos2 = pos2(600.0, 400.0);

    fn mods(ctrl: bool, shift: bool, alt: bool) -> egui::Modifiers {
        egui::Modifiers {
            ctrl,
            command: ctrl,
            shift,
            alt,
            ..Default::default()
        }
    }

    /// One frame; returns the Timeline's layer-name column, when it drew one.
    fn frame(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) -> Option<Rect> {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            modifiers,
            ..Default::default()
        };
        let mut header = None;
        let _ = ctx.run(raw, |ctx| {
            draw(state, ctx);
            header = crate::ui::tracks::header_rect(ctx);
        });
        header
    }

    /// `notches` of the wheel at `at` (positive is up), with `m` held.
    fn turn(ctx: &egui::Context, state: &mut AppState, at: Pos2, notches: f32, m: egui::Modifiers) {
        frame(ctx, state, vec![egui::Event::PointerMoved(at)], m);
        frame(
            ctx,
            state,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Line,
                delta: vec2(0.0, notches),
                modifiers: m,
            }],
            m,
        );
    }

    /// Twelve frames, drawings on 0 / 3 / 6 / 9 of the bottom layer (the
    /// rough), and an empty layer over it (the cleanup), active.
    fn state() -> AppState {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        while state.project.frame_count < 12 {
            state.project.add_frame();
        }
        let (w, h) = (state.project.width, state.project.height);
        for f in [0, 3, 6, 9] {
            let id = state.project.cells.len();
            state.project.cells.push(crate::doc::canvas::Canvas::marked(w, h).into());
            state.project.layers[0].set_key(f, id);
        }
        state.project.add_layer();
        state.project.goto(0);
        state
    }

    #[test]
    fn the_plain_wheel_still_steps_frames() {
        let mut state = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![], mods(false, false, false));
        turn(&ctx, &mut state, AT, -1.0, mods(false, false, false));
        assert_eq!(state.project.current_frame, 1, "down advances one frame");
        turn(&ctx, &mut state, AT, -2.0, mods(false, false, false));
        assert_eq!(state.project.current_frame, 3);
    }

    /// The ask: drawing on an empty cleanup layer linked to its rough, Shift
    /// and the wheel walk the rough's drawings.
    #[test]
    fn shift_wheel_jumps_through_the_linked_drawings() {
        let mut state = state();
        let clean = state.project.current_layer;
        state.project.layers[clean].keys_from = Some(state.project.layers[0].uid);
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![], mods(false, false, false));
        let shift = mods(false, true, false);
        turn(&ctx, &mut state, AT, -1.0, shift);
        assert_eq!(state.project.current_frame, 3);
        turn(&ctx, &mut state, AT, -2.0, shift);
        assert_eq!(state.project.current_frame, 9);
        turn(&ctx, &mut state, AT, -1.0, shift);
        assert_eq!(state.project.current_frame, 9, "clamps at the last drawing");
        turn(&ctx, &mut state, AT, 1.0, shift);
        assert_eq!(state.project.current_frame, 6, "up goes back");
        assert_eq!(state.project.current_layer, clean, "never left the cleanup layer");
        // Unlinked, the empty layer has nowhere to jump.
        state.project.layers[clean].keys_from = None;
        turn(&ctx, &mut state, AT, -1.0, shift);
        assert_eq!(state.project.current_frame, 6);
    }

    #[test]
    fn ctrl_wheel_zooms_the_view_about_the_pointer() {
        let mut state = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![], mods(false, false, false));
        let at = pos2(500.0, 300.0);
        let before = Xform::new(&state, state.canvas_rect).screen_to_doc(at);
        let zoom = state.view.zoom;
        turn(&ctx, &mut state, at, 2.0, mods(true, false, false));
        assert!(state.view.zoom > zoom * 1.3, "{} → {}", zoom, state.view.zoom);
        assert_eq!(state.project.current_frame, 0, "and doesn't scrub");
        let after = Xform::new(&state, state.canvas_rect).doc_to_screen(before.0, before.1);
        assert!((after - at).length() < 0.5, "{after:?}");
    }

    /// The map is the user's: whatever a slot holds is what it does.
    #[test]
    fn a_remapped_slot_does_its_new_job() {
        let mut state = state();
        state.shortcuts.set_wheel(WheelSlot::Plain, WheelAction::Layers);
        state.shortcuts.set_wheel(WheelSlot::Alt, WheelAction::BrushSize);
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![], mods(false, false, false));
        let top = state.project.current_layer;
        turn(&ctx, &mut state, AT, -1.0, mods(false, false, false));
        assert_eq!(state.project.current_layer, 0, "down walks to the layer below");
        assert_eq!(state.project.current_frame, 0);
        turn(&ctx, &mut state, AT, 1.0, mods(false, false, false));
        assert_eq!(state.project.current_layer, top);
        let r = state.brush.radius;
        turn(&ctx, &mut state, AT, 1.0, mods(false, false, true));
        assert!(state.brush.radius > r);
    }

    /// Over the Timeline, Alt pans the tracks and leaves the frame alone;
    /// Shift jumps drawings there too instead of panning as it used to.
    #[test]
    fn over_the_timeline_alt_pans_and_shift_jumps() {
        let mut state = state();
        state.show_panels = true;
        // Padded at the end: the drawings stay on 0 / 3 / 6 / 9.
        state.project.ensure_frame_count(300);
        let ctx = egui::Context::default();
        let mut header = None;
        for _ in 0..3 {
            header = frame(&ctx, &mut state, vec![], mods(false, false, false));
        }
        let header = header.expect("the Timeline drew its tracks");
        let over = pos2(header.max.x + 120.0, header.min.y + 6.0);
        let x = state.track_scroll.x;
        turn(&ctx, &mut state, over, -2.0, mods(false, false, true));
        assert!(state.track_scroll.x > x + 40.0, "{x} → {}", state.track_scroll.x);
        assert_eq!(state.project.current_frame, 0);
        // The empty, unlinked layer has no drawing to jump to.
        let x = state.track_scroll.x;
        turn(&ctx, &mut state, over, -1.0, mods(false, true, false));
        assert_eq!(state.track_scroll.x, x, "Shift no longer pans");
        assert_eq!(state.project.current_frame, 0);
        let clean = state.project.current_layer;
        state.project.layers[clean].keys_from = Some(state.project.layers[0].uid);
        turn(&ctx, &mut state, over, -1.0, mods(false, true, false));
        assert_eq!(state.project.current_frame, 3, "the rough's next drawing");
    }
}

/// Middle- and right-button drags through the real canvas.
#[cfg(test)]
mod button_drag_tests {
    use super::*;
    use crate::input::shortcuts::KeyCombo;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    fn state() -> AppState {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        while state.project.frame_count < 12 {
            state.project.add_frame();
        }
        state.project.goto(0);
        state
    }

    /// Press `button` at `from`, drag by `by` in a few moves, and let go.
    fn drag(
        ctx: &egui::Context,
        state: &mut AppState,
        button: egui::PointerButton,
        from: Pos2,
        by: Vec2,
    ) {
        let press = |pos, pressed| egui::Event::PointerButton {
            pos,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(from), press(from, true)]);
        for i in 1..=4 {
            frame(ctx, state, vec![egui::Event::PointerMoved(from + by * (i as f32 / 4.0))]);
        }
        frame(ctx, state, vec![press(from + by, false)]);
        frame(ctx, state, vec![]);
    }

    #[test]
    fn a_middle_drag_scrubs_by_default_and_draws_nothing() {
        let mut state = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let cells = state.project.cells.len();
        let pan = state.view.pan;
        drag(&ctx, &mut state, egui::PointerButton::Middle, pos2(600.0, 400.0), vec2(35.0, 0.0));
        assert_eq!(state.project.current_frame, 3);
        assert_eq!(state.view.pan, pan, "no longer pans");
        assert_eq!(state.project.cells.len(), cells);
        assert!(state.button_drag.is_none() && state.stroke.is_none());
    }

    #[test]
    fn a_right_drag_picks_from_the_pie_by_default() {
        let mut state = state();
        state.palette = (0..10u8).map(|i| [i * 20, 0, 0]).collect();
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let cells = state.project.cells.len();
        drag(&ctx, &mut state, egui::PointerButton::Secondary, pos2(600.0, 400.0), vec2(50.0, 0.0));
        assert_eq!(state.brush.color, [40, 0, 0, 255]);
        assert_eq!(state.project.cells.len(), cells, "a right drag no longer draws");
        assert_eq!(state.history.undo_len(), 0);
    }

    #[test]
    fn a_button_bound_to_pan_still_pans() {
        let mut state = state();
        state.middle_drag = ButtonDrag::Pan;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let pan = state.view.pan;
        drag(&ctx, &mut state, egui::PointerButton::Middle, pos2(600.0, 400.0), vec2(40.0, 20.0));
        assert!((state.view.pan - pan - vec2(40.0, 20.0)).length() < 1.0, "{:?}", state.view.pan);
        assert_eq!(state.project.current_frame, 0);
    }

    #[test]
    fn settings_shows_the_button_pickers() {
        let mut state = state();
        state.show_settings = true;
        state.settings_tab = crate::app::SettingsTab::Input;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        frame(&ctx, &mut state, vec![]);
    }

    fn frame_mods(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
        modifiers: egui::Modifiers,
    ) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    /// A left (pen) drag of `by` from `from` in four moves, with `key` and
    /// `mods` held from before the press. With `let_go_after: Some(n)`, both
    /// are released after the `n`th move.
    fn hold_drag(
        ctx: &egui::Context,
        state: &mut AppState,
        key: Option<egui::Key>,
        mods: egui::Modifiers,
        from: Pos2,
        by: Vec2,
        let_go_after: Option<usize>,
    ) {
        let key_event = |k, pressed, modifiers| egui::Event::Key {
            key: k,
            physical_key: Some(k),
            pressed,
            repeat: false,
            modifiers,
        };
        let press = |pos, pressed, modifiers| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        let mut m = mods;
        let mut first = vec![egui::Event::PointerMoved(from)];
        first.extend(key.map(|k| key_event(k, true, m)));
        frame_mods(ctx, state, first, m);
        frame_mods(ctx, state, vec![press(from, true, m)], m);
        for i in 1..=4 {
            let mut events = Vec::new();
            if let_go_after.is_some_and(|n| i == n + 1) {
                events.extend(key.map(|k| key_event(k, false, egui::Modifiers::NONE)));
                m = egui::Modifiers::NONE;
            }
            events.push(egui::Event::PointerMoved(from + by * (i as f32 / 4.0)));
            frame_mods(ctx, state, events, m);
        }
        frame_mods(ctx, state, vec![press(from + by, false, m)], m);
        if let_go_after.is_none() {
            frame_mods(ctx, state, key.map(|k| key_event(k, false, m)).into_iter().collect(), m);
        }
        frame(ctx, state, vec![]);
    }

    fn space_pans(state: &mut AppState) {
        state.shortcuts = crate::input::shortcuts::ShortcutMap::default();
        state.shortcuts.set(Action::CanvasPan, KeyCombo::plain(egui::Key::Space));
        state.shortcuts.set(Action::PlayPause, KeyCombo::ctrl(egui::Key::Space));
    }

    #[test]
    fn holding_space_pans_a_pen_drag_and_draws_nothing() {
        let mut state = state();
        space_pans(&mut state);
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let pan = state.view.pan;
        let space = Some(egui::Key::Space);
        hold_drag(&ctx, &mut state, space, egui::Modifiers::NONE, pos2(600.0, 400.0), vec2(40.0, 20.0), None);
        assert!((state.view.pan - pan - vec2(40.0, 20.0)).length() < 1.0, "{:?}", state.view.pan);
        assert_eq!(state.history.undo_len(), 0, "drew a stroke");
        assert!(state.hold_latch.is_none() && !state.drag_inert);
    }

    /// Krita's Space-pan: letting go of Space mid-drag ends the pan right
    /// there, and the rest of that pen-down draws nothing.
    #[test]
    fn releasing_space_mid_drag_stops_the_pan_and_draws_nothing_after() {
        let mut state = state();
        space_pans(&mut state);
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let pan = state.view.pan;
        let space = Some(egui::Key::Space);
        hold_drag(&ctx, &mut state, space, egui::Modifiers::NONE, pos2(600.0, 400.0), vec2(40.0, 0.0), Some(2));
        let moved = state.view.pan - pan;
        assert!((moved.x - 20.0).abs() < 1.0, "panned {moved:?}");
        assert_eq!(state.history.undo_len(), 0, "drew after Space came up");
        assert!(state.stroke.is_none());
        // And the next drag is an ordinary stroke again.
        drag(&ctx, &mut state, egui::PointerButton::Primary, pos2(500.0, 300.0), vec2(40.0, 0.0));
        assert_eq!(state.history.undo_len(), 1);
    }

    #[test]
    fn holding_shift_adjusts_the_brush() {
        let mut state = state();
        space_pans(&mut state);
        state
            .shortcuts
            .set(Action::HoldToolAdjust, KeyCombo::modifier_only(false, true, false));
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let (radius, pan) = (state.brush.radius, state.view.pan);
        let shift = egui::Modifiers {
            shift: true,
            ..Default::default()
        };
        hold_drag(&ctx, &mut state, None, shift, pos2(600.0, 400.0), vec2(200.0, 0.0), None);
        assert!(state.brush.radius > radius * 1.5, "{radius} -> {}", state.brush.radius);
        assert_eq!(state.view.pan, pan);
        assert_eq!(state.history.undo_len(), 0);
    }

    #[test]
    fn a_hold_pan_in_transform_mode_moves_the_layer() {
        let mut state = state();
        space_pans(&mut state);
        state.layer_xform = true;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let (pan, tx) = (state.view.pan, state.project.layers[0].transform.tx);
        let space = Some(egui::Key::Space);
        hold_drag(&ctx, &mut state, space, egui::Modifiers::NONE, pos2(600.0, 400.0), vec2(40.0, 0.0), None);
        assert_eq!(state.view.pan, pan);
        assert!(state.project.layers[0].transform.tx != tx, "the layer stayed put");
    }

    /// A red square at 200..300 selected with the rectangle lasso, not yet
    /// lifted; the bindings as reported (pan Shift, rotate Alt, intersect
    /// Shift+Alt). Returns the screen points of its bottom-right handle and
    /// its middle.
    fn boxed(ctx: &egui::Context, state: &mut AppState) -> (Pos2, Pos2) {
        state.shortcuts = crate::input::shortcuts::ShortcutMap::default();
        let cell = state.project.ensure_active_cell();
        let c = state.project.cell_mut(cell).unwrap();
        for y in 200..300u32 {
            for x in 200..300u32 {
                let i = ((y * c.width + x) * 4) as usize;
                c.pixels_mut()[i..i + 4].copy_from_slice(&[200, 0, 0, 255]);
            }
        }
        state.set_tool(ActiveTool::Lasso);
        state.sel_shape = SelShape::Rect;
        state.select_down((190.0, 190.0), None);
        state.select_move((310.0, 310.0));
        state.select_up();
        frame(ctx, state, vec![]);
        let m = state.active_cell_mask().expect("a selection");
        let xf = Xform::new(state, SCREEN);
        let br = xf.doc_to_screen((m.x + m.w) as f32, (m.y + m.h) as f32);
        (br, xf.doc_to_screen(250.0, 250.0))
    }

    fn mods(ctrl: bool, shift: bool, alt: bool) -> egui::Modifiers {
        egui::Modifiers {
            ctrl,
            shift,
            alt,
            command: ctrl,
            ..Default::default()
        }
    }

    #[test]
    fn alt_on_a_handle_scales_instead_of_rotating_the_canvas() {
        let mut state = state();
        let ctx = egui::Context::default();
        let (br, _) = boxed(&ctx, &mut state);
        let rotation = state.view.rotation;
        hold_drag(&ctx, &mut state, None, mods(false, false, true), br, vec2(40.0, 40.0), None);
        assert_eq!(state.view.rotation, rotation, "the canvas turned");
        let sel = state.selection.as_ref().expect("the handle took the press");
        assert!(sel.pose.scale.0 > 1.1, "{:?}", sel.pose.scale);
    }

    #[test]
    fn shift_alt_on_a_handle_beats_intersect() {
        let mut state = state();
        let ctx = egui::Context::default();
        let (br, _) = boxed(&ctx, &mut state);
        hold_drag(&ctx, &mut state, None, mods(false, true, true), br, vec2(40.0, 40.0), None);
        let sel = state.selection.as_ref().expect("the handle took the press");
        assert!(sel.pose.scale.0 > 1.1, "{:?}", sel.pose.scale);
        assert_eq!(state.sel_mask.as_ref().unwrap().at(250, 250), 255, "not intersected away");
    }

    #[test]
    fn space_over_a_handle_still_pans() {
        let mut state = state();
        let ctx = egui::Context::default();
        let (br, _) = boxed(&ctx, &mut state);
        state.shortcuts.set(Action::CanvasPan, KeyCombo::plain(egui::Key::Space));
        let pan = state.view.pan;
        let space = Some(egui::Key::Space);
        hold_drag(&ctx, &mut state, space, egui::Modifiers::NONE, br, vec2(40.0, 0.0), None);
        assert!((state.view.pan - pan - vec2(40.0, 0.0)).length() < 1.0, "{:?}", state.view.pan);
        assert!(state.selection.is_none(), "the box was left alone");
    }

    /// Inside a selection that isn't lifted, a held mode still starts a new
    /// shape: that is how you add to a selection from within it.
    #[test]
    fn a_held_mode_inside_an_unlifted_selection_still_starts_a_shape() {
        let mut state = state();
        let ctx = egui::Context::default();
        let (_, mid) = boxed(&ctx, &mut state);
        let to = Xform::new(&state, SCREEN).doc_to_screen(380.0, 380.0);
        hold_drag(&ctx, &mut state, None, mods(true, true, false), mid, to - mid, None);
        assert!(state.selection.is_none(), "nothing lifted");
        let m = state.sel_mask.as_ref().unwrap();
        assert_eq!(m.at(250, 250), 255, "kept");
        assert_eq!(m.at(350, 350), 255, "added");
    }

    /// Liquify end to end: a drag on the canvas pushes the drawing along,
    /// and its panel and mesh draw.
    #[test]
    fn a_liquify_drag_moves_the_pixels() {
        let mut state = state();
        let cell = state.project.ensure_active_cell();
        let c = state.project.cell_mut(cell).unwrap();
        for y in 300..310u32 {
            for x in 300..310u32 {
                let i = ((y * c.width + x) * 4) as usize;
                c.pixels_mut()[i..i + 4].copy_from_slice(&[200, 0, 0, 255]);
            }
        }
        state.set_tool(ActiveTool::Liquify);
        state.brush.radius = 40.0;
        state.brush.liquify_strength = 1.0;
        state.brush.liquify_mesh = true;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let xf = Xform::new(&state, SCREEN);
        let from = xf.doc_to_screen(305.0, 305.0);
        let to = xf.doc_to_screen(365.0, 305.0);
        // Alpha-weighted x of the drawing.
        let mid_x = |state: &AppState| {
            let c = state.project.cell(cell).unwrap();
            let (mut s, mut n) = (0.0, 0.0);
            for y in 280..330 {
                for x in 280..420 {
                    let a = c.px(x, y)[3] as f32;
                    s += x as f32 * a;
                    n += a;
                }
            }
            s / n
        };
        let before = mid_x(&state);
        drag(&ctx, &mut state, egui::PointerButton::Primary, from, to - from);
        assert!(state.liquify.is_some(), "a warp under way");
        let moved = mid_x(&state) - before;
        assert!(moved > 5.0, "pushed right by {moved}");
        assert_eq!(state.history.undo_len(), 0, "not landed yet");
        state.show_panels = true;
        frame(&ctx, &mut state, vec![]);
        frame(&ctx, &mut state, vec![]);
    }

    /// Shape's Thickness slider shows a big pen's size without cutting it
    /// down: an egui slider clamps whatever it shows to its range.
    #[test]
    fn the_shape_panel_keeps_a_big_pen_size() {
        let mut state = state();
        state.brush.radius = 100.0;
        state.set_tool(ActiveTool::Shape);
        state.show_panels = true;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        frame(&ctx, &mut state, vec![]);
        assert_eq!(state.brush.radius, 100.0);
        state.set_tool(ActiveTool::PENCIL);
        assert_eq!(state.brush.radius, 100.0);
    }

    #[test]
    fn the_lasso_mode_hold_still_wins_on_the_lasso() {
        let mut state = state();
        space_pans(&mut state);
        state.shortcuts.set(Action::SelModeAdd, KeyCombo::plain(egui::Key::Space));
        state.tool = ActiveTool::Lasso;
        let ctx = egui::Context::default();
        frame(&ctx, &mut state, vec![]);
        let pan = state.view.pan;
        let space = Some(egui::Key::Space);
        hold_drag(&ctx, &mut state, space, egui::Modifiers::NONE, pos2(600.0, 400.0), vec2(40.0, 40.0), None);
        assert_eq!(state.view.pan, pan, "panned on the Lasso");
    }
}

/// The Tools panel's buttons, drawn headless.
#[cfg(test)]
mod tool_button_tests {
    use super::shortcut_clash_tests::settle;
    use super::*;

    /// The dots marking stabilized pens.
    fn dots(shapes: &[egui::Shape]) -> usize {
        shapes
            .iter()
            .filter(|s| {
                matches!(s, egui::Shape::Circle(c) if c.fill == theme::accent() && c.radius == STABILIZED_DOT_R)
            })
            .count()
    }

    /// A stabilized pen wears a dot on its button, whichever tool is in hand.
    #[test]
    fn a_stabilized_pen_shows_a_dot_on_its_button() {
        let mut state = AppState::for_test();
        state.show_panels = true;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        assert_eq!(dots(&settle(&ctx, &mut state)), 0);
        state.dispatch(Action::ToolInk);
        state.dispatch(Action::StabilizerToggle);
        state.dispatch(Action::ToolFill);
        assert_eq!(dots(&settle(&ctx, &mut state)), 1, "Ink's, with the Fill in hand");
        state.dispatch(Action::ToolEraser);
        state.dispatch(Action::StabilizerToggle);
        assert_eq!(dots(&settle(&ctx, &mut state)), 2);
    }
}

/// The Krita brush through the real UI: the preset is offered, its summary
/// replaces the sliders it does not use, and a drag on the canvas paints
/// with it as one undoable stroke.
/// Settings flags shortcuts that clash, and the Edit menu says so before
/// the list is open.
#[cfg(test)]
mod shortcut_clash_tests {
    use super::*;
    use crate::input::shortcuts::{KeyCombo, ShortcutMap};
    use egui::{pos2, Pos2};

    /// One frame's painted shapes, flattened.
    pub(super) fn shapes(ctx: &egui::Context, state: &mut AppState) -> Vec<egui::Shape> {
        fn walk(shape: egui::Shape, out: &mut Vec<egui::Shape>) {
            match shape {
                egui::Shape::Vec(v) => v.into_iter().for_each(|s| walk(s, out)),
                s => out.push(s),
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1280.0, 1400.0))),
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(s.shape, &mut out);
        }
        out
    }

    /// Run frames until the windows have faded in, so colours are exact;
    /// returns the last frame's shapes.
    pub(super) fn settle(ctx: &egui::Context, state: &mut AppState) -> Vec<egui::Shape> {
        for _ in 0..30 {
            shapes(ctx, state);
        }
        shapes(ctx, state)
    }

    fn texts(shapes: &[egui::Shape]) -> Vec<String> {
        shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            })
            .collect()
    }

    /// The orange dot on the Edit menu.
    fn edit_dot(shapes: &[egui::Shape]) -> bool {
        shapes
            .iter()
            .any(|s| matches!(s, egui::Shape::Circle(c) if c.fill == theme::warn() && c.radius == 3.0))
    }

    /// Settings open on the defaults. The test state loads the user's own
    /// shortcuts file, so pin the map here.
    fn setup() -> (AppState, egui::Context) {
        let mut state = AppState::for_test();
        state.show_panels = true;
        state.show_settings = true;
        state.settings_tab = crate::app::SettingsTab::Keys;
        state.shortcuts = ShortcutMap::default();
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        (state, ctx)
    }

    #[test]
    fn a_clean_map_flags_nothing() {
        let (mut state, ctx) = setup();
        let s = settle(&ctx, &mut state);
        let t = texts(&s);
        assert!(!t.iter().any(|x| x.contains("clash")), "{t:?}");
        assert!(!edit_dot(&s));
        assert!(t.iter().any(|x| x == "Tool: pen slot 3"), "{t:?}");
    }

    /// The Keys tab lists bindings under group rows; the search box keeps
    /// the ones whose name, group or combo matches, and says when none do.
    #[test]
    fn the_keys_tab_groups_and_searches() {
        let (mut state, ctx) = setup();
        // The Tools panel's title would read as the list's Tools group.
        state.set_panel_shown(PanelId::Tools, false);
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Tools"), "{t:?}");
        assert!(!t.iter().any(|x| x == "Brush and colour"), "below the fold: {t:?}");

        // A group name finds the whole group, its heading on top.
        state.shortcut_filter = "colour".into();
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Brush and colour"), "{t:?}");
        assert!(!t.iter().any(|x| x == "Tools"), "{t:?}");

        state.shortcut_filter = "PEN slot".into();
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Tool: pen slot 3"), "{t:?}");
        assert!(!t.iter().any(|x| x == "Undo") && !t.iter().any(|x| x == "Edit and file"), "{t:?}");

        state.shortcut_filter = "ctrl + z".into();
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Undo"), "found by its combo: {t:?}");
        assert!(!t.iter().any(|x| x == "Tool: pen slot 3"));

        state.shortcut_filter = "layers".into();
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Add layer"), "found by its group: {t:?}");

        state.shortcut_filter = "qqqq".into();
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x.starts_with("No bindings match")), "{t:?}");
    }

    #[test]
    fn a_shared_combo_is_counted_flagged_and_filterable() {
        let (mut state, ctx) = setup();
        state.shortcuts.set(Action::ToolInk, KeyCombo::plain(egui::Key::Q));
        let s = settle(&ctx, &mut state);
        let t = texts(&s);
        let summary = theme::icon_text(ic::WARNING, "2 shortcuts clash");
        assert!(t.contains(&summary), "{t:?}");
        assert!(t.iter().filter(|x| *x == ic::WARNING).count() >= 2, "both rows flagged");
        assert!(edit_dot(&s), "the Edit menu carries the dot");

        state.shortcut_clashes_only = true;
        let t = texts(&settle(&ctx, &mut state));
        assert!(t.iter().any(|x| x == "Tool: pen slot 1") && t.iter().any(|x| x == "Tool: pen slot 2"));
        assert!(!t.iter().any(|x| x == "Tool: pen slot 3"), "clean rows are filtered out");

        // Fixing the clash clears the summary and lifts the filter with it.
        state.shortcuts.set(Action::ToolInk, KeyCombo::plain(egui::Key::W));
        let s = settle(&ctx, &mut state);
        let t = texts(&s);
        assert!(!t.contains(&summary));
        assert!(t.iter().any(|x| x == "Tool: pen slot 3"));
        assert!(!edit_dot(&s));
    }
}

#[cfg(test)]
mod krita_brush_tests {
    use super::*;
    use crate::tools::BrushSettings;
    use egui::{pos2, vec2, Pos2};

    /// Tall enough for the whole Brush settings window, grown to the bottom.
    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 1000.0));

    fn run(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<String> {
        fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    fn button(pos: Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    #[test]
    fn the_krita_pencil_is_offered_and_paints_through_the_canvas() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolPencil);
        state.show_brush_settings = true;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        run(&ctx, &mut state, vec![]);
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Pencil-5"), "preset button");
        assert!(!t.iter().any(|s| s.starts_with("Krita · ")), "no summary yet");

        state.brush = BrushSettings::pencil5_krita();
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Krita · Pencil-5 Tilted"), "{t:?}");
        assert!(!t.iter().any(|s| s == "Hardness"), "sliders it ignores are gone");

        state.show_brush_settings = false;
        run(&ctx, &mut state, vec![]);
        let id = state.project.ensure_active_cell();
        let from = Xform::new(&state, SCREEN).doc_to_screen(300.0, 300.0);
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=30 {
            run(&ctx, &mut state, vec![egui::Event::PointerMoved(from + vec2(i as f32 * 6.0, 0.0))]);
        }
        run(&ctx, &mut state, vec![button(from + vec2(180.0, 0.0), false)]);
        run(&ctx, &mut state, vec![]);

        let c = state.project.cell(id).unwrap();
        let painted = c.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 100, "painted {painted} pixels");
        assert_eq!(state.history.undo_len(), 1, "one stroke, one undo step");
    }

    /// Where a frame drew `label`'s text, if it did.
    fn text_at(ctx: &egui::Context, state: &mut AppState, label: &str) -> Option<Pos2> {
        fn walk(shape: &egui::Shape, label: &str, out: &mut Option<Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, label, out)),
                egui::Shape::Text(t) if t.galley.text() == label => {
                    *out = Some(t.pos + t.galley.rect.center().to_vec2());
                }
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let mut out = None;
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, label, &mut out);
        }
        out
    }

    fn click_text(ctx: &egui::Context, state: &mut AppState, label: &str) {
        let at = text_at(ctx, state, label).unwrap_or_else(|| panic!("no `{label}` drawn"));
        run(ctx, state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        run(ctx, state, vec![button(at, false)]);
        run(ctx, state, vec![]);
    }

    /// Let the library's loader finish, as the app's frames would.
    fn settle_library(state: &mut AppState) {
        let t0 = std::time::Instant::now();
        while state.brush_library.loading() && t0.elapsed().as_secs() < 30 {
            state.brush_library.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        state.brush_library.poll();
    }

    /// Drag Brush settings' corner to the screen's bottom, as a user would
    /// to see what runs below its default height.
    fn grow_brush_settings(ctx: &egui::Context, state: &mut AppState) {
        let r = egui::AreaState::load(ctx, egui::Id::new("window_brush_settings")).unwrap().rect();
        let grip = r.max - egui::vec2(3.0, 3.0);
        // To the bottom of the screen, whatever its height.
        let bottom = SCREEN.max.y - 5.0;
        run(ctx, state, vec![egui::Event::PointerMoved(grip), button(grip, true)]);
        for i in 1..=10 {
            let p = egui::pos2(grip.x, grip.y + (bottom - grip.y) * i as f32 / 10.0);
            run(ctx, state, vec![egui::Event::PointerMoved(p)]);
        }
        run(ctx, state, vec![button(egui::pos2(grip.x, bottom), false)]);
        run(ctx, state, vec![]);
    }

    /// Stabilizer brings Krita's own options in place of the Weighted ones.
    #[test]
    fn the_stabilizer_offers_krita_s_options() {
        let (ctx, mut state) = picker_state();
        state.smoothing_mut().unwrap().kind = Smoothing::Stabilizer;
        state.brush_search = "nothing matches this".into();
        run(&ctx, &mut state, vec![]);
        grow_brush_settings(&ctx, &mut state);
        let t = run(&ctx, &mut state, vec![]);
        for want in ["Stabilizer", "Delay", "Delay distance", "Finish line", "Stabilize sensors"] {
            assert!(t.iter().any(|s| s == want), "{want} in {t:?}");
        }
        assert!(!t.iter().any(|s| s == "Tail aggressiveness"), "{t:?}");
        // The Ink keeps its own smoothing, Basic.
        state.dispatch(Action::ToolInk);
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Basic"), "{t:?}");
        assert!(!t.iter().any(|s| s == "Finish line"), "{t:?}");
    }

    /// Noise sits under Grain for the app's own brushes; the rest of its
    /// controls come once there is some, and a Krita brush shows none of it.
    #[test]
    fn noise_options_come_with_noise_and_not_for_krita_brushes() {
        use crate::tools::BrushSettings;
        let (ctx, mut state) = picker_state();
        state.brush = BrushSettings::airbrush();
        state.brush_search = "nothing matches this".into();
        run(&ctx, &mut state, vec![]);
        grow_brush_settings(&ctx, &mut state);
        let has = |t: &[String], s: &str| t.iter().any(|x| x == s);
        let t = run(&ctx, &mut state, vec![]);
        assert!(has(&t, "Noise"), "{t:?}");
        for s in ["Noise size", "Noise from", "Stipple"] {
            assert!(!has(&t, s), "{s} hidden while there is no noise");
        }
        state.brush.noise = 0.5;
        let t = run(&ctx, &mut state, vec![]);
        for s in ["Noise size", "Noise from", "Fine", "Paper", "Stipple"] {
            assert!(has(&t, s), "{s} in {t:?}");
        }
        state.brush = BrushSettings { noise: 0.5, ..BrushSettings::pencil5_krita() };
        let t = run(&ctx, &mut state, vec![]);
        assert!(!has(&t, "Noise") && !has(&t, "Stipple"), "{t:?}");
    }

    fn picker_state() -> (egui::Context, AppState) {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolPencil);
        state.show_brush_settings = true;
        settle_library(&mut state);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        run(&ctx, &mut state, vec![]);
        run(&ctx, &mut state, vec![]);
        (ctx, state)
    }

    #[test]
    fn the_brush_picker_offers_krita_presets_and_picks_one() {
        let (ctx, mut state) = picker_state();
        let t = run(&ctx, &mut state, vec![]);
        for want in ["App", "Krita", "Pencil-5", "Eraser Circle"] {
            assert!(t.iter().any(|s| s == want), "{want} in {t:?}");
        }
        let colour = state.brush.color;
        state.brush_search = "basic-5".into();
        click_text(&ctx, &mut state, "Basic-5 Size default");
        assert_eq!(state.brush.mode, BrushMode::Krita);
        assert_eq!(state.brush.krita_id.as_deref(), Some("krita/b)_Basic-5_Size_default"));
        assert_eq!(state.brush.color, colour, "the colour stays");
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Krita · Basic-5 Size default"), "{t:?}");
        assert!(t.iter().any(|s| s.starts_with("Wash")), "{t:?}");

        // A preset the engine cannot paint does nothing when clicked.
        let root = std::env::temp_dir().join(format!("animator-picker-{}", std::process::id()));
        crate::brush_library::tests::write_hairy(&root);
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        settle_library(&mut state);
        state.brush_search = "hairy".into();
        click_text(&ctx, &mut state, "Hairy");
        assert_eq!(state.brush.krita_id.as_deref(), Some("krita/b)_Basic-5_Size_default"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// The import window against a fake Krita: unpaintable presets are
    /// hidden, Import copies one into the brushes folder, and Use paints
    /// with it.
    #[test]
    fn the_krita_import_window_imports_and_uses_a_brush() {
        use crate::brush_library::import::{tests as fake, KritaImport};
        let (ctx, mut state) = picker_state();
        let (root, places) = fake::fake_krita("window");
        let brushes = root.join("brushes");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(brushes.clone()));
        settle_library(&mut state);
        // Brush settings offers it; the test opens it on the fake Krita
        // rather than this machine's.
        let open = theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import from Krita…");
        assert!(text_at(&ctx, &mut state, &open).is_some(), "the button under the picker");
        // So does File, on the top bar the panels bring.
        state.show_panels = true;
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, &theme::icon_text(ic::FOLDER, "File"));
        click_text(&ctx, &mut state, &theme::icon_text(ic::PAINT_BRUSH, "Krita"));
        let item = theme::icon_text(ic::DOWNLOAD_SIMPLE, "Import Krita brushes…");
        assert!(text_at(&ctx, &mut state, &item).is_some(), "in File ▸ Krita");
        run(&ctx, &mut state, vec![egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }]);
        assert!(state.krita_import.is_none(), "looking does not open it");
        state.show_panels = false;
        run(&ctx, &mut state, vec![]);
        state.krita_import = Some(KritaImport::start(places, Some(brushes.clone())));
        fake::settle(state.krita_import.as_mut().unwrap());
        // A new window's first frame only measures it.
        run(&ctx, &mut state, vec![]);
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Your Krita presets  ·  2 of 3 paint"), "{t:?}");
        assert!(t.iter().any(|s| s == "My Grain"), "{t:?}");
        assert!(!t.iter().any(|s| s == "Hairy"), "unpaintable presets wait for Show the rest");
        // Its rows fill the width without pushing the window wider.
        let size = || egui::AreaState::load(&ctx, egui::Id::new("window_krita_import")).map(|a| a.rect().size());
        let before = size();
        for _ in 0..5 {
            run(&ctx, &mut state, vec![]);
        }
        assert!(before.is_some());
        assert_eq!(size(), before);

        state.krita_import.as_mut().unwrap().search = "grain".into();
        click_text(&ctx, &mut state, "Import");
        assert!(brushes.join("My Grain").join("graphite_grain.gih").is_file());
        assert!(state.brush_library.entry("user/My Grain").is_some(), "the picker lists it");
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s.starts_with("Imported My Grain.")), "{t:?}");

        click_text(&ctx, &mut state, "Use");
        assert_eq!(state.brush.mode, BrushMode::Krita);
        assert_eq!(state.brush.krita_id.as_deref(), Some("user/My Grain"));
        std::fs::remove_dir_all(&root).ok();
    }

    /// One whole app frame — textures synced, then drawn — returning the
    /// textures egui frees with it.
    fn frame_frees(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<egui::TextureId> {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            state.sync_textures(ctx);
            draw(state, ctx);
        })
        .textures_delta
        .free
    }

    /// The import window's X closes it, and its thumbnails outlive the frame
    /// that drew them. Freed in that frame, egui-wgpu destroys them before
    /// the frame is submitted and wgpu refuses the submit — which closed the
    /// whole app.
    #[test]
    fn closing_the_krita_import_window_frees_its_thumbnails_a_frame_later() {
        use crate::brush_library::import::{tests as fake, KritaImport};
        let (ctx, mut state) = picker_state();
        let (root, places) = fake::fake_krita("close");
        let brushes = root.join("brushes");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(brushes.clone()));
        settle_library(&mut state);
        state.krita_import = Some(KritaImport::start(places, Some(brushes)));
        fake::settle(state.krita_import.as_mut().unwrap());
        for _ in 0..3 {
            frame_frees(&ctx, &mut state, vec![]);
        }
        let thumbs: Vec<egui::TextureId> =
            state.krita_import.as_ref().unwrap().thumbs.values().map(|t| t.id()).collect();
        assert!(!thumbs.is_empty(), "the fake presets carry thumbnails");

        // The X sits on the diagonal in from the title bar's right corner.
        let r = egui::AreaState::load(&ctx, egui::Id::new("window_krita_import")).unwrap().rect();
        let x = egui::pos2(r.max.x - 19.0, r.min.y + 19.0);
        frame_frees(&ctx, &mut state, vec![egui::Event::PointerMoved(x)]);
        frame_frees(&ctx, &mut state, vec![button(x, true)]);
        let freed = frame_frees(&ctx, &mut state, vec![button(x, false)]);
        assert!(state.krita_import.is_none(), "the X closed it");
        assert!(!thumbs.iter().any(|t| freed.contains(t)), "none freed in the frame that drew them");
        let freed = frame_frees(&ctx, &mut state, vec![]);
        assert!(thumbs.iter().all(|t| freed.contains(t)), "all freed the frame after");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The same for the picker's thumbnails of imported brushes, which an
    /// import or a Save as new throws away to load afresh — while Brush
    /// settings, open beside them, has just drawn them.
    #[test]
    fn rescanning_brushes_frees_the_pickers_thumbnails_a_frame_later() {
        let (ctx, mut state) = picker_state();
        let mut ids = Vec::new();
        let raw = || egui::RawInput {
            screen_rect: Some(SCREEN),
            ..Default::default()
        };
        let _ = ctx.run(raw(), |ctx| {
            for id in ["user/Mine", "krita/Theirs"] {
                let tex = ctx.load_texture(id, egui::ColorImage::example(), egui::TextureOptions::LINEAR);
                ids.push(tex.id());
                state.brush_thumbs.insert(id.to_owned(), tex);
            }
        });
        let freed = ctx.run(raw(), |_| state.rescan_brushes()).textures_delta.free;
        assert!(!state.brush_thumbs.contains_key("user/Mine"), "dropped from the picker");
        assert!(state.brush_thumbs.contains_key("krita/Theirs"));
        assert!(!freed.contains(&ids[0]), "but not freed in the frame that may have drawn it");
        let freed = frame_frees(&ctx, &mut state, vec![]);
        assert!(freed.contains(&ids[0]) && !freed.contains(&ids[1]), "{freed:?}");
    }

    /// The editor under a picked Krita preset: an edit is an override the
    /// stroke paints with, Reset drops it, and Save as new keeps it as a
    /// brush of its own.
    #[test]
    fn the_krita_editor_edits_resets_and_saves() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("editor");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        settle_library(&mut state);
        state.brush_search = "tilted".into();
        click_text(&ctx, &mut state, "Pencil-5 Tilted");
        assert_eq!(state.brush.krita_id.as_deref(), Some("krita/c)_Pencil-5_Tilted"));
        // An empty grid leaves the editor room.
        state.brush_search = "nothing matches this".into();
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Krita · Pencil-5 Tilted"), "{t:?}");
        // The editor runs below the window's default height.
        grow_brush_settings(&ctx, &mut state);
        assert!(!state.krita_brush().wash);

        click_text(&ctx, &mut state, "Wash");
        assert_eq!(state.brush.krita_overrides, vec![("PaintOpAction".to_owned(), "2".to_owned())]);
        assert!(state.krita_brush().wash, "the stroke paints the edit");
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "edited"), "{t:?}");
        assert!(t.iter().any(|s| s == "Flow"), "wash shows its flow: {t:?}");

        click_text(&ctx, &mut state, "Reset");
        assert!(state.brush.krita_overrides.is_empty());
        assert!(!state.krita_brush().wash);

        // A sensor on: Size reads speed too. Off again: nothing to keep.
        use crate::tools::krita::sensors::SensorKind;
        click_text(&ctx, &mut state, &format!("Size {} Tilt amount", ic::ARROW_LEFT));
        // Opening is animated.
        for _ in 0..30 {
            run(&ctx, &mut state, vec![]);
        }
        click_text(&ctx, &mut state, "Speed");
        assert!(state.brush.krita_overrides.iter().any(|(k, v)| k == "SizeSensor" && v.contains("speed")), "{:?}", state.brush.krita_overrides);
        assert!(state.krita_brush().size.sensors.iter().any(|s| s.kind == SensorKind::Speed));
        click_text(&ctx, &mut state, "Speed");
        assert!(state.brush.krita_overrides.is_empty(), "{:?}", state.brush.krita_overrides);
        click_text(&ctx, &mut state, &format!("Size {} Tilt amount", ic::ARROW_LEFT));
        for _ in 0..30 {
            run(&ctx, &mut state, vec![]);
        }

        click_text(&ctx, &mut state, "Wash");
        click_text(&ctx, &mut state, "Save as new…");
        click_text(&ctx, &mut state, "Save");
        assert_eq!(state.brush.krita_id.as_deref(), Some("user/Pencil-5 Tilted edited"));
        assert!(state.brush.krita_overrides.is_empty(), "the new preset holds the edit itself");
        assert!(state.krita_brush().wash);
        assert!(root.join("Pencil-5 Tilted edited").join("Pencil-5 Tilted edited.kpp").is_file());
        settle_library(&mut state);
        let entry = state.brush_library.entry("user/Pencil-5 Tilted edited").expect("it joins the picker");
        assert_eq!(entry.group, crate::brush_library::Group::Mine, "made here, so with the user's own");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The brush maker: a new brush from the selection turns with the
    /// stroke; the editor's Turn-with-the-stroke, Flip and colour options
    /// write their overrides and the stroke paints them.
    #[test]
    fn a_brush_is_made_from_the_selection_and_edited() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("maker");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        settle_library(&mut state);
        state.brush_search = "nothing matches this".into();
        let new_brush = theme::icon_text(ic::PLUS, "New brush");
        assert!(text_at(&ctx, &mut state, &new_brush).is_some(), "beside Import");

        // A blob of ink on the drawing, selected.
        let id = state.project.ensure_active_cell();
        {
            let c = state.project.cell_mut(id).unwrap();
            let w = c.width as usize;
            let px = c.pixels_mut();
            for y in 100..160 {
                for x in 100..130 + (y - 100) {
                    px[(y * w + x) * 4 + 3] = 255;
                }
            }
            c.mark_dirty(100, 100, 100, 60);
        }
        state.dispatch(Action::SelectAll);
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, &new_brush);
        click_text(&ctx, &mut state, "From selection");
        let made = state.brush.krita_id.clone().expect("the new brush is picked");
        assert!(made.starts_with("user/From selection"), "{made}");
        let b = state.krita_brush();
        assert!(b.rotation.checked && !b.wash, "it turns with the stroke");
        assert!(root.join(".tips").join("Selection.png").is_file());

        // Off and on again from the editor.
        grow_brush_settings(&ctx, &mut state);
        click_text(&ctx, &mut state, "Turn with the stroke");
        assert!(!state.krita_brush().rotation.checked, "{:?}", state.brush.krita_overrides);
        click_text(&ctx, &mut state, "Turn with the stroke");
        assert!(state.krita_brush().rotation.checked);

        // Flip on: it picks left/right for itself, and the brush flips.
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Flip: off") && t.iter().any(|s| s == "Colour: off"), "{t:?}");
        click_text(&ctx, &mut state, "Flip: off");
        for _ in 0..30 {
            run(&ctx, &mut state, vec![]);
        }
        let on_at = text_at(&ctx, &mut state, "On").expect("Flip's On");
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(on_at), button(on_at, true)]);
        run(&ctx, &mut state, vec![button(on_at, false)]);
        run(&ctx, &mut state, vec![]);
        let b = state.krita_brush();
        assert!(b.mirror.checked && b.mirror_axes == (true, false), "{:?}", state.brush.krita_overrides);
        // Folded again, the axes show under it.
        click_text(&ctx, &mut state, &format!("Flip {} Pressure", ic::ARROW_LEFT));
        for _ in 0..30 {
            run(&ctx, &mut state, vec![]);
        }
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Left/right") && t.iter().any(|s| s == "Up/down"), "{t:?}");
        std::fs::remove_dir_all(&root).ok();
    }

    /// Switching brushes keeps what was changed on the one left, for when it
    /// is picked again, and picking the one in hand takes nothing away.
    #[test]
    fn a_changed_brush_comes_back_as_it_was_left() {
        use crate::ui::brush_picker::pick;
        let (_, mut state) = picker_state();
        // The pen's brush from before brushes noted which one they were.
        assert_eq!(state.brush.preset, None);
        state.brush.hardness = 0.33;
        state.brush.radius = 9.0;
        pick(&mut state, "app/G-Pen");
        assert_eq!(state.brush.hardness, BrushSettings::default_ink().hardness);
        state.set_brush_color([9, 8, 7]);
        pick(&mut state, "app/Pencil");
        assert_eq!((state.brush.hardness, state.brush.radius), (0.33, 9.0));
        assert_eq!(state.brush.color, [9, 8, 7, 255], "the colour is the pen's");
        assert!(state.kept_brushes.iter().all(|b| b.preset.as_deref() != Some("app/G-Pen")), "left as it came");
        pick(&mut state, "app/Pencil");
        assert_eq!(state.brush.hardness, 0.33);

        // A Krita brush's own changes too.
        let krita = state
            .brush_library
            .entries
            .iter()
            .find(|e| e.group == crate::brush_library::Group::Krita)
            .map(|e| e.id.clone())
            .unwrap();
        pick(&mut state, &krita);
        let change = vec![("FlowValue".to_owned(), "0.5".to_owned())];
        state.brush.krita_overrides = change.clone();
        pick(&mut state, "app/Airbrush");
        assert!(state.brush.krita_overrides.is_empty());
        pick(&mut state, &krita);
        assert_eq!(state.brush.krita_overrides, change);

        // Picked with Fill in hand, a brush leaves Fill's settings be.
        state.dispatch(Action::ToolFill);
        state.brush.fill_gap = 7;
        pick(&mut state, "app/4B");
        assert_eq!(state.brush.fill_gap, 7);
    }

    /// Over the settings, an app brush says it was changed and Reset takes
    /// the changes back, its size left alone. An eraser given another brush
    /// has a way back to the plain one, as it was left.
    #[test]
    fn reset_puts_an_app_brush_back_and_the_plain_eraser_is_one_click_away() {
        let (ctx, mut state) = picker_state();
        state.brush_search = "nothing matches this".into();
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Pencil") && !t.iter().any(|s| s == "edited"), "{t:?}");
        let came = state.brush.hardness;
        state.brush.hardness = 0.33;
        state.brush.radius = 9.0;
        assert!(run(&ctx, &mut state, vec![]).iter().any(|s| s == "edited"));
        click_text(&ctx, &mut state, "Reset");
        assert_eq!((state.brush.hardness, state.brush.radius), (came, 9.0));
        assert!(!run(&ctx, &mut state, vec![]).iter().any(|s| s == "edited"), "a size is not an edit");

        state.dispatch(Action::ToolEraser);
        state.brush.hardness = 0.21;
        let back = "Back to the plain eraser";
        assert!(text_at(&ctx, &mut state, back).is_none());
        crate::ui::brush_picker::pick(&mut state, "app/Airbrush");
        assert_ne!(state.brush.hardness, 0.21);
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, back);
        assert_eq!(state.brush.hardness, 0.21);
    }

    /// One of the user's own brushes takes its changes with Save, and a new
    /// name with a right-click, staying the brush every pen paints with.
    #[test]
    fn a_brush_of_the_user_s_own_saves_over_and_renames() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("picker-save");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        let full = image::GrayImage::from_pixel(20, 20, image::Luma([255]));
        let tip = state.brush_library.add_tip("dot", &full).unwrap();
        let dot = state.brush_library.new_brush("Dot", &tip).unwrap();
        settle_library(&mut state);
        crate::ui::brush_picker::pick(&mut state, &dot);

        state.brush_search = "nothing matches this".into();
        state.brush.krita_overrides = vec![("PaintOpAction".into(), "2".into())];
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, "Save");
        settle_library(&mut state);
        assert!(state.brush.krita_overrides.is_empty(), "they are the brush's own now");
        assert_eq!(state.brush.krita_id.as_deref(), Some(dot.as_str()));
        assert!(state.brush_library.brush(&dot).unwrap().wash);

        state.brush_search = "dot".into();
        let at = text_at(&ctx, &mut state, "Dot").expect("its tile");
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(at), press(true)]);
        run(&ctx, &mut state, vec![press(false)]);
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, &theme::icon_text(ic::PENCIL_SIMPLE, "Rename brush…"));
        run(&ctx, &mut state, vec![egui::Event::Text(" pen".into())]);
        click_text(&ctx, &mut state, "Rename");
        settle_library(&mut state);
        assert_eq!(state.brush_library.entry(&dot).unwrap().name, "Dot pen");
        assert!(state.brush_library.brush(&dot).is_some_and(|b| b.wash), "the same brush");
        assert!(text_at(&ctx, &mut state, "Rename").is_none(), "the row has gone");

        // An app brush has no Save, only Save as new.
        crate::ui::brush_picker::pick(&mut state, "krita/c)_Pencil-5_Tilted");
        state.brush_search = "nothing matches this".into();
        assert!(text_at(&ctx, &mut state, "Save").is_none());
        assert!(text_at(&ctx, &mut state, "Save as new…").is_some());
        assert!(state.brush_library.save_over("krita/c)_Pencil-5_Tilted", &[]).is_err());
        assert!(state.brush_library.rename("app/Pencil", "Mine now").is_err());
        std::fs::remove_dir_all(&root).ok();
    }

    /// A Ribbon brush with settings changed saves as one of the user's own,
    /// which then takes later changes, its size with them, and can be picked
    /// again as it was saved.
    #[test]
    fn a_ribbon_brush_saves_as_the_user_s_own() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("picker-ribbon");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        settle_library(&mut state);
        crate::ui::brush_picker::pick(&mut state, "app/G-Pen");
        assert_eq!(state.brush.mode, BrushMode::Ribbon, "the test wants a ribbon");
        state.brush_search = "nothing matches this".into();
        assert!(text_at(&ctx, &mut state, "Save").is_none(), "an app brush has no Save");

        state.brush.noise = 0.33;
        state.brush.radius = 31.0;
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, "Save as new…");
        click_text(&ctx, &mut state, "Save");
        settle_library(&mut state);
        let id = "user/G-Pen edited";
        let entry = state.brush_library.entry(id).expect("it joins the picker").clone();
        assert_eq!(entry.group, crate::brush_library::Group::Mine);
        assert_eq!(entry.status, crate::brush_library::Status::Ready);
        assert!(state.brush_library.thumbnail(id).is_some(), "with a picture");
        assert_eq!(state.brush.preset.as_deref(), Some(id), "and is the brush in hand");
        assert!(!run(&ctx, &mut state, vec![]).iter().any(|s| s == "edited"));

        // Its own Save, for a change of size alone.
        state.brush.radius = 12.0;
        run(&ctx, &mut state, vec![]);
        click_text(&ctx, &mut state, "Save");
        settle_library(&mut state);
        crate::ui::brush_picker::pick(&mut state, "app/G-Pen");
        assert_ne!(state.brush.noise, 0.33, "the app's is as it comes");
        crate::ui::brush_picker::pick(&mut state, id);
        assert_eq!((state.brush.noise, state.brush.radius), (0.33, 12.0));

        // It renames and deletes like any other of the user's.
        state.brush_library.rename(id, "Wet ink").unwrap();
        settle_library(&mut state);
        assert_eq!(state.brush_library.entry(id).unwrap().name, "Wet ink");
        crate::ui::brush_picker::pick(&mut state, "app/G-Pen");
        crate::ui::brush_picker::pick(&mut state, id);
        assert_eq!(state.brush.noise, 0.33);
        state.brush_library.delete(id).unwrap();
        crate::ui::brush_picker::forget_brush(&mut state, id);
        assert!(state.brush_library.entry(id).is_none());
        assert_eq!(state.brush.noise, 0.33, "the pen paints on as it did");
        std::fs::remove_dir_all(&root).ok();
    }

    /// A settings file that doesn't read is shown refused, not dropped.
    #[test]
    fn a_broken_saved_brush_says_so() {
        let root = crate::brush_library::import::tests::tmp("picker-broken");
        std::fs::create_dir_all(root.join("Bad")).unwrap();
        std::fs::write(root.join("Bad").join("Bad.brush.ron"), "(radius: oops").unwrap();
        let lib = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        let e = lib.entry("user/Bad").expect("listed");
        assert!(matches!(e.status, crate::brush_library::Status::Refused(_)), "{:?}", e.status);
        std::fs::remove_dir_all(&root).ok();
    }

    /// A brush of the user's own deletes from the picker on a right-click,
    /// once confirmed: its folder goes, and the brush in hand that painted
    /// with it stops naming it. Keep leaves one alone.
    #[test]
    fn a_brush_deletes_from_the_picker_once_confirmed() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("picker-delete");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        let full = image::GrayImage::from_pixel(20, 20, image::Luma([255]));
        let tip = state.brush_library.add_tip("dot", &full).unwrap();
        let dot = state.brush_library.new_brush("Dot", &tip).unwrap();
        let blob = state.brush_library.new_brush("Blob", &tip).unwrap();
        settle_library(&mut state);
        crate::ui::brush_picker::pick(&mut state, &dot);
        assert_eq!(state.brush.krita_id.as_deref(), Some(dot.as_str()));

        let right_click = |ctx: &egui::Context, state: &mut AppState, label: &str| {
            let at = text_at(ctx, state, label).unwrap_or_else(|| panic!("no `{label}` drawn"));
            let press = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Secondary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            run(ctx, state, vec![egui::Event::PointerMoved(at), press(true)]);
            run(ctx, state, vec![press(false)]);
            run(ctx, state, vec![]);
        };
        let delete = theme::icon_text(ic::TRASH, "Delete brush…");

        // Asked, then kept.
        state.brush_search = "blob".into();
        right_click(&ctx, &mut state, "Blob");
        click_text(&ctx, &mut state, &delete);
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Delete \"Blob\" for good?"), "{t:?}");
        click_text(&ctx, &mut state, "Keep");
        assert!(state.brush_library.entry(&blob).is_some());
        assert!(!run(&ctx, &mut state, vec![]).iter().any(|s| s.starts_with("Delete \"")));

        // Asked, then deleted: the brush in hand lets go of it.
        state.brush_search = "dot".into();
        right_click(&ctx, &mut state, "Dot");
        click_text(&ctx, &mut state, &delete);
        click_text(&ctx, &mut state, "Delete");
        assert!(state.brush_library.entry(&dot).is_none());
        assert!(!root.join("Dot").exists());
        assert_eq!(state.brush.krita_id, None, "it paints the built-in Pencil-5 now");
        assert!(state.brush_library.entry(&blob).is_some());

        // The app's own offer no Delete.
        state.brush_search = "tilted".into();
        right_click(&ctx, &mut state, "Pencil-5 Tilted");
        assert!(text_at(&ctx, &mut state, &delete).is_none());
        std::fs::remove_dir_all(&root).ok();
    }

    /// My tips, under the tip list's "+": the user's tips by name, and
    /// Delete all, asked first, after which none are left and the brush made
    /// from one still paints.
    #[test]
    fn my_tips_list_and_delete_all_from_the_editor() {
        let (ctx, mut state) = picker_state();
        let root = crate::brush_library::import::tests::tmp("my-tips");
        state.brush_library = crate::brush_library::BrushLibrary::new(Some(root.clone()));
        let ink = image::GrayImage::from_pixel(12, 12, image::Luma([255]));
        let tip = state.brush_library.add_tip("Selection", &ink).unwrap();
        state.brush_library.add_tip("Smudge", &ink).unwrap();
        let id = state.brush_library.new_brush("Owl", &tip).unwrap();
        settle_library(&mut state);
        crate::ui::brush_picker::pick(&mut state, &id);
        state.brush_search = "nothing matches this".into();
        run(&ctx, &mut state, vec![]);
        grow_brush_settings(&ctx, &mut state);

        click_text(&ctx, &mut state, ic::PLUS);
        click_text(&ctx, &mut state, "My tips (2)");
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Selection") && t.iter().any(|s| s == "Smudge"), "{t:?}");
        click_text(&ctx, &mut state, &theme::icon_text(ic::TRASH, "Delete all my tips…"));
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Delete all 2 for good?"), "{t:?}");
        click_text(&ctx, &mut state, "Delete");
        assert!(state.brush_library.user_tip_files().is_empty());
        assert_eq!(state.brush.krita_id.as_deref(), Some(id.as_str()));
        assert!(!state.krita_brush().wash, "the brush still builds from its own copy");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn the_brush_picker_searches_by_name() {
        let (ctx, mut state) = picker_state();
        state.brush_search = "tilted".into();
        let t = run(&ctx, &mut state, vec![]);
        assert!(t.iter().any(|s| s == "Pencil-5 Tilted"), "{t:?}");
        assert!(t.iter().any(|s| s == "Tilted"), "the app's own matches too");
        assert!(!t.iter().any(|s| s == "Eraser Circle"), "{t:?}");
    }

    /// A shipped wash preset, picked in the picker, paints through the
    /// canvas as one undoable stroke.
    #[test]
    fn a_picked_krita_preset_paints_through_the_canvas() {
        let (ctx, mut state) = picker_state();
        state.brush_search = "basic-2".into();
        click_text(&ctx, &mut state, "Basic-2 Opacity");
        assert!(state.krita_brush().wash);
        state.show_brush_settings = false;
        run(&ctx, &mut state, vec![]);
        let id = state.project.ensure_active_cell();
        let from = Xform::new(&state, SCREEN).doc_to_screen(300.0, 300.0);
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=30 {
            run(&ctx, &mut state, vec![egui::Event::PointerMoved(from + vec2(i as f32 * 6.0, 0.0))]);
        }
        run(&ctx, &mut state, vec![button(from + vec2(180.0, 0.0), false)]);
        run(&ctx, &mut state, vec![]);
        let c = state.project.cell(id).unwrap();
        let painted = c.pixels().chunks(4).filter(|p| p[3] > 0).count();
        assert!(painted > 500, "painted {painted} pixels");
        assert_eq!(state.history.undo_len(), 1);
    }

    /// A brush whose library preset has gone falls back to the built-in
    /// one rather than failing.
    #[test]
    fn a_missing_library_preset_falls_back() {
        let mut state = AppState::for_test();
        state.brush = BrushSettings::pencil5_krita();
        state.brush.krita_id = Some("user/gone".into());
        assert_eq!(state.krita_brush().diameter(), crate::tools::krita::KritaPreset::Pencil5Tilted.brush().diameter());
    }

    /// Every closed outline one frame drew.
    fn closed_paths(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<Vec<Pos2>> {
        fn walk(shape: &egui::Shape, out: &mut Vec<Vec<Pos2>>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Path(p) if p.closed => out.push(p.points.clone()),
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// Over the canvas a Krita brush shows its tip's outline — a thin
    /// rectangle round the pointer — instead of the round brush ring.
    #[test]
    fn the_krita_pencil_cursor_is_its_tip_outline() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolPencil);
        state.brush = BrushSettings::pencil5_krita();
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        closed_paths(&ctx, &mut state, vec![]);
        let at = Xform::new(&state, SCREEN).doc_to_screen(300.0, 300.0);
        let paths = closed_paths(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
        // The canvas frame is a closed rectangle too; the outline is the one
        // round the pointer.
        let around = |r: &&Vec<Pos2>| {
            let mid = (r[0].to_vec2() + r[2].to_vec2()) / 2.0;
            (mid - at.to_vec2()).length() < 3.0
        };
        let rects: Vec<_> = paths.iter().filter(|p| p.len() == 4).filter(around).collect();
        assert!(!rects.is_empty(), "no outline round the pointer among {paths:?}");
        for r in rects {
            let (a, b) = ((r[1] - r[0]).length(), (r[2] - r[1]).length());
            assert!(a.max(b) > 3.0 * a.min(b), "a thin bar: {a} x {b}");
        }
    }
}

#[cfg(test)]
mod color_panel_layout_tests {
    use super::*;
    use egui::{pos2, Pos2};

    /// One frame of the whole app on a 1080p screen.
    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1920.0, 1080.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| draw(state, ctx)).shapes
    }

    /// The colour wheel's width, from its mesh.
    fn wheel_side(shapes: &[egui::epaint::ClippedShape]) -> f32 {
        use color_wheel::{RINGS, SEGMENTS};
        shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Mesh(m) if m.vertices.len() == 1 + RINGS * SEGMENTS => {
                    let (lo, hi) = m.vertices.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(v.pos.x), hi.max(v.pos.x)));
                    Some(hi - lo + 2.0)
                }
                _ => None,
            })
            .expect("a wheel")
    }

    /// Press at `from`, move by `by` over several frames, let go.
    fn drag(ctx: &egui::Context, state: &mut AppState, from: Pos2, by: egui::Vec2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(from)]);
        frame(ctx, state, vec![button(from, true)]);
        for i in 1..=10 {
            frame(ctx, state, vec![egui::Event::PointerMoved(from + by * (i as f32 / 10.0))]);
        }
        frame(ctx, state, vec![button(from + by, false)]);
        for _ in 0..3 {
            frame(ctx, state, vec![]);
        }
    }

    /// The wheel opens at the size it always did, and takes the panel's
    /// height from there: taller grows it until the width stops it, shorter
    /// shrinks it, and a wider panel leaves it alone. Round throughout, and
    /// the panel never grows by itself.
    #[test]
    fn the_wheel_follows_the_brush_panel_s_height() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        let mut state = AppState::for_test();
        let mut shapes = Vec::new();
        for _ in 0..5 {
            shapes = frame(&ctx, &mut state, vec![]);
        }
        let id = egui::Id::new(panel_key(PanelId::Brush));
        let rect = |ctx: &egui::Context| egui::AreaState::load(ctx, id).expect("laid out").rect();
        let near = |a: f32, b: f32| (a - b).abs() <= 1.0;
        let opened = rect(&ctx);
        let open_side = wheel_side(&shapes);
        assert!(near(open_side, 159.0), "opens as it did: {open_side}, the panel {}", opened.height());

        // 40 shorter: the wheel gives up what the panel did.
        drag(&ctx, &mut state, pos2(opened.center().x, opened.bottom() - 1.0), egui::vec2(0.0, -40.0));
        let shapes = frame(&ctx, &mut state, vec![]);
        let short = rect(&ctx);
        assert!(near(short.height(), opened.height() - 40.0), "{opened:?} → {short:?}");
        let short_side = wheel_side(&shapes);
        let lost = opened.height() - short.height();
        assert!((short_side - (open_side - lost)).abs() <= 1.0, "{open_side} - {lost} → {short_side}");

        // 100 taller: the wheel grows until the width stops it, and the
        // panel stops there too, with no empty space under it.
        drag(&ctx, &mut state, pos2(short.center().x, short.bottom() - 1.0), egui::vec2(0.0, 100.0));
        let shapes = frame(&ctx, &mut state, vec![]);
        let tall = rect(&ctx);
        let across = 200.0 - color_wheel::BAR_W - color_wheel::LANE_W - ctx.style().spacing.item_spacing.x;
        assert!(near(wheel_side(&shapes), across), "{}", wheel_side(&shapes));
        assert!((tall.height() - (short.height() + across - short_side)).abs() <= 1.5, "{short:?} → {tall:?}");

        // Wider: no taller, and the wheel as it was, the height being what
        // holds it now. Then taller again, into the new width.
        drag(&ctx, &mut state, pos2(tall.right() - 1.0, tall.center().y), egui::vec2(60.0, 0.0));
        let shapes = frame(&ctx, &mut state, vec![]);
        let wide = rect(&ctx);
        assert!(near(wide.height(), tall.height()) && near(wide.width(), tall.width() + 60.0), "{tall:?} → {wide:?}");
        assert!(near(wheel_side(&shapes), across), "{}", wheel_side(&shapes));
        drag(&ctx, &mut state, pos2(wide.center().x, wide.bottom() - 1.0), egui::vec2(0.0, 30.0));
        let shapes = frame(&ctx, &mut state, vec![]);
        let wide = rect(&ctx);
        assert!(near(wheel_side(&shapes), across + 30.0), "{}", wheel_side(&shapes));
        for _ in 0..5 {
            frame(&ctx, &mut state, vec![]);
        }
        assert_eq!(rect(&ctx), wide, "at rest it stays put");
    }

    /// Where the square filled with `rgb` and `side` across is drawn.
    fn square(shapes: &[egui::epaint::ClippedShape], rgb: [u8; 3], side: f32) -> Option<Pos2> {
        let fill = Color32::from_rgb(rgb[0], rgb[1], rgb[2]);
        shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Rect(r) if r.fill == fill && (r.rect.width() - side).abs() < 0.1 => Some(r.rect.center()),
            _ => None,
        })
    }

    /// Where the Brush panel draws `text`.
    fn text_in_brush(ctx: &egui::Context, shapes: &[egui::epaint::ClippedShape], text: &str) -> Option<Pos2> {
        let panel = egui::AreaState::load(ctx, egui::Id::new(panel_key(PanelId::Brush)))?.rect();
        shapes.iter().find_map(|c| match &c.shape {
            egui::Shape::Text(t) if t.galley.text() == text && panel.contains(t.pos) => {
                Some(t.pos + t.galley.size() / 2.0)
            }
            _ => None,
        })
    }

    fn press(ctx: &egui::Context, state: &mut AppState, at: Pos2, button: egui::PointerButton) {
        // Two moves: a pointer that has never moved counts as long at rest,
        // and the tooltip comes up at once and takes the press.
        for d in [1.0, 0.0] {
            frame(ctx, state, vec![egui::Event::PointerMoved(at + egui::vec2(d, 0.0))]);
        }
        for pressed in [true, false] {
            let e = egui::Event::PointerButton { pos: at, button, pressed, modifiers: egui::Modifiers::NONE };
            frame(ctx, state, vec![e]);
        }
    }

    /// A right-click takes a pinned swatch off the strip at once, and pins a
    /// recent colour: no menu either way.
    #[test]
    fn a_right_click_unpins_a_swatch_and_pins_a_recent_colour() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        let mut state = AppState::for_test();
        let (a, b, recent) = ([11, 22, 33], [44, 55, 66], [77, 88, 99]);
        state.palette = vec![a, b];
        state.recent_colors = vec![recent];
        for _ in 0..4 {
            frame(&ctx, &mut state, vec![]);
        }
        let shapes = frame(&ctx, &mut state, vec![]);
        press(&ctx, &mut state, square(&shapes, a, 16.0).expect("a swatch"), egui::PointerButton::Secondary);
        assert_eq!(state.palette, [b], "gone on the click itself");
        let shapes = frame(&ctx, &mut state, vec![]);
        press(&ctx, &mut state, square(&shapes, recent, 14.0).expect("a recent colour"), egui::PointerButton::Secondary);
        assert_eq!(state.palette, [b, recent]);
        assert_eq!(state.recent_colors, [recent], "still recent");
    }

    /// The recent colours share the Brush settings button's row, to its
    /// left; the button is an icon that opens the settings, in the same
    /// place with no recent colours and with more than fit.
    #[test]
    fn recent_colours_sit_left_of_the_brush_settings_icon() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        let mut state = AppState::for_test();
        state.recent_colors.clear();
        for _ in 0..4 {
            frame(&ctx, &mut state, vec![]);
        }
        let id = egui::Id::new(panel_key(PanelId::Brush));
        let panel = |ctx: &egui::Context| egui::AreaState::load(ctx, id).expect("laid out").rect();
        let shapes = frame(&ctx, &mut state, vec![]);
        let empty = text_in_brush(&ctx, &shapes, ic::SLIDERS).expect("the settings icon");
        let before = panel(&ctx);

        state.recent_colors = (0..AppState::MAX_RECENT_COLORS as u8).map(|i| [i * 9, 3, 200]).collect();
        for _ in 0..4 {
            frame(&ctx, &mut state, vec![]);
        }
        let shapes = frame(&ctx, &mut state, vec![]);
        let icon = text_in_brush(&ctx, &shapes, ic::SLIDERS).expect("the settings icon");
        assert!((icon - empty).length() < 0.5, "{empty:?} → {icon:?}");
        assert_eq!(panel(&ctx), before, "the colours never push the panel wider or taller");
        let drawn: Vec<Pos2> = state.recent_colors.iter().filter_map(|&c| square(&shapes, c, 14.0)).collect();
        assert!(drawn.len() >= 6, "{} fit", drawn.len());
        for p in &drawn {
            assert!((p.y - icon.y).abs() < 1.0 && p.x < icon.x - 16.0, "{p:?} left of {icon:?}");
        }

        press(&ctx, &mut state, icon, egui::PointerButton::Primary);
        assert!(state.show_brush_settings);
    }

    /// The Brush panel, wheel and all, opens under Tools and clear of the
    /// Timeline on a 1080p screen, with no Color panel of its own.
    #[test]
    fn the_brush_panel_holds_the_wheel_and_fits_a_1080p_screen() {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        let mut state = AppState::for_test();
        // A few frames: windows settle their size after the first.
        for _ in 0..4 {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1920.0, 1080.0))),
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| draw(&mut state, ctx));
        }
        let rect = |id| {
            egui::AreaState::load(&ctx, egui::Id::new(panel_key(id)))
                .expect("panel laid out")
                .rect()
        };
        let (tools, brush) = (rect(PanelId::Tools), rect(PanelId::Brush));
        assert!(brush.top() >= tools.bottom(), "{tools:?} vs {brush:?}");
        assert!(brush.bottom() <= 1080.0, "{brush:?}");
        assert!(!brush.intersects(rect(PanelId::Timeline)), "{brush:?}");
        assert!(egui::AreaState::load(&ctx, egui::Id::new(panel_key(PanelId::Color))).is_none());
        assert!(!PanelId::ALL.contains(&PanelId::Color), "not in the Panels menu");
        // 200 points inside, and the frame: no row may push it wider.
        let frame = floating_frame().inner_margin.sum().x;
        assert!((brush.width() - (200.0 + frame)).abs() < 0.5, "{brush:?}");
    }
}

#[cfg(test)]
mod camera_panel_tests {
    use super::*;
    use egui::{pos2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(300.0, 1600.0));

    /// One frame of the Camera panel's contents on their own — clear of the
    /// other panels, which overlap it at their default spots — and where each
    /// piece of text was drawn.
    pub(super) fn frame(
        ctx: &egui::Context,
        state: &mut AppState,
        events: Vec<egui::Event>,
    ) -> Vec<(String, Pos2)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => {
                    out.push((t.galley.text().to_string(), t.pos + t.galley.rect.center().to_vec2()));
                }
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let full = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| camera_content(state, ui));
        });
        let mut out = Vec::new();
        for s in &full.shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// Click the button whose label ends in `label` (an icon may lead it).
    pub(super) fn click(ctx: &egui::Context, state: &mut AppState, label: &str) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let at = frame(ctx, state, vec![])
            .into_iter()
            .find(|(t, _)| t.ends_with(label))
            .unwrap_or_else(|| panic!("no `{label}` drawn"))
            .1;
        frame(ctx, state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(ctx, state, vec![button(at, false)]);
        frame(ctx, state, vec![]);
    }

    pub(super) fn setup() -> (egui::Context, AppState) {
        let mut state = AppState::for_test();
        state.load_project(crate::doc::project::Project::new(3840, 2160, 24.0), None);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut state, vec![]);
        (ctx, state)
    }

    #[test]
    fn the_panel_jumps_from_camera_key_to_camera_key() {
        let (ctx, mut state) = setup();
        state.project.ensure_frame_count(10);
        for f in [3, 7] {
            state.project.set_camera_key(f, crate::doc::camera::Camera::default());
        }
        click(&ctx, &mut state, ic::CARET_LINE_RIGHT);
        assert_eq!(state.project.current_frame, 3);
        click(&ctx, &mut state, ic::CARET_LINE_RIGHT);
        assert_eq!(state.project.current_frame, 7);
        click(&ctx, &mut state, ic::CARET_LINE_LEFT);
        assert_eq!(state.project.current_frame, 3);
        // Same through the shortcut actions, which start unbound.
        assert!(state.shortcuts.get(Action::CameraKeyNext).is_none());
        state.dispatch(Action::CameraKeyNext);
        assert_eq!(state.project.current_frame, 7);
        state.dispatch(Action::CameraKeyPrev);
        assert_eq!(state.project.current_frame, 3);
    }

    #[test]
    fn a_preset_gives_the_camera_a_frame_of_its_own() {
        let (ctx, mut state) = setup();
        assert_eq!(state.project.output_size(), (3840, 2160));
        click(&ctx, &mut state, "Full HD");
        assert_eq!(state.project.output_size(), (1920, 1080));
        assert!(
            frame(&ctx, &mut state, vec![]).iter().any(|(t, _)| t.ends_with("Resolution · 1920×1080")),
            "the header says what is set",
        );
        assert_eq!((state.project.width, state.project.height), (3840, 2160), "the canvas is as it was");
        assert!(state.project.camera.is_identity(), "and the camera has not moved");
    }

    #[test]
    fn portrait_stands_the_frame_on_end_and_presets_keep_it_so() {
        let (ctx, mut state) = setup();
        click(&ctx, &mut state, "Full HD");
        click(&ctx, &mut state, "Portrait");
        assert_eq!(state.project.output_size(), (1080, 1920));
        click(&ctx, &mut state, "HD 720p");
        assert_eq!(state.project.output_size(), (720, 1280));
        click(&ctx, &mut state, "Landscape");
        assert_eq!(state.project.output_size(), (1280, 720));
    }

    /// Looking through a camera with a frame of its own fills the view with
    /// that frame; with none, with the canvas, as it always has.
    #[test]
    fn looking_through_fits_the_camera_s_frame() {
        let (_, mut state) = setup();
        state.camera_look_through = true;
        let view = Rect::from_min_size(pos2(10.0, 20.0), egui::vec2(960.0, 540.0));
        let near = |a: Pos2, b: Pos2| (a - b).length() < 1e-2;

        let xf = Xform::new(&state, view);
        assert!(near(xf.doc_to_screen(0.0, 0.0), view.min));
        assert!(near(xf.doc_to_screen(3840.0, 2160.0), view.max));

        state.set_camera_size(Some((1920, 1080)));
        let xf = Xform::new(&state, view);
        assert!(near(xf.doc_to_screen(960.0, 540.0), view.min), "the frame's corner, mid-canvas");
        assert!(near(xf.doc_to_screen(2880.0, 1620.0), view.max));
    }

    /// A 1080p frame on the 4K canvas: fit and fill are both half, 1:1 is
    /// one, and only 1:1 leaves the camera where it stands.
    #[test]
    fn the_framing_buttons_frame_the_canvas() {
        let (ctx, mut state) = setup();
        // A square frame fit to the canvas shows past its edge, which Keep
        // inside canvas would push back in.
        state.project.camera_opts.keep_inside = false;
        state.set_camera_size(Some((1920, 1080)));
        state.project.camera.tx = 300.0;
        state.project.camera.zoom = 3.0;
        click(&ctx, &mut state, "Fit");
        let cam = state.project.camera;
        assert!((cam.zoom - 0.5).abs() < 1e-5 && cam.tx == 0.0, "{cam:?}");

        state.project.camera.tx = 300.0;
        click(&ctx, &mut state, "1:1");
        let cam = state.project.camera;
        assert_eq!((cam.zoom, cam.tx), (1.0, 300.0));

        click(&ctx, &mut state, "Centre");
        let cam = state.project.camera;
        assert_eq!((cam.zoom, cam.tx, cam.ty), (1.0, 0.0, 0.0));

        // A square frame fills by its height, and fits by its width.
        state.set_camera_size(Some((1080, 1080)));
        click(&ctx, &mut state, "Fill");
        assert!((state.project.camera.zoom - 0.5).abs() < 1e-5);
        click(&ctx, &mut state, "Fit");
        assert!((state.project.camera.zoom - 1080.0 / 3840.0).abs() < 1e-5);

        // Each is one step back.
        state.undo();
        assert!((state.project.camera.zoom - 0.5).abs() < 1e-5);
    }

    /// The size is the session's; the last one set is offered again.
    #[test]
    fn the_last_size_set_is_one_click_away_in_a_new_project() {
        let (ctx, mut state) = setup();
        assert!(!frame(&ctx, &mut state, vec![]).iter().any(|(t, _)| t.starts_with("Last:")));
        click(&ctx, &mut state, "Full HD");
        click(&ctx, &mut state, "Portrait");
        assert_eq!(state.last_camera_size, Some((1080, 1920)));
        assert!(
            !frame(&ctx, &mut state, vec![]).iter().any(|(t, _)| t.starts_with("Last:")),
            "not offered while it is the size in use",
        );

        state.load_project(crate::doc::project::Project::new(3840, 2160, 24.0), None);
        assert_eq!(state.project.camera_opts.size, None, "a project opens on its canvas");
        click(&ctx, &mut state, "Last: 1080×1920");
        assert_eq!(state.project.output_size(), (1080, 1920));
    }

    #[test]
    fn keep_inside_canvas_holds_the_panel_s_edits() {
        let (ctx, mut state) = setup();
        state.set_camera_size(Some((1920, 1080)));
        assert!(state.project.camera_opts.keep_inside, "on from the start");
        state.apply_camera_pan(5000.0, 0.0);
        assert_eq!(state.project.camera.tx, 960.0, "half the canvas less half the frame");
        state.apply_camera_zoom(0.01);
        assert!((state.project.camera.zoom - 0.5).abs() < 1e-5, "no further out than the canvas");
        assert_eq!(state.project.camera.tx, 0.0);

        click(&ctx, &mut state, "Keep inside canvas");
        assert!(!state.project.camera_opts.keep_inside);
        state.apply_camera_pan(5000.0, 0.0);
        assert!(state.project.camera.tx > 1000.0, "off, it goes past the edge");
    }

    #[test]
    fn the_panel_turns_the_free_camera_box_on_and_off() {
        let (ctx, mut state) = setup();
        click(&ctx, &mut state, "Free shape");
        assert!(state.camera_box_free);
        click(&ctx, &mut state, "Free shape");
        assert!(!state.camera_box_free);
    }

    /// Fourteen lines, all of them inside the frame, the thirds a third in.
    #[test]
    fn the_overlay_is_drawn_inside_the_frame() {
        let q = [pos2(100.0, 50.0), pos2(400.0, 50.0), pos2(400.0, 200.0), pos2(100.0, 200.0)];
        let lines = camera_overlay_lines(q);
        assert_eq!(lines.len(), 4 + 8 + 2);
        let frame = Rect::from_min_max(q[0], q[2]).expand(1e-3);
        assert!(lines.iter().flatten().all(|p| frame.contains(*p)));
        assert_eq!(lines[0], [pos2(200.0, 50.0), pos2(200.0, 200.0)]);
        // Title-safe: a tenth in from each edge.
        assert_eq!(lines[8][0], pos2(130.0, 65.0));
    }

    fn two_keys(state: &mut AppState) {
        state.project.ensure_frame_count(100);
        state.project.loop_end = 100;
        state.add_camera_key();
        state.project.goto(99);
        state.project.camera.tx = 500.0;
        state.add_camera_key();
        state.project.goto(0);
    }

    /// The Over loops section says what the setting will do — or why it
    /// will do nothing yet.
    #[test]
    fn the_loops_section_says_how_long_the_move_will_run() {
        let (ctx, mut state) = setup();
        let says = |ctx: &egui::Context, state: &mut AppState, what: &str| {
            frame(ctx, state, vec![]).iter().any(|(t, _)| t.contains(what))
        };
        assert!(!says(&ctx, &mut state, "More than 1"), "folded away until asked for");
        click(&ctx, &mut state, "Over loops");
        // The fold opens over a few frames.
        for _ in 0..30 {
            frame(&ctx, &mut state, vec![]);
        }
        assert!(says(&ctx, &mut state, "More than 1"));

        state.project.camera_opts.loops = 3;
        assert!(says(&ctx, &mut state, "Needs two camera keys"));
        assert!(says(&ctx, &mut state, "Over loops · 3×"), "the header says what is set");

        two_keys(&mut state);
        assert!(says(&ctx, &mut state, "plays once over 300 frames (12.5s)"));
        state.project.camera_opts.fill = Fill::PingPong;
        assert!(says(&ctx, &mut state, "plays once over 594 frames"));
    }

    #[test]
    fn the_smooth_path_tick_sets_the_session_option() {
        let (ctx, mut state) = setup();
        click(&ctx, &mut state, "Smooth path through keys");
        assert!(state.project.camera_opts.smooth);
        click(&ctx, &mut state, "Smooth path through keys");
        assert!(!state.project.camera_opts.smooth);
    }

    /// The export dialog counts a stretched move's frames, and hands its own
    /// ping-pong over to the camera's fill.
    #[test]
    fn the_export_dialog_counts_a_stretched_move() {
        let (ctx, mut state) = setup();
        two_keys(&mut state);
        open_export(&mut state, ExportKind::Mp4);
        let texts = |ctx: &egui::Context, state: &mut AppState| {
            fn walk(shape: &egui::Shape, out: &mut Vec<String>) {
                match shape {
                    egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                    egui::Shape::Text(t) => out.push(t.galley.text().to_string()),
                    _ => {}
                }
            }
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 900.0))),
                ..Default::default()
            };
            let mut out = Vec::new();
            for _ in 0..2 {
                out.clear();
                for s in &ctx.run(raw.clone(), |ctx| export_dialog(state, ctx)).shapes {
                    walk(&s.shape, &mut out);
                }
            }
            out
        };
        let t = texts(&ctx, &mut state);
        assert!(t.iter().any(|s| s == "100 frames - 4.2s at 24 fps"), "{t:?}");
        assert!(!t.iter().any(|s| s.contains("camera's move spans")));

        state.project.camera_opts.loops = 3;
        let t = texts(&ctx, &mut state);
        assert!(t.iter().any(|s| s == "300 frames - 12.5s at 24 fps"), "{t:?}");
        assert!(t.iter().any(|s| s.contains("The camera's move spans 3 loops (Loop)")), "{t:?}");
    }

    #[test]
    fn match_canvas_hands_the_frame_back() {
        let (ctx, mut state) = setup();
        click(&ctx, &mut state, "Match canvas");
        assert_eq!(state.project.camera_opts.size, None, "greyed out with nothing to hand back");
        click(&ctx, &mut state, "Full HD");
        click(&ctx, &mut state, "Match canvas");
        assert_eq!(state.project.camera_opts.size, None);
        assert_eq!(state.project.output_size(), (3840, 2160));
    }
}

#[cfg(test)]
mod camera_frame_drag_tests {
    use super::*;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 900.0));

    fn run(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| draw(state, ctx));
    }

    /// Press at `from`, drag by `by`, let go.
    fn drag(ctx: &egui::Context, state: &mut AppState, from: Pos2, by: Vec2) {
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(ctx, state, vec![egui::Event::PointerMoved(from), button(from, true)]);
        for i in 1..=10 {
            run(ctx, state, vec![egui::Event::PointerMoved(from + by * (i as f32 / 10.0))]);
        }
        run(ctx, state, vec![button(from + by, false)]);
        run(ctx, state, vec![]);
    }

    /// A 1280×720 canvas, nothing but the canvas on screen, a 640×360 camera
    /// frame in the middle of it and the pencil in hand.
    fn setup() -> (egui::Context, AppState, CellId) {
        let mut state = AppState::for_test();
        state.load_project(crate::doc::project::Project::new(1280, 720, 24.0), None);
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolPencil);
        state.set_camera_size(Some((640, 360)));
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        run(&ctx, &mut state, vec![]);
        run(&ctx, &mut state, vec![]);
        let id = state.project.ensure_active_cell();
        (ctx, state, id)
    }

    fn painted(state: &AppState, id: CellId) -> usize {
        state.project.cell(id).unwrap().pixels().chunks(4).filter(|p| p[3] > 0).count()
    }

    /// The pin for everything that isn't camera edit mode: with it off, a
    /// drag across the frame is a stroke, as it always was.
    #[test]
    fn with_camera_edit_off_a_drag_over_the_frame_draws() {
        let (ctx, mut state, id) = setup();
        let from = Xform::new(&state, state.canvas_rect).doc_to_screen(560.0, 360.0);
        drag(&ctx, &mut state, from, vec2(120.0, 0.0));
        assert!(painted(&state, id) > 50, "painted {}", painted(&state, id));
        assert!(state.project.camera.is_identity());
        assert_eq!(state.history.undo_len(), 1);
    }

    #[test]
    fn in_camera_edit_mode_a_drag_inside_the_frame_moves_the_camera_instead() {
        let (ctx, mut state, id) = setup();
        state.camera_edit = true;
        let xf = Xform::new(&state, state.canvas_rect);
        let from = xf.doc_to_screen(560.0, 360.0);
        let by = xf.doc_to_screen(680.0, 400.0) - from;
        drag(&ctx, &mut state, from, by);
        assert_eq!(painted(&state, id), 0, "nothing was drawn");
        let cam = state.project.camera;
        assert!((cam.tx - 120.0).abs() < 0.5 && (cam.ty - 40.0).abs() < 0.5, "{cam:?}");
        assert_eq!(state.history.undo_len(), 1, "one step for the drag");
        assert!(state.cam_drag.is_none());
    }

    #[test]
    fn in_camera_edit_mode_a_drag_clear_of_the_frame_still_draws() {
        let (ctx, mut state, id) = setup();
        state.camera_edit = true;
        let from = Xform::new(&state, state.canvas_rect).doc_to_screen(80.0, 80.0);
        drag(&ctx, &mut state, from, vec2(60.0, 0.0));
        assert!(painted(&state, id) > 20, "painted {}", painted(&state, id));
        assert!(state.project.camera.is_identity());
    }

    /// The frame (TL, BR) of the camera keyed on `frame`, in the document.
    fn keyed_box(state: &AppState, frame: usize) -> ((f32, f32), (f32, f32)) {
        let cam = state.project.camera_keys.iter().find(|k| k.frame == frame).unwrap().camera;
        let t = cam.as_frame_transform();
        let at = |u, v| t.cell_to_doc(u, v, 640.0, 360.0, 1280.0, 720.0);
        (at(0.0, 0.0), at(640.0, 360.0))
    }

    fn near(a: (f32, f32), b: (f32, f32)) -> bool {
        (a.0 - b.0).abs() < 1.0 && (a.1 - b.1).abs() < 1.0
    }

    /// The whole ask: an untouched camera, a box drawn on frame 12 inside
    /// its frame. The old camera is keyed on frame 0, the box on 12, both
    /// easing, in one undo step, and nothing is painted.
    #[test]
    fn a_box_drawn_inside_the_frame_keys_the_camera_into_it() {
        let (ctx, mut state, id) = setup();
        state.dispatch(Action::CameraBoxToggle);
        assert!(state.camera_box);
        state.project.ensure_frame_count(48);
        state.project.goto(12);
        run(&ctx, &mut state, vec![]);
        let before = state.project.camera;
        let xf = Xform::new(&state, state.canvas_rect);
        let from = xf.doc_to_screen(600.0, 320.0);
        let by = xf.doc_to_screen(760.0, 360.0) - from;
        drag(&ctx, &mut state, from, by);

        assert_eq!(painted(&state, id), 0, "nothing was drawn");
        let keys: Vec<usize> = state.project.camera_keys.iter().map(|k| k.frame).collect();
        assert_eq!(keys, vec![0, 12]);
        assert!(state.project.camera_keys.iter().all(|k| k.ease == Ease::Both));
        assert_eq!(state.project.camera_keys[0].camera, before);
        let (tl, br) = keyed_box(&state, 12);
        assert!(near(tl, (600.0, 320.0)) && near(br, (760.0, 410.0)), "{tl:?} {br:?}");
        assert_eq!(state.project.camera, state.project.camera_keys[1].camera);
        assert_eq!(state.history.undo_len(), 1, "one step for the box");
        assert!(state.cam_box.is_none());

        // Halfway there, the camera is on its way between the two.
        let mid = state.project.resolve_camera(6);
        assert!(mid.zoom > before.zoom && mid.zoom < state.project.camera.zoom, "{mid:?}");

        state.undo();
        assert!(state.project.camera_keys.is_empty());
        assert_eq!(state.project.camera, before);
    }

    /// On a frame that has a key, a box replaces it and keeps its ease;
    /// on one that has none, it adds just the one key.
    #[test]
    fn a_box_over_a_key_replaces_it() {
        let (ctx, mut state, _) = setup();
        state.project.ensure_frame_count(48);
        state.project.goto(12);
        state.add_camera_key();
        state.set_camera_key_ease(Ease::In);
        state.set_camera_box(true);
        let xf = Xform::new(&state, state.canvas_rect);
        let from = xf.doc_to_screen(400.0, 200.0);
        drag(&ctx, &mut state, from, xf.doc_to_screen(560.0, 290.0) - from);
        assert_eq!(state.project.camera_keys.len(), 1);
        assert_eq!(state.project.camera_keys[0].ease, Ease::In);
        let (tl, br) = keyed_box(&state, 12);
        assert!(near(tl, (400.0, 200.0)) && near(br, (560.0, 290.0)), "{tl:?} {br:?}");

        state.project.goto(30);
        run(&ctx, &mut state, vec![]);
        assert_eq!(state.camera_ghost(), Some(state.project.camera_keys[0].camera));
        let xf = Xform::new(&state, state.canvas_rect);
        let from = xf.doc_to_screen(700.0, 400.0);
        drag(&ctx, &mut state, from, xf.doc_to_screen(860.0, 490.0) - from);
        let keys: Vec<usize> = state.project.camera_keys.iter().map(|k| k.frame).collect();
        assert_eq!(keys, vec![12, 30], "no frame-0 key once there are keys");
        assert_eq!(state.project.camera_keys[1].ease, Ease::Both);
    }

    /// With Free shape, the box dragged on the canvas becomes the camera's
    /// size, whatever its shape.
    #[test]
    fn a_free_box_drawn_on_the_canvas_sizes_the_camera() {
        let (ctx, mut state, _) = setup();
        state.set_camera_box(true);
        state.camera_box_free = true;
        let xf = Xform::new(&state, state.canvas_rect);
        let from = xf.doc_to_screen(200.0, 100.0);
        drag(&ctx, &mut state, from, xf.doc_to_screen(600.0, 400.0) - from);
        let (w, h) = state.project.output_size();
        assert!((w as f32 - 400.0).abs() <= 2.0 && (h as f32 - 300.0).abs() <= 2.0, "{w}×{h}");
        assert_eq!(state.project.camera_keys.len(), 1);
    }

    /// A tap centres the camera where it lands, the size it was; a drag
    /// brought back to where it began keys nothing.
    #[test]
    fn a_tap_centres_and_a_box_brought_back_does_nothing() {
        let (ctx, mut state, id) = setup();
        // Centred near the corner, the frame hangs off the canvas.
        state.project.camera_opts.keep_inside = false;
        state.set_camera_box(true);
        let xf = Xform::new(&state, state.canvas_rect);
        let at = xf.doc_to_screen(300.0, 250.0);
        drag(&ctx, &mut state, at, vec2(0.0, 0.0));
        let cam = state.project.camera;
        assert!(near((cam.tx, cam.ty), (300.0 - 640.0, 250.0 - 360.0)), "{cam:?}");
        assert!((cam.zoom - 1.0).abs() < 1e-6);
        assert_eq!(state.project.camera_keys.len(), 1);
        assert_eq!(state.history.undo_len(), 1);

        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(at), button(at, true)]);
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(at + vec2(80.0, 40.0))]);
        assert!(state.camera_box_camera().is_some(), "a box is showing");
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
        assert!(state.camera_box_camera().is_none(), "brought back to nothing");
        run(&ctx, &mut state, vec![button(at, false)]);
        run(&ctx, &mut state, vec![]);
        assert_eq!(state.project.camera, cam);
        assert_eq!(state.history.undo_len(), 1, "no second step");
        assert_eq!(painted(&state, id), 0);
    }

    /// Closed four-cornered paths (frames) and line segments painted on one
    /// frame of the app.
    fn tally(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> (usize, usize) {
        fn walk(shape: &egui::Shape, out: &mut (usize, usize)) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Path(p) if p.closed && p.points.len() == 4 => out.0 += 1,
                egui::Shape::LineSegment { .. } => out.1 += 1,
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut out = (0, 0);
        for s in &ctx.run(raw, |ctx| draw(state, ctx)).shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// The mode shows the frame the camera comes from, dashed, and while a
    /// box is being dragged out, the box.
    #[test]
    fn the_ghost_and_the_box_are_drawn() {
        let (ctx, mut state, _) = setup();
        state.project.ensure_frame_count(48);
        state.project.goto(12);
        state.add_camera_key();
        state.project.goto(30);
        let (frames, segments) = tally(&ctx, &mut state, vec![]);
        state.set_camera_box(true);
        let (frames_on, segments_on) = tally(&ctx, &mut state, vec![]);
        assert_eq!(frames_on, frames);
        assert!(segments_on > segments + 8, "dashed: {segments} -> {segments_on}");

        let xf = Xform::new(&state, state.canvas_rect);
        let at = xf.doc_to_screen(300.0, 250.0);
        let press = egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed: true,
            modifiers: egui::Modifiers::NONE,
        };
        tally(&ctx, &mut state, vec![egui::Event::PointerMoved(at), press]);
        tally(&ctx, &mut state, vec![egui::Event::PointerMoved(at + vec2(90.0, 30.0))]);
        assert!(state.camera_box_camera().is_some(), "{:?}", state.cam_box);
        // Overlays are painted under the canvas's input, so a step of the
        // drag shows on the next frame.
        let (frames_drag, _) = tally(&ctx, &mut state, vec![]);
        assert_eq!(frames_drag, frames + 2, "the box, two-tone");
    }

    /// The two modes that claim the plain drag put each other out.
    #[test]
    fn draw_camera_and_camera_edit_put_each_other_out() {
        let (_, mut state, _) = setup();
        state.dispatch(Action::CameraEditToggle);
        state.dispatch(Action::CameraBoxToggle);
        assert!(state.camera_box && !state.camera_edit);
        state.dispatch(Action::CameraEditToggle);
        assert!(state.camera_edit && !state.camera_box);
    }

    /// While playing, a press in Draw camera mode neither boxes nor paints.
    #[test]
    fn while_playing_a_press_in_draw_camera_mode_does_nothing() {
        let (ctx, mut state, id) = setup();
        state.set_camera_box(true);
        state.playback.playing = true;
        let from = Xform::new(&state, state.canvas_rect).doc_to_screen(560.0, 360.0);
        drag(&ctx, &mut state, from, vec2(120.0, 40.0));
        state.playback.playing = false;
        assert_eq!(painted(&state, id), 0);
        assert!(state.project.camera_keys.is_empty());
        assert!(state.project.camera.is_identity());
    }
}

/// Single windows through the real egui window, with the app's theme, at
/// widths their content has to keep up with.
#[cfg(test)]
mod window_layout_tests {
    use super::*;
    use egui::{pos2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1400.0, 900.0));

    type Shapes = Vec<egui::epaint::ClippedShape>;

    fn setup() -> (egui::Context, AppState) {
        let mut state = AppState::for_test();
        state.load_project(crate::doc::project::Project::new(1920, 1080, 24.0), None);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        (ctx, state)
    }

    fn run(ctx: &egui::Context, events: Vec<egui::Event>, show: &mut dyn FnMut(&egui::Context)) -> Shapes {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| show(ctx)).shapes
    }

    fn settle(ctx: &egui::Context, show: &mut dyn FnMut(&egui::Context)) -> Shapes {
        let mut shapes = Vec::new();
        for _ in 0..4 {
            shapes = run(ctx, vec![], show);
        }
        shapes
    }

    fn window(ctx: &egui::Context, id: egui::Id) -> Rect {
        egui::AreaState::load(ctx, id).expect("window laid out").rect()
    }

    /// Drag a window's right edge to `x`, over several frames.
    fn drag_right_edge(ctx: &egui::Context, id: egui::Id, x: f32, show: &mut dyn FnMut(&egui::Context)) {
        let r = window(ctx, id);
        let from = pos2(r.max.x - 1.0, r.center().y);
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(ctx, vec![egui::Event::PointerMoved(from)], show);
        run(ctx, vec![button(from, true)], show);
        for i in 1..=12 {
            let p = pos2(from.x + (x - from.x) * (i as f32 / 12.0), from.y);
            run(ctx, vec![egui::Event::PointerMoved(p)], show);
        }
        run(ctx, vec![button(pos2(x, from.y), false)], show);
        settle(ctx, show);
    }

    /// Every piece of text drawn, with its bounds.
    fn texts(shapes: &Shapes) -> Vec<(String, Rect)> {
        fn walk(shape: &egui::Shape, out: &mut Vec<(String, Rect)>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
                egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.visual_bounding_rect())),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            walk(&s.shape, &mut out);
        }
        out
    }

    /// Every filled rectangle of colour `fill`.
    fn fills(shapes: &Shapes, fill: Color32) -> Vec<Rect> {
        fn walk(shape: &egui::Shape, fill: Color32, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, fill, out)),
                egui::Shape::Rect(r) if r.fill == fill => out.push(r.rect),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            walk(&s.shape, fill, &mut out);
        }
        out
    }

    #[test]
    fn a_narrowed_timeline_keeps_its_frame_counter_off_the_buttons() {
        let (ctx, mut state) = setup();
        let id = egui::Id::new(panel_key(PanelId::Timeline));
        let mut show =
            |ctx: &egui::Context| panel_window(&mut state, ctx, PanelId::Timeline, [20.0, 300.0], 640.0, true, None, None);
        settle(&ctx, &mut show);
        let left = window(&ctx, id).min.x;
        drag_right_edge(&ctx, id, left + 300.0, &mut show);
        let shapes = settle(&ctx, &mut show);
        let t = texts(&shapes);
        let at = |s: &str| t.iter().find(|(x, _)| x == s).unwrap_or_else(|| panic!("no {s:?} drawn")).1;
        let last_button = at(ic::MINUS);
        let clock = at(ic::CLOCK);
        assert!(clock.min.x > last_button.max.x, "counter {clock:?} over the buttons {last_button:?}");
        assert!(window(&ctx, id).width() > 300.0, "the panel stopped at the toolbar");
    }

    #[test]
    fn a_layer_row_spans_a_widened_layers_panel() {
        let (ctx, mut state) = setup();
        let id = egui::Id::new(panel_key(PanelId::Layers));
        let mut show =
            |ctx: &egui::Context| panel_window(&mut state, ctx, PanelId::Layers, [20.0, 20.0], 252.0, true, None, None);
        settle(&ctx, &mut show);
        let left = window(&ctx, id).min.x;
        drag_right_edge(&ctx, id, left + 420.0, &mut show);
        let shapes = settle(&ctx, &mut show);
        let panel = window(&ctx, id);
        // The selected row, not a slider's fill, which shares its colour.
        let rows = fills(&shapes, theme::accent_dim());
        let row = rows.iter().find(|r| r.height() > 10.0).expect("the selected row is filled");
        assert!(row.max.x > panel.max.x - 14.0, "row {row:?} stops short of {panel:?}");
        assert!((panel.width() - 420.0).abs() < 2.0, "{panel:?}");
    }

    #[test]
    fn x_sheet_stripes_reach_the_panel_edge() {
        let (ctx, mut state) = setup();
        for _ in 0..6 {
            state.project.add_frame();
        }
        let id = egui::Id::new(panel_key(PanelId::Xsheet));
        let mut show =
            |ctx: &egui::Context| panel_window(&mut state, ctx, PanelId::Xsheet, [20.0, 20.0], 252.0, true, None, None);
        settle(&ctx, &mut show);
        let left = window(&ctx, id).min.x;
        drag_right_edge(&ctx, id, left + 400.0, &mut show);
        let shapes = settle(&ctx, &mut show);
        let panel = window(&ctx, id);
        let stripes = fills(&shapes, ctx.style().visuals.faint_bg_color);
        assert!(stripes.len() >= 3, "{} stripes", stripes.len());
        for s in &stripes {
            assert!(s.max.x > panel.max.x - 14.0, "stripe {s:?} stops short of {panel:?}");
        }
    }

    #[test]
    fn dragging_settings_sideways_keeps_its_height() {
        let (ctx, mut state) = setup();
        state.show_settings = true;
        state.settings_tab = crate::app::SettingsTab::Keys;
        let id = egui::Id::new("window_settings");
        let mut show = |ctx: &egui::Context| settings_window(&mut state, ctx);
        settle(&ctx, &mut show);
        let before = window(&ctx, id);
        drag_right_edge(&ctx, id, before.max.x + 80.0, &mut show);
        let wide = window(&ctx, id);
        assert!((wide.width() - (before.width() + 80.0)).abs() < 2.0, "{before:?} → {wide:?}");
        assert!((wide.height() - before.height()).abs() < 1.0, "{before:?} → {wide:?}");
        // Back again: it opens at its content's narrowest, so this is as far
        // as it goes.
        drag_right_edge(&ctx, id, before.max.x, &mut show);
        let back = window(&ctx, id);
        assert!((back.width() - before.width()).abs() < 2.0, "{before:?} → {back:?}");
        assert!((back.height() - before.height()).abs() < 1.0, "{before:?} → {back:?}");
    }

    /// The middle of the panel header's close ×, at the right of its bar.
    fn close_x(shapes: &Shapes, win: Rect) -> Pos2 {
        texts(shapes)
            .into_iter()
            .filter(|(t, r)| t == ic::X && win.contains(r.center()) && r.center().y < win.min.y + 36.0)
            .map(|(_, r)| r.center())
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .expect("a close × in the title bar")
    }

    /// The header's tab sits in the middle of its bar, folded or open:
    /// folded, egui makes the window a widget-tall row, taller than the
    /// title, and the bar has to fill all of it.
    #[test]
    fn a_panel_header_sits_in_the_middle_of_its_bar() {
        for open in [false, true] {
            let (ctx, mut state) = setup();
            let id = egui::Id::new(panel_key(PanelId::Camera));
            let mut show =
                |ctx: &egui::Context| panel_window(&mut state, ctx, PanelId::Camera, [20.0, 20.0], 252.0, open, None, None);
            let shapes = settle(&ctx, &mut show);
            let win = window(&ctx, id);
            let label = texts(&shapes).into_iter().find(|(t, _)| t == "Camera").expect("the tab's title").1;
            let close = texts(&shapes).into_iter().find(|(t, _)| t == ic::X).expect("the close cross").1;
            let bar = if open {
                floating_frame().inner_margin.sum().y + title_budget(&ctx, &theme::icon_text(ic::VIDEO_CAMERA, "Camera"))
            } else {
                win.height()
            };
            let mid = win.top() + bar / 2.0;
            assert!((label.center().y - mid).abs() < 1.5, "open {open}: title {label:?} in {win:?}, bar {bar}");
            assert!((close.center().y - mid).abs() < 1.5, "open {open}: close {close:?} in {win:?}, bar {bar}");
        }
    }

    #[test]
    fn a_panel_closes_from_its_title_bar_and_the_reset_brings_it_back_fresh() {
        let (ctx, mut state) = setup();
        state.show_panels = true;
        let titled = |shapes: &Shapes| texts(shapes).iter().any(|(t, _)| t.ends_with(" Layers"));
        let shapes = settle(&ctx, &mut |ctx| draw(&mut state, ctx));
        assert!(titled(&shapes));
        let area = panel_area(&state, PanelId::Layers);
        let at = close_x(&shapes, window(&ctx, area));
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        run(&ctx, vec![egui::Event::PointerMoved(at), button(true)], &mut |ctx| draw(&mut state, ctx));
        run(&ctx, vec![button(false)], &mut |ctx| draw(&mut state, ctx));
        assert!(!state.panel_shown(PanelId::Layers), "the × hides it");
        let shapes = settle(&ctx, &mut |ctx| draw(&mut state, ctx));
        assert!(!titled(&shapes), "and nothing of it is drawn");

        state.reset_panel_layout();
        assert!(state.panel_shown(PanelId::Layers));
        assert_ne!(panel_area(&state, PanelId::Layers), area, "a fresh window, at its first spot");
        let shapes = settle(&ctx, &mut |ctx| draw(&mut state, ctx));
        assert!(titled(&shapes));
        assert!(egui::AreaState::load(&ctx, panel_area(&state, PanelId::Layers)).is_some());
    }

    #[test]
    fn picking_a_scheme_in_settings_restyles_the_app() {
        use crate::ui::theme::Palette;
        let (ctx, mut state) = setup();
        state.show_settings = true;
        state.settings_tab = crate::app::SettingsTab::Appearance;
        let mut show = |state: &mut AppState, events| run(&ctx, events, &mut |ctx| settings_window(state, ctx));
        let card = |shapes: &Shapes, name: &str| {
            let label = texts(shapes)
                .into_iter()
                .find(|(t, _)| t == name)
                .unwrap_or_else(|| panic!("no {name} card"))
                .1;
            // The card sits right above its name.
            label.center() - egui::vec2(0.0, 27.0)
        };
        let click = |state: &mut AppState, show: &mut dyn FnMut(&mut AppState, Vec<egui::Event>) -> Shapes, at| {
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            show(state, vec![egui::Event::PointerMoved(at), button(true)]);
            show(state, vec![button(false)]);
            show(state, vec![])
        };
        let mut shapes = Shapes::new();
        for _ in 0..3 {
            shapes = show(&mut state, vec![]);
        }
        assert!(!texts(&shapes).iter().any(|(t, _)| t == "Buttons and fields"), "no pickers off Custom");
        let at = card(&shapes, "Paper");
        let shapes = click(&mut state, &mut show, at);
        assert_eq!(state.color_scheme, Scheme::Paper);
        assert_eq!(ctx.style().visuals.window_fill, Palette::PAPER.bg_panel);
        assert_eq!(theme::text(), Palette::PAPER.text);

        let at = card(&shapes, "Custom");
        let shapes = click(&mut state, &mut show, at);
        assert_eq!(state.color_scheme, Scheme::Custom);
        assert!(texts(&shapes).iter().any(|(t, _)| t == "Buttons and fields"), "the five pickers");
        assert_eq!(ctx.style().visuals.window_fill, Palette::derive(state.custom_colors).bg_panel);
        assert!(
            !texts(&shapes).iter().any(|(t, _)| t.contains("hard to read")),
            "the Graphite five read fine"
        );
        // Unreadable text is called out.
        state.custom_colors.text = state.custom_colors.panel;
        let shapes = show(&mut state, vec![]);
        assert!(texts(&shapes).iter().any(|(t, _)| t.contains("hard to read")));
        theme::apply(&ctx, Palette::GRAPHITE);
    }

    /// A pie's key is set from the Pies tab: its button arms the same
    /// capture the Keys tab uses.
    #[test]
    fn the_pies_tab_sets_a_pies_key() {
        let (ctx, mut state) = setup();
        state.show_settings = true;
        state.settings_tab = SettingsTab::Pies;
        state.shortcuts.clear(Action::PieTools);
        let show = |state: &mut AppState, events| run(&ctx, events, &mut |ctx| settings_window(state, ctx));
        let mut shapes = Shapes::new();
        for _ in 0..3 {
            shapes = show(&mut state, vec![]);
        }
        let at = texts(&shapes).into_iter().find(|(t, _)| t == "Set key").expect("Tools has no key yet").1.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show(&mut state, vec![egui::Event::PointerMoved(at), button(true)]);
        show(&mut state, vec![button(false)]);
        assert_eq!(state.rebinding, Some(Action::PieTools));
    }

    /// Settings > Appearance picks how colours are written, and the rest of
    /// the app is drawn in it from the next frame on.
    #[test]
    fn the_color_format_is_picked_under_appearance() {
        use crate::color::{color_format, fmt_rgb, ColorFormat};
        let (ctx, mut state) = setup();
        state.show_panels = true;
        state.show_settings = true;
        state.settings_tab = SettingsTab::Appearance;
        let show = |state: &mut AppState, events| run(&ctx, events, &mut |ctx| settings_window(state, ctx));
        let mut shapes = Shapes::new();
        for _ in 0..3 {
            shapes = show(&mut state, vec![]);
        }
        let at = texts(&shapes).into_iter().find(|(t, _)| t == "Hex").expect("a Hex button").1.center();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        show(&mut state, vec![egui::Event::PointerMoved(at)]);
        show(&mut state, vec![button(true)]);
        show(&mut state, vec![button(false)]);
        assert_eq!(state.color_format, ColorFormat::Hex);
        run(&ctx, vec![], &mut |ctx| draw(&mut state, ctx));
        assert_eq!(color_format(), ColorFormat::Hex);
        assert_eq!(fmt_rgb([51, 102, 153]), "#336699");
    }

    /// Each tab shows its own sections, a click on a tab switches to it, and
    /// the window keeps its size whichever tab is showing.
    #[test]
    fn settings_tabs_switch_and_keep_the_window_size() {
        let (ctx, mut state) = setup();
        state.show_settings = true;
        let id = egui::Id::new("window_settings");
        let show = |state: &mut AppState, events| run(&ctx, events, &mut |ctx| settings_window(state, ctx));
        let has = |shapes: &Shapes, s: &str| texts(shapes).iter().any(|(t, _)| t.ends_with(s));
        let mut shapes = Shapes::new();
        for _ in 0..3 {
            shapes = show(&mut state, vec![]);
        }
        assert_eq!(state.settings_tab, SettingsTab::General);
        assert!(has(&shapes, "Files") && has(&shapes, "Blender"));
        assert!(!has(&shapes, "Tool adjust") && !has(&shapes, "Colours"));
        let size = window(&ctx, id).size();
        for (tab, inside) in [
            (SettingsTab::Input, "Tool adjust"),
            (SettingsTab::Keys, "Esc = cancel."),
            (SettingsTab::Pies, "Pen 1"),
            (SettingsTab::Appearance, "Colours"),
            (SettingsTab::General, "Files"),
        ] {
            // The Keys tab may say how many clash after its name.
            let at = texts(&shapes)
                .into_iter()
                .find(|(t, _)| t.starts_with(tab.label()))
                .unwrap_or_else(|| panic!("no {} tab", tab.label()))
                .1
                .center();
            let button = |pressed| egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            show(&mut state, vec![egui::Event::PointerMoved(at), button(true)]);
            show(&mut state, vec![button(false)]);
            for _ in 0..3 {
                shapes = show(&mut state, vec![]);
            }
            assert_eq!(state.settings_tab, tab);
            assert!(has(&shapes, inside), "{} shows {inside}", tab.label());
            let now = window(&ctx, id).size();
            assert!((now - size).length() < 1.0, "{}: {size:?} → {now:?}", tab.label());
        }
    }

    #[test]
    fn a_long_file_name_is_cut_in_the_middle() {
        assert_eq!(ellipsize_middle("short.anim", 28), "short.anim");
        let cut = ellipsize_middle("my_very_long_project_name_shot_04.anim", 28);
        assert_eq!(cut, "my_very_long_pr…shot_04.anim");
        assert_eq!(cut.chars().count(), 28);
        // No extension: the stem's own end is kept instead.
        let bare = ellipsize_middle("a_name_with_no_extension_at_all_here", 20);
        assert_eq!(bare.chars().count(), 20);
        assert!(bare.starts_with("a_name") && bare.ends_with("_here"), "{bare}");
        // Counted in characters, not bytes.
        let wide = ellipsize_middle("アニメーションのとても長い名前のファイル.anim", 12);
        assert_eq!(wide.chars().count(), 12);
        assert!(wide.ends_with(".anim"), "{wide}");
    }

    fn settle_layers(ctx: &egui::Context, state: &mut AppState) -> Shapes {
        settle(ctx, &mut |ctx| panel_window(state, ctx, PanelId::Layers, [20.0, 20.0], 252.0, true, None, None))
    }

    /// Each cleanup layer is one more row, and a cleanup of a cleanup is a
    /// longer name ("Body clean clean") with a longer link chip. Neither may
    /// grow the panel: the list scrolls and the names are cut short.
    #[test]
    fn cleanup_layers_leave_the_layers_panel_its_size() {
        let (ctx, mut state) = setup();
        state.project.layers[0].name = "Body".into();
        let id = egui::Id::new(panel_key(PanelId::Layers));
        settle_layers(&ctx, &mut state);
        let before = window(&ctx, id);
        let mut shapes = Shapes::new();
        for _ in 0..14 {
            state.add_cleanup_layer(state.project.current_layer);
            shapes = settle_layers(&ctx, &mut state);
            let now = window(&ctx, id);
            assert!(
                (now.size() - before.size()).length() < 0.5,
                "{before:?} → {now:?} at {} layers",
                state.project.layers.len()
            );
        }
        // Fifteen rows don't fit: the bottom one, the rough, is scrolled away.
        let panel = window(&ctx, id);
        let shown = |name: &str| texts(&shapes).iter().any(|(t, r)| t == name && panel.contains_rect(*r));
        assert!(shown(&state.project.layers[14].name), "the new top row is in view");
        assert!(!shown("Body"), "the rough is scrolled out of view");
    }
}

#[cfg(test)]
#[path = "sweep_tests.rs"]
mod sweep_tests;

/// The Tool adjust table in Settings, driven by clicks.
#[cfg(test)]
mod tool_adjust_table_tests {
    use super::*;
    use crate::input::button_drag::{AdjustTool, AdjustValue};
    use egui::{pos2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(800.0, 900.0));

    /// One frame of the table alone; every place `label` was drawn, top
    /// first.
    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>, label: &str) -> Vec<Pos2> {
        fn walk(shape: &egui::Shape, label: &str, out: &mut Vec<Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, label, out)),
                egui::Shape::Text(t) if t.galley.text() == label => {
                    out.push(t.pos + t.galley.rect.center().to_vec2());
                }
                _ => {}
            }
        }
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let mut out = Vec::new();
        for s in ctx
            .run(raw, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| tool_adjust_rows(state, ui));
            })
            .shapes
        {
            walk(&s.shape, label, &mut out);
        }
        out.sort_by(|a, b| a.y.total_cmp(&b.y));
        out
    }

    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: Default::default(),
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(at), press(true)], "");
        frame(ctx, state, vec![press(false)], "");
    }

    /// Open the topmost dropdown showing `shown`, then pick `item` from it.
    fn pick(ctx: &egui::Context, state: &mut AppState, shown: &str, item: &str) {
        let at = frame(ctx, state, vec![], shown)[0];
        click(ctx, state, at);
        let items = frame(ctx, state, vec![], item);
        let at = *items.last().unwrap_or_else(|| panic!("no `{item}` in the open list"));
        click(ctx, state, at);
        frame(ctx, state, vec![], "");
    }

    #[test]
    fn picking_in_the_table_remaps_and_a_taken_value_swaps() {
        let mut state = AppState::for_test();
        let ctx = egui::Context::default();
        theme::install(&ctx);
        frame(&ctx, &mut state, vec![], "");
        // Pens is the top row: its Size is the first drawn.
        pick(&ctx, &mut state, "Size", "Hardness");
        let p = state.tool_adjust.get(AdjustTool::Pens);
        assert_eq!((p.sideways, p.up_down), (AdjustValue::Hardness, AdjustValue::Opacity));
        assert_eq!(
            state.tool_adjust.get(AdjustTool::Eraser).sideways,
            AdjustValue::Size,
            "the Eraser keeps its own"
        );
        // Hardness on Up / down too: the two swap.
        pick(&ctx, &mut state, "Opacity", "Hardness");
        let p = state.tool_adjust.get(AdjustTool::Pens);
        assert_eq!((p.sideways, p.up_down), (AdjustValue::Opacity, AdjustValue::Hardness));
        // Reset puts the defaults back.
        let reset = frame(&ctx, &mut state, vec![], &theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Reset tool adjust"))[0];
        click(&ctx, &mut state, reset);
        assert_eq!(state.tool_adjust, crate::input::button_drag::AdjustMap::default());
    }
}

#[cfg(test)]
mod canvas_gpu_tests {
    use super::*;
    use crate::doc::canvas::Canvas;
    use crate::timeline::onion::OnionPin;
    use crate::tools::select_mask::SelShape;
    use crate::ui::canvas_gpu::{CanvasGpu, Recorded};
    use egui::{pos2, Pos2};
    use std::sync::Arc;

    /// One painted quad, however it was painted, or anything else.
    #[derive(Debug, PartialEq)]
    enum Token {
        Quad {
            tex: egui::TextureId,
            corners: [Pos2; 4],
            tint: Color32,
            clip: Rect,
        },
        Other,
    }

    fn tokens(shapes: &[egui::epaint::ClippedShape]) -> Vec<Token> {
        shapes
            .iter()
            .map(|c| match &c.shape {
                egui::Shape::Mesh(m) if m.indices == [0, 1, 2, 0, 2, 3] && m.vertices.len() == 4 => Token::Quad {
                    tex: m.texture_id,
                    corners: std::array::from_fn(|i| m.vertices[i].pos),
                    tint: m.vertices[0].color,
                    clip: c.clip_rect,
                },
                egui::Shape::Callback(cb) => {
                    let r = cb.callback.downcast_ref::<Recorded>().expect("a canvas quad");
                    assert_eq!(cb.rect, c.clip_rect, "the callback covers its clip");
                    Token::Quad {
                        tex: r.tex,
                        corners: r.corners,
                        tint: r.tint,
                        clip: c.clip_rect,
                    }
                }
                _ => Token::Other,
            })
            .collect()
    }

    /// A drawing with a block of `rgba` in it.
    fn block(st: &AppState, (x0, y0, x1, y1): (u32, u32, u32, u32), rgba: [u8; 4]) -> Canvas {
        let (w, h) = (st.project.width, st.project.height);
        let mut c = Canvas::new(w, h);
        let px = c.pixels_mut();
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                px[i..i + 4].copy_from_slice(&rgba);
            }
        }
        c
    }

    /// Every kind of artwork the canvas paints, at once: a reference layer, a
    /// group drawn merged below full opacity, a plain layer with past, future
    /// and pinned ghosts, a layer clipped to it, and a floating selection.
    /// Returns the state and the layers' indices: reference, group, plain,
    /// clipped.
    fn scene() -> (AppState, [usize; 4]) {
        let mut st = AppState::for_test();
        st.show_panels = false;
        st.show_mini_timeline = false;
        for _ in 0..4 {
            st.project.add_layer();
        }
        let blocks = [
            ((40, 40, 300, 200), [10, 20, 30, 255]),
            ((100, 300, 400, 500), [200, 30, 30, 255]),
            ((350, 320, 700, 600), [30, 200, 30, 180]),
            ((600, 100, 900, 400), [246, 240, 226, 255]),
            ((650, 150, 1200, 700), [20, 20, 220, 255]),
        ];
        for (li, (r, rgba)) in blocks.into_iter().enumerate() {
            let c = block(&st, r, rgba);
            let id = st.project.cells.len();
            st.project.cells.push(Arc::new(c));
            st.project.layers[li].set_key(0, id);
        }
        let cells: Vec<CellId> = (0..5).map(|li| st.project.layers[li].resolve(0).unwrap()).collect();
        st.project.layers[0].reference = true;
        let g = st.project.group_layers(&[1, 2]).expect("grouped");
        st.project.layers[g].opacity = 0.6;
        let find = |st: &AppState, cell: CellId| {
            (0..st.project.layers.len())
                .find(|&li| st.project.layers[li].resolve(0) == Some(cell))
                .expect("layer")
        };
        let (reference, plain, clipped) = (find(&st, cells[0]), find(&st, cells[3]), find(&st, cells[4]));
        assert_eq!(clipped, plain + 1, "clipped sits right above its base");
        st.project.layers[clipped].clip = true;

        // Ghosts: four more frames of the plain layer, the playhead on 2.
        st.project.current_layer = plain;
        st.onion.enabled = true;
        st.onion.light(1, 1);
        for _ in 0..4 {
            st.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
        }
        st.project.layers[plain].onion_pins =
            vec![OnionPin { frame: 4, tint: [0, 200, 0], visible: true, opacity: 0.75 }];
        st.project.goto(2);
        let cur = st.project.layers[plain].resolve(2).unwrap();
        st.project.cells[cur] = Arc::new(block(&st, (600, 100, 900, 400), [246, 240, 226, 255]));
        st.mark_dirty(cur);

        // A selection lifted off it and moved.
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = SelShape::Rect;
        let drag = |st: &mut AppState, a: (f32, f32), b: (f32, f32)| {
            st.select_down(a, None);
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                st.select_move((a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t));
            }
            st.select_up();
        };
        drag(&mut st, (620.0, 120.0), (760.0, 260.0));
        drag(&mut st, (700.0, 200.0), (740.0, 230.0));
        assert!(st.selection.is_some(), "floating");
        (st, [reference, g, plain, clipped])
    }

    /// Two passes, the second past `GHOST_REST` so ghosts get built; the
    /// second's shapes.
    fn paint(st: &mut AppState) -> Vec<egui::epaint::ClippedShape> {
        let ctx = egui::Context::default();
        let mut shapes = Vec::new();
        for time in [0.0, 1.0] {
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
                time: Some(time),
                max_texture_side: Some(8192),
                ..Default::default()
            };
            shapes = ctx
                .run(raw, |ctx| {
                    st.sync_textures(ctx);
                    draw(st, ctx);
                })
                .shapes;
        }
        shapes
    }

    /// With two layers picked and their pixels lifted, each float draws just
    /// over its own layer — the bottom one's under the top layer — and at
    /// its layer's opacity.
    #[test]
    fn floats_draw_at_their_own_layers_depth() {
        let mut st = AppState::for_test();
        st.show_panels = false;
        st.show_mini_timeline = false;
        st.project.add_layer();
        for (li, rgba) in [(0, [200, 30, 30, 255]), (1, [30, 30, 200, 255])] {
            let c = block(&st, (100, 100, 300, 300), rgba);
            let id = st.project.cells.len();
            st.project.cells.push(Arc::new(c));
            st.project.layers[li].set_key(0, id);
        }
        st.project.layers[0].opacity = 0.5;
        st.project.current_layer = 1;
        st.selected_layers.insert(st.project.layers[0].uid);
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = SelShape::Rect;
        // The left half lifted, so each drawing keeps its right half to draw.
        st.select_down((50.0, 50.0), None);
        st.select_move((200.0, 350.0));
        st.select_up();
        st.select_down((150.0, 200.0), None);
        st.select_move((150.0, 400.0));
        st.select_up();
        assert_eq!(st.sel_followers.len(), 1, "layer 0 floats too");

        let toks = tokens(&paint(&mut st));
        let at = |want: egui::TextureId| {
            toks.iter()
                .position(|t| matches!(t, Token::Quad { tex, .. } if *tex == want))
                .unwrap_or_else(|| panic!("{want:?} not drawn among {toks:?}"))
        };
        let cell_tex = |li: usize| {
            let id = st.project.layers[li].resolve(0).unwrap();
            st.cell_textures.get(&id).expect("cell texture").tex.id()
        };
        let follower = st.sel_followers[0].tex.as_ref().expect("follower texture").id();
        let lead = st.selection_tex.as_ref().expect("float texture").id();
        let order = [at(cell_tex(0)), at(follower), at(cell_tex(1)), at(lead)];
        assert!(order.windows(2).all(|w| w[0] < w[1]), "stacked as the layers: {order:?}");
        let Token::Quad { tint, .. } = &toks[order[1]] else { unreachable!() };
        assert_eq!(tint.a(), 127, "at layer 0's half opacity");
    }

    /// The artwork's quads as the recording pipeline got them, in order.
    fn art_quads(shapes: &[egui::epaint::ClippedShape]) -> Vec<(egui::TextureId, [Pos2; 4], Color32)> {
        shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Callback(cb) => cb.callback.downcast_ref::<Recorded>().map(|r| (r.tex, r.corners, r.tint)),
                _ => None,
            })
            .collect()
    }

    fn stacks(shapes: &[egui::epaint::ClippedShape]) -> Vec<crate::ui::canvas_gpu::RecordedStack> {
        shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Callback(cb) => cb.callback.downcast_ref::<crate::ui::canvas_gpu::RecordedStack>().cloned(),
                _ => None,
            })
            .collect()
    }

    /// With a layer on show in a blend mode, all the artwork goes through
    /// one art stack — the reference, the ghosts, the layers, the group's
    /// image and the lifted pixels, exactly as and where the plain quads
    /// went — and only the blended layer's own pixels carry its mode.
    #[test]
    fn a_blend_mode_sends_the_art_through_one_stack_in_the_same_order() {
        let (mut st, [_, _, plain, _]) = scene();
        st.canvas_gpu = Some(CanvasGpu::recording());
        let quads = art_quads(&paint(&mut st));
        assert!(stacks(&paint(&mut st)).is_empty(), "no blend mode, no stack");

        let (mut st, [_, _, plain2, _]) = scene();
        assert_eq!(plain, plain2);
        st.canvas_gpu = Some(CanvasGpu::recording());
        st.project.layers[plain].blend = BlendMode::Multiply;
        let shapes = paint(&mut st);
        assert!(art_quads(&shapes).is_empty(), "no artwork left outside the stack");
        let stacked = stacks(&shapes);
        assert_eq!(stacked.len(), 1);
        let items = &stacked[0].items;
        let got: Vec<_> = items.iter().map(|i| (i.tex, i.corners, i.tint)).collect();
        assert_eq!(got, quads, "the same quads in the same order");

        let own = st.layer_texture(plain).expect("plain layer drawn").1.id();
        let lifted = st.selection_tex.as_ref().expect("float texture").id();
        for it in items {
            let want = if it.tex == own || it.tex == lifted { BlendMode::Multiply } else { BlendMode::Normal };
            assert_eq!(it.blend, want, "{:?}", it.tex);
        }
        assert!(items.iter().any(|i| i.tex == own) && items.iter().any(|i| i.tex == lifted));
    }

    /// Without a GPU pipeline there is no stack: the artwork draws as it
    /// always did, every blend mode shown as Normal.
    #[test]
    fn without_a_gpu_a_blend_mode_draws_as_normal() {
        let (mut plain_st, [_, _, plain, _]) = scene();
        let (mut st, _) = scene();
        st.project.layers[plain].blend = BlendMode::Screen;
        assert_eq!(tokens(&paint(&mut plain_st)), tokens(&paint(&mut st)));
    }

    /// A blend mode inside a group is blended into the group's merged image;
    /// the canvas draws that image Normal and needs no stack.
    #[test]
    fn a_blend_inside_a_group_needs_no_stack() {
        let (mut st, [_, g, _, _]) = scene();
        st.canvas_gpu = Some(CanvasGpu::recording());
        let kid = st.project.children(g).next().expect("a layer in the group");
        st.project.layers[kid].blend = BlendMode::Overlay;
        st.project.layers[g].opacity = 1.0;
        assert!(st.group_drawn_whole(g), "merged at full opacity, for the blend");
        assert!(!st.art_blends());
        assert!(stacks(&paint(&mut st)).is_empty());
    }

    /// Drawing through the canvas pipeline paints exactly what the mesh path
    /// paints: every quad, in the same order among everything else, at the
    /// same corners, tint and clip. And none of the artwork is left to the
    /// mesh path.
    #[test]
    fn gpu_path_draws_what_the_mesh_path_draws() {
        let (mut mesh, _) = scene();
        let (mut gpu, [reference, g, plain, clipped]) = scene();
        gpu.canvas_gpu = Some(CanvasGpu::recording());
        let by_mesh = paint(&mut mesh);
        let by_gpu = paint(&mut gpu);
        assert!(
            !by_mesh.iter().any(|c| matches!(c.shape, egui::Shape::Callback(_))),
            "without a GPU nothing goes to the pipeline"
        );
        assert_eq!(tokens(&by_mesh), tokens(&by_gpu));

        let recorded: Vec<egui::TextureId> = by_gpu
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Callback(cb) => cb.callback.downcast_ref::<Recorded>().map(|r| r.tex),
                _ => None,
            })
            .collect();
        let cell_tex = |li: usize| {
            let id = gpu.project.layers[li].resolve(gpu.project.current_frame).unwrap();
            gpu.cell_textures.get(&id).expect("cell texture").tex.id()
        };
        let ghost = |f: usize| {
            let id = gpu.project.layers[plain].resolve(f).unwrap();
            gpu.ghost_textures.get(&id).expect("ghost built").1.id()
        };
        let wanted = [
            ("reference", cell_tex(reference)),
            ("merged group", gpu.group_texture(g).expect("group image").0.id()),
            ("plain layer", cell_tex(plain)),
            ("clipped layer", gpu.layer_texture(clipped).expect("clip texture").1.id()),
            ("past ghost", ghost(1)),
            ("future ghost", ghost(3)),
            ("pinned ghost", ghost(4)),
            ("floating selection", gpu.selection_tex.as_ref().expect("selection texture").id()),
        ];
        for (name, tex) in wanted {
            assert!(recorded.contains(&tex), "the {name} went through the canvas pipeline");
        }
    }

    /// A texture re-filled whole this frame still holds its old image on the
    /// GPU while the frame is built, so it draws as a mesh, once.
    #[test]
    fn a_texture_refilled_whole_draws_as_a_mesh_that_frame() {
        let (mut st, [_, _, plain, _]) = scene();
        st.canvas_gpu = Some(CanvasGpu::recording());
        let _ = paint(&mut st);
        let tex = {
            let id = st.project.layers[plain].resolve(st.project.current_frame).unwrap();
            st.cell_textures.get(&id).unwrap().tex.id()
        };
        st.fresh_full.insert(tex);
        let ctx = egui::Context::default();
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
            ..Default::default()
        };
        let shapes = ctx.run(raw, |ctx| draw(&mut st, ctx)).shapes;
        let as_mesh = shapes
            .iter()
            .any(|c| matches!(&c.shape, egui::Shape::Mesh(m) if m.texture_id == tex));
        let as_callback = shapes.iter().any(|c| match &c.shape {
            egui::Shape::Callback(cb) => cb.callback.downcast_ref::<Recorded>().is_some_and(|r| r.tex == tex),
            _ => false,
        });
        assert!(as_mesh && !as_callback);
    }
}

#[cfg(test)]
mod axis_lock_tests {
    use super::*;
    use egui::{pos2, vec2, Pos2};

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1200.0, 800.0));

    /// One frame, reading the modifiers first as the app's update does.
    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            ctx.input(|i| state.read_input(i));
            draw(state, ctx);
        });
    }

    fn button(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    fn alpha_at_doc(state: &AppState, doc: (f32, f32)) -> u8 {
        let Some(id) = state.project.resolved_current() else {
            return 0;
        };
        let c = state.project.cell(id).unwrap();
        let (x, y) = state.doc_to_active_cell(doc);
        let (x, y) = (x.round() as u32, y.round() as u32);
        c.pixels()[((y * c.width + x) * 4 + 3) as usize]
    }

    /// Shift held as the press lands is still the pan hold; Shift pressed
    /// once the line is under way holds it level.
    #[test]
    fn shift_after_the_press_holds_a_line_and_at_the_press_still_pans() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolShape);
        state.brush.shape_kind = ShapeKind::Line;
        state.brush.radius = 3.0;
        let ctx = egui::Context::default();
        let (none, shift) = (egui::Modifiers::NONE, egui::Modifiers::SHIFT);
        frame(&ctx, &mut state, vec![], none);
        // A few degrees off level: the nearest 15° step is level itself.
        let (from, to) = (pos2(500.0, 400.0), pos2(700.0, 415.0));

        let pan = state.view.pan;
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true, shift)], shift);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)], shift);
        }
        frame(&ctx, &mut state, vec![button(to, false, shift)], shift);
        frame(&ctx, &mut state, vec![], none);
        assert_ne!(state.view.pan, pan, "Shift at the press pans");
        let blank = state.project.resolved_current().map_or(true, |id| {
            state.project.cell(id).unwrap().pixels().chunks(4).all(|p| p[3] == 0)
        });
        assert!(blank, "and draws nothing");

        let xf = Xform::new(&state, state.canvas_rect);
        let (a, b) = (xf.screen_to_doc(from), xf.screen_to_doc(to));
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true, none)], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from + vec2(20.0, 0.0))], none);
        assert!(state.shape_drag.is_some(), "a line under way");
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)], shift);
        }
        frame(&ctx, &mut state, vec![button(to, false, shift)], shift);
        frame(&ctx, &mut state, vec![], none);
        let mid = (a.0 + b.0) * 0.5;
        assert!(alpha_at_doc(&state, (mid, a.1)) > 200, "level through the press");
        assert_eq!(alpha_at_doc(&state, (mid, (a.1 + b.1) * 0.5)), 0, "not the slant it was dragged");
    }

    /// Space pressed partway through a rectangle slides it, on the default
    /// keys where Space is also Play / Pause, and doesn't play; Alt pressed
    /// partway grows the next one from its press, and doesn't turn the view.
    #[test]
    fn space_partway_slides_a_rect_and_alt_grows_one_from_the_press() {
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.dispatch(Action::ToolShape);
        state.brush.shape_kind = ShapeKind::Rect;
        state.brush.radius = 3.0;
        assert_eq!(state.shortcuts.get(Action::PlayPause), Some(crate::input::shortcuts::KeyCombo::plain(egui::Key::Space)));
        let ctx = egui::Context::default();
        let (none, alt) = (egui::Modifiers::NONE, egui::Modifiers::ALT);
        // As the app's update runs a frame: input, then keys, then the UI.
        let run = |state: &mut AppState, events: Vec<egui::Event>, modifiers| {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                modifiers,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                ctx.input(|i| state.read_input(i));
                state.handle_keys(ctx);
                draw(state, ctx);
            });
        };
        let space = |pressed| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: Some(egui::Key::Space),
            pressed,
            repeat: false,
            modifiers: none,
        };
        let moved = egui::Event::PointerMoved;
        run(&mut state, vec![], none);
        // Idle, Space plays: the check below means something.
        run(&mut state, vec![space(true)], none);
        assert!(state.playback.playing, "Space is Play / Pause");
        run(&mut state, vec![space(false)], none);
        state.playback.stop();
        run(&mut state, vec![], none);

        let xf = Xform::new(&state, state.canvas_rect);
        let (from, to, by) = (pos2(400.0, 300.0), pos2(500.0, 360.0), vec2(150.0, 90.0));
        run(&mut state, vec![moved(from), button(from, true, none)], none);
        for i in 1..=4 {
            run(&mut state, vec![moved(from + (to - from) * (i as f32 / 4.0))], none);
        }
        run(&mut state, vec![space(true)], none);
        for i in 1..=4 {
            run(&mut state, vec![moved(to + by * (i as f32 / 4.0))], none);
        }
        run(&mut state, vec![space(false)], none);
        assert!(!state.playback.playing, "Space slid the shape; it didn't play");
        run(&mut state, vec![button(to + by, false, none)], none);
        run(&mut state, vec![], none);
        let (a, b) = (xf.screen_to_doc(from + by), xf.screen_to_doc(to + by));
        assert!(alpha_at_doc(&state, (a.0, (a.1 + b.1) * 0.5)) > 200, "left side, slid along");
        let (a0, b0) = (xf.screen_to_doc(from), xf.screen_to_doc(to));
        assert_eq!(alpha_at_doc(&state, (a0.0, (a0.1 + b0.1) * 0.5)), 0, "not where it was pressed");

        // Alt partway: the press is the middle.
        let view = (state.view.rotation, state.view.pan);
        let (from, to) = (pos2(700.0, 500.0), pos2(760.0, 540.0));
        run(&mut state, vec![moved(from), button(from, true, none)], none);
        for i in 1..=4 {
            run(&mut state, vec![moved(from + (to - from) * (i as f32 / 4.0))], none);
        }
        run(&mut state, vec![moved(to)], alt);
        run(&mut state, vec![button(to, false, alt)], alt);
        run(&mut state, vec![], none);
        assert_eq!((state.view.rotation, state.view.pan), view, "the view stayed put");
        let (c, e) = (xf.screen_to_doc(from), xf.screen_to_doc(to));
        let left = 2.0 * c.0 - e.0;
        assert!(alpha_at_doc(&state, (left, c.1)) > 200, "as far left of the press as right");
        assert!(alpha_at_doc(&state, (e.0, c.1)) > 200, "and the right side under the pointer");
    }

    /// The bindings as reported: plain Space is the brush-size hold and
    /// Ctrl+Space plays. Space down before the press still sizes the brush
    /// and draws nothing; pressed partway through a rectangle it slides the
    /// rectangle and leaves the size alone.
    #[test]
    fn with_space_on_brush_size_space_partway_still_slides_a_rect() {
        use crate::input::shortcuts::KeyCombo;
        let mut state = AppState::for_test();
        state.show_panels = false;
        state.show_mini_timeline = false;
        state.shortcuts.set(Action::HoldToolAdjust, KeyCombo::plain(egui::Key::Space));
        state.shortcuts.set(Action::PlayPause, KeyCombo::ctrl(egui::Key::Space));
        assert_eq!(state.shortcuts.get(Action::ShapeMove), Some(KeyCombo::plain(egui::Key::Space)));
        state.dispatch(Action::ToolShape);
        state.brush.shape_kind = ShapeKind::Rect;
        state.brush.radius = 3.0;
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let run = |state: &mut AppState, events: Vec<egui::Event>| {
            let raw = egui::RawInput {
                screen_rect: Some(SCREEN),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                ctx.input(|i| state.read_input(i));
                state.handle_keys(ctx);
                draw(state, ctx);
            });
        };
        let space = |pressed| egui::Event::Key {
            key: egui::Key::Space,
            physical_key: Some(egui::Key::Space),
            pressed,
            repeat: false,
            modifiers: none,
        };
        let moved = egui::Event::PointerMoved;
        run(&mut state, vec![]);

        // Space down before the press: a brush-size drag, no rectangle.
        let (from, by) = (pos2(400.0, 300.0), vec2(200.0, 0.0));
        run(&mut state, vec![moved(from), space(true)]);
        run(&mut state, vec![button(from, true, none)]);
        for i in 1..=4 {
            run(&mut state, vec![moved(from + by * (i as f32 / 4.0))]);
        }
        run(&mut state, vec![button(from + by, false, none)]);
        run(&mut state, vec![space(false)]);
        run(&mut state, vec![]);
        assert!(state.brush.radius > 3.0 * 1.5, "Space at the press sized the brush: {}", state.brush.radius);
        assert_eq!(state.history.undo_len(), 0, "drew a rectangle");

        // Space pressed partway: the rectangle slides, the size stays.
        state.brush.radius = 3.0;
        let xf = Xform::new(&state, state.canvas_rect);
        let (from, to, by) = (pos2(400.0, 300.0), pos2(500.0, 360.0), vec2(150.0, 90.0));
        run(&mut state, vec![moved(from), button(from, true, none)]);
        for i in 1..=4 {
            run(&mut state, vec![moved(from + (to - from) * (i as f32 / 4.0))]);
        }
        run(&mut state, vec![space(true)]);
        for i in 1..=4 {
            run(&mut state, vec![moved(to + by * (i as f32 / 4.0))]);
        }
        run(&mut state, vec![space(false)]);
        run(&mut state, vec![button(to + by, false, none)]);
        run(&mut state, vec![]);
        assert_eq!(state.brush.radius, 3.0, "Space partway left the size alone");
        assert!(!state.playback.playing);
        assert_eq!(state.history.undo_len(), 1);
        let (a, b) = (xf.screen_to_doc(from + by), xf.screen_to_doc(to + by));
        assert!(alpha_at_doc(&state, (a.0, (a.1 + b.1) * 0.5)) > 200, "left side, slid along");
        let (a0, b0) = (xf.screen_to_doc(from), xf.screen_to_doc(to));
        assert_eq!(alpha_at_doc(&state, (a0.0, (a0.1 + b0.1) * 0.5)), 0, "not where it was pressed");
    }
}

/// The pen slots' row in the Tools panel and each slot's right-click menu.
#[cfg(test)]
mod pen_slot_tests {
    use super::*;
    use crate::tools::BrushSettings;
    use egui::{pos2, Pos2};

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> Vec<egui::epaint::ClippedShape> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            panel_window(state, ctx, PanelId::Tools, [12.0, 48.0], 232.0, true, None, None);
        })
        .shapes
    }

    fn settle(ctx: &egui::Context, state: &mut AppState) -> Vec<egui::epaint::ClippedShape> {
        for _ in 0..3 {
            frame(ctx, state, vec![]);
        }
        frame(ctx, state, vec![])
    }

    /// Every place `text` was painted, exactly that.
    fn text_rects(shapes: &[egui::epaint::ClippedShape], text: &str) -> Vec<Rect> {
        fn find(shape: &egui::Shape, text: &str, out: &mut Vec<Rect>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| find(s, text, out)),
                egui::Shape::Text(t) if t.galley.text() == text => out.push(t.visual_bounding_rect()),
                _ => {}
            }
        }
        let mut out = Vec::new();
        for s in shapes {
            find(&s.shape, text, &mut out);
        }
        out
    }

    fn at(shapes: &[egui::epaint::ClippedShape], text: &str) -> Pos2 {
        let r = text_rects(shapes, text);
        r.first().unwrap_or_else(|| panic!("{text:?} not painted")).center()
    }

    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2, button: egui::PointerButton) -> Vec<egui::epaint::ClippedShape> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, state, vec![egui::Event::PointerMoved(at), press(true)]);
        frame(ctx, state, vec![press(false)]);
        settle(ctx, state)
    }

    fn setup() -> (egui::Context, AppState) {
        let ctx = egui::Context::default();
        theme::install(&ctx);
        ctx.style_mut(|s| s.animation_time = 0.0);
        (ctx, AppState::for_test())
    }

    /// The pens and the eraser after them on the first row; every other tool
    /// on the second, the colour picker last.
    #[test]
    fn the_pens_and_the_eraser_lead_and_the_other_tools_follow() {
        let (ctx, mut state) = setup();
        let s = settle(&ctx, &mut state);
        let first: Vec<Pos2> = [ic::PENCIL, ic::PEN_NIB, ic::ERASER].iter().map(|g| at(&s, g)).collect();
        let second: Vec<Pos2> = [ic::PAINT_BUCKET, ic::SHAPES, ic::LASSO, ic::CROSSHAIR, ic::PERSPECTIVE, ic::DROP, ic::EYEDROPPER]
            .iter()
            .map(|g| at(&s, g))
            .collect();
        for row in [&first, &second] {
            assert!(row.iter().all(|p| (p.y - row[0].y).abs() < 2.0), "one row: {row:?}");
            assert!(row.windows(2).all(|w| w[0].x < w[1].x), "in order: {row:?}");
        }
        assert!(second[0].y > first[0].y + 20.0, "the tools under the pens");
    }

    /// The right-click menu gives the slot another icon and another brush,
    /// leaving the pen in hand alone.
    #[test]
    fn the_menu_sets_a_slots_icon_and_brush() {
        let (ctx, mut state) = setup();
        let s = settle(&ctx, &mut state);
        let s = click(&ctx, &mut state, at(&s, ic::PEN_NIB), egui::PointerButton::Secondary);
        assert!(!text_rects(&s, &theme::icon_text(ic::TRASH, "Remove slot")).is_empty(), "the menu opened");
        let s = click(&ctx, &mut state, at(&s, ic::FEATHER), egui::PointerButton::Primary);
        assert_eq!(state.pens[1].icon, "feather");
        assert!(!text_rects(&s, ic::FEATHER).is_empty(), "the button wears it");
        click(&ctx, &mut state, at(&s, "4B"), egui::PointerButton::Primary);
        assert_eq!(state.pens[1].brush.radius, BrushSettings::pencil_4b().radius);
        assert_eq!(state.pens[1].brush.color, BrushSettings::default_ink().color, "its own colour kept");
        assert_eq!(state.tool, ActiveTool::PENCIL, "still on the pencil");
    }

    /// The "+" adds a slot at the end, picks it and opens its menu; Remove
    /// there asks for a second click, then takes the slot out.
    #[test]
    fn the_plus_adds_a_slot_and_opens_its_menu() {
        let (ctx, mut state) = setup();
        let s = settle(&ctx, &mut state);
        let (ink, plus, eraser) = (at(&s, ic::PEN_NIB), at(&s, ic::PLUS), at(&s, ic::ERASER));
        assert!(ink.x < plus.x && plus.x < eraser.x, "the + before the eraser");
        assert!(eraser.x - plus.x < 45.0, "no gap: {plus:?} {eraser:?}");
        let s = click(&ctx, &mut state, plus, egui::PointerButton::Primary);
        assert_eq!(state.pens.len(), 3);
        assert_eq!(state.tool, ActiveTool::Pen(2));
        let remove = theme::icon_text(ic::TRASH, "Remove slot");
        assert!(!text_rects(&s, &remove).is_empty(), "its menu opened");
        let (brush, plus) = (at(&s, ic::PAINT_BRUSH), at(&s, ic::PLUS));
        assert!(ink.x < brush.x && brush.x < plus.x && (brush.y - ink.y).abs() < 2.0, "{brush:?} {plus:?}");

        let s = click(&ctx, &mut state, at(&s, &remove), egui::PointerButton::Primary);
        assert_eq!(state.pens.len(), 3, "not yet");
        let again = theme::icon_text(ic::TRASH, "Click again to remove");
        let s = click(&ctx, &mut state, at(&s, &again), egui::PointerButton::Primary);
        assert_eq!(state.pens.len(), 2);
        assert_eq!(state.tool, ActiveTool::INK, "to the slot before it");
        assert!(text_rects(&s, ic::PAINT_BRUSH).is_empty());
        assert!(text_rects(&s, &again).is_empty(), "the menu closed");
    }

    /// Duplicate in a slot's menu puts a copy right after it, picked, with
    /// the copy's own menu open.
    #[test]
    fn duplicate_puts_a_copy_after_its_slot() {
        let (ctx, mut state) = setup();
        let s = settle(&ctx, &mut state);
        let s = click(&ctx, &mut state, at(&s, ic::PENCIL), egui::PointerButton::Secondary);
        let s = click(&ctx, &mut state, at(&s, &theme::icon_text(ic::COPY, "Duplicate")), egui::PointerButton::Primary);
        assert_eq!((state.pen_name(1), state.pen_name(2)), ("Pencil 2".into(), "Ink".into()));
        assert_eq!(state.tool, ActiveTool::Pen(1));
        assert!(!text_rects(&s, &theme::icon_text(ic::TRASH, "Remove slot")).is_empty(), "the copy's menu");
        assert_eq!(text_rects(&s, ic::PENCIL).len(), 3, "two pencil buttons, and the icon in the menu");
    }

    /// Six slots and the eraser are a row of seven, like the tools under
    /// them, with no "+" left.
    #[test]
    fn six_slots_and_the_eraser_make_a_row_of_seven() {
        let (ctx, mut state) = setup();
        while state.add_pen().is_some() {}
        assert_eq!(state.pens.len(), MAX_PENS);
        for (i, p) in state.pens.iter_mut().enumerate() {
            p.icon = PEN_ICONS[i].0.to_owned();
        }
        let s = settle(&ctx, &mut state);
        let row: Vec<Pos2> = PEN_ICONS[..MAX_PENS].iter().map(|i| at(&s, i.1)).chain([at(&s, ic::ERASER)]).collect();
        assert!(row.iter().all(|p| (p.y - row[0].y).abs() < 2.0), "one row: {row:?}");
        assert!(text_rects(&s, ic::PLUS).is_empty(), "no + with the row full");
        let tools: Vec<Pos2> = [ic::PAINT_BUCKET, ic::EYEDROPPER].iter().map(|g| at(&s, g)).collect();
        assert!((row[6].x - tools[1].x).abs() < 30.0, "as wide as the row under it: {row:?} {tools:?}");
    }

    /// How tall the Tools panel opens on the pencil: what the Brush panel
    /// under it is placed by before the panel has been laid out.
    #[test]
    fn the_tools_panel_opens_as_tall_as_its_start_height() {
        let (ctx, mut state) = setup();
        settle(&ctx, &mut state);
        let h = egui::AreaState::load(&ctx, panel_area(&state, PanelId::Tools)).expect("laid out").rect().height();
        assert!((h - TOOLS_START_H).abs() <= 12.0, "{h} vs {TOOLS_START_H}");
    }
}

/// The size rows hold the Tools panel's width at every size.
#[cfg(test)]
mod size_row_tests {
    use super::*;
    use egui::{pos2, Pos2};

    fn width(ctx: &egui::Context, state: &mut AppState) -> f32 {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 900.0))),
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            panel_window(state, ctx, PanelId::Tools, [12.0, 48.0], 232.0, true, None, None);
        });
        egui::AreaState::load(ctx, panel_area(state, PanelId::Tools)).expect("laid out").rect().width()
    }

    /// Dragging the size up to the largest, a frame per step, on a pen and on
    /// Shape, lock on and off, leaves the panel the width it opened at. The
    /// lock icon after the slider was drawn wider than the room the slider
    /// left it, and from three-digit sizes on, the panel grew every frame.
    #[test]
    fn a_growing_size_never_widens_the_panel() {
        for (tool, lock) in [(ActiveTool::PENCIL, false), (ActiveTool::PENCIL, true), (ActiveTool::Shape, false)] {
            let ctx = egui::Context::default();
            theme::install(&ctx);
            ctx.style_mut(|s| s.animation_time = 0.0);
            let mut state = AppState::for_test();
            state.set_tool(tool);
            state.lock_brush_to_view = lock;
            state.brush.radius = 6.0;
            for _ in 0..5 {
                width(&ctx, &mut state);
            }
            let start = width(&ctx, &mut state);
            let mut r = 6.0f32;
            while r < *BRUSH_SIZES.end() {
                r = (r * 1.07).min(*BRUSH_SIZES.end());
                state.brush.radius = (r * 10.0).round() / 10.0 - 0.1;
                let w = width(&ctx, &mut state);
                assert!(w <= start + 0.5, "{tool:?}, lock {lock}: {start} -> {w} at size {}", state.brush.radius);
            }
            for _ in 0..20 {
                let w = width(&ctx, &mut state);
                assert!(w <= start + 0.5, "{tool:?}, lock {lock}: {start} -> {w} at rest");
            }
        }
    }
}

#[cfg(test)]
mod symmetry_ui_tests {
    use super::*;

    const RECT: Rect = Rect {
        min: egui::Pos2 { x: 0.0, y: 0.0 },
        max: egui::Pos2 { x: 1280.0, y: 720.0 },
    };

    fn state() -> AppState {
        let mut st = AppState::for_test();
        st.reset_with(1280, 720, 24.0);
        st
    }

    #[test]
    fn the_handles_show_only_with_the_axis() {
        let mut st = state();
        assert!(symmetry_handles(&st, &Xform::new(&st, RECT), RECT).is_none());
        st.toggle_mirror_left_right();
        let (dot, ring) = symmetry_handles(&st, &Xform::new(&st, RECT), RECT).expect("handles");
        let xf = Xform::new(&st, RECT);
        let (cx, cy) = st.symmetry_centre();
        assert!(dot.distance(xf.doc_to_screen(cx, cy)) < 0.5, "the dot is on the centre");
        assert!((dot.distance(ring) - SYM_RING_PX).abs() < 0.5);
        assert!(ring.y < dot.y, "the ring is up the upright axis");
        assert_eq!(symmetry_grab_at(&st, RECT, dot), Some(SymGrab::Move));
        assert_eq!(symmetry_grab_at(&st, RECT, ring), Some(SymGrab::Turn));
        assert_eq!(symmetry_grab_at(&st, RECT, dot + egui::vec2(0.0, 30.0)), None, "the line itself draws");
        st.toggle_mirror_left_right();
        st.show_symmetrize = true;
        assert!(symmetry_grab_at(&st, RECT, dot).is_some(), "the Symmetrize window shows it too");
    }

    #[test]
    fn an_axis_off_screen_keeps_its_dot_in_view() {
        let mut st = state();
        st.toggle_mirror_left_right();
        st.symmetry.centre = Some([640.0, -5000.0]);
        let (dot, _) = symmetry_handles(&st, &Xform::new(&st, RECT), RECT).expect("handles");
        assert!(RECT.contains(dot), "{dot:?}");
    }

    #[test]
    fn the_symmetry_labels_have_their_glyphs() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let missing: Vec<char> = "↔↕".chars().filter(|&c| !ctx.fonts(|f| f.has_glyphs(&egui::FontId::proportional(14.0), &c.to_string()))).collect();
        assert!(missing.is_empty(), "menu labels would show boxes: {missing:?}");
    }
}

/// What the X-sheet shows in its slots, and what a press on one does.
#[cfg(test)]
mod xsheet_tests {
    use super::*;
    use crate::doc::project::Project;

    const SCREEN: Rect = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(400.0, 400.0));

    fn frame(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>) -> Vec<egui::Shape> {
        let raw = egui::RawInput { screen_rect: Some(SCREEN), events, ..Default::default() };
        let out = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| xsheet_content(st, ui));
        });
        out.shapes.into_iter().map(|s| s.shape).collect()
    }

    /// The sheet numbers drawings as the Timeline does, a reused one by the
    /// same number; a blank is a ×, a hold a line down to the next key, and
    /// an empty slot takes a click anywhere in it.
    #[test]
    fn the_sheet_shows_drawings_blanks_and_holds() {
        let mut p = Project::new(16, 16, 24.0);
        p.ensure_frame_count(8);
        p.layers[0].name = "Ink".into();
        p.layers[0].exposures.iter_mut().for_each(|e| *e = None);
        let mut key = |f: usize, drawn: bool| {
            let id = p.alloc_cell_for(0);
            if drawn {
                p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            }
            p.layers[0].set_key(f, id);
            id
        };
        // 1 held over three, a blank over two, 2, then 1 again, held.
        let first = key(0, true);
        key(3, false);
        key(5, true);
        p.layers[0].set_key(6, first);
        let mut st = AppState::for_test();
        st.load_project(p, None);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut st, vec![]);
        let shapes = frame(&ctx, &mut st, vec![]);

        let texts: Vec<(String, egui::Pos2)> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::Text(t) => Some((t.galley.text().to_owned(), t.visual_bounding_rect().center())),
                _ => None,
            })
            .collect();
        let ink = shapes
            .iter()
            .find_map(|s| match s {
                egui::Shape::Text(t) if t.galley.text() == "Ink" => Some(t.pos.x),
                _ => None,
            })
            .expect("the column's name");
        let mid = ink + XSHEET_COL_W * 0.5;
        let mut column: Vec<_> = texts.iter().filter(|(t, at)| t != "Ink" && (at.x - mid).abs() < 4.0).collect();
        column.sort_by(|a, b| a.1.y.total_cmp(&b.1.y));
        let says: Vec<&str> = column.iter().map(|(t, _)| t.as_str()).filter(|t| !t.is_empty()).collect();
        assert_eq!(says, ["1", "×", "2", "1"], "{texts:?}");

        // Frames 1 and 2 hold drawing 1, and 7 does again; 4 holds a blank.
        let holds: Vec<f32> = shapes
            .iter()
            .filter_map(|s| match s {
                egui::Shape::LineSegment { points: [a, b], .. } if a.x == b.x && (a.x - mid).abs() < 4.0 => {
                    Some((a.y + b.y) * 0.5)
                }
                _ => None,
            })
            .collect();
        assert_eq!(holds.len(), 3, "{holds:?}");

        // A press off to the side of an empty slot.
        let at = egui::pos2(mid + 9.0, holds[1]);
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut st, vec![egui::Event::PointerMoved(at), button(true)]);
        frame(&ctx, &mut st, vec![button(false)]);
        assert_eq!(st.project.current_frame, 2);
    }
}

/// The spring-loaded tool keys and the layer pick, driven the way `update`
/// runs a frame: the keys first, then the window, with real key and pointer
/// events.
#[cfg(test)]
mod hold_tool_tests {
    use super::*;
    use crate::doc::canvas::Canvas;
    use crate::input::shortcuts::{KeyCombo, ShortcutMap};

    const SCREEN: Rect = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1200.0, 800.0));

    fn frame(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>) -> Vec<String> {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            st.handle_keys(ctx);
            draw(st, ctx);
        });
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    fn key(key: egui::Key, pressed: bool, repeat: bool) -> egui::Event {
        egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed,
            repeat,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn state() -> AppState {
        let mut st = AppState::for_test();
        st.shortcuts = ShortcutMap::default();
        // Floating panels would sit over the canvas and take the press.
        st.show_panels = false;
        st.show_mini_timeline = false;
        st.dispatch(Action::ToolPencil);
        st
    }

    /// A press, a short drag and a release in the middle of the canvas.
    fn stroke(ctx: &egui::Context, st: &mut AppState) {
        let at = SCREEN.center();
        frame(ctx, st, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(ctx, st, vec![egui::Event::PointerMoved(at + egui::vec2(20.0, 0.0))]);
        frame(ctx, st, vec![button(at + egui::vec2(20.0, 0.0), false)]);
        frame(ctx, st, vec![]);
    }

    #[test]
    fn a_held_eraser_goes_back_to_the_pen_once_the_pen_lifts() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        let at = SCREEN.center();
        frame(&ctx, &mut st, vec![key(egui::Key::E, true, false)]);
        assert_eq!(st.tool, ActiveTool::Eraser, "on the key-down's own frame");
        frame(&ctx, &mut st, vec![egui::Event::PointerMoved(at), button(at, true)]);
        assert!(st.stroke.is_some(), "an erase under way");
        frame(&ctx, &mut st, vec![egui::Event::PointerMoved(at + egui::vec2(20.0, 0.0))]);
        frame(&ctx, &mut st, vec![key(egui::Key::E, true, true)]);
        assert_eq!(st.tool, ActiveTool::Eraser, "auto-repeat changes nothing");
        frame(&ctx, &mut st, vec![key(egui::Key::E, false, false)]);
        assert_eq!(st.tool, ActiveTool::Eraser, "let go mid-stroke: the pen is still down");
        frame(&ctx, &mut st, vec![button(at + egui::vec2(20.0, 0.0), false)]);
        frame(&ctx, &mut st, vec![]);
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    #[test]
    fn a_tapped_tool_key_still_just_switches() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![key(egui::Key::E, true, false)]);
        frame(&ctx, &mut st, vec![key(egui::Key::E, false, false)]);
        stroke(&ctx, &mut st);
        assert_eq!(st.tool, ActiveTool::Eraser);
    }

    #[test]
    fn holding_the_fill_key_leaves_its_mode_alone() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![key(egui::Key::R, true, false)]);
        assert_eq!(st.tool, ActiveTool::Fill);
        let mode = st.fill_mode;
        for _ in 0..3 {
            frame(&ctx, &mut st, vec![key(egui::Key::R, true, true)]);
        }
        assert_eq!(st.fill_mode, mode, "auto-repeat swapped bucket and lasso");
        frame(&ctx, &mut st, vec![key(egui::Key::R, false, false)]);
        frame(&ctx, &mut st, vec![key(egui::Key::R, true, false)]);
        assert_ne!(st.fill_mode, mode, "a second press still swaps them");
    }

    /// Layer 1 inked opaque all over frame 0, under an empty layer 2 that is
    /// the active one; the pick on L.
    fn two_layers() -> AppState {
        let mut st = state();
        st.shortcuts.set(Action::PickLayer, KeyCombo::plain(egui::Key::L));
        st.project.current_frame = 0;
        let (w, h) = (st.project.width, st.project.height);
        let mut c = Canvas::new(w, h);
        for px in c.pixels_mut().chunks_exact_mut(4) {
            px.copy_from_slice(&[0, 0, 0, 255]);
        }
        let id = st.project.cells.len();
        st.project.cells.push(c.into());
        st.project.layers[0].set_key(0, id);
        st.project.layers[0].name = "Ink".into();
        st.project.add_layer();
        st.project.layers[1].name = "Empty".into();
        st
    }

    #[test]
    fn the_pick_key_then_a_press_picks_and_draws_nothing() {
        let mut st = two_layers();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        let cells = st.project.cells.len();
        frame(&ctx, &mut st, vec![key(egui::Key::L, true, false)]);
        frame(&ctx, &mut st, vec![key(egui::Key::L, false, false)]);
        assert!(st.layer_pick, "a tap arms it");
        // The tag names what a press would pick.
        let texts = frame(&ctx, &mut st, vec![egui::Event::PointerMoved(SCREEN.center())]);
        assert!(texts.iter().any(|t| t == "Ink"), "{texts:?}");
        stroke(&ctx, &mut st);
        assert_eq!(st.project.current_layer, 0);
        assert!(!st.layer_pick, "the press ended it");
        assert!(st.project.layers[1].resolve(0).is_none(), "nothing drawn on the empty layer");
        assert_eq!(st.project.cells.len(), cells);
        assert!(st.stroke.is_none());
        // The next press draws again.
        stroke(&ctx, &mut st);
        assert!(st.project.layers[0].resolve(0).is_some());
        assert_eq!(st.project.current_layer, 0);
    }

    /// A hidden layer takes no stroke: the pen's tag says so, over it and
    /// through the press.
    #[test]
    fn a_press_on_a_hidden_layer_draws_nothing_and_says_why() {
        let mut st = two_layers();
        let ctx = egui::Context::default();
        st.project.layers[1].visible = false;
        frame(&ctx, &mut st, vec![]);
        let cells = st.project.cells.len();
        let texts = frame(&ctx, &mut st, vec![egui::Event::PointerMoved(SCREEN.center())]);
        let tag = "\u{201c}Empty\u{201d} is hidden";
        assert!(texts.iter().any(|t| t == tag), "{texts:?}");
        stroke(&ctx, &mut st);
        assert!(st.project.layers[1].resolve(0).is_none() && st.project.cells.len() == cells);
        assert!(!st.history.can_undo());
        // Shown again, the next press draws.
        st.project.layers[1].visible = true;
        let texts = frame(&ctx, &mut st, vec![]);
        assert!(!texts.iter().any(|t| t == tag), "{texts:?}");
        stroke(&ctx, &mut st);
        assert!(st.project.layers[1].resolve(0).is_some());
    }

    #[test]
    fn a_held_pick_key_picks_too() {
        let mut st = two_layers();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        let at = SCREEN.center();
        frame(&ctx, &mut st, vec![key(egui::Key::L, true, false)]);
        frame(&ctx, &mut st, vec![key(egui::Key::L, true, true)]);
        assert!(st.layer_pick, "auto-repeat doesn't put it away");
        frame(&ctx, &mut st, vec![egui::Event::PointerMoved(at), button(at, true)]);
        frame(&ctx, &mut st, vec![button(at, false), key(egui::Key::L, false, false)]);
        assert_eq!(st.project.current_layer, 0);
        assert!(!st.layer_pick);
    }

    #[test]
    fn esc_puts_the_pick_away_and_nothing_else() {
        let mut st = two_layers();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, vec![]);
        st.sel_mask = Some(crate::tools::select_mask::SelectionMask::all());
        frame(&ctx, &mut st, vec![key(egui::Key::L, true, false)]);
        frame(&ctx, &mut st, vec![key(egui::Key::L, false, false), key(egui::Key::Escape, true, false)]);
        assert!(!st.layer_pick);
        assert!(st.sel_mask.is_some(), "the selection waits for the next Esc");
        assert_eq!(st.project.current_layer, 1);
    }
}

/// Pie menus through the real input: a key held, the pen moved, the key let
/// go; a tap and a click; a right-button drag set to a pie.
#[cfg(test)]
mod pie_menu_tests {
    use super::*;
    use crate::input::pie::{wedge_dir, PieId, PIE_LABEL_R};
    use crate::input::shortcuts::{KeyCombo, ShortcutMap};

    const SCREEN: Rect = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1200.0, 800.0));
    const AT: egui::Pos2 = egui::pos2(600.0, 400.0);

    /// One frame at `time` seconds.
    fn frame(ctx: &egui::Context, st: &mut AppState, time: f64, events: Vec<egui::Event>) {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            time: Some(time),
            events,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            st.handle_keys(ctx);
            draw(st, ctx);
        });
    }

    fn key(pressed: bool) -> egui::Event {
        egui::Event::Key {
            key: egui::Key::P,
            physical_key: Some(egui::Key::P),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn button(b: egui::PointerButton, pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button: b, pressed, modifiers: egui::Modifiers::NONE }
    }

    fn wedge(i: usize) -> egui::Pos2 {
        let d = wedge_dir(i);
        AT + egui::vec2(d[0], d[1]) * PIE_LABEL_R
    }

    fn state() -> AppState {
        let mut st = AppState::for_test();
        st.shortcuts = ShortcutMap::default();
        st.shortcuts.set(Action::PieTools, KeyCombo::plain(egui::Key::P));
        st.show_panels = false;
        st.show_mini_timeline = false;
        st.dispatch(Action::ToolPencil);
        st
    }

    #[test]
    fn held_key_opens_at_the_pen_and_letting_go_over_a_wedge_runs_it() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, 0.0, vec![egui::Event::PointerMoved(AT)]);
        frame(&ctx, &mut st, 0.1, vec![key(true)]);
        let p = st.pie.expect("open on the key-down's own frame");
        assert_eq!((p.id, p.aim.centre), (PieId::Tools, AT));
        frame(&ctx, &mut st, 0.3, vec![egui::Event::PointerMoved(wedge(4))]);
        assert_eq!(st.pie.and_then(|p| p.hover), Some(4));
        frame(&ctx, &mut st, 0.6, vec![key(false)]);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::Eraser);
    }

    #[test]
    fn a_tap_stays_open_and_the_click_picks_without_drawing() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, 0.0, vec![egui::Event::PointerMoved(AT)]);
        frame(&ctx, &mut st, 0.1, vec![key(true)]);
        frame(&ctx, &mut st, 0.15, vec![key(false)]);
        assert_eq!(st.pie.map(|p| p.via), Some(PieVia::Sticky));
        frame(&ctx, &mut st, 1.0, vec![egui::Event::PointerMoved(wedge(2))]);
        frame(&ctx, &mut st, 1.1, vec![button(egui::PointerButton::Primary, wedge(2), true)]);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::Fill);
        // The rest of that press belongs to the pie: no fill, no stroke.
        let undo = st.history.undo_len();
        frame(&ctx, &mut st, 1.2, vec![egui::Event::PointerMoved(wedge(2) + egui::vec2(30.0, 0.0))]);
        frame(&ctx, &mut st, 1.3, vec![button(egui::PointerButton::Primary, wedge(2) + egui::vec2(30.0, 0.0), false)]);
        frame(&ctx, &mut st, 1.4, vec![]);
        assert!(st.stroke.is_none());
        assert_eq!(st.history.undo_len(), undo, "nothing filled");
    }

    #[test]
    fn esc_and_a_right_click_close_it_picking_nothing() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, 0.0, vec![egui::Event::PointerMoved(AT)]);
        frame(&ctx, &mut st, 0.1, vec![key(true)]);
        frame(&ctx, &mut st, 0.15, vec![key(false)]);
        frame(&ctx, &mut st, 0.5, vec![egui::Event::PointerMoved(wedge(4))]);
        let esc = |pressed| egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: Some(egui::Key::Escape),
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &mut st, 0.6, vec![esc(true)]);
        frame(&ctx, &mut st, 0.7, vec![esc(false)]);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::PENCIL);

        frame(&ctx, &mut st, 1.0, vec![key(true)]);
        frame(&ctx, &mut st, 1.05, vec![key(false)]);
        assert!(st.pie.is_some());
        frame(&ctx, &mut st, 1.5, vec![button(egui::PointerButton::Secondary, wedge(4), true)]);
        frame(&ctx, &mut st, 1.6, vec![button(egui::PointerButton::Secondary, wedge(4), false)]);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    #[test]
    fn never_opens_over_a_stroke() {
        let mut st = state();
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, 0.0, vec![egui::Event::PointerMoved(AT)]);
        frame(&ctx, &mut st, 0.1, vec![button(egui::PointerButton::Primary, AT, true)]);
        frame(&ctx, &mut st, 0.2, vec![egui::Event::PointerMoved(AT + egui::vec2(20.0, 0.0))]);
        frame(&ctx, &mut st, 0.3, vec![key(true)]);
        assert!(st.pie.is_none() && st.pie_request.is_none());
        frame(&ctx, &mut st, 0.4, vec![key(false), button(egui::PointerButton::Primary, AT + egui::vec2(20.0, 0.0), false)]);
        assert!(st.pie.is_none());
    }

    #[test]
    fn a_right_drag_set_to_a_pie_picks_on_release() {
        let mut st = state();
        st.right_drag = ButtonDrag::Pie(PieId::Tools);
        let ctx = egui::Context::default();
        frame(&ctx, &mut st, 0.0, vec![egui::Event::PointerMoved(AT)]);
        frame(&ctx, &mut st, 0.1, vec![button(egui::PointerButton::Secondary, AT, true)]);
        frame(&ctx, &mut st, 0.2, vec![egui::Event::PointerMoved(AT + egui::vec2(4.0, 0.0))]);
        frame(&ctx, &mut st, 0.3, vec![egui::Event::PointerMoved(wedge(6))]);
        assert_eq!(st.pie.map(|p| (p.via, p.hover)), Some((PieVia::Button, Some(6))));
        frame(&ctx, &mut st, 0.4, vec![button(egui::PointerButton::Secondary, wedge(6), false)]);
        frame(&ctx, &mut st, 0.5, vec![]);
        assert!(st.pie.is_none());
        assert_eq!(st.tool, ActiveTool::Lasso);
        assert!(st.stroke.is_none());
    }
}

/// Every glyph the UI's text can show is in its fonts: a missing one draws
/// as an empty box. Reads the source itself, so a new string can't slip in
/// one the fonts lack (`→`, `▸` and `←` did).
#[cfg(test)]
mod ui_glyph_tests {
    use std::collections::BTreeMap;
    use std::path::Path;

    /// Files compiled only for the tests.
    const TEST_FILES: [&str; 3] = ["krita_stress.rs", "golden_tests.rs", "sweep_tests.rs"];
    /// Text that never reaches the screen when it starts a literal's line:
    /// logs, panics and test checks.
    const NOT_SHOWN: [&str; 9] =
        ["log::", "println!", "eprintln!", "panic!", "assert", "expect(", "unreachable!", "debug!", "trace!"];

    /// The string and char literals of `src` outside `#[cfg(test)] mod`
    /// blocks, escapes decoded, each with its line and the text of that
    /// line and the one before (where a `log::info!(` often sits).
    pub(super) fn literals(src: &str) -> Vec<(usize, String, String)> {
        let lines: Vec<&str> = src.lines().collect();
        let b: Vec<char> = src.chars().collect();
        let mut out = Vec::new();
        let (mut i, mut line, mut depth) = (0usize, 1usize, 0i32);
        // Brace depth at which a test module opened, while inside one.
        let mut skip_from: Option<i32> = None;
        let mut test_mod_pending = false;
        let starts = |i: usize, pat: &str| pat.chars().enumerate().all(|(k, c)| b.get(i + k) == Some(&c));
        let context = |l: usize| format!("{}\n{}", lines[l.saturating_sub(2)], lines[l - 1]);
        while i < b.len() {
            let c = b[i];
            if c == '\n' {
                line += 1;
                i += 1;
            } else if starts(i, "//") {
                while i < b.len() && b[i] != '\n' {
                    i += 1;
                }
            } else if starts(i, "/*") {
                i += 2;
                while i < b.len() && !starts(i, "*/") {
                    if b[i] == '\n' {
                        line += 1;
                    }
                    i += 1;
                }
                i += 2;
            } else if starts(i, "#[cfg(test)]") {
                // A test module follows if `mod` comes before any `;` or `{`.
                let rest: String = b[i + 12..b.len().min(i + 200)].iter().collect();
                let head = rest.split(|c| c == '{' || c == ';').next().unwrap_or("");
                test_mod_pending = head.split_whitespace().any(|w| w == "mod") && rest.contains('{');
                i += 12;
            } else if c == '{' {
                if test_mod_pending && skip_from.is_none() {
                    skip_from = Some(depth);
                    test_mod_pending = false;
                }
                depth += 1;
                i += 1;
            } else if c == '}' {
                depth -= 1;
                if skip_from == Some(depth) {
                    skip_from = None;
                }
                i += 1;
            } else if c == ';' {
                test_mod_pending = false;
                i += 1;
            } else if (c == 'r' || (c == 'b' && b.get(i + 1) == Some(&'r')))
                && (i == 0 || !(b[i - 1].is_alphanumeric() || b[i - 1] == '_'))
                && {
                    let mut k = i + if c == 'b' { 2 } else { 1 };
                    while b.get(k) == Some(&'#') {
                        k += 1;
                    }
                    b.get(k) == Some(&'"')
                }
            {
                // Raw string: no escapes, ends at `"` and as many `#`.
                let mut k = i + if c == 'b' { 2 } else { 1 };
                let mut hashes = 0;
                while b[k] == '#' {
                    hashes += 1;
                    k += 1;
                }
                k += 1;
                let (start_line, mut text) = (line, String::new());
                let close: String = std::iter::once('"').chain(std::iter::repeat('#').take(hashes)).collect();
                while k < b.len() && !starts(k, &close) {
                    if b[k] == '\n' {
                        line += 1;
                    }
                    text.push(b[k]);
                    k += 1;
                }
                if skip_from.is_none() {
                    out.push((start_line, text, context(start_line)));
                }
                i = k + close.chars().count();
            } else if c == '"' || (c == '\'' && is_char_literal(&b, i)) {
                let quote = c;
                let (start_line, mut text) = (line, String::new());
                let mut k = i + 1;
                while k < b.len() && b[k] != quote {
                    if b[k] == '\\' {
                        k += 1;
                        match b.get(k) {
                            Some('\n') => {
                                line += 1;
                                k += 1;
                                while b.get(k).is_some_and(|c| c.is_whitespace()) {
                                    if b[k] == '\n' {
                                        line += 1;
                                    }
                                    k += 1;
                                }
                                continue;
                            }
                            Some('u') => {
                                let end = (k..b.len()).find(|&j| b[j] == '}').unwrap_or(k);
                                let hex: String = b[k + 2..end].iter().collect();
                                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                                    text.push(ch);
                                }
                                k = end + 1;
                                continue;
                            }
                            Some('x') => {
                                k += 3;
                                continue;
                            }
                            _ => {
                                k += 1;
                                continue;
                            }
                        }
                    }
                    if b[k] == '\n' {
                        line += 1;
                    }
                    text.push(b[k]);
                    k += 1;
                }
                if skip_from.is_none() {
                    out.push((start_line, text, context(start_line)));
                }
                i = k + 1;
            } else {
                i += 1;
            }
        }
        out
    }

    /// Whether the `'` at `i` opens a char literal rather than a lifetime.
    fn is_char_literal(b: &[char], i: usize) -> bool {
        match b.get(i + 1) {
            Some('\\') => true,
            Some(_) => b.get(i + 2) == Some(&'\''),
            None => false,
        }
    }

    fn rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let p = e.path();
            if p.is_dir() {
                rs_files(&p, out);
            } else if p.extension().is_some_and(|x| x == "rs")
                && !TEST_FILES.iter().any(|t| p.file_name().is_some_and(|n| n == *t))
            {
                out.push(p);
            }
        }
    }

    #[test]
    fn the_lexer_finds_strings_and_skips_tests_comments_and_lifetimes() {
        let src = "fn a<'x>(s: &'x str) -> char { '\u{2192}' }\n// \"no\"\nconst T: &str = \"one \\\n     two \\u{25b8}\";\n#[cfg(test)]\nmod tests {\n    const N: &str = \"\u{2190}\";\n}\nconst R: &str = r#\"raw \"q\"\"#;\n";
        let got: Vec<(usize, String)> = literals(src).into_iter().map(|(l, t, _)| (l, t)).collect();
        assert_eq!(
            got,
            vec![
                (1, "\u{2192}".to_string()),
                (3, "one two \u{25b8}".to_string()),
                (9, "raw \"q\"".to_string()),
            ]
        );
    }

    #[test]
    fn every_glyph_in_ui_text_is_in_the_fonts() {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let has = |c: char| ctx.fonts(|f| f.has_glyphs(&egui::FontId::proportional(14.0), &c.to_string()));
        let mut files = Vec::new();
        rs_files(&Path::new(env!("CARGO_MANIFEST_DIR")).join("src"), &mut files);
        let mut missing: BTreeMap<char, Vec<String>> = BTreeMap::new();
        for f in files {
            let src = std::fs::read_to_string(&f).unwrap();
            for (line, text, at) in literals(&src) {
                if NOT_SHOWN.iter().any(|n| at.contains(n)) {
                    continue;
                }
                for c in text.chars().filter(|c| !c.is_ascii() && !c.is_whitespace()) {
                    if !has(c) {
                        let name = f.file_name().unwrap().to_string_lossy();
                        missing.entry(c).or_default().push(format!("{name}:{line}"));
                    }
                }
            }
        }
        assert!(missing.is_empty(), "glyphs the fonts lack, which would draw as boxes: {missing:#?}");
        // The icons that stand in for the ones they lack, inside plain text.
        use egui_phosphor::regular as ic;
        for icon in [ic::ARROW_RIGHT, ic::ARROW_LEFT, ic::DIAMOND, ic::INTERSECT] {
            assert!(icon.chars().all(has), "icon {icon:?} doesn't draw in text");
        }
    }
}

/// Settings ▸ Pies: a pie just added takes the keyboard for its name, and
/// the name lands when the field lets go.
#[cfg(test)]
mod custom_pie_tests {
    use super::*;
    use crate::input::pie::PieId;

    const SCREEN: Rect = Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1400.0, 1000.0));

    fn frame(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>) {
        let raw = egui::RawInput { screen_rect: Some(SCREEN), events, ..Default::default() };
        let _ = ctx.run(raw, |ctx| settings_window(st, ctx));
    }

    #[test]
    fn a_new_pies_name_takes_the_keys_at_once_and_lands_on_enter() {
        let mut st = AppState::for_test();
        st.shortcuts = crate::input::shortcuts::ShortcutMap::default();
        st.show_settings = true;
        st.settings_tab = SettingsTab::Pies;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut st, vec![]);
        // What New pie does.
        let p = st.shortcuts.add_pie([None; 8], None).unwrap();
        st.pie_name_focus = Some(p);
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![]);
        assert!(ctx.memory(|m| m.has_focus(egui::Id::new(("pie_name", p.key())))), "ready to type");
        let key = |k, m| egui::Event::Key { key: k, physical_key: Some(k), pressed: true, repeat: false, modifiers: m };
        frame(&ctx, &mut st, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        frame(&ctx, &mut st, vec![egui::Event::Text("Inking".into())]);
        assert_eq!(st.shortcuts.pie_name(p), "Pie 1", "kept aside while typing");
        frame(&ctx, &mut st, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        frame(&ctx, &mut st, vec![]);
        assert_eq!(st.shortcuts.pie_name(p), "Inking");
        assert!(st.pie_name_edit.is_none());
        // Cleared and let go: the pie's own name again.
        st.pie_name_focus = Some(p);
        frame(&ctx, &mut st, vec![]);
        frame(&ctx, &mut st, vec![key(egui::Key::A, egui::Modifiers::COMMAND)]);
        frame(&ctx, &mut st, vec![key(egui::Key::Backspace, egui::Modifiers::NONE)]);
        frame(&ctx, &mut st, vec![key(egui::Key::Enter, egui::Modifiers::NONE)]);
        frame(&ctx, &mut st, vec![]);
        assert_eq!(st.shortcuts.pie_name(p), "Pie 1");
    }

    /// Where each text shape reading exactly `text` is, in draw order (a
    /// popup's last).
    fn texts(ctx: &egui::Context, st: &mut AppState, text: &str) -> Vec<egui::Pos2> {
        fn walk(shape: &egui::Shape, text: &str, out: &mut Vec<egui::Pos2>) {
            match shape {
                egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, text, out)),
                egui::Shape::Text(t) if t.galley.text().trim() == text => out.push(t.visual_bounding_rect().center()),
                _ => {}
            }
        }
        let raw = egui::RawInput { screen_rect: Some(SCREEN), ..Default::default() };
        let mut out = Vec::new();
        for s in ctx.run(raw, |ctx| settings_window(st, ctx)).shapes {
            walk(&s.shape, text, &mut out);
        }
        out
    }

    fn click_at(ctx: &egui::Context, st: &mut AppState, at: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, st, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, st, vec![press(true)]);
        frame(ctx, st, vec![press(false)]);
        frame(ctx, st, vec![]);
    }

    #[test]
    fn a_built_in_pie_removes_and_adds_back_from_settings() {
        let mut st = AppState::for_test();
        st.shortcuts = crate::input::shortcuts::ShortcutMap::default();
        st.show_settings = true;
        st.settings_tab = SettingsTab::Pies;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        frame(&ctx, &mut st, vec![]);
        let add_back_label = theme::icon_text(ic::ARROW_COUNTER_CLOCKWISE, "Add back");
        assert!(texts(&ctx, &mut st, &add_back_label).is_empty(), "nothing removed yet");
        // Down to Tools and Timing, so all of it is in view.
        for p in PieId::ALL.into_iter().skip(2) {
            st.remove_pie(p);
        }
        let top = |ctx: &egui::Context, st: &mut AppState| {
            let trash = texts(ctx, st, ic::TRASH);
            trash.iter().copied().min_by(|a, b| a.y.total_cmp(&b.y)).expect("a Remove button")
        };
        // The first trash button is the Tools pie's, at the top.
        let first = top(&ctx, &mut st);
        click_at(&ctx, &mut st, first);
        assert!(!st.shortcuts.pie_exists(PieId::Tools));
        // Timing is the last left: its Remove does nothing.
        let last = top(&ctx, &mut st);
        click_at(&ctx, &mut st, last);
        assert!(st.shortcuts.pie_exists(PieId::Timing));
        let add_back = *texts(&ctx, &mut st, &add_back_label).first().expect("Add back shows");
        click_at(&ctx, &mut st, add_back);
        let item = *texts(&ctx, &mut st, "Tools").last().expect("Tools in the menu");
        click_at(&ctx, &mut st, item);
        assert!(st.shortcuts.pie_exists(PieId::Tools));
        assert_eq!(st.shortcuts.pie(PieId::Tools), PieId::Tools.defaults());
    }
}
