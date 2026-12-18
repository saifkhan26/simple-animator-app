//! Timeline layer tracks: a frame ruler over one row per layer, with every
//! drawing shown as a bar from its key to the next. The bars are where timing
//! gets edited — click to select (Shift for a rectangle, Ctrl to toggle), drag
//! to move (Ctrl to copy), drag a bar's right edge to retime, Delete or
//! Ctrl+Delete, and a right-click menu for the rest. A drag over empty space
//! picks what its box touches; so does a Shift-drag from anywhere, adding to
//! what is picked.
//!
//! One custom-painted widget rather than nested `ScrollArea`s, for two
//! reasons. egui has no frozen panes, and the header column has to stay put
//! while the frames scroll sideways, the ruler while the rows scroll down. And
//! the wheel over the Timeline scrubs frames or jumps drawings
//! (`shell::wheel_map`), so a `ScrollArea` in here would scroll and scrub on
//! the same notch. The tracks take only what the wheel map gives them —
//! zooming and panning, Ctrl and Alt by default — and the wheel over the
//! layer names, and leave the rest to the scrubber.

use std::collections::BTreeSet;

use egui::{pos2, vec2, Color32, CursorIcon, Id, Pos2, Rect, Sense, Stroke};
use egui_phosphor::regular as ic;

use crate::app::AppState;
use crate::doc::layer::CellId;
use crate::doc::project::{layer_retime, ripple_move, Block, CellReq};
use crate::input::shortcuts::{Action, WheelAction};
use crate::ui::shell::combo_text;
use crate::ui::theme;

/// Frame column width a fresh install starts at, in points.
pub const DEFAULT_FRAME_W: f32 = 16.0;
const MIN_FRAME_W: f32 = 6.0;
const MAX_FRAME_W: f32 = 48.0;
const ROW_H: f32 = 24.0;
const RULER_H: f32 = 20.0;
const HEADER_W: f32 = 132.0;
/// Space between a bar and the top and bottom of its row.
const BAR_INSET: f32 = 5.0;
/// Width of the grab zone at a bar's right end, in points.
const EDGE_GRAB: f32 = 5.0;
/// How close to an edge a drag gets before the tracks scroll that way.
const AUTOSCROLL_ZONE: f32 = 20.0;
/// Frames kept between the playhead and the edge when following it.
const FOLLOW_MARGIN: f32 = 3.0;
/// Frames of room past the end, so the last drawing's edge can be dragged
/// out beyond it.
const END_SLACK: f32 = 4.0;
/// Stand-in id for the blank cell a previewed retime would allocate.
const PREVIEW_BLANK: CellId = CellId::MAX;
/// How long the pointer rests on a bar before its details show, in seconds.
const HOVER_DELAY: f32 = 0.5;
/// Where `show` leaves this frame's header rect for the wheel scrubber.
const HEADER_RECT_KEY: &str = "tracks_header_rect";

// The tracks sit in an inset well, a step below the panel the way the app's
// inputs sit on theirs: the theme's own surfaces and its one accent, nothing
// new (`theme::well`, `row_line`, `bar`).
const WELL_ROUNDING: f32 = 6.0;
const BAR_ROUNDING: f32 = 4.0;
/// Thickness of the scroll thumbs along the bottom and right edges.
const THUMB: f32 = 4.0;

/// The active layer's row, lifted just enough to find.
fn active_tint() -> Color32 {
    theme::accent().gamma_multiply(0.07)
}

/// A drag in progress in the tracks.
#[derive(Clone, Copy, Debug)]
pub enum TrackDrag {
    /// Moving the selection — or copying it, if Ctrl is down at release —
    /// picked up at this (layer, frame).
    Body { grab: (usize, usize) },
    /// Stretching one drawing's hold by its right edge.
    Edge { block: Block },
    /// Moving `layer`'s transform key off frame `from` — or copying it, if
    /// Alt is down at release, as the ruler's camera keys do.
    Pose { layer: usize, from: usize },
    /// Drawing a box round drawings to pick them, from this spot on the
    /// sheet — in frames and rows, so it stays put as the tracks scroll or
    /// zoom under the drag. With `add`, on top of what is picked already.
    Box { frame: f32, row: f32, add: bool },
}

/// This frame's header column, if the tracks drew one. The wheel scrolls the
/// rows there instead of scrubbing.
pub fn header_rect(ctx: &egui::Context) -> Option<Rect> {
    let (pass, rect): (u64, Rect) = ctx.data(|d| d.get_temp(Id::new(HEADER_RECT_KEY)))?;
    (pass == ctx.cumulative_pass_nr()).then_some(rect)
}

/// Screen mapping for this frame.
#[derive(Clone, Copy)]
struct Geo<'a> {
    tracks: Rect,
    fw: f32,
    scroll: egui::Vec2,
    n_layers: usize,
    frame_count: usize,
    /// The layers that get a row, top first, as the Layers panel lists them:
    /// a folded group's layers have none.
    rows: &'a [usize],
    /// Each layer's row: its own, or for a folded group's layer, the group's.
    row_of: &'a [usize],
}

impl Geo<'_> {
    fn x(&self, frame: f32) -> f32 {
        self.tracks.min.x + frame * self.fw - self.scroll.x
    }

    /// Frame under screen `x`, unclamped.
    fn frame_at(&self, x: f32) -> isize {
        ((x - self.tracks.min.x + self.scroll.x) / self.fw).floor() as isize
    }

    /// Frame under screen `x`, clamped onto the timeline.
    fn frame_on_sheet(&self, x: f32) -> usize {
        self.frame_at(x).clamp(0, self.frame_count as isize - 1) as usize
    }

    /// Frame boundary nearest screen `x`.
    fn boundary_at(&self, x: f32) -> isize {
        ((x - self.tracks.min.x + self.scroll.x) / self.fw).round() as isize
    }

    /// Where screen point `p` is on the sheet, in frames and rows.
    fn spot(&self, p: Pos2) -> (f32, f32) {
        let q = p - self.tracks.min + self.scroll;
        (q.x / self.fw, q.y / ROW_H)
    }

    /// Screen point of a spot on the sheet.
    fn at_spot(&self, frame: f32, row: f32) -> Pos2 {
        pos2(self.x(frame), self.tracks.min.y + row * ROW_H - self.scroll.y)
    }

    /// Top of layer `layer`'s row. The top layer is drawn first, matching the
    /// Layers panel.
    fn row_y(&self, layer: usize) -> f32 {
        let r = self.row_of.get(layer).copied().unwrap_or(0);
        self.tracks.min.y + r as f32 * ROW_H - self.scroll.y
    }


    fn row(&self, layer: usize) -> Rect {
        let y = self.row_y(layer);
        Rect::from_min_max(pos2(self.tracks.min.x, y), pos2(self.tracks.max.x, y + ROW_H))
    }

    /// Layer under screen `y`, or `None` off the rows.
    fn layer_at(&self, y: f32) -> Option<usize> {
        let r = ((y - self.tracks.min.y + self.scroll.y) / ROW_H).floor();
        (r >= 0.0).then(|| self.rows.get(r as usize).copied()).flatten()
    }

    /// Layer under screen `y`, clamped onto the sheet.
    fn layer_on_sheet(&self, y: f32) -> usize {
        let r = ((y - self.tracks.min.y + self.scroll.y) / ROW_H).floor() as isize;
        self.rows[r.clamp(0, self.rows.len() as isize - 1) as usize]
    }

    /// Bar for frames `start..end` on `layer`.
    fn bar(&self, layer: usize, start: usize, end: usize) -> Rect {
        let row = self.row(layer);
        Rect::from_min_max(
            pos2(self.x(start as f32) + 1.0, row.min.y + BAR_INSET),
            pos2(self.x(end as f32) - 1.0, row.max.y - BAR_INSET),
        )
    }
}

/// What the pointer is over in the tracks.
#[derive(Clone, Copy)]
struct Hit {
    layer: usize,
    frame: usize,
    block: Option<Block>,
    /// On the grab zone at the block's right end.
    edge: bool,
}

fn hit_test(state: &AppState, g: &Geo, p: Pos2) -> Option<Hit> {
    if !g.tracks.contains(p) {
        return None;
    }
    let layer = g.layer_at(p.y)?;
    let f = g.frame_at(p.x);
    if f < 0 || f as usize >= g.frame_count {
        return None;
    }
    let frame = f as usize;
    // A gap is empty space: nothing there to pick, drag or retime.
    let block = state
        .project
        .block_at(layer, frame)
        .filter(|b| !is_gap(state, b.layer, b.start));
    let edge = block.is_some_and(|b| {
        let span = b.span(g.frame_count);
        let zone = EDGE_GRAB.min(span.len() as f32 * g.fw / 3.0).max(2.0);
        p.x >= g.x(span.end as f32) - zone
    });
    Some(Hit {
        layer,
        frame,
        block,
        edge,
    })
}

/// Whether the key on `start` of `layer` is a gap — a blank cell, not one
/// made on purpose to draw on — which the tracks show as the empty space it
/// is. Known blanks only ([`AppState::known_gap`]): `paint` scans what is on
/// show.
fn is_gap(state: &AppState, layer: usize, start: usize) -> bool {
    state
        .project
        .layers
        .get(layer)
        .and_then(|l| l.exposures.get(start).copied().flatten())
        .is_some_and(|id| state.known_gap(id))
}

/// Whether `layer` has a key on `frame` that shows a drawing, not a gap.
fn drawing_key(state: &AppState, layer: usize, frame: usize) -> bool {
    state.project.layers[layer].is_key(frame) && !is_gap(state, layer, frame)
}

/// Height of the strip along a row's bottom edge where a transform key's
/// diamond is picked up, in points. The diamonds sit 2.5 up from the edge,
/// in the gap under the bars.
const POSE_GRAB_H: f32 = 7.0;

/// The transform key whose diamond is under `p`, as (layer, frame). None on
/// a locked layer: its keys aren't there to move.
fn pose_at(state: &AppState, g: &Geo, p: Pos2) -> Option<(usize, usize)> {
    if !g.tracks.contains(p) {
        return None;
    }
    let layer = g.layer_at(p.y)?;
    let f = usize::try_from(g.frame_at(p.x)).ok().filter(|&f| f < g.frame_count)?;
    let low = p.y >= g.row_y(layer) + ROW_H - POSE_GRAB_H;
    let keyed = state.project.layers[layer].has_transform_key(f) && !state.project.locked_eff(layer);
    (low && keyed).then_some((layer, f))
}

/// What letting go right now would do.
#[derive(Clone, Copy)]
enum Target {
    Body {
        dl: isize,
        df: isize,
        /// (layer, frame) the grabbed frame lands on.
        cursor: (usize, usize),
        moved: bool,
        ok: bool,
    },
    Edge {
        block: Block,
        old_len: usize,
        new_len: usize,
    },
    Pose {
        layer: usize,
        from: usize,
        to: usize,
    },
    Box {
        rect: Rect,
        add: bool,
    },
}

/// What a box over `rect` picks: every drawing whose bar it touches, on the
/// rows there are. With `add`, what is picked already as well.
fn boxed(state: &AppState, g: &Geo, rect: Rect, add: bool) -> BTreeSet<(usize, usize)> {
    let mut out = if add { state.track_sel.clone() } else { BTreeSet::new() };
    for &layer in g.rows {
        if !g.row(layer).intersects(rect) {
            continue;
        }
        for b in state.project.blocks(layer) {
            let s = b.span(g.frame_count);
            if g.bar(layer, s.start, s.end).intersects(rect) && !is_gap(state, layer, b.start) {
                out.insert((layer, b.start));
            }
        }
    }
    out
}

fn drag_target(state: &AppState, g: &Geo, drag: TrackDrag, p: Pos2, copy: bool) -> Option<Target> {
    match drag {
        TrackDrag::Body { grab } => {
            let sel = state.track_selection();
            let min_l = sel.iter().map(|s| s.0).min()? as isize;
            let max_l = sel.iter().map(|s| s.0).max()? as isize;
            let min_f = sel.iter().map(|s| s.1).min()? as isize;
            // Clamped so the selection stops at the sheet's edges instead of
            // turning red there. The drawings land back to back from the
            // first one, so only it has to stay on the sheet — and one frame
            // past the end, in the slack, appends them.
            let mut dl = (g.layer_on_sheet(p.y) as isize - grab.0 as isize)
                .clamp(-min_l, g.n_layers as isize - 1 - max_l);
            let mut df = (g.frame_at(p.x) - grab.1 as isize)
                .clamp(-min_f, g.frame_count as isize - min_f);
            // Shift, pressed partway, keeps them on their layers or on their
            // frames, whichever way the pointer has gone further from the
            // frame it grabbed.
            if state.axis_lock_on() {
                let sideways = (p.x - g.x(grab.1 as f32 + 0.5)).abs();
                let across = (p.y - (g.row_y(grab.0) + ROW_H * 0.5)).abs();
                if sideways >= across {
                    dl = 0;
                } else {
                    df = 0;
                }
            }
            let moved = copy || dl != 0 || df != 0;
            Some(Target::Body {
                dl,
                df,
                cursor: (
                    (grab.0 as isize + dl) as usize,
                    (grab.1 as isize + df) as usize,
                ),
                moved,
                ok: moved && state.project.can_move_blocks(&sel, dl, df, copy),
            })
        }
        TrackDrag::Edge { block } => {
            let old_len = block.len.unwrap_or(g.frame_count - block.start);
            let new_len = (g.boundary_at(p.x) - block.start as isize).max(1) as usize;
            Some(Target::Edge {
                block,
                old_len,
                new_len,
            })
        }
        TrackDrag::Pose { layer, from } => Some(Target::Pose { layer, from, to: g.frame_on_sheet(p.x) }),
        // Kept to the tracks, so nothing out of sight is picked: past an edge
        // they scroll, and bring it in.
        TrackDrag::Box { frame, row, add } => Some(Target::Box {
            rect: Rect::from_two_pos(g.at_spot(frame, row), g.tracks.clamp(p)),
            add,
        }),
    }
}

/// (start, end, cell) for every drawing in one layer's exposures.
fn bars(exposures: &[Option<CellId>]) -> Vec<(usize, usize, CellId)> {
    let keys: Vec<(usize, CellId)> = exposures
        .iter()
        .enumerate()
        .filter_map(|(f, e)| e.map(|id| (f, id)))
        .collect();
    keys.iter()
        .enumerate()
        .map(|(i, &(s, id))| (s, keys.get(i + 1).map_or(exposures.len(), |k| k.0), id))
        .collect()
}

/// The tracks: ruler, layer headers and drawing bars. Fills the width it is
/// given.
pub fn show(state: &mut AppState, ui: &mut egui::Ui) {
    let n_layers = state.project.layers.len();
    if n_layers == 0 {
        return;
    }
    let ctx = ui.ctx().clone();
    let id = ui.id().with("tracks");
    let fc = state.project.frame_count.max(1);
    state.track_frame_w = state.track_frame_w.clamp(MIN_FRAME_W, MAX_FRAME_W);

    // Fill whatever the panel gives: dragging its edge is how more layers or
    // more frames come into view.
    let avail = ui.available_size();
    let size = vec2(avail.x.max(HEADER_W + 80.0), avail.y.max(RULER_H + ROW_H));
    let (outer, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(outer, WELL_ROUNDING, theme::well());
    let corner = Rect::from_min_size(outer.min, vec2(HEADER_W, RULER_H));
    let ruler = Rect::from_min_max(pos2(corner.max.x, outer.min.y), pos2(outer.max.x, corner.max.y));
    let header = Rect::from_min_max(pos2(outer.min.x, corner.max.y), pos2(corner.max.x, outer.max.y));
    let tracks = Rect::from_min_max(corner.max, outer.max);
    // Read outside `data_mut`: the context's lock is not re-entrant, and
    // asking it anything from inside that closure deadlocks.
    let pass = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| d.insert_temp(Id::new(HEADER_RECT_KEY), (pass, header)));

    wheel(state, ui, ruler.union(tracks), header);
    follow_cursor(state, ui, tracks, id);
    let rows = state.project.panel_rows();
    clamp_scroll(state, tracks, fc, rows.len());
    let row_of: Vec<usize> = (0..n_layers)
        .map(|li| {
            let r = state.project.panel_row_of(li);
            rows.iter().position(|&x| x == r).unwrap_or(0)
        })
        .collect();

    let g = Geo {
        tracks,
        fw: state.track_frame_w,
        scroll: state.track_scroll,
        n_layers,
        frame_count: fc,
        rows: &rows,
        row_of: &row_of,
    };

    corner_ui(state, ui, corner, id);
    ruler_ui(state, ui, &g, ruler, id);
    header_ui(state, ui, &g, header, id);

    let resp = ui.interact(tracks, id.with("area"), Sense::click_and_drag());
    let (pointer, mods) = ui.input(|i| (i.pointer.interact_pos(), i.modifiers));
    // Keys copy on Alt, the ruler's way; drawings on Ctrl.
    let copy = match state.track_drag {
        Some(TrackDrag::Pose { .. }) => mods.alt,
        _ => mods.command,
    };

    if resp.clicked() || resp.secondary_clicked() || resp.drag_started() {
        state.canvas_has_keys = false;
    }
    if resp.clicked() {
        if let Some(h) = resp.interact_pointer_pos().and_then(|p| hit_test(state, &g, p)) {
            click(state, h, mods);
        }
    }
    if resp.secondary_clicked() {
        // The menu acts on the selection and on the slot it was opened over,
        // so both follow the right-click first.
        if let Some(h) = resp.interact_pointer_pos().and_then(|p| hit_test(state, &g, p)) {
            match h.block {
                Some(b) => {
                    if !state.track_sel.contains(&(b.layer, b.start)) {
                        state.track_sel = [(b.layer, b.start)].into_iter().collect();
                        state.track_anchor = Some((h.layer, h.frame));
                    }
                }
                // On empty space the menu mustn't act on drawings picked
                // somewhere else.
                None => state.track_sel.clear(),
            }
            state.project.current_layer = h.layer;
            state.project.goto(h.frame);
        }
    }
    if resp.drag_started() {
        let origin = ui.input(|i| i.pointer.press_origin());
        // Shift draws a box wherever it starts: a busy layer has no empty
        // space to start one in.
        let free = |p: Pos2| {
            let on_bar = hit_test(state, &g, p).is_some_and(|h| h.block.is_some());
            mods.shift || (!on_bar && pose_at(state, &g, p).is_none())
        };
        let spot = origin.filter(|&p| resp.drag_started_by(egui::PointerButton::Primary) && free(p));
        if let Some((frame, row)) = spot.map(|p| g.spot(p)) {
            let add = mods.shift || mods.command;
            state.track_drag = Some(TrackDrag::Box { frame, row, add });
        } else if let Some((layer, from)) = origin.and_then(|p| pose_at(state, &g, p)) {
            state.track_drag = Some(TrackDrag::Pose { layer, from });
            state.playback.stop();
            state.drag_began();
        } else if let Some(h) = origin.and_then(|p| hit_test(state, &g, p)) {
            if let Some(b) = h.block {
                state.track_drag = Some(if h.edge {
                    TrackDrag::Edge { block: b }
                } else {
                    // Grabbing an unselected drawing drags it alone, as a
                    // file manager does.
                    if !state.track_sel.contains(&(b.layer, b.start)) {
                        state.track_sel = [(b.layer, b.start)].into_iter().collect();
                        state.track_anchor = Some((h.layer, h.frame));
                    }
                    TrackDrag::Body {
                        grab: (h.layer, h.frame),
                    }
                });
                state.playback.stop();
                state.drag_began();
            }
        }
    }

    let mut target = match (state.track_drag, pointer) {
        (Some(drag), Some(p)) if resp.dragged() || resp.drag_stopped() => {
            drag_target(state, &g, drag, p, copy)
        }
        _ => None,
    };

    if resp.drag_stopped() {
        // Applied, then forgotten: the selection now sits where it landed,
        // so this frame's preview would offset it a second time.
        let applied = target.take();
        if state.track_drag.take().is_some() {
            match applied {
                Some(Target::Body {
                    dl,
                    df,
                    cursor,
                    ok: true,
                    ..
                }) => state.move_track_selection(dl, df, copy, cursor),
                Some(Target::Edge { block, new_len, .. }) => state.retime_track_block(block, new_len),
                Some(Target::Pose { layer, from, to }) => state.move_transform_key(layer, from, to, copy),
                Some(Target::Box { rect, add }) => state.track_sel = boxed(state, &g, rect, add),
                _ => {}
            }
        }
    } else if resp.dragged() && state.track_drag.is_some() {
        if let Some(p) = pointer {
            let rows = matches!(target, Some(Target::Body { .. } | Target::Box { .. }));
            autoscroll(state, &ctx, tracks, p, rows);
        }
    }

    // What the pointer is doing decides the cursor.
    let hover = if resp.hovered() {
        pointer.and_then(|p| hit_test(state, &g, p))
    } else {
        None
    };
    // A diamond that can be picked up says so by growing under the pointer.
    let hot_pose = match state.track_drag {
        None if resp.hovered() => pointer.and_then(|p| pose_at(state, &g, p)),
        _ => None,
    };
    match target {
        Some(Target::Body { moved, ok, .. }) => ctx.set_cursor_icon(match (moved, ok) {
            (true, false) => CursorIcon::NoDrop,
            (true, true) if copy => CursorIcon::Copy,
            _ => CursorIcon::Grabbing,
        }),
        Some(Target::Edge { .. }) => ctx.set_cursor_icon(CursorIcon::ResizeHorizontal),
        Some(Target::Box { .. }) => ctx.set_cursor_icon(CursorIcon::Crosshair),
        Some(Target::Pose { .. }) if copy => ctx.set_cursor_icon(CursorIcon::Copy),
        Some(Target::Pose { .. }) => ctx.set_cursor_icon(CursorIcon::Grabbing),
        None if hot_pose.is_some() => ctx.set_cursor_icon(CursorIcon::Grab),
        None if hover.is_some_and(|h| h.edge) => ctx.set_cursor_icon(CursorIcon::ResizeHorizontal),
        None => {}
    }

    let dragging = state.track_drag.is_some();
    // What a box would pick is lit as it is drawn, and picked on release.
    let lit = match target {
        Some(Target::Box { rect, add }) => Some(boxed(state, &g, rect, add)),
        _ => None,
    };
    paint(state, ui, &g, target, copy, hover.filter(|_| !dragging), hot_pose, lit.as_ref());
    well_lines(ui, outer, header, ruler);
    scrollbars(state, ui, &g, id);

    if let (Some(t), Some(p)) = (target.filter(|_| state.track_drag.is_some()), pointer) {
        let text = match &lit {
            Some(picked) => Some(picked.len()).filter(|&n| n > 0).map(drawings),
            None => drag_label(state, t, copy),
        };
        if let Some(text) = text {
            pointer_label(&ctx, id, p, text);
        }
    }

    resp.context_menu(|ui| context_menu(state, ui));
    // A label of our own, offset from the pointer, rather than egui's
    // at-pointer tooltip: on the frame that tooltip first appears it can sit
    // over the pointer, and a press then lands on it instead of the bar.
    let idle = state.track_drag.is_none()
        && !resp.context_menu_opened()
        && !ui.input(|i| i.pointer.any_down());
    let over = hot_pose.is_some() || hover.is_some_and(|h| h.block.is_some());
    if let (true, true, Some(p)) = (idle, over, pointer) {
        let still = ui.input(|i| i.pointer.time_since_last_movement());
        if still >= HOVER_DELAY {
            let text = match (hot_pose, hover.and_then(|h| h.block)) {
                (Some((_, f)), _) => {
                    format!("Transform key · frame {f}\nDrag to move it, Alt-drag to copy it.")
                }
                (None, Some(b)) => hover_text(state, b),
                (None, None) => String::new(),
            };
            pointer_label(&ctx, id.with("hover"), p, text);
        } else {
            ctx.request_repaint_after(std::time::Duration::from_secs_f32(HOVER_DELAY - still));
        }
    }
}

/// A plain click selects the drawing under it, Shift-click selects every
/// drawing in the rectangle back to the last plain click, Ctrl-click toggles
/// one. All three move the cursor there.
fn click(state: &mut AppState, h: Hit, mods: egui::Modifiers) {
    let key = h.block.map(|b| (b.layer, b.start));
    if mods.command {
        if let Some(k) = key {
            if !state.track_sel.remove(&k) {
                state.track_sel.insert(k);
            }
        }
    } else if let (true, Some((al, af))) = (mods.shift, state.track_anchor) {
        let (l0, l1) = (al.min(h.layer), al.max(h.layer));
        let (f0, f1) = (af.min(h.frame), af.max(h.frame));
        let fc = state.project.frame_count;
        let picked: Vec<(usize, usize)> = (l0..=l1)
            .flat_map(|l| state.project.blocks(l))
            .filter(|b| {
                let s = b.span(fc);
                s.start <= f1 && s.end > f0 && !is_gap(state, b.layer, b.start)
            })
            .map(|b| (b.layer, b.start))
            .collect();
        state.track_sel = picked.into_iter().collect();
    } else {
        state.track_sel = key.into_iter().collect();
        state.track_anchor = Some((h.layer, h.frame));
    }
    state.project.current_layer = h.layer;
    state.project.goto(h.frame);
}

/// The wheel over the tracks, where the wheel map gives it to them: Zoom
/// widens the frames about the pointer, Pan timeline scrolls them sideways,
/// as a sideways trackpad swipe does too. Any wheel over the layer names
/// scrolls the rows. The rest over the frames is left alone — that is
/// `shell::wheel_map`'s.
fn wheel(state: &mut AppState, ui: &egui::Ui, frames: Rect, header: Rect) {
    let Some(p) = ui.input(|i| i.pointer.hover_pos()) else {
        return;
    };
    // A popup or another window over the tracks keeps its own wheel.
    if ui.ctx().layer_id_at(p) != Some(ui.layer_id()) {
        return;
    }
    let (over_frames, over_header) = (frames.contains(p), header.contains(p));
    if !over_frames && !over_header {
        return;
    }
    let (delta, mods) = ui.input(|i| {
        let mut d = egui::Vec2::ZERO;
        for e in &i.events {
            if let egui::Event::MouseWheel { unit, delta, .. } = e {
                d += *delta
                    * match unit {
                        egui::MouseWheelUnit::Point => 1.0,
                        egui::MouseWheelUnit::Line => 40.0,
                        egui::MouseWheelUnit::Page => 200.0,
                    };
            }
        }
        (d, i.modifiers)
    });
    if delta == egui::Vec2::ZERO {
        return;
    }
    if over_header {
        state.track_scroll.y -= delta.y;
        return;
    }
    match state.shortcuts.wheel_action(mods) {
        WheelAction::Zoom => {
            let old = state.track_frame_w;
            let new = (old * 1.15f32.powf(delta.y / 40.0)).clamp(MIN_FRAME_W, MAX_FRAME_W);
            // Keep the frame under the pointer where it is.
            let at = (p.x - frames.min.x + state.track_scroll.x) / old;
            state.track_frame_w = new;
            state.track_scroll.x = at * new - (p.x - frames.min.x);
        }
        WheelAction::PanTimeline => state.track_scroll.x -= delta.x + delta.y,
        // Under Shift a Mac turns the wheel sideways, and `wheel_map` takes
        // that as the wheel; a sideways swipe pans only without it.
        _ if mods.shift => {}
        _ => state.track_scroll.x -= delta.x,
    }
}

/// Bring the playhead and the active layer into view when either changes —
/// only then, so the tracks can still be scrolled away from them freely.
fn follow_cursor(state: &mut AppState, ui: &egui::Ui, tracks: Rect, id: Id) {
    let key = id.with("follow");
    let cur = (state.project.current_frame, state.project.current_layer);
    let last: Option<(usize, usize)> = ui.data(|d| d.get_temp(key));
    if last == Some(cur) {
        return;
    }
    ui.data_mut(|d| d.insert_temp(key, cur));
    if state.track_drag.is_some() {
        return;
    }
    let fw = state.track_frame_w;
    let margin = FOLLOW_MARGIN * fw;
    let s = &mut state.track_scroll;
    let x0 = cur.0 as f32 * fw;
    if x0 - margin < s.x {
        s.x = x0 - margin;
    } else if x0 + fw + margin > s.x + tracks.width() {
        s.x = x0 + fw + margin - tracks.width();
    }
    let row = state.project.panel_row_of(cur.1);
    let rows = state.project.panel_rows();
    let y0 = rows.iter().position(|&r| r == row).unwrap_or(0) as f32 * ROW_H;
    if y0 < s.y {
        s.y = y0;
    } else if y0 + ROW_H > s.y + tracks.height() {
        s.y = y0 + ROW_H - tracks.height();
    }
}

fn clamp_scroll(state: &mut AppState, tracks: Rect, fc: usize, n_layers: usize) {
    let w = (fc as f32 + END_SLACK) * state.track_frame_w;
    let h = n_layers as f32 * ROW_H;
    let s = &mut state.track_scroll;
    s.x = s.x.clamp(0.0, (w - tracks.width()).max(0.0));
    s.y = s.y.clamp(0.0, (h - tracks.height()).max(0.0));
}

/// Scroll toward whichever edge a drag is pressing against. Rows only for a
/// move: a retime stays on its own layer.
fn autoscroll(state: &mut AppState, ctx: &egui::Context, tracks: Rect, p: Pos2, rows: bool) {
    let push = |lo: f32, hi: f32, v: f32| -> f32 {
        if v > hi - AUTOSCROLL_ZONE {
            ((v - (hi - AUTOSCROLL_ZONE)) / AUTOSCROLL_ZONE).min(2.0)
        } else if v < lo + AUTOSCROLL_ZONE {
            -((lo + AUTOSCROLL_ZONE - v) / AUTOSCROLL_ZONE).min(2.0)
        } else {
            0.0
        }
    };
    let dx = push(tracks.min.x, tracks.max.x, p.x) * state.track_frame_w * 0.5;
    let dy = if rows {
        push(tracks.min.y, tracks.max.y, p.y) * ROW_H * 0.25
    } else {
        0.0
    };
    if dx != 0.0 || dy != 0.0 {
        state.track_scroll += vec2(dx, dy);
        ctx.request_repaint();
    }
}

/// Above the layer names: a label, and zoom buttons — the wheel can do the
/// same, but a gesture nobody can see is one nobody finds.
fn corner_ui(state: &mut AppState, ui: &mut egui::Ui, corner: Rect, id: Id) {
    let painter = ui.painter_at(corner);
    painter.text(
        pos2(corner.min.x + 10.0, corner.center().y),
        egui::Align2::LEFT_CENTER,
        "Layers",
        egui::FontId::proportional(10.5),
        theme::text_muted(),
    );
    let size = vec2(18.0, 16.0);
    let plus = Rect::from_min_size(
        pos2(corner.max.x - size.x - 4.0, corner.center().y - size.y / 2.0),
        size,
    );
    let minus = plus.translate(vec2(-(size.x + 1.0), 0.0));
    // Name the wheel that zooms, as the map has it now.
    let on_wheel = state
        .shortcuts
        .wheel_slot_of(WheelAction::Zoom)
        .map(|s| format!(" ({})", s.label()))
        .unwrap_or_default();
    let narrower = format!("Narrower frames{on_wheel}");
    let wider = format!("Wider frames{on_wheel}");
    for (rect, glyph, factor, tip) in [
        (minus, ic::MAGNIFYING_GLASS_MINUS, 1.0 / 1.25, narrower.as_str()),
        (plus, ic::MAGNIFYING_GLASS_PLUS, 1.25, wider.as_str()),
    ] {
        let r = ui.interact(rect, id.with(glyph), Sense::click()).on_hover_text(tip);
        if r.hovered() {
            painter.rect_filled(rect, 4.0, theme::bg_hover());
        }
        let color = if r.hovered() { theme::text() } else { theme::text_muted() };
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            glyph,
            egui::FontId::proportional(11.0),
            color,
        );
        if r.clicked() {
            state.track_frame_w = (state.track_frame_w * factor).clamp(MIN_FRAME_W, MAX_FRAME_W);
        }
    }
}

/// Height of the strip along the ruler's bottom edge where a camera key's
/// dot is picked up, in points. The dots sit 3 up from the edge.
const KEY_GRAB_H: f32 = 8.0;

/// Frame numbers, camera keys, a loop range that isn't the whole timeline,
/// and the playhead as an accent pill carrying its frame number. Click or drag
/// to scrub — except a drag that starts on a camera key's dot, which takes
/// the key along the timeline instead (Alt leaves a copy behind). A
/// right-click sets the loop range ([`loop_menu`]).
fn ruler_ui(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, ruler: Rect, id: Id) {
    let resp = ui.interact(ruler, id.with("ruler"), Sense::click_and_drag());
    // The camera key whose dot is under `p`, if one is.
    let key_under = |state: &AppState, p: Pos2| -> Option<usize> {
        let f = g.frame_at(p.x);
        let on_strip = p.y >= ruler.max.y - KEY_GRAB_H && p.y <= ruler.max.y;
        (on_strip && f >= 0 && (f as usize) < g.frame_count && state.project.has_camera_key(f as usize))
            .then_some(f as usize)
    };
    if resp.drag_started() {
        let pressed = ui.input(|i| i.pointer.press_origin());
        state.cam_key_drag = pressed
            .and_then(|p| key_under(state, p))
            .map(|from| crate::app::CamKeyDrag { from, to: from });
    }
    let copy_key = ui.input(|i| i.modifiers.alt);
    if let Some(mut d) = state.cam_key_drag {
        if resp.dragged() {
            if let Some(p) = resp.interact_pointer_pos() {
                d.to = g.frame_on_sheet(p.x);
                state.cam_key_drag = Some(d);
                autoscroll(state, ui.ctx(), ruler, p, false);
            }
        } else {
            // Let go — or the drag ended somewhere this never heard of.
            state.cam_key_drag = None;
            if resp.drag_stopped() {
                state.move_camera_key(d.from, d.to, copy_key);
            }
        }
    } else if resp.clicked() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            state.project.goto(g.frame_on_sheet(p.x));
            if resp.dragged() {
                autoscroll(state, ui.ctx(), ruler, p, false);
            }
        }
    }
    // The menu is about the frame it was opened over, wherever the playhead
    // is, and the playhead stays.
    let menu_frame = id.with("ruler_menu_frame");
    if resp.secondary_clicked() {
        if let Some(p) = resp.interact_pointer_pos() {
            ui.data_mut(|d| d.insert_temp(menu_frame, g.frame_on_sheet(p.x)));
        }
    }
    resp.context_menu(|ui| {
        let frame = ui.data(|d| d.get_temp::<usize>(menu_frame)).unwrap_or(0);
        loop_menu(state, ui, frame);
    });
    let key_drag = state.cam_key_drag;
    // A dot that can be picked up says so by growing under the pointer.
    let hot_key = match key_drag {
        Some(_) => None,
        None => resp.hover_pos().and_then(|p| key_under(state, p)),
    };

    let painter = ui.painter_at(ruler);
    let fc = g.frame_count;
    let cur = state.project.current_frame;

    // The playhead's pill, laid out first so the numbers can step around it.
    let pill_text = painter.layout_no_wrap(
        format!("{cur}"),
        egui::FontId::proportional(10.5),
        theme::accent_text(),
    );
    let pill_h = RULER_H - 6.0;
    let pill = Rect::from_center_size(
        pos2(g.x(cur as f32 + 0.5), ruler.center().y),
        vec2((pill_text.size().x + 10.0).max(g.fw - 2.0), pill_h),
    );

    // A number every `step` frames, however far out the zoom.
    let step = [1usize, 2, 5, 10, 20, 50, 100, 200, 500]
        .into_iter()
        .find(|&s| s as f32 * g.fw >= 30.0)
        .unwrap_or(1000);
    let first = (g.frame_at(ruler.min.x).max(0) as usize).min(fc);
    let last = (g.frame_at(ruler.max.x).max(0) as usize + 1).min(fc);
    for f in first..last {
        let x = g.x(f as f32);
        if g.fw >= 9.0 || f % step == 0 {
            let tick = if f % step == 0 { 4.0 } else { 2.0 };
            painter.vline(
                x,
                (ruler.max.y - tick)..=ruler.max.y,
                Stroke::new(1.0, theme::stroke_thin()),
            );
        }
        if f % step != 0 || f == cur {
            continue;
        }
        let label = painter.layout_no_wrap(
            format!("{f}"),
            egui::FontId::proportional(10.0),
            theme::text_muted(),
        );
        let at = pos2(
            g.x(f as f32 + 0.5) - label.size().x / 2.0,
            ruler.center().y - label.size().y / 2.0 - 1.0,
        );
        let rect = Rect::from_min_size(at, label.size());
        if !rect.expand(2.0).intersects(pill) {
            painter.galley(at, label, theme::text_muted());
        }
    }

    // The loop range, when it isn't everything: a bar along the bottom, a
    // post at each end, and the frames it leaves out shaded.
    let (lo, hi) = (state.project.loop_start, state.project.loop_end.min(fc));
    if lo < hi && (lo, hi) != (0, fc) {
        let (x0, x1) = (g.x(lo as f32), g.x(hi as f32));
        let color = theme::accent().gamma_multiply(0.6);
        for (a, b) in [(g.x(0.0), x0), (x1, g.x(fc as f32))] {
            let out = Rect::from_min_max(pos2(a, ruler.min.y), pos2(b, ruler.max.y));
            painter.rect_filled(out, 0.0, Color32::from_black_alpha(40));
        }
        let bar = Rect::from_min_max(pos2(x0, ruler.max.y - 3.0), pos2(x1, ruler.max.y - 1.0));
        painter.rect_filled(bar, 1.0, color);
        for x in [x0 + 0.75, x1 - 0.75] {
            painter.vline(x, (ruler.min.y + 3.0)..=(ruler.max.y - 1.0), Stroke::new(1.5, color));
        }
    }
    for k in &state.project.camera_keys {
        if k.frame < fc {
            let c = pos2(g.x(k.frame as f32 + 0.5), ruler.max.y - 3.0);
            // The key being carried off is faded where it was — unless a
            // copy is being made, when it stays.
            let lifted = !copy_key && key_drag.is_some_and(|d| d.from == k.frame && d.to != d.from);
            let color = if lifted { theme::key_camera().gamma_multiply(0.35) } else { theme::key_camera() };
            let r = if hot_key == Some(k.frame) { 3.0 } else { 1.8 };
            painter.circle_filled(c, r, color);
        }
    }
    if let Some(d) = key_drag {
        // Where it lands if let go now.
        let c = pos2(g.x(d.to as f32 + 0.5), ruler.max.y - 3.0);
        painter.circle_filled(c, 3.0, theme::key_camera());
    }
    // The active grid's keys, in its own colour, beside the camera's — while
    // grids are on show. Diamonds, as the grids' own key marks are.
    if let Some((frames, color)) = crate::ui::shell::grid_key_marks(state) {
        for f in frames.into_iter().filter(|&f| f < fc) {
            let beside = state.project.has_camera_key(f);
            let x = g.x(f as f32 + 0.5) - if beside { 4.0 } else { 0.0 };
            let c = pos2(x, ruler.max.y - 3.0);
            let r = 2.2;
            let diamond = vec![
                c + vec2(0.0, -r),
                c + vec2(r, 0.0),
                c + vec2(0.0, r),
                c + vec2(-r, 0.0),
            ];
            painter.add(egui::Shape::convex_polygon(diamond, color, Stroke::NONE));
        }
    }

    // Past the end, as in the tracks below.
    let end_x = g.x(fc as f32);
    if end_x < ruler.max.x {
        let shade = Rect::from_min_max(pos2(end_x, ruler.min.y), ruler.max);
        let rounding = egui::Rounding {
            ne: WELL_ROUNDING - 1.0,
            ..Default::default()
        };
        painter.rect_filled(shade, rounding, Color32::from_black_alpha(40));
    }

    painter.rect_filled(pill, pill_h / 2.0, theme::accent());
    painter.galley(pill.center() - pill_text.size() / 2.0, pill_text, theme::accent_text());
}

/// The ruler's right-click menu: the loop range, its ends put on `frame`,
/// the one under the click. Each item shows the key that does the same at
/// the playhead.
fn loop_menu(state: &mut AppState, ui: &mut egui::Ui, frame: usize) {
    let item = |state: &AppState, text: String, a: Action| egui::Button::new(text).shortcut_text(combo_text(state, a));
    if ui.add(item(state, format!("Loop from frame {frame}"), Action::LoopStartHere)).clicked() {
        state.loop_from(frame);
        ui.close_menu();
    }
    if ui.add(item(state, format!("Loop to frame {frame}"), Action::LoopEndHere)).clicked() {
        state.loop_to(frame);
        ui.close_menu();
    }
    ui.separator();
    let picked = !state.track_selection().is_empty();
    if ui
        .add_enabled(picked, item(state, "Loop picked drawings".into(), Action::LoopPicked))
        .on_disabled_hover_text("Pick drawings in the tracks first")
        .clicked()
    {
        state.loop_picked();
        ui.close_menu();
    }
    let part = !state.project.whole_loop();
    if ui
        .add_enabled(part, item(state, "Loop the whole timeline".into(), Action::LoopWhole))
        .on_disabled_hover_text("It already does")
        .clicked()
    {
        state.loop_whole();
        ui.close_menu();
    }
}

/// One row per layer: visibility, lock and name, the active layer marked by
/// an accent edge the way the active tool is underlined. Clicking the name
/// selects the layer; the Layers panel keeps everything else.
fn header_ui(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, header: Rect, id: Id) {
    let painter = ui.painter_at(header);
    let cur = state.project.current_layer;
    for &layer in g.rows {
        let y = g.row_y(layer);
        let row = Rect::from_min_max(pos2(header.min.x, y), pos2(header.max.x, y + ROW_H));
        if !row.intersects(header) {
            continue;
        }
        let active = layer == cur;
        if active {
            painter.rect_filled(row, 0.0, active_tint());
            let edge = Rect::from_min_size(
                pos2(row.min.x + 3.0, row.min.y + 5.0),
                vec2(2.5, ROW_H - 10.0),
            );
            painter.rect_filled(edge, 1.25, theme::accent());
        }
        painter.hline(row.x_range(), row.max.y, Stroke::new(1.0, theme::row_line()));

        let eye = Rect::from_center_size(pos2(row.min.x + 20.0, row.center().y), vec2(20.0, 20.0));
        let lock = eye.translate(vec2(21.0, 0.0));
        let onion = lock.translate(vec2(21.0, 0.0));
        let name = Rect::from_min_max(pos2(onion.max.x + 5.0, row.min.y), pos2(row.max.x - 6.0, row.max.y));
        // A group's layers sit indented; a group shows a folder that folds it.
        let (is_group, folded) = {
            let l = &state.project.layers[layer];
            (l.is_group(), l.collapsed)
        };
        let name = if state.project.layers[layer].in_group {
            Rect::from_min_max(pos2(name.min.x + 12.0, name.min.y), name.max)
        } else {
            name
        };
        let (fold, name) = if is_group {
            let f = Rect::from_min_size(name.min, vec2(16.0, ROW_H));
            (Some(f), Rect::from_min_max(pos2(f.max.x + 2.0, name.min.y), name.max))
        } else {
            (None, name)
        };

        // Interaction rects are clipped by hand: `ui.interact` would let a
        // row scrolled out of the header take clicks meant for the ruler.
        let hit = |rect: Rect, salt: &str| -> Option<egui::Response> {
            let r = rect.intersect(header);
            r.is_positive()
                .then(|| ui.interact(r, id.with((salt, layer)), Sense::click()))
        };
        let l = &state.project.layers[layer];
        let (visible, locked, reference, onion_on) = (l.visible, l.locked, l.reference, l.onion);
        let name_text = l.name.clone();

        // Resting states are quiet; the unusual one (hidden, locked) stands
        // out, since that's the one that explains why a layer won't draw.
        let icon = |rect: Rect, glyph: &str, loud: bool, hovered: bool| {
            if hovered {
                painter.rect_filled(rect, 4.0, theme::bg_hover());
            }
            let color = if hovered || loud {
                theme::text()
            } else {
                theme::text_muted().gamma_multiply(0.6)
            };
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                glyph,
                egui::FontId::proportional(13.0),
                color,
            );
        };
        if let Some(r) = hit(eye, "eye") {
            let r = r.on_hover_text(if visible { "Hide layer" } else { "Show layer" });
            icon(eye, if visible { ic::EYE } else { ic::EYE_SLASH }, !visible, r.hovered());
            if r.clicked() {
                state.project.layers[layer].visible = !visible;
            }
        }
        if let Some(r) = hit(lock, "lock") {
            let r = r.on_hover_text(if locked { "Unlock layer" } else { "Lock layer" });
            let glyph = if locked { ic::LOCK_SIMPLE } else { ic::LOCK_SIMPLE_OPEN };
            icon(lock, glyph, locked, r.hovered());
            if r.clicked() {
                state.project.layers[layer].locked = !locked;
            }
        }
        // Onion skin kept on while another layer is active. A group has no
        // drawings to ghost.
        if let Some(r) = (!is_group).then(|| hit(onion, "onion")).flatten() {
            let r = r.on_hover_text(crate::ui::shell::layer_onion_tip(onion_on));
            if r.hovered() {
                painter.rect_filled(onion, 4.0, theme::bg_hover());
            }
            let color = if onion_on {
                theme::accent()
            } else if r.hovered() {
                theme::text()
            } else {
                theme::text_muted().gamma_multiply(0.6)
            };
            painter.text(
                onion.center(),
                egui::Align2::CENTER_CENTER,
                ic::CIRCLES_THREE,
                egui::FontId::proportional(13.0),
                color,
            );
            if r.clicked() {
                state.project.layers[layer].onion = !onion_on;
            }
        }
        if let Some(r) = fold.and_then(|f| hit(f, "fold").map(|r| (f, r))) {
            let (f, r) = r;
            let r = r.on_hover_text(if folded { "Show the group's layers" } else { "Fold the group" });
            icon(f, if folded { ic::FOLDER_SIMPLE } else { ic::FOLDER_OPEN }, false, r.hovered());
            if r.clicked() {
                state.project.layers[layer].collapsed = !folded;
                let cur = state.project.current_layer;
                state.project.current_layer = state.project.panel_row_of(cur);
            }
        }
        if let Some(r) = hit(name, "name") {
            let color = if active || r.hovered() || is_group {
                theme::text()
            } else {
                theme::text_muted()
            };
            let color = if !visible || reference {
                color.gamma_multiply(0.6)
            } else {
                color
            };
            // One line, cut with an ellipsis rather than clipped mid-letter.
            let mut job = egui::text::LayoutJob::simple_singleline(
                name_text,
                egui::FontId::proportional(12.5),
                color,
            );
            job.wrap = egui::text::TextWrapping {
                max_width: name.width(),
                max_rows: 1,
                break_anywhere: true,
                overflow_character: Some('…'),
            };
            let galley = painter.layout_job(job);
            let at = pos2(name.min.x, row.center().y - galley.size().y / 2.0);
            painter.galley(at, galley, color);
            if r.clicked() {
                state.project.current_layer = layer;
            }
        }
    }
}

/// The well's edges, drawn over everything inside it: its outline, and the
/// hairlines under the ruler and beside the names.
fn well_lines(ui: &egui::Ui, outer: Rect, header: Rect, ruler: Rect) {
    let painter = ui.painter();
    let line = Stroke::new(1.0, theme::stroke_thin());
    painter.hline((outer.min.x + 1.0)..=(outer.max.x - 1.0), ruler.max.y, line);
    painter.vline(header.max.x, (outer.min.y + 1.0)..=(outer.max.y - 1.0), line);
    painter.rect_stroke(outer, WELL_ROUNDING, line);
}

/// Thin scroll thumbs along the bottom and right edges, only while there is
/// more to see. The plain wheel scrubs here, so these are the one way to
/// scroll the tracks without a modifier key.
fn scrollbars(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, id: Id) {
    let content = vec2(
        (g.frame_count as f32 + END_SLACK) * g.fw,
        g.rows.len() as f32 * ROW_H,
    );
    let view = g.tracks.size();
    let both = content.x > view.x && content.y > view.y;
    for axis in 0..2 {
        let (c, v) = (content[axis], view[axis]);
        if c <= v + 0.5 {
            continue;
        }
        // Leave the corner free when both show, so they never cross.
        let corner = if both { THUMB + 4.0 } else { 0.0 };
        let t = g.tracks;
        let track = if axis == 0 {
            Rect::from_min_max(
                pos2(t.min.x + 4.0, t.max.y - THUMB - 2.0),
                pos2(t.max.x - 4.0 - corner, t.max.y - 2.0),
            )
        } else {
            Rect::from_min_max(
                pos2(t.max.x - THUMB - 2.0, t.min.y + 4.0),
                pos2(t.max.x - 2.0, t.max.y - 4.0 - corner),
            )
        };
        let span = track.size()[axis];
        let len = (v / c * span).clamp(24.0_f32.min(span), span);
        let max_scroll = c - v;
        let frac = (state.track_scroll[axis] / max_scroll).clamp(0.0, 1.0);
        let from = track.min[axis] + frac * (span - len);
        let thumb = if axis == 0 {
            Rect::from_min_size(pos2(from, track.min.y), vec2(len, THUMB))
        } else {
            Rect::from_min_size(pos2(track.min.x, from), vec2(THUMB, len))
        };
        let resp = ui.interact(thumb.expand(3.0), id.with(("thumb", axis)), Sense::drag());
        if resp.dragged() {
            let d = resp.drag_delta()[axis];
            state.track_scroll[axis] += d * max_scroll / (span - len).max(1.0);
        }
        let alpha = if resp.dragged() {
            0.75
        } else if resp.hovered() {
            0.55
        } else {
            0.3
        };
        ui.painter()
            .rect_filled(thumb, THUMB / 2.0, theme::text_muted().gamma_multiply(alpha));
    }
}

/// One bar ready to paint.
struct BarPaint {
    layer: usize,
    start: usize,
    end: usize,
    cell: CellId,
    /// Drawn from a previewed retime rather than the real sheet.
    preview: bool,
}

/// `lit` is drawn as picked instead of what is, while a box would change it.
#[allow(clippy::too_many_arguments)]
fn paint(
    state: &mut AppState,
    ui: &egui::Ui,
    g: &Geo,
    target: Option<Target>,
    copy: bool,
    hover: Option<Hit>,
    hot_pose: Option<(usize, usize)>,
    lit: Option<&BTreeSet<(usize, usize)>>,
) {
    let painter = ui.painter_at(g.tracks);
    let fc = g.frame_count;
    let cur_layer = state.project.current_layer;
    for &layer in g.rows {
        let row = g.row(layer);
        if !row.intersects(g.tracks) {
            continue;
        }
        if layer == cur_layer {
            painter.rect_filled(row, 0.0, active_tint());
        }
        painter.hline(row.x_range(), row.max.y, Stroke::new(1.0, theme::row_line()));
    }

    // Past the end of the timeline: shaded, with a hairline where it stops.
    let end_x = g.x(fc as f32);
    if end_x < g.tracks.max.x {
        let shade = Rect::from_min_max(pos2(end_x, g.tracks.min.y), g.tracks.max);
        let rounding = egui::Rounding {
            se: WELL_ROUNDING - 1.0,
            ..Default::default()
        };
        painter.rect_filled(shade, rounding, Color32::from_black_alpha(40));
        painter.vline(end_x, g.tracks.y_range(), Stroke::new(1.0, theme::stroke_thin()));
    }

    // The playhead's column, under the bars.
    let cur = state.project.current_frame;
    let column = Rect::from_min_max(
        pos2(g.x(cur as f32), g.tracks.min.y),
        pos2(g.x(cur as f32 + 1.0), g.tracks.max.y),
    );
    painter.rect_filled(column, 0.0, theme::accent().gamma_multiply(0.08));

    // A move previews its whole result on a copy of the layers: gaps closing,
    // drawings sliding along, the timeline growing into the slack.
    let move_preview = match target {
        Some(Target::Body {
            dl,
            df,
            moved: true,
            ok: true,
            ..
        }) => {
            let mut layers = state.project.layers.clone();
            let sel = state.track_selection();
            let (_, landed) = ripple_move(&mut layers, fc, &sel, dl, df, copy, |req| match req {
                CellReq::Moved { id, .. } => id,
                CellReq::Blank { .. } => PREVIEW_BLANK,
            });
            Some((layers, landed))
        }
        _ => None,
    };

    // Gather first: `cell_is_blank` needs the state mutably.
    let mut todo: Vec<BarPaint> = Vec::new();
    for &layer in g.rows {
        if !g.row(layer).intersects(g.tracks) {
            continue;
        }
        let preview = match target {
            Some(Target::Edge { block, new_len, .. }) if block.layer == layer => {
                let mut l = state.project.layers[layer].clone();
                let gap_after = block.len.is_some_and(|n| is_gap(state, layer, block.start + n));
                layer_retime(&mut l, fc, block, new_len, gap_after, || PREVIEW_BLANK);
                Some(l.exposures)
            }
            // Only the rows the move changes read as a preview.
            _ => move_preview
                .as_ref()
                .map(|(ls, _)| &ls[layer].exposures)
                .filter(|e| **e != state.project.layers[layer].exposures)
                .cloned(),
        };
        let is_preview = preview.is_some();
        let exposures = preview.unwrap_or_else(|| state.project.layers[layer].exposures.clone());
        for (start, end, cell) in bars(&exposures) {
            if g.x(end as f32) < g.tracks.min.x || g.x(start as f32) > g.tracks.max.x {
                continue;
            }
            todo.push(BarPaint {
                layer,
                start,
                end,
                cell,
                preview: is_preview,
            });
        }
    }

    let moving = match target {
        Some(Target::Body { moved, .. }) => moved && !copy,
        _ => false,
    };
    // Layers that show a drawing on more than one key number their bars, so
    // a reused drawing reads as one. Hovering a shared drawing outlines the
    // other keys that show it.
    let mut numbers: std::collections::HashMap<usize, Vec<CellId>> = std::collections::HashMap::new();
    for b in &todo {
        if !numbers.contains_key(&b.layer) && state.layer_reuses(b.layer) {
            numbers.insert(b.layer, state.numbered_drawings(b.layer));
        }
    }
    let hovered_drawing = hover.and_then(|h| h.block).and_then(|b| {
        let id = state.project.layers[b.layer].exposures.get(b.start).copied().flatten()?;
        (state.project.keys_showing(b.layer, id) > 1).then_some((b.layer, b.start, id))
    });
    let mut pending_scan = false;
    for b in &todo {
        let blank = if b.cell == PREVIEW_BLANK {
            true
        } else {
            match state.cell_is_blank(b.cell) {
                Some(blank) => blank,
                None => {
                    pending_scan = true;
                    false
                }
            }
        };
        // A gap is empty space: no bar, no key mark. A blank drawing made on
        // purpose shows, faintly, with a ring for its key.
        let on_purpose = b.cell == PREVIEW_BLANK || state.project.blank_drawings.contains(&b.cell);
        if blank && !on_purpose {
            continue;
        }
        let selected = !b.preview && lit.unwrap_or(&state.track_sel).contains(&(b.layer, b.start));
        let hovered = hover
            .and_then(|h| h.block)
            .is_some_and(|h| h.layer == b.layer && h.start == b.start);
        let rect = g.bar(b.layer, b.start, b.end);
        let dim = if moving && selected { 0.4 } else { 1.0 };
        let (fill, stroke) = match (selected, blank) {
            (true, _) => (
                if hovered { theme::accent_hover() } else { theme::accent() }.gamma_multiply(dim),
                Stroke::NONE,
            ),
            (false, false) => (
                if hovered { theme::bar_hover() } else { theme::bar() }.gamma_multiply(dim),
                Stroke::NONE,
            ),
            (false, true) => (
                theme::tint(if hovered { 14 } else { 6 }),
                Stroke::new(1.0, theme::text_muted().gamma_multiply(0.35 * dim)),
            ),
        };
        painter.rect(rect, BAR_ROUNDING, fill, stroke);
        if let Some((hl, hs, hid)) = hovered_drawing {
            if !b.preview && b.layer == hl && b.cell == hid && b.start != hs {
                painter.rect_stroke(rect.shrink(0.5), BAR_ROUNDING, Stroke::new(1.0, theme::accent()));
            }
        }

        // The key: a dot in the middle of the drawing's first frame, under
        // that frame's number on the ruler (and on the playhead's line).
        let r = 2.5f32.min(rect.width() / 2.0 - 1.0).max(1.0);
        let dot = pos2(
            g.x(b.start as f32 + 0.5).min(rect.max.x - r).max(rect.min.x + r),
            rect.center().y,
        );
        let ink = if selected {
            theme::accent_text()
        } else {
            theme::text().gamma_multiply(0.9 * dim)
        };
        if blank {
            painter.circle_stroke(dot, r, Stroke::new(1.0, ink.gamma_multiply(0.8)));
        } else {
            painter.circle_filled(dot, r, ink);
        }

        // The drawing's number, on a layer that reuses drawings, where it
        // fits beside the dot.
        let number = numbers
            .get(&b.layer)
            .and_then(|ids| ids.iter().position(|&d| d == b.cell))
            .map(|i| (i + 1).to_string())
            .filter(|n| dot.x + r + 3.0 + n.len() as f32 * 6.0 <= rect.max.x - 2.0);
        // Room it takes from the hold length: a digit is about 6 points.
        let number_w = number.as_ref().map_or(0.0, |n| n.len() as f32 * 6.0 + 4.0);
        if let Some(n) = number {
            painter.text(
                pos2(dot.x + r + 3.0, rect.center().y),
                egui::Align2::LEFT_CENTER,
                n,
                egui::FontId::proportional(10.0),
                ink,
            );
        }

        // Hold length, where there's room to read it. The last drawing holds
        // to the end, so its length is the timeline's, not a timing choice.
        let open = b.end >= fc && !b.preview;
        if rect.width() >= 36.0 + number_w && !open {
            let color = if selected {
                theme::accent_text().gamma_multiply(0.85)
            } else {
                theme::text_muted()
            };
            painter.text(
                pos2(rect.max.x - 5.0, rect.center().y),
                egui::Align2::RIGHT_CENTER,
                format!("{}", b.end - b.start),
                egui::FontId::proportional(10.0),
                color,
            );
        }

        // On the retime handle: a grip, so the edge reads as something to pull.
        if hovered && hover.is_some_and(|h| h.edge) {
            painter.vline(
                rect.max.x - 2.5,
                (rect.min.y + 3.0)..=(rect.max.y - 3.0),
                Stroke::new(1.5, if selected { theme::accent_text() } else { theme::text() }),
            );
        }
    }
    if pending_scan {
        ui.ctx().request_repaint();
    }

    // A group's row: a tick wherever one of its layers has a key, so a
    // folded group still shows where its drawings change.
    for &layer in g.rows {
        let row = g.row(layer);
        if !row.intersects(g.tracks) || !state.project.is_group(layer) {
            continue;
        }
        let kids = state.project.children(layer);
        for f in 0..fc {
            if kids.clone().any(|c| state.project.layers[c].is_key(f)) {
                let x = g.x(f as f32 + 0.5);
                painter.vline(x, (row.center().y - 4.0)..=(row.center().y + 4.0), Stroke::new(2.0, theme::text_muted()));
            }
        }
    }

    // The active layer's key-jump link: a tick dropping in from the top of
    // its row wherever the linked layer has a drawing it doesn't — where
    // Shift+A / Shift+S will stop, over its own bars or an empty row alike.
    if let Some(src) = state.project.key_link(cur_layer) {
        let row = g.row(cur_layer);
        if g.rows.contains(&cur_layer) && row.intersects(g.tracks) {
            for f in (0..fc).filter(|&f| drawing_key(state, src, f) && !drawing_key(state, cur_layer, f)) {
                let x = g.x(f as f32 + 0.5);
                if x < g.tracks.min.x || x > g.tracks.max.x {
                    continue;
                }
                painter.vline(
                    x,
                    (row.min.y + 1.0)..=(row.min.y + BAR_INSET + 5.0),
                    Stroke::new(1.5, theme::text_muted()),
                );
            }
        }
    }

    // Transform keys, per layer, in the gap under each row's bars. One
    // being dragged off is faded where it was, unless a copy is being made,
    // and shows where it would land.
    let diamond = |layer: usize, frame: usize, r: f32, color: Color32| {
        let c = pos2(g.x(frame as f32 + 0.5), g.row(layer).max.y - 2.5);
        painter.add(egui::Shape::convex_polygon(
            vec![
                pos2(c.x, c.y - r),
                pos2(c.x + r, c.y),
                pos2(c.x, c.y + r),
                pos2(c.x - r, c.y),
            ],
            color,
            Stroke::NONE,
        ));
    };
    let pose_drag = match target {
        Some(Target::Pose { layer, from, to }) => Some((layer, from, to)),
        _ => None,
    };
    for &layer in g.rows {
        if !g.row(layer).intersects(g.tracks) {
            continue;
        }
        for k in state.project.layers[layer].transform_keys.iter().filter(|k| k.frame < fc) {
            let lifted = !copy && pose_drag.is_some_and(|(l, from, to)| (l, from) == (layer, k.frame) && to != from);
            let color = if lifted { theme::key_layer().gamma_multiply(0.35) } else { theme::key_layer() };
            let r = if hot_pose == Some((layer, k.frame)) { 3.5 } else { 2.0 };
            diamond(layer, k.frame, r, color);
        }
    }
    if let Some((layer, _, to)) = pose_drag {
        diamond(layer, to, 3.5, theme::key_layer());
    }

    // Where a move lands: the moved drawings outlined in the previewed rows,
    // or, when it can't land, a mark where the pointer is dropping it.
    if let Some((layers, landed)) = &move_preview {
        for &(tl, ts) in landed {
            let l = &layers[tl];
            let end = (ts + 1..l.exposures.len())
                .find(|&f| l.is_key(f))
                .unwrap_or(l.exposures.len());
            let rect = g.bar(tl, ts, end).expand(1.5);
            painter.rect(
                rect,
                BAR_ROUNDING + 1.0,
                theme::accent().gamma_multiply(0.15),
                Stroke::new(1.5, theme::accent()),
            );
        }
    } else if let Some(Target::Body {
        cursor,
        moved: true,
        ok: false,
        ..
    }) = target
    {
        let rect = g.bar(cursor.0, cursor.1, cursor.1 + 1).expand(1.5);
        painter.rect(
            rect,
            BAR_ROUNDING + 1.0,
            theme::warn().gamma_multiply(0.15),
            Stroke::new(1.5, theme::warn()),
        );
    }

    // The playhead itself, over everything.
    let x = g.x(cur as f32 + 0.5);
    painter.vline(x, g.tracks.y_range(), Stroke::new(1.0, theme::accent()));

    if let Some(Target::Box { rect, .. }) = target {
        painter.rect(rect, 2.0, theme::accent().gamma_multiply(0.12), Stroke::new(1.0, theme::accent()));
    }
}

/// "1 drawing", "4 drawings".
fn drawings(n: usize) -> String {
    if n == 1 { "1 drawing".into() } else { format!("{n} drawings") }
}

fn drag_label(state: &AppState, t: Target, copy: bool) -> Option<String> {
    match t {
        Target::Body {
            dl,
            df,
            moved: true,
            ok,
            ..
        } => {
            let n = state.track_sel.len();
            if !ok {
                return Some("Can't drop on a locked or reference layer".into());
            }
            let what = if n == 1 { "drawing".to_string() } else { format!("{n} drawings") };
            let verb = if copy { "Copy" } else { "Move" };
            let mut s = format!("{verb} {what}");
            if df != 0 {
                s.push_str(&format!("  {df:+} fr"));
            }
            if dl != 0 {
                s.push_str(&format!("  {dl:+} layer"));
            }
            Some(s)
        }
        Target::Edge {
            old_len, new_len, ..
        } => Some(format!("{old_len} {} {new_len} fr", ic::ARROW_RIGHT)),
        Target::Pose { from, to, .. } if from != to => {
            let verb = if copy { "Copy" } else { "Move" };
            Some(format!("{verb} transform key  {from} {} {to}", ic::ARROW_RIGHT))
        }
        _ => None,
    }
}

/// A small label beside the pointer. Painted straight onto a tooltip layer
/// rather than laid out as widgets: widgets are hit-tested, and one sitting
/// under the pointer for even a frame would take the press meant for a bar.
fn pointer_label(ctx: &egui::Context, id: Id, p: Pos2, text: String) {
    let painter = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, id.with("pointer_label")));
    let galley = painter.layout(text, egui::FontId::proportional(11.0), theme::text(), 360.0);
    let pad = vec2(6.0, 4.0);
    let size = galley.size() + pad * 2.0;
    let screen = ctx.screen_rect();
    // Below-right of the pointer, flipped above it at the bottom of the
    // screen — where the Timeline usually sits.
    let mut min = p + vec2(14.0, 12.0);
    if min.y + size.y > screen.max.y {
        min.y = p.y - 12.0 - size.y;
    }
    min.x = min.x.min(screen.max.x - size.x);
    let rect = Rect::from_min_size(min, size);
    painter.rect(rect, 4.0, theme::bg_panel(), Stroke::new(1.0, theme::stroke_thin()));
    painter.galley(rect.min + pad, galley, theme::text());
}

fn hover_text(state: &AppState, b: Block) -> String {
    let fc = state.project.frame_count;
    let span = b.span(fc);
    let l = &state.project.layers[b.layer];
    let cell = l.exposures[b.start].unwrap_or_default();
    let length = match b.len {
        Some(n) => format!("{n} fr"),
        None => "holds to the end".into(),
    };
    let name = match state.drawing_number(b.layer, cell) {
        Some(n) => format!("Drawing {n}"),
        None => "Blank".to_string(),
    };
    let also: Vec<String> = (0..l.exposures.len())
        .filter(|&f| f != b.start && l.exposures[f] == Some(cell))
        .map(|f| f.to_string())
        .collect();
    let shared = match also.len() {
        0 => String::new(),
        1 => format!(", also on frame {}", also[0]),
        _ => format!(", also on frames {}", also.join(", ")),
    };
    format!(
        "{name}{shared} · frames {}–{} · {length}\n\
         Drag to move, Ctrl-drag to copy. Drag the right edge to retime.",
        span.start,
        span.end - 1,
    )
}

fn context_menu(state: &mut AppState, ui: &mut egui::Ui) {
    let has_sel = !state.track_sel.is_empty();
    let del = combo_text(state, Action::TrackClear);
    let close = combo_text(state, Action::TrackCloseGap);
    ui.add_enabled_ui(has_sel, |ui| {
        ui.menu_button("Timing", |ui| {
            let keys = [Some(Action::TrackOnes), Some(Action::TrackTwos), Some(Action::TrackThrees), None];
            for (n, key) in (1..).zip(keys) {
                let key = key.map(|a| combo_text(state, a)).unwrap_or_default();
                if ui.add(egui::Button::new(format!("On {n}s")).shortcut_text(key)).clicked() {
                    state.set_track_timing(n);
                    ui.close_menu();
                }
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(
                    egui::DragValue::new(&mut state.track_timing_n)
                        .range(1..=99)
                        .prefix("On ")
                        .suffix("s"),
                );
                if ui.button("Apply").clicked() {
                    let n = state.track_timing_n;
                    state.set_track_timing(n);
                    ui.close_menu();
                }
            });
        })
        .response
        .on_hover_text("Give every selected drawing the same hold; the ones after slide");
        ui.menu_button("Range", |ui| {
            let reverse = combo_text(state, Action::TrackReverse);
            if ui
                .add(egui::Button::new("Reverse").shortcut_text(reverse))
                .on_hover_text("Play them backwards, each drawing keeping its length")
                .clicked()
            {
                state.reverse_track_selection();
                ui.close_menu();
            }
            let swing = combo_text(state, Action::TrackSwing);
            if ui
                .add(egui::Button::new("Swing").shortcut_text(swing))
                .on_hover_text(
                    "Forward, then back to the start: A B C D C B A. Only the turn plays \
                     once. The way back is copies.",
                )
                .clicked()
            {
                state.swing_track_selection();
                ui.close_menu();
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.add(egui::DragValue::new(&mut state.track_repeat_n).range(2..=99).prefix("Repeat ×"))
                    .on_hover_text("Times over in all, back to back; the repeats are copies");
                if ui.button("Apply").clicked() {
                    let n = state.track_repeat_n;
                    state.repeat_track_selection(n);
                    ui.close_menu();
                }
            });
            ui.horizontal(|ui| {
                ui.label("Stretch to");
                let field = ui.add(
                    egui::TextEdit::singleline(&mut state.track_stretch)
                        .hint_text("18 or *1.5")
                        .desired_width(64.0),
                );
                let entered = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                field.on_hover_text(
                    "Frames for the whole run, or a change to its length: *1.5 makes \
                     twos into threes, /2 halves it. Each drawing keeps its share.",
                );
                if ui.button("Apply").clicked() || entered {
                    let text = state.track_stretch.clone();
                    state.stretch_track_selection(&text);
                    ui.close_menu();
                }
            });
        })
        .response
        .on_hover_text("Reverse, swing, repeat or stretch each run of selected drawings");
        if ui
            .add(egui::Button::new("Loop").shortcut_text(combo_text(state, Action::LoopPicked)))
            .on_hover_text(
                "Playback goes round these drawings only. The same again goes back to the whole \
                 timeline; right-click the frame numbers for the rest.",
            )
            .clicked()
        {
            state.loop_picked();
            ui.close_menu();
        }
        if ui
            .add(egui::Button::new("Delete drawing").shortcut_text(del))
            .on_hover_text(
                "Leave the frames empty — nothing else moves. Partway through a drawing's hold, \
                 it keeps the frames before the playhead.",
            )
            .clicked()
        {
            state.clear_track_selection();
            ui.close_menu();
        }
        if ui
            .add(egui::Button::new("Delete drawing and close gap").shortcut_text(close))
            .on_hover_text(
                "Remove the frames — later drawings on the layer slide up. Partway through a \
                 drawing's hold, it keeps the frames before the playhead.",
            )
            .clicked()
        {
            state.close_track_selection();
            ui.close_menu();
        }
    });
    ui.menu_button("Drawing", |ui| drawing_picker(state, ui))
        .response
        .on_hover_text(
            "Show another of this layer's drawings on the picked keys. Right-clicked partway \
             through a drawing's hold, it starts on the frame clicked instead. It is shared: \
             drawing on it changes every key that shows it.",
        );
    let shared = state.picked_drawings_shared();
    if ui
        .add_enabled(
            shared,
            egui::Button::new("Make independent").shortcut_text(combo_text(state, Action::TrackUnlink)),
        )
        .on_hover_text("Give each picked drawing a copy of its own, so drawing on it changes it alone")
        .on_disabled_hover_text("None of the picked drawings is shared with another key")
        .clicked()
    {
        state.unlink_track_selection();
        ui.close_menu();
    }
    ui.separator();
    let n = state.frame_step_count();
    let frames = if n == 1 {
        "a frame".to_string()
    } else {
        format!("{n} frames")
    };
    if ui
        .add(
            egui::Button::new("Insert in-between")
                .shortcut_text(combo_text(state, Action::KeyInbetween)),
        )
        .on_hover_text(
            "A blank drawing in the middle of the gap to the next drawing, on the selected \
             layers. Drawings on neighbouring frames make room: the later ones slide a frame.",
        )
        .clicked()
    {
        state.insert_inbetween_here();
        ui.close_menu();
    }
    // The frame commands, by the step size, on the selected layers (the
    // active one when none are picked; the whole scene when all are):
    // adds grow the timeline, deletes keep it.
    let scope = "On the selected layers, or the whole scene when every layer is selected.";
    if ui
        .add(
            egui::Button::new(format!("Insert {frames} before"))
                .shortcut_text(combo_text(state, Action::FrameInsertBefore)),
        )
        .on_hover_text(format!("{scope} From the playhead on, drawings slide later; blank at the start."))
        .clicked()
    {
        state.insert_frames_before();
        ui.close_menu();
    }
    if ui
        .add(egui::Button::new(format!("Add {frames} after")).shortcut_text(combo_text(state, Action::FrameAdd)))
        .on_hover_text(format!("{scope} The drawing here holds longer; later ones slide."))
        .clicked()
    {
        state.add_frames();
        ui.close_menu();
    }
    if ui
        .add(egui::Button::new(format!("Delete {frames}")).shortcut_text(combo_text(state, Action::FrameDelete)))
        .on_hover_text(format!("{scope} From the playhead on; later drawings slide up."))
        .clicked()
    {
        state.delete_frames();
        ui.close_menu();
    }
    ui.separator();
    let cut = combo_text(state, Action::CellCut);
    let copy = combo_text(state, Action::CellCopy);
    let paste = combo_text(state, Action::CellPaste);
    if ui.add(egui::Button::new("Cut drawing").shortcut_text(cut)).clicked() {
        state.cut_cell();
        ui.close_menu();
    }
    if ui.add(egui::Button::new("Copy drawing").shortcut_text(copy)).clicked() {
        state.cell_clip = state.project.copy_active_cell();
        ui.close_menu();
    }
    let can_paste = state.cell_clip.is_some();
    if ui
        .add_enabled(can_paste, egui::Button::new("Paste drawing").shortcut_text(paste))
        .clicked()
    {
        state.paste_cell();
        ui.close_menu();
    }
}

/// Displayed size of a thumbnail's longer side in the Drawing picker.
const PICK_THUMB: f32 = 64.0;

/// Thumbnails to a row in the Drawing picker.
const PICK_COLUMNS: usize = 4;

/// The Drawing submenu: the active layer's drawings as numbered thumbnails.
/// A click shows that drawing on the layer's picked keys, or from the
/// playhead when none are picked or the menu was opened partway through
/// the picked drawing's hold — shared, not copied. What shows there now
/// is outlined.
fn drawing_picker(state: &mut AppState, ui: &mut egui::Ui) {
    let li = state.project.current_layer;
    let ids = state.numbered_drawings(li);
    if ids.is_empty() {
        ui.label(egui::RichText::new("No drawings on this layer yet").color(theme::text_muted()));
        return;
    }
    let showing = state.substitution_shows();
    let editable = state.project.paintable(li);
    let ctx = ui.ctx().clone();
    let (pw, ph) = (state.project.width.max(1) as f32, state.project.height.max(1) as f32);
    let card = if pw >= ph {
        vec2(PICK_THUMB, (PICK_THUMB * ph / pw).max(PICK_THUMB / 3.0))
    } else {
        vec2((PICK_THUMB * pw / ph).max(PICK_THUMB / 3.0), PICK_THUMB)
    };
    let label_h = 14.0;
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        egui::Grid::new("drawing_picker").spacing([6.0, 6.0]).show(ui, |ui| {
            for (i, &id) in ids.iter().enumerate() {
                let sense = if editable { Sense::click() } else { Sense::hover() };
                let (rect, resp) = ui.allocate_exact_size(card + vec2(0.0, label_h), sense);
                let frame = Rect::from_min_size(rect.min, card);
                let painter = ui.painter();
                // The paper the drawing sits on, as on the canvas.
                painter.rect_filled(frame, 3.0, Color32::from_gray(238));
                if let Some(t) = state.drawing_thumb(&ctx, id) {
                    let k = (card.x / t.size.x).min(card.y / t.size.y);
                    let at = Rect::from_center_size(frame.center(), t.size * k);
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    painter.image(t.id, at, uv, Color32::WHITE);
                }
                let shown = showing.contains(&id);
                let edge = if shown {
                    Stroke::new(2.0, theme::accent())
                } else if resp.hovered() && editable {
                    Stroke::new(1.0, theme::text())
                } else {
                    Stroke::new(1.0, theme::text_muted().gamma_multiply(0.4))
                };
                painter.rect_stroke(frame, 3.0, edge);
                painter.text(
                    pos2(frame.center().x, frame.max.y + label_h / 2.0 + 1.0),
                    egui::Align2::CENTER_CENTER,
                    format!("{}", i + 1),
                    egui::FontId::proportional(11.0),
                    if shown { theme::text() } else { theme::text_muted() },
                );
                let keys = state.project.keys_showing(li, id);
                let tip = match keys {
                    1 => format!("Drawing {} · on 1 key", i + 1),
                    k => format!("Drawing {} · on {k} keys", i + 1),
                };
                if resp.on_hover_text(tip).clicked() {
                    state.substitute_drawing(id);
                    ui.close_menu();
                }
                if (i + 1) % PICK_COLUMNS == 0 {
                    ui.end_row();
                }
            }
        });
    });
    if !editable {
        ui.label(egui::RichText::new("This layer can't be edited").color(theme::text_muted()).size(11.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::doc::project::Project;

    /// One layer, a distinct drawing keyed on each of `keys`, marked with
    /// its key frame + 1 in its first byte (alpha set, so it is not blank).
    fn sheet(frames: usize, keys: &[usize]) -> Project {
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(frames);
        p.layers[0].exposures = vec![None; frames];
        for &f in keys {
            let id = p.alloc_cell_for(0);
            p.cell_mut(id).unwrap().pixels_mut()[0] = f as u8 + 1;
            p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            p.layers[0].set_key(f, id);
        }
        p
    }

    /// The mark of the drawing showing on every frame of `layer`.
    fn row(p: &Project, layer: usize) -> Vec<u8> {
        (0..p.frame_count)
            .map(|f| p.layers[layer].resolve(f).map_or(0, |id| p.cells[id].pixels()[0]))
            .collect()
    }

    /// Run one frame of the tracks, laid out from the top-left corner.
    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| show(state, ui));
        });
    }

    /// Centre of `frame` on the top row, at the default zoom with no scroll.
    fn at(frame: usize, row: usize) -> Pos2 {
        pos2(
            HEADER_W + (frame as f32 + 0.5) * DEFAULT_FRAME_W,
            RULER_H + (row as f32 + 0.5) * ROW_H,
        )
    }

    /// Press at `from`, drag through to `to`, release — each step its own
    /// frame, as a real drag arrives.
    fn drag(state: &mut AppState, from: Pos2, to: Pos2, modifiers: egui::Modifiers) {
        let ctx = egui::Context::default();
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        };
        frame(&ctx, state, vec![], modifiers);
        frame(&ctx, state, vec![egui::Event::PointerMoved(from), button(from, true)], modifiers);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, state, vec![egui::Event::PointerMoved(p)], modifiers);
        }
        frame(&ctx, state, vec![button(to, false)], modifiers);
        frame(&ctx, state, vec![], modifiers);
    }

    /// A right-click partway through a hold, then a drawing picked from the
    /// menu: it starts on the frame clicked, and the drawing held there
    /// keeps the frames before it.
    #[test]
    fn a_drawing_picked_on_a_held_frame_starts_there() {
        let mut state = AppState::for_test();
        state.project = sheet(8, &[0, 2]);
        let first = state.project.layers[0].exposures[0].unwrap();
        let ctx = egui::Context::default();
        let right = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let m = egui::Modifiers::NONE;
        frame(&ctx, &mut state, vec![], m);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(5, 0)), right(at(5, 0), true)], m);
        frame(&ctx, &mut state, vec![right(at(5, 0), false)], m);
        state.substitute_drawing(first);
        assert_eq!(row(&state.project, 0), vec![1, 1, 3, 3, 3, 1, 1, 1]);
    }

    /// A click on a held frame picks the drawing and puts the playhead there;
    /// Delete then keeps the frames before it. What's left is empty space:
    /// a click there picks nothing.
    #[test]
    fn delete_from_a_held_frame_then_a_click_in_the_gap_picks_nothing() {
        let mut state = AppState::for_test();
        state.project = sheet(8, &[0, 3, 7]);
        let ctx = egui::Context::default();
        let left = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let m = egui::Modifiers::NONE;
        frame(&ctx, &mut state, vec![], m);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(5, 0)), left(at(5, 0), true)], m);
        frame(&ctx, &mut state, vec![left(at(5, 0), false)], m);
        assert_eq!(state.track_selection(), [(0, 3)]);
        assert_eq!(state.project.current_frame, 5);
        state.dispatch(crate::input::shortcuts::Action::TrackClear);
        assert_eq!(row(&state.project, 0), vec![1, 1, 1, 4, 4, 0, 0, 8]);
        for _ in 0..30 {
            frame(&ctx, &mut state, vec![], m);
        }
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(6, 0)), left(at(6, 0), true)], m);
        frame(&ctx, &mut state, vec![left(at(6, 0), false)], m);
        assert_eq!(state.project.current_frame, 6, "the click still moves the playhead");
        assert!(state.track_sel.is_empty(), "nothing to pick in a gap");
        // Dragging from the gap moves nothing either.
        let before = state.project.layers[0].exposures.clone();
        drag(&mut state, at(6, 0), at(1, 0), m);
        assert_eq!(state.project.layers[0].exposures, before);
    }

    /// Insert blank key makes a drawing to draw on: it shows — a ring for its
    /// key — and a click picks it, where a gap would show nothing.
    #[test]
    fn an_inserted_blank_key_shows_and_can_be_picked() {
        let mut state = AppState::for_test();
        state.project = sheet(8, &[0]);
        state.project.goto(3);
        state.project.insert_blank_key_here();
        let ctx = egui::Context::default();
        let left = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let m = egui::Modifiers::NONE;
        let raw = |events| egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
            events,
            ..Default::default()
        };
        let mut rings = Vec::new();
        for _ in 0..3 {
            let out = ctx.run(raw(vec![]), |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| show(&mut state, ui));
            });
            rings = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Circle(d) if d.fill == Color32::TRANSPARENT && d.stroke.width > 0.0 => Some(d.center.x),
                    _ => None,
                })
                .collect();
        }
        assert_eq!(rings.len(), 1, "one ring, for the blank key");
        assert!((rings[0] - at(3, 0).x).abs() < 0.01);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(4, 0)), left(at(4, 0), true)], m);
        frame(&ctx, &mut state, vec![left(at(4, 0), false)], m);
        assert_eq!(state.track_selection(), [(0, 3)]);
    }

    /// The key's dot sits in the middle of its frame — under that frame's
    /// number on the ruler — not tucked against the bar's left end.
    #[test]
    fn a_key_dot_sits_under_its_frame_number() {
        let mut state = AppState::for_test();
        state.project = sheet(8, &[0, 3]);
        let ctx = egui::Context::default();
        let raw = || egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
            ..Default::default()
        };
        let mut dots = Vec::new();
        for _ in 0..3 {
            let out = ctx.run(raw(), |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| show(&mut state, ui));
            });
            dots = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    egui::Shape::Circle(d) if (d.center.y - at(0, 0).y).abs() < 1.0 => Some(d.center.x),
                    _ => None,
                })
                .collect();
        }
        assert_eq!(dots.len(), 2, "{dots:?}");
        for (x, f) in dots.into_iter().zip([0, 3]) {
            assert!((x - at(f, 0).x).abs() < 0.01, "frame {f}: dot at {x}, frame centre {}", at(f, 0).x);
        }
    }

    #[test]
    fn a_plain_drag_moves_the_drawing() {
        let mut state = AppState::for_test();
        state.project = sheet(3, &[0, 1, 2]);
        drag(&mut state, at(0, 0), at(2, 0), egui::Modifiers::NONE);
        assert_eq!(row(&state.project, 0), vec![2, 3, 1], "A lands on 2, B and C close up");
    }

    /// A group's row takes no drawings, and a folded group's layers have no
    /// rows at all.
    #[test]
    fn a_group_row_takes_no_drawings_and_folding_hides_its_layers() {
        let mut state = AppState::for_test();
        state.project = sheet(3, &[0, 1, 2]);
        state.project.add_layer();
        let g = state.project.group_layers(&[0]).unwrap();
        // Rows, top first: the top layer, the group, its layer.
        assert_eq!(state.project.panel_rows(), [2, g, 0]);
        let before = row(&state.project, 0);
        drag(&mut state, at(0, 2), at(0, 1), egui::Modifiers::NONE);
        assert_eq!(row(&state.project, 0), before, "nothing lands on a group's row");
        assert!(state.project.layers[g].exposures.iter().all(Option::is_none));
        // Folded: two rows, and the group's drawings can't be picked up.
        state.project.layers[g].collapsed = true;
        assert_eq!(state.project.panel_rows(), [2, g]);
        drag(&mut state, at(0, 2), at(1, 2), egui::Modifiers::NONE);
        assert_eq!(row(&state.project, 0), before, "no row to drag from");
    }

    /// Two layers over 12 frames: drawings on 0, 2 and 4 of the bottom one
    /// (row 1), the last held to the end; on 6 and 8 of the top one (row 0),
    /// with nothing before them and a gap from 10 on.
    fn two_rows() -> AppState {
        let mut state = AppState::for_test();
        let mut p = sheet(12, &[0, 2, 4]);
        p.add_layer();
        p.layers[1].exposures = vec![None; 12];
        for f in [6, 8] {
            let id = p.alloc_cell_for(1);
            p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            p.layers[1].set_key(f, id);
        }
        let gap = p.alloc_cell_for(1);
        p.layers[1].set_key(10, gap);
        state.project = p;
        state
    }

    fn picks(state: &AppState) -> Vec<(usize, usize)> {
        state.track_sel.iter().copied().collect()
    }

    /// A drag over empty space picks every drawing its box touches, on every
    /// row it crosses, and changes nothing else.
    #[test]
    fn a_drag_over_empty_space_picks_what_its_box_touches() {
        let mut state = two_rows();
        let before = (row(&state.project, 0), state.project.current_frame, state.history.undo_len());
        drag(&mut state, at(5, 0), at(7, 1), egui::Modifiers::NONE);
        assert_eq!(picks(&state), [(0, 4), (1, 6)]);
        assert_eq!((row(&state.project, 0), state.project.current_frame, state.history.undo_len()), before);
        assert!(state.track_drag.is_none());
        // From the other corner, over the gap: which is nothing to pick.
        drag(&mut state, at(11, 0), at(9, 0), egui::Modifiers::NONE);
        assert_eq!(picks(&state), [(1, 8)], "a new box starts over");
        // Below the rows, over nothing: lets go of everything.
        drag(&mut state, at(1, 4), at(6, 3), egui::Modifiers::NONE);
        assert!(picks(&state).is_empty());
    }

    /// Shift draws a box even from a drawing, which doesn't move, and adds to
    /// what is picked. Without it the drawing is dragged, as ever.
    #[test]
    fn a_shift_drag_boxes_from_anywhere_and_adds() {
        let mut state = two_rows();
        let before = row(&state.project, 0);
        state.track_sel = [(1, 8)].into_iter().collect();
        drag(&mut state, at(0, 1), at(3, 1), egui::Modifiers::SHIFT);
        assert_eq!(picks(&state), [(0, 0), (0, 2), (1, 8)]);
        assert_eq!(row(&state.project, 0), before, "nothing moved");
        drag(&mut state, at(0, 1), at(2, 1), egui::Modifiers::NONE);
        assert_ne!(row(&state.project, 0), before);
    }

    /// Esc partway leaves the picks as they were: they change on release.
    #[test]
    fn a_box_let_go_of_with_esc_picks_nothing() {
        let mut state = two_rows();
        state.track_sel = [(0, 0)].into_iter().collect();
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: none,
        };
        frame(&ctx, &mut state, vec![], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(4, 0)), button(at(4, 0), true)], none);
        for f in 5..=8 {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(f, 0))], none);
        }
        assert!(matches!(state.track_drag, Some(TrackDrag::Box { .. })));
        assert_eq!(picks(&state), [(0, 0)], "not yet");
        // What the app's Esc does.
        state.track_drag = None;
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(9, 0))], none);
        frame(&ctx, &mut state, vec![button(at(9, 0), false)], none);
        assert_eq!(picks(&state), [(0, 0)]);
    }

    /// The box's first corner stays on its frame while the tracks scroll
    /// under the drag, so it takes in what has gone out of sight.
    #[test]
    fn a_box_keeps_its_corner_as_the_tracks_scroll() {
        let mut state = AppState::for_test();
        let keys: Vec<usize> = (4..120).step_by(2).collect();
        state.project = sheet(120, &keys);
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: none,
        };
        frame(&ctx, &mut state, vec![], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(at(1, 0)), button(at(1, 0), true)], none);
        // Held at the right edge, where the tracks scroll on their own.
        let edge = pos2(895.0, at(1, 0).y);
        for _ in 0..40 {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(edge)], none);
        }
        assert!(state.track_scroll.x > 10.0 * DEFAULT_FRAME_W, "scrolled {}", state.track_scroll.x);
        frame(&ctx, &mut state, vec![button(edge, false)], none);
        let got = picks(&state);
        assert_eq!(got.first(), Some(&(0, 4)), "from where it began");
        let last = (edge.x - HEADER_W + state.track_scroll.x) / DEFAULT_FRAME_W;
        assert!((got[got.len() - 1].1 as f32 - last).abs() <= 3.0, "to the pointer: {got:?}");
    }

    /// Boxed drawings are picked as clicked ones are: a folded group's are
    /// left alone, Delete is the Timeline's again, and edits reach them.
    #[test]
    fn boxed_drawings_are_picked_like_any_others() {
        let mut state = two_rows();
        state.canvas_has_keys = true;
        state.reach = crate::app::Reach::Picked;
        drag(&mut state, at(11, 2), at(0, 0), egui::Modifiers::NONE);
        assert_eq!(picks(&state).len(), 5, "both layers' drawings, and not the gap");
        assert!(!state.canvas_has_keys);
        assert_eq!(state.reach_count().drawings, 5);

        state.project.group_layers(&[0]);
        let g = state.project.group_of(0).unwrap();
        state.project.layers[g].collapsed = true;
        state.track_sel.clear();
        drag(&mut state, at(11, 4), at(0, 0), egui::Modifiers::NONE);
        assert!(picks(&state).iter().all(|&(l, _)| state.project.group_of(l).is_none()), "{:?}", picks(&state));
        assert_eq!(picks(&state).len(), 2, "the folded group's stay out of it");
    }

    /// Shift pressed partway through a drag that has gone further along than
    /// across keeps the drawing on its own layer.
    #[test]
    fn shift_partway_keeps_a_drag_on_its_layer() {
        let base = || {
            let mut p = sheet(4, &[0, 1, 2, 3]);
            p.add_layer();
            p
        };
        // Layer 0 is the bottom row. Two frames along, and most of a row up.
        let (from, to) = (at(0, 1), at(2, 0) + vec2(0.0, 6.0));
        let mut state = AppState::for_test();
        state.project = base();
        drag(&mut state, from, to, egui::Modifiers::NONE);
        assert_eq!(row(&state.project, 1)[2], 1, "free: up onto the top layer");

        let mut state = AppState::for_test();
        state.project = base();
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: none,
        };
        frame(&ctx, &mut state, vec![], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from), button(from, true)], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(from + vec2(12.0, 0.0))], none);
        assert!(state.track_drag.is_some(), "under way before Shift");
        state.read_modifiers(egui::Modifiers::SHIFT);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(p)], egui::Modifiers::SHIFT);
        }
        frame(&ctx, &mut state, vec![button(to, false)], egui::Modifiers::SHIFT);
        assert_eq!(row(&state.project, 0)[2], 1, "held: along its own layer");
        assert!(row(&state.project, 1).iter().all(|&m| m == 0), "nothing on the top layer");
    }

    #[test]
    fn a_ctrl_drag_copies_the_drawing() {
        let mut state = AppState::for_test();
        state.project = sheet(3, &[0, 1, 2]);
        drag(&mut state, at(0, 0), at(2, 0), egui::Modifiers::COMMAND);
        assert_eq!(row(&state.project, 0), vec![1, 2, 1, 3], "C pushed along, not overwritten");
    }

    /// How many frames of `layer` show the drawing marked `mark`.
    fn frames_showing(p: &Project, layer: usize, mark: u8) -> usize {
        row(p, layer).iter().filter(|&&m| m == mark).count()
    }

    /// Every plain drag of every drawing, grabbed at every one of its frames,
    /// to every frame of both layers: a move never leaves the drawing showing
    /// on more frames than it had.
    #[test]
    fn no_plain_drag_ever_duplicates() {
        // Bottom layer: drawings marked 1, 3, 6, the last holding to the end.
        // Top layer: two drawings marked 50 and 51.
        let base = || {
            let mut p = sheet(8, &[0, 2, 5]);
            p.add_layer();
            for (f, mark) in [(0, 50u8), (4, 51)] {
                let id = p.alloc_cell_for(1);
                p.cell_mut(id).unwrap().pixels_mut()[0] = mark;
                p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
                p.layers[1].set_key(f, id);
            }
            p
        };
        // Row on screen for a layer: the top layer is drawn first.
        let row_of = |layer: usize| 1 - layer;
        let probe = base();
        let fc = probe.frame_count;
        let mut bad = Vec::new();
        for from_layer in 0..2 {
            for b in probe.blocks(from_layer) {
                let id = probe.layers[from_layer].exposures[b.start].unwrap();
                let mark = probe.cells[id].pixels()[0];
                let before = frames_showing(&probe, 0, mark) + frames_showing(&probe, 1, mark);
                for grab in b.span(fc) {
                    for to_layer in 0..2 {
                        for to in 0..fc {
                            let mut state = AppState::for_test();
                            state.project = base();
                            let (from, dest) = (at(grab, row_of(from_layer)), at(to, row_of(to_layer)));
                            drag(&mut state, from, dest, egui::Modifiers::NONE);
                            let p = &state.project;
                            let after = frames_showing(p, 0, mark) + frames_showing(p, 1, mark);
                            if after > before {
                                bad.push(format!(
                                    "drawing {mark} {:?} on L{from_layer}, grab {grab} -> L{to_layer} f{to}:                                      {before} -> {after} frames  L0 {:?} L1 {:?}",
                                    b.span(fc),
                                    row(p, 0),
                                    row(p, 1)
                                ));
                            }
                        }
                    }
                }
            }
        }
        assert!(bad.is_empty(), "{} drags spread a drawing:
{}", bad.len(), bad.join("
"));
    }

    /// Resting on a bar until its details show, then dragging it, still
    /// drags. egui's at-pointer tooltip used to appear over the pointer and
    /// take the press.
    #[test]
    fn a_drag_after_resting_on_a_bar_still_moves_it() {
        let mut state = AppState::for_test();
        state.project = sheet(3, &[0, 1, 2]);
        let ctx = egui::Context::default();
        let mut t = 0.0;
        let mut step = |state: &mut AppState, events: Vec<egui::Event>| {
            t += 0.1;
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
                time: Some(t),
                events,
                ..Default::default()
            };
            let _ = ctx.run(raw, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::none())
                    .show(ctx, |ui| show(state, ui));
            });
        };
        let button = |pos, pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let (from, to) = (at(0, 0), at(2, 0));
        step(&mut state, vec![egui::Event::PointerMoved(from)]);
        for _ in 0..10 {
            step(&mut state, vec![]); // a second of resting
        }
        step(&mut state, vec![button(from, true)]);
        for i in 1..=4 {
            step(&mut state, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
        }
        step(&mut state, vec![button(to, false)]);
        assert_eq!(row(&state.project, 0), vec![2, 3, 1], "it moved");
    }
}

#[cfg(test)]
mod pose_and_loop_tests {
    use super::*;
    use crate::doc::transform::{Ease, Transform};

    /// Twelve frames of one layer, a drawing on 0 and on 6, transform keys
    /// on 2 (ease in) and 8.
    fn scene() -> AppState {
        let mut st = AppState::for_test();
        st.project.ensure_frame_count(12);
        for f in [0, 6] {
            let id = st.project.alloc_cell_for(0);
            st.project.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            st.project.layers[0].set_key(f, id);
        }
        let l = &mut st.project.layers[0];
        l.set_transform_key(2, Transform { tx: 20.0, ..Default::default() });
        l.set_transform_key_ease(2, Ease::In);
        l.set_transform_key(8, Transform { tx: 80.0, ..Default::default() });
        st
    }

    fn poses(st: &AppState) -> Vec<(usize, f32)> {
        st.project.layers[0].transform_keys.iter().map(|k| (k.frame, k.transform.tx)).collect()
    }

    fn drawings(st: &AppState) -> Vec<usize> {
        st.project.blocks(0).iter().map(|b| b.start).collect()
    }

    fn frame(ctx: &egui::Context, st: &mut AppState, events: Vec<egui::Event>, modifiers: egui::Modifiers) -> Vec<String> {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let out = ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| show(st, ui));
        });
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// The diamond of the top layer's key on `frame`.
    fn diamond(frame: usize) -> Pos2 {
        pos2(HEADER_W + (frame as f32 + 0.5) * DEFAULT_FRAME_W, RULER_H + ROW_H - 2.5)
    }

    fn button(pos: Pos2, button: egui::PointerButton, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton { pos, button, pressed, modifiers }
    }

    fn drag(st: &mut AppState, from: Pos2, to: Pos2, m: egui::Modifiers) {
        use egui::PointerButton::Primary;
        let ctx = egui::Context::default();
        frame(&ctx, st, vec![], m);
        frame(&ctx, st, vec![egui::Event::PointerMoved(from), button(from, Primary, true, m)], m);
        for i in 1..=4 {
            frame(&ctx, st, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))], m);
        }
        frame(&ctx, st, vec![button(to, Primary, false, m)], m);
        frame(&ctx, st, vec![], m);
    }

    #[test]
    fn dragging_a_diamond_retimes_the_key_and_leaves_the_drawings() {
        let mut st = scene();
        drag(&mut st, diamond(2), diamond(5), egui::Modifiers::NONE);
        assert_eq!(poses(&st), [(5, 20.0), (8, 80.0)]);
        assert_eq!(st.project.layers[0].transform_keys[0].ease, Ease::In, "its ease came along");
        assert_eq!(drawings(&st), [0, 6]);
        assert!(st.track_drag.is_none());
        assert_eq!(st.history.undo_len(), 1);
        st.undo();
        assert_eq!(poses(&st), [(2, 20.0), (8, 80.0)]);
    }

    #[test]
    fn alt_copies_a_key_and_one_dropped_on_another_takes_its_place() {
        let mut st = scene();
        drag(&mut st, diamond(2), diamond(4), egui::Modifiers::ALT);
        assert_eq!(poses(&st), [(2, 20.0), (4, 20.0), (8, 80.0)]);
        drag(&mut st, diamond(4), diamond(8), egui::Modifiers::NONE);
        assert_eq!(poses(&st), [(2, 20.0), (8, 20.0)]);
        drag(&mut st, diamond(2), diamond(2) + vec2(3.0, 0.0), egui::Modifiers::NONE);
        assert_eq!(st.history.undo_len(), 2, "back where it was is no step");
    }

    /// A locked layer's keys stay put, and a drag on the bar above a
    /// diamond is still the drawing's.
    #[test]
    fn a_locked_layer_s_keys_stay_and_the_bar_above_still_drags() {
        let mut st = scene();
        st.project.layers[0].locked = true;
        drag(&mut st, diamond(2), diamond(5), egui::Modifiers::NONE);
        assert_eq!(poses(&st), [(2, 20.0), (8, 80.0)]);

        let mut st = scene();
        let bar = diamond(8) - vec2(0.0, 10.0);
        drag(&mut st, bar, bar - vec2(2.0 * DEFAULT_FRAME_W, 0.0), egui::Modifiers::NONE);
        assert_ne!(drawings(&st), [0, 6], "the drawing moved");
    }

    /// The ruler's menu sets the loop to the frame it was opened over, the
    /// playhead where it was.
    #[test]
    fn the_ruler_s_menu_sets_the_loop_where_it_was_opened() {
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        let mut st = scene();
        st.project.goto(1);
        let pick = |st: &mut AppState, on: usize, item: &str| {
            use egui::PointerButton::{Primary, Secondary};
            let at = pos2(diamond(on).x, 6.0);
            frame(&ctx, st, vec![egui::Event::PointerMoved(at)], none);
            frame(&ctx, st, vec![button(at, Secondary, true, none)], none);
            frame(&ctx, st, vec![button(at, Secondary, false, none)], none);
            frame(&ctx, st, vec![], none);
            let raw = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
                ..Default::default()
            };
            let out = ctx.run(raw, |ctx| {
                egui::CentralPanel::default().frame(egui::Frame::none()).show(ctx, |ui| show(st, ui));
            });
            let at = out
                .shapes
                .iter()
                .find_map(|c| match &c.shape {
                    egui::Shape::Text(t) if t.galley.text() == item => Some(t.pos + t.galley.size() / 2.0),
                    _ => None,
                })
                .unwrap_or_else(|| panic!("no {item:?} in the menu"));
            frame(&ctx, st, vec![egui::Event::PointerMoved(at)], none);
            frame(&ctx, st, vec![button(at, Primary, true, none)], none);
            frame(&ctx, st, vec![button(at, Primary, false, none)], none);
            frame(&ctx, st, vec![], none);
        };
        let range = |st: &AppState| (st.project.loop_start, st.project.loop_end);
        pick(&mut st, 3, "Loop from frame 3");
        assert_eq!(range(&st), (3, 12));
        pick(&mut st, 7, "Loop to frame 7");
        assert_eq!(range(&st), (3, 8));
        assert_eq!(st.project.current_frame, 1, "the playhead stays");
        st.track_sel = [(0, 0)].into_iter().collect();
        pick(&mut st, 7, "Loop picked drawings");
        assert_eq!(range(&st), (0, 6));
        pick(&mut st, 7, "Loop the whole timeline");
        assert_eq!(range(&st), (0, 12));
    }

    /// On 1s, 2s and 3s as actions: every picked drawing held that long.
    #[test]
    fn the_timing_actions_hold_the_picked_drawings() {
        for (action, want) in [(Action::TrackOnes, 1), (Action::TrackTwos, 2), (Action::TrackThrees, 3)] {
            let mut st = scene();
            assert!(!st.action_ready(action), "nothing picked");
            st.track_sel = [(0, 0)].into_iter().collect();
            assert!(st.action_ready(action));
            st.dispatch(action);
            assert_eq!(drawings(&st), [0, want]);
        }
    }
}

#[cfg(test)]
mod camera_key_drag_tests {
    use super::*;
    use crate::doc::camera::{Camera, CameraKey, Ease};
    use crate::doc::project::Project;

    /// Twelve frames, camera keys on 2 (ease in) and 8.
    fn keyed() -> AppState {
        let mut state = AppState::for_test();
        let mut p = Project::new(4, 4, 12.0);
        p.ensure_frame_count(12);
        let key = |frame, tx, ease| CameraKey {
            frame,
            camera: Camera {
                tx,
                ..Default::default()
            },
            ease,
        };
        p.camera_keys = vec![key(2, 20.0, Ease::In), key(8, 80.0, Ease::Linear)];
        state.project = p;
        state
    }

    fn keys(state: &AppState) -> Vec<(usize, f32)> {
        state.project.camera_keys.iter().map(|k| (k.frame, k.camera.tx)).collect()
    }

    fn frame(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>, modifiers: egui::Modifiers) {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(900.0, 300.0))),
            events,
            modifiers,
            ..Default::default()
        };
        let _ = ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| show(state, ui));
        });
    }

    /// The dot of a key on `frame`, at the default zoom with no scroll.
    fn dot(frame: usize) -> Pos2 {
        pos2(HEADER_W + (frame as f32 + 0.5) * DEFAULT_FRAME_W, RULER_H - 3.0)
    }

    /// The same frame's number, up in the ruler clear of the dots.
    fn number(frame: usize) -> Pos2 {
        pos2(dot(frame).x, 5.0)
    }

    fn button(pos: Pos2, pressed: bool, modifiers: egui::Modifiers) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers,
        }
    }

    fn drag(state: &mut AppState, from: Pos2, to: Pos2, modifiers: egui::Modifiers) {
        let ctx = egui::Context::default();
        frame(&ctx, state, vec![], modifiers);
        frame(&ctx, state, vec![egui::Event::PointerMoved(from), button(from, true, modifiers)], modifiers);
        for i in 1..=4 {
            let p = from + (to - from) * (i as f32 / 4.0);
            frame(&ctx, state, vec![egui::Event::PointerMoved(p)], modifiers);
        }
        frame(&ctx, state, vec![button(to, false, modifiers)], modifiers);
        frame(&ctx, state, vec![], modifiers);
    }

    #[test]
    fn dragging_a_key_s_dot_retimes_the_key_and_leaves_the_playhead() {
        let mut state = keyed();
        drag(&mut state, dot(2), dot(5), egui::Modifiers::NONE);
        assert_eq!(keys(&state), [(5, 20.0), (8, 80.0)]);
        assert_eq!(state.project.camera_keys[0].ease, Ease::In);
        assert_eq!(state.project.current_frame, 0, "a key drag is not a scrub");
        assert!(state.cam_key_drag.is_none());
        assert_eq!(state.history.undo_len(), 1);
        state.undo();
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0)]);
    }

    #[test]
    fn alt_dragging_leaves_a_copy_behind() {
        let mut state = keyed();
        drag(&mut state, dot(8), dot(10), egui::Modifiers::ALT);
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0), (10, 80.0)]);
    }

    #[test]
    fn a_key_dropped_on_another_takes_its_place() {
        let mut state = keyed();
        drag(&mut state, dot(2), dot(8), egui::Modifiers::NONE);
        assert_eq!(keys(&state), [(8, 20.0)]);
    }

    /// The pins for the ruler as it was: everything that isn't a drag from
    /// a dot still scrubs, and moves no key.
    #[test]
    fn a_drag_from_anywhere_else_on_the_ruler_still_scrubs() {
        // From the same frame, but up among the numbers.
        let mut state = keyed();
        drag(&mut state, number(2), number(6), egui::Modifiers::NONE);
        assert_eq!(state.project.current_frame, 6);
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0)]);
        assert_eq!(state.history.undo_len(), 0);

        // From the dots' strip, on a frame with no key.
        let mut state = keyed();
        drag(&mut state, dot(4), dot(9), egui::Modifiers::NONE);
        assert_eq!(state.project.current_frame, 9);
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0)]);
    }

    #[test]
    fn a_click_on_a_dot_still_goes_to_its_frame() {
        let mut state = keyed();
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        frame(&ctx, &mut state, vec![], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(dot(8)), button(dot(8), true, none)], none);
        frame(&ctx, &mut state, vec![button(dot(8), false, none)], none);
        frame(&ctx, &mut state, vec![], none);
        assert_eq!(state.project.current_frame, 8);
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0)]);
        assert_eq!(state.history.undo_len(), 0);
    }

    #[test]
    fn a_key_dragged_back_to_where_it_was_changes_nothing() {
        let mut state = keyed();
        let ctx = egui::Context::default();
        let none = egui::Modifiers::NONE;
        frame(&ctx, &mut state, vec![], none);
        frame(&ctx, &mut state, vec![egui::Event::PointerMoved(dot(2)), button(dot(2), true, none)], none);
        for f in [4, 6, 4, 2] {
            frame(&ctx, &mut state, vec![egui::Event::PointerMoved(dot(f))], none);
        }
        assert_eq!(state.cam_key_drag.map(|d| (d.from, d.to)), Some((2, 2)));
        frame(&ctx, &mut state, vec![button(dot(2), false, none)], none);
        frame(&ctx, &mut state, vec![], none);
        assert_eq!(keys(&state), [(2, 20.0), (8, 80.0)]);
        assert_eq!(state.history.undo_len(), 0);
    }
}
