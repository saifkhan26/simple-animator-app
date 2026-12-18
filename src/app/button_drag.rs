//! Middle- and right-button drags on the canvas: scrub, flip, tool adjust and
//! the swatch pie. Pan, zoom and rotate reuse the canvas navigation drag, so
//! they never come through here.
//!
//! A child of `app` so it can work on `AppState`'s private state directly;
//! split out only because `app.rs` is long enough already.

use super::brush_sizes::{size_with_detents, SIZE_DETENT_PX};
use super::AppState;
use crate::doc::project::Project;
use crate::input::button_drag::{
    drag_steps, past_dead_zone, pie_slot, AdjustTool, AdjustValue, ButtonDrag, FLIP_PX_PER_KEY,
    SCRUB_PX_PER_FRAME,
};
use crate::tools::fill::{step_gap, MAX_EXPAND};
use crate::tools::perspective::{GridKind, PerspectiveGrid, FAN_RAYS, MAX_DIVISIONS};
use crate::tools::select_mask::{SelShape, SelectionMask};
use crate::tools::{wand, ActiveTool, BrushMode, Smoothing};
use crate::undo;

/// Screen points of drag that double (or halve) the brush size, or the
/// smoothing distance.
const SIZE_PX_PER_DOUBLING: f32 = 150.0;
/// Screen points of drag that take an opacity, a flow, a hardness or a
/// strength from nothing to full.
const OPACITY_PX: f32 = 300.0;
/// Brush radius bounds for a size drag — the same as the size keys'.
const MIN_RADIUS: f32 = 0.5;
const MAX_RADIUS: f32 = 256.0;
/// A size drag never takes a brush all the way to invisible.
const MIN_OPACITY: f32 = 0.01;
/// The least flow, as its slider.
const MIN_FLOW: f32 = 0.02;
/// The smoothing distances a drag reaches, as the Distance sliders: the
/// Weighted one's, and the Stabilizer's longer one.
const MIN_SMOOTH: f32 = 3.0;
const MAX_WEIGHTED: f32 = 200.0;
const MAX_STABILIZER: f32 = 1000.0;
/// The biggest warp brush a size drag reaches, matching the Liquify slider.
const MAX_LIQUIFY_RADIUS: f32 = 1000.0;
/// The pixels a selection grows, shrinks or feathers by, one rung per step
/// of drag: fine near nothing, where the soft edge of a line is caught, and
/// coarse out to the Grow buttons' most.
const SEL_LADDER: [u32; 20] = [1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 20, 25, 30, 40, 50, 60, 80, 100, 150, 200];
/// Fan rays a step of drag adds or takes away.
const RAYS_PER_STEP: i32 = 4;
/// The faintest a drag takes a guide, as its Opacity slider.
const MIN_GRID_OPACITY: f32 = 0.05;

/// What a tool adjust works from that is too big to copy with every move of
/// the pen, as [`ButtonDragState`] is.
pub(super) enum AdjustBase {
    /// The Lasso's drawn shapes.
    Selection(SelAdjust),
    /// The Perspective tool: guide `grid` as it was at the press.
    Grid { grid: usize, before: Box<PerspectiveGrid> },
}

/// A selection being grown or shrunk and feathered by a tool adjust. Every
/// step works afresh from `base`, so going back and forth never wears the
/// edge down.
pub(super) struct SelAdjust {
    /// Set at the first step away from the press, after any float has
    /// landed: a press that never moves leaves the float up.
    started: bool,
    base: Option<SelectionMask>,
    /// Pixels: out when positive, in when negative.
    grow: i32,
    feather: u32,
    /// `base` grown by this many pixels, before the feather — kept so a step
    /// that only feathers does not grow it all again.
    edged: Option<(i32, Option<SelectionMask>)>,
}

/// A middle- or right-button drag under way on the canvas.
#[derive(Clone, Copy, Debug)]
pub struct ButtonDragState {
    pub kind: ButtonDrag,
    /// Where the press landed, in screen points. Tool adjust keeps the brush
    /// ring here and the swatch pie is centred on it.
    pub anchor: egui::Pos2,
    /// Where a scrub counts from: the press, or wherever Shift last went down
    /// or up — switching between frames and keys starts afresh from there.
    from: egui::Pos2,
    from_frame: usize,
    /// The frame the drag started on, which Flip and Esc go back to.
    start_frame: usize,
    /// Whether the scrub steps key drawings rather than frames.
    keys_only: bool,
    /// Started by holding a combo with Shift in it, so Shift is the gesture's
    /// own key here and can't also mean "keys only".
    shift_locked: bool,
    // The tool values at the press, which tool adjust moves away from.
    radius: f32,
    opacity: f32,
    flow: f32,
    hardness: f32,
    strength: f32,
    gap: u8,
    expand: u8,
    fill_tolerance: u8,
    tolerance: u8,
    wand_gap: u8,
    wand_expand: u8,
    /// The freehand tool's smoothing distances, slow-stroke and fast, if
    /// it has smoothing.
    smooth: Option<(f32, f32)>,
    /// The swatch pie's ring, and the swatch under the pen.
    pub ring: super::RingAim,
    pub pie_hover: Option<usize>,
}

impl AppState {
    /// Start a drag the pressed button is bound to, at screen point `at`.
    /// [`ButtonDrag::None`] starts one too, which swallows the drag so it
    /// never reaches the active tool.
    pub fn begin_button_drag(&mut self, kind: ButtonDrag, at: egui::Pos2) {
        self.begin_held_drag(kind, at, false);
    }

    /// [`AppState::begin_button_drag`] for a drag started by a held combo
    /// rather than a button. `shift_locked` when that combo has Shift in it.
    pub fn begin_held_drag(&mut self, kind: ButtonDrag, at: egui::Pos2, shift_locked: bool) {
        if matches!(kind, ButtonDrag::Scrub | ButtonDrag::Flip) {
            // Playback rewrites the frame every tick; a scrub over it would be
            // invisible.
            self.playback.stop();
        }
        let frame = self.project.current_frame;
        self.button_drag = Some(ButtonDragState {
            kind,
            anchor: at,
            from: at,
            from_frame: frame,
            start_frame: frame,
            keys_only: kind == ButtonDrag::Flip
                || (kind == ButtonDrag::Scrub && self.shift_held && !shift_locked),
            shift_locked,
            radius: self.brush.radius,
            opacity: self.brush.opacity,
            flow: self.brush.flow,
            hardness: self.brush.hardness,
            strength: self.brush.liquify_strength,
            gap: self.brush.fill_gap,
            expand: self.brush.fill_expand,
            fill_tolerance: self.brush.fill_tolerance,
            tolerance: self.wand.tolerance,
            wand_gap: self.wand.gap,
            wand_expand: self.wand.expand,
            smooth: self.smoothing().map(|o| (o.distance_max, o.distance_min)),
            ring: super::RingAim::new(at, self.canvas_rect),
            pie_hover: None,
        });
        self.adjust_base = None;
        if let ButtonDrag::Pie(id) = kind {
            if self.shortcuts.pie_exists(id) {
                self.open_pie(id, at, super::PieVia::Button);
            }
        }
        if kind == ButtonDrag::ToolAdjust {
            self.adjust_base = match self.tool {
                ActiveTool::Lasso if self.sel_shape != SelShape::Wand => {
                    Some(AdjustBase::Selection(SelAdjust {
                        started: false,
                        base: None,
                        grow: 0,
                        feather: 0,
                        edged: None,
                    }))
                }
                ActiveTool::Perspective => self.adjustable_grid().map(|i| AdjustBase::Grid {
                    grid: i,
                    before: Box::new(self.perspective.grids[i].clone()),
                }),
                _ => None,
            };
        }
    }

    /// The guide a tool adjust on the Perspective tool works on: the active
    /// one, unless it is hidden or locked.
    fn adjustable_grid(&self) -> Option<usize> {
        let i = self.perspective.active;
        self.perspective
            .grids
            .get(i)
            .filter(|g| g.visible && !g.locked)
            .map(|_| i)
    }

    /// The pen, still holding the button, is at screen point `at`.
    pub fn button_drag_to(&mut self, at: egui::Pos2) {
        let Some(mut d) = self.button_drag else {
            return;
        };
        match d.kind {
            ButtonDrag::Scrub | ButtonDrag::Flip => {
                let keys_only = d.kind == ButtonDrag::Flip || (self.shift_held && !d.shift_locked);
                if keys_only != d.keys_only {
                    d.keys_only = keys_only;
                    d.from = at;
                    d.from_frame = self.project.current_frame;
                }
                let dx = at.x - d.from.x;
                let frame = if d.keys_only {
                    key_steps(&self.project, d.from_frame, (dx / FLIP_PX_PER_KEY).trunc() as i32)
                } else {
                    let n = self.project.frame_count.max(1) as i64;
                    let f = d.from_frame as i64 + (dx / SCRUB_PX_PER_FRAME).trunc() as i64;
                    f.clamp(0, n - 1) as usize
                };
                self.project.goto(frame);
            }
            ButtonDrag::ToolAdjust => {
                // Shift, pressed partway, sets just one of the two.
                let at = self.lock_screen_drag(d.anchor, at);
                let (dx, up) = (at.x - d.anchor.x, d.anchor.y - at.y);
                self.adjust_tool(&d, dx, up);
            }
            ButtonDrag::SwatchPie => {
                let off = d.ring.offset(at);
                let (colors, cap) = self.pie_colors();
                d.pie_hover = pie_slot(colors.len(), cap, [off.x, off.y]);
            }
            ButtonDrag::Pie(_) => self.pie_hover(at),
            ButtonDrag::None | ButtonDrag::Pan | ButtonDrag::Zoom | ButtonDrag::Rotate => {}
        }
        self.button_drag = Some(d);
    }

    /// The button came up: finish the drag.
    pub fn end_button_drag(&mut self) {
        let Some(d) = self.button_drag.take() else {
            return;
        };
        let base = self.adjust_base.take();
        match d.kind {
            ButtonDrag::ToolAdjust => self.finish_adjust(base),
            ButtonDrag::Flip => self.project.goto(d.start_frame),
            ButtonDrag::SwatchPie => {
                if let Some(rgb) = d.pie_hover.and_then(|i| self.pie_colors().0.get(i).copied()) {
                    self.set_brush_color(rgb);
                }
            }
            ButtonDrag::Pie(_) => self.pie_release(),
            _ => {}
        }
    }

    /// Esc during a button drag: undo what it did so far and ignore the rest
    /// of it until the button comes up. `true` if there was one.
    pub fn cancel_button_drag(&mut self) -> bool {
        let Some(d) = self.button_drag else {
            return false;
        };
        match d.kind {
            ButtonDrag::Scrub | ButtonDrag::Flip => self.project.goto(d.start_frame),
            ButtonDrag::ToolAdjust => {
                self.brush.radius = d.radius;
                self.brush.opacity = d.opacity;
                self.brush.flow = d.flow;
                self.brush.hardness = d.hardness;
                self.brush.liquify_strength = d.strength;
                self.brush.fill_gap = d.gap;
                self.brush.fill_expand = d.expand;
                self.brush.fill_tolerance = d.fill_tolerance;
                self.wand.tolerance = d.tolerance;
                self.wand.gap = d.wand_gap;
                self.wand.expand = d.wand_expand;
                if let (Some((max, min)), Some(o)) = (d.smooth, self.smoothing_mut()) {
                    o.distance_max = max;
                    o.distance_min = min;
                }
                match self.adjust_base.take() {
                    Some(AdjustBase::Selection(s)) if s.started => self.set_mask(s.base, false),
                    Some(AdjustBase::Grid { grid, before }) => {
                        if let Some(g) = self.perspective.grids.get_mut(grid) {
                            *g = *before;
                        }
                    }
                    _ => {}
                }
            }
            ButtonDrag::Pie(_) => {
                self.close_pie();
            }
            _ => {}
        }
        self.button_drag = Some(ButtonDragState {
            kind: ButtonDrag::None,
            pie_hover: None,
            ..d
        });
        true
    }

    /// What to show beside the pen while a button drag runs, if anything.
    pub fn button_drag_readout(&self) -> Option<String> {
        let d = self.button_drag.as_ref()?;
        match d.kind {
            ButtonDrag::Scrub | ButtonDrag::Flip => {
                // From 0, as the Timeline's ruler counts.
                let frame = format!("{} / {}", self.project.current_frame, self.project.frame_count);
                Some(if d.keys_only { format!("{frame} · keys") } else { frame })
            }
            ButtonDrag::ToolAdjust => self.adjust_readout(),
            _ => None,
        }
    }

    /// Which row of the tool adjust map the active tool reads, if it has one.
    fn adjust_row(&self) -> Option<AdjustTool> {
        Some(match self.tool {
            ActiveTool::Pen(_) => AdjustTool::Pens,
            ActiveTool::Eraser => AdjustTool::Eraser,
            ActiveTool::Shape => AdjustTool::Shape,
            ActiveTool::Fill => AdjustTool::Fill,
            ActiveTool::Liquify => AdjustTool::Liquify,
            ActiveTool::Lasso if self.sel_shape == SelShape::Wand => AdjustTool::MagicSelect,
            ActiveTool::Lasso => AdjustTool::Selection,
            ActiveTool::Perspective => AdjustTool::Guides,
            _ => return None,
        })
    }

    /// Tool adjust's readout: each value it moves, sideways first, or why
    /// there is nothing to move.
    fn adjust_readout(&self) -> Option<String> {
        let row = self.adjust_row()?;
        match row {
            AdjustTool::Selection if !self.has_adjustable_selection() => return Some("No selection".into()),
            AdjustTool::Guides => match self.perspective.active_grid() {
                None => return Some("No guide".into()),
                Some(g) if !g.visible => return Some("Guide hidden".into()),
                Some(g) if g.locked => return Some("Guide locked".into()),
                Some(_) => {}
            },
            _ => {}
        }
        let pair = self.tool_adjust.get(row);
        let parts: Vec<String> = [pair.sideways, pair.up_down]
            .into_iter()
            .filter_map(|v| self.adjust_value_text(row, v))
            .collect();
        Some(if parts.is_empty() {
            "Nothing to adjust (Settings: Tool adjust)".into()
        } else {
            parts.join(" · ")
        })
    }

    /// Whether a selection tool adjust has a selection to work on.
    fn has_adjustable_selection(&self) -> bool {
        match &self.adjust_base {
            Some(AdjustBase::Selection(s)) if s.started => s.base.is_some(),
            _ => self.sel_mask.is_some() || self.selection.is_some(),
        }
    }

    /// `v` as `row` has it now, for the readout. `None` for a value that is
    /// nothing, or that the tool's current state has nothing of.
    fn adjust_value_text(&self, row: AdjustTool, v: AdjustValue) -> Option<String> {
        use AdjustValue as V;
        let b = &self.brush;
        let krita = b.mode == BrushMode::Krita;
        let pct = |x: f32| format!("{:.0}%", x * 100.0);
        Some(match (row, v) {
            (_, V::Nothing) => return None,
            (AdjustTool::Liquify, V::Size) => format!("Size {:.0}", b.radius),
            (_, V::Size) => format!("Size {:.1}{}", b.radius, self.size_note()),
            (AdjustTool::Guides, V::Opacity) => format!("Opacity {}", pct(self.perspective.active_grid()?.opacity)),
            (_, V::Opacity) => format!("Opacity {}", pct(b.opacity)),
            (_, V::Flow) if krita => "Flow: Krita brush keeps its own".into(),
            (_, V::Flow) => format!("Flow {}", pct(b.flow)),
            (_, V::Hardness) if krita => "Hardness: Krita brush keeps its own".into(),
            (_, V::Hardness) => format!("Hardness {}", pct(b.hardness)),
            (_, V::Smoothing) => {
                let o = self.smoothing()?;
                match o.kind {
                    Smoothing::Weighted => format!("Smoothing {:.0} px", o.distance_max),
                    Smoothing::Stabilizer => format!("Stabilizer {:.0} ms", o.distance_max),
                    Smoothing::Basic => "Smoothing Basic: no distance".into(),
                    Smoothing::None => "Smoothing off".into(),
                }
            }
            (_, V::Strength) => format!("Strength {}", pct(b.liquify_strength)),
            (AdjustTool::MagicSelect, V::Gap) => format!("Gap {}", self.wand.gap),
            (_, V::Gap) => format!("Gap {}", b.fill_gap),
            (AdjustTool::MagicSelect, V::Expand) => format!("Expand {}", self.wand.expand),
            (_, V::Expand) => format!("Expand {}", b.fill_expand),
            (AdjustTool::MagicSelect, V::Tolerance) => format!("Tolerance {}", self.wand.tolerance),
            (_, V::Tolerance) => format!("Tolerance {}", b.fill_tolerance),
            (_, V::Grow) => {
                let grow = match &self.adjust_base {
                    Some(AdjustBase::Selection(s)) => s.grow,
                    _ => 0,
                };
                if grow < 0 {
                    format!("Shrink {} px", -grow)
                } else {
                    format!("Grow {grow} px")
                }
            }
            (_, V::Feather) => {
                let feather = match &self.adjust_base {
                    Some(AdjustBase::Selection(s)) => s.feather,
                    _ => 0,
                };
                format!("Feather {feather} px")
            }
            (_, V::Lines) => {
                let g = self.perspective.active_grid()?;
                match g.kind {
                    GridKind::Perspective | GridKind::Flat | GridKind::Isometric => {
                        format!("Columns {} · Rows {}", g.cols, g.rows)
                    }
                    GridKind::Ruler => format!("Divisions {}", g.divisions),
                    GridKind::Parallel => format!("Lines {}", g.rows),
                    GridKind::Point => format!("Rays {}", g.fan_rays),
                    GridKind::Ellipse => return None,
                    GridKind::PanHorizontal | GridKind::PanVertical | GridKind::PanLoop => {
                        format!("Curves {}", g.rows)
                    }
                    GridKind::Fisheye => format!("Arcs {}", g.rows),
                }
            }
        })
    }

    /// The pen lifted off a tool adjust: a selection reshape or a guide's
    /// change becomes one undo step, as a Grow button's or a handle drag's
    /// does.
    fn finish_adjust(&mut self, base: Option<AdjustBase>) {
        match base {
            Some(AdjustBase::Selection(s)) if s.started && s.base != self.sel_mask => {
                self.history.push(undo::Command::Selection {
                    before: s.base.as_ref().map(SelectionMask::pack),
                    after: self.sel_mask.as_ref().map(SelectionMask::pack),
                });
            }
            Some(AdjustBase::Grid { grid, before }) => {
                self.grid_pose_edited(grid);
                if let Some(after) = self.perspective.grids.get(grid) {
                    // A grid step puts back only the motion — the opacity
                    // here, and any key auto-key set — as the panel's
                    // line counts are never undone either. A drag that
                    // changed only those leaves no step that undoes nothing.
                    let mut moved = (*before).clone();
                    moved.restore_motion(after);
                    if moved != *before {
                        self.history.push(undo::Command::Grid {
                            before,
                            after: Box::new(after.clone()),
                        });
                    }
                }
            }
            _ => {}
        }
    }

    /// A selection tool adjust has reached `grow` px out (in when negative)
    /// and `feather` px of softening.
    fn adjust_selection(&mut self, grow: i32, feather: u32) {
        let mut s = match self.adjust_base.take() {
            Some(AdjustBase::Selection(s)) => s,
            other => {
                self.adjust_base = other;
                return;
            }
        };
        if (grow, feather) != (s.grow, s.feather) {
            s.grow = grow;
            s.feather = feather;
            if !s.started {
                s.started = true;
                self.land_float();
                s.base = self.sel_mask.clone();
            }
            if let Some(base) = &s.base {
                if s.edged.as_ref().map(|e| e.0) != Some(grow) {
                    s.edged = Some((grow, edged(base, grow)));
                }
                let edge = s.edged.as_ref().and_then(|(_, m)| m.as_ref());
                let next = match feather {
                    0 => edge.cloned(),
                    r => edge.and_then(|m| m.feather(r)),
                };
                self.set_mask(next, false);
            }
        }
        self.adjust_base = Some(AdjustBase::Selection(s));
    }

    /// A guide tool adjust: `steps` more lines, rays or divisions than at the
    /// press, and `fade` more opacity.
    fn adjust_grid(&mut self, steps: i32, fade: f32) {
        let Some(AdjustBase::Grid { grid, before }) = &self.adjust_base else {
            return;
        };
        let Some(g) = self.perspective.grids.get_mut(*grid) else {
            return;
        };
        let count = |v: u32, lo: u32| (v as i32 + steps).clamp(lo as i32, MAX_DIVISIONS as i32) as u32;
        match g.kind {
            GridKind::Perspective | GridKind::Flat | GridKind::Isometric => {
                g.rows = count(before.rows, 1);
                g.cols = count(before.cols, 1);
            }
            GridKind::Ruler => g.divisions = count(before.divisions, 0),
            GridKind::Point => {
                let (lo, hi) = (*FAN_RAYS.start() as i32, *FAN_RAYS.end() as i32);
                g.fan_rays = (before.fan_rays as i32 + steps * RAYS_PER_STEP).clamp(lo, hi) as u32;
            }
            GridKind::Ellipse => {}
            GridKind::Parallel
            | GridKind::PanHorizontal
            | GridKind::PanVertical
            | GridKind::PanLoop
            | GridKind::Fisheye => g.rows = count(before.rows, 1),
        }
        g.opacity = (before.opacity + fade).clamp(MIN_GRID_OPACITY, 1.0);
    }

    /// Tool adjust: `dx` sideways and `up` upward, in screen points from the
    /// press. Each axis moves the value [`AppState::tool_adjust`] puts on it
    /// for the active tool, always counted from the value at the press; a
    /// value on neither axis is left alone.
    fn adjust_tool(&mut self, d: &ButtonDragState, dx: f32, up: f32) {
        use AdjustValue as V;
        let Some(row) = self.adjust_row() else {
            return;
        };
        let map = self.tool_adjust;
        let along = |v| map.along(row, v, dx, up);
        // A slide of `a` points from `from`, full range in `OPACITY_PX`.
        let slide = |from: f32, a: f32| from + past_dead_zone(a) / OPACITY_PX;
        match row {
            // The bucket steps its values as its own drag does.
            AdjustTool::Fill => {
                if let Some(a) = along(V::Gap) {
                    self.brush.fill_gap = step_gap(d.gap, drag_steps(a));
                }
                if let Some(a) = along(V::Expand) {
                    self.brush.fill_expand =
                        (d.expand as i32 + drag_steps(a)).clamp(0, MAX_EXPAND as i32) as u8;
                }
                if let Some(a) = along(V::Tolerance) {
                    self.brush.fill_tolerance = wand::step_tolerance(d.fill_tolerance, drag_steps(a));
                }
            }
            AdjustTool::Pens | AdjustTool::Eraser | AdjustTool::Shape => {
                // The size holds a moment on each size the brush was drawn
                // at or pinned, then carries on past it.
                if let Some(a) = along(V::Size) {
                    let stops = self.size_detents(d.radius);
                    let (r, _) =
                        size_with_detents(d.radius, past_dead_zone(a), SIZE_PX_PER_DOUBLING, &stops, SIZE_DETENT_PX);
                    self.brush.radius = r.clamp(MIN_RADIUS, MAX_RADIUS);
                }
                if let Some(a) = along(V::Opacity) {
                    self.brush.opacity = slide(d.opacity, a).clamp(MIN_OPACITY, 1.0);
                }
                // A Krita preset paints with its own flow and edge.
                if self.brush.mode != BrushMode::Krita {
                    if let Some(a) = along(V::Flow) {
                        self.brush.flow = slide(d.flow, a).clamp(MIN_FLOW, 1.0);
                    }
                    if let Some(a) = along(V::Hardness) {
                        self.brush.hardness = slide(d.hardness, a).clamp(0.0, 1.0);
                    }
                }
                if let (Some(a), Some((max, min))) = (along(V::Smoothing), d.smooth) {
                    self.adjust_smoothing(max, min, a);
                }
            }
            // The warp brush sized for moving limbs rather than drawing
            // lines.
            AdjustTool::Liquify => {
                if let Some(a) = along(V::Size) {
                    let grow = (past_dead_zone(a) / SIZE_PX_PER_DOUBLING).exp2();
                    self.brush.radius =
                        (d.radius * grow).clamp(crate::tools::liquify::MIN_RADIUS, MAX_LIQUIFY_RADIUS);
                }
                if let Some(a) = along(V::Strength) {
                    self.brush.liquify_strength = slide(d.strength, a).clamp(MIN_OPACITY, 1.0);
                }
            }
            // The magic select sets before the click what its own drag after
            // the click sets.
            AdjustTool::MagicSelect => {
                if let Some(a) = along(V::Tolerance) {
                    self.wand.tolerance = wand::step_tolerance(d.tolerance, drag_steps(a));
                }
                if let Some(a) = along(V::Gap) {
                    self.wand.gap = step_gap(d.wand_gap, drag_steps(a));
                }
                if let Some(a) = along(V::Expand) {
                    self.wand.expand =
                        (d.wand_expand as i32 + drag_steps(a)).clamp(0, MAX_EXPAND as i32) as u8;
                }
            }
            // The drawn shapes work on the selection already made: out or
            // in, and softer one way only.
            AdjustTool::Selection => {
                let grow = along(V::Grow).map_or(0, |a| sel_rung(drag_steps(a)));
                let feather = along(V::Feather).map_or(0, |a| sel_rung(drag_steps(a)).max(0) as u32);
                self.adjust_selection(grow, feather);
            }
            AdjustTool::Guides => {
                let lines = along(V::Lines).map_or(0, drag_steps);
                let fade = along(V::Opacity).map_or(0.0, |a| past_dead_zone(a) / OPACITY_PX);
                self.adjust_grid(lines, fade);
            }
        }
    }

    /// The active freehand tool's smoothing distance, `a` points of drag
    /// from `max` (and `min`, the fast-stroke one): doubling as the size
    /// does, within the Distance slider of the kind it has. Basic and None
    /// have no distance, so stay as they are.
    fn adjust_smoothing(&mut self, max: f32, min: f32, a: f32) {
        let Some(o) = self.smoothing_mut() else {
            return;
        };
        let hi = match o.kind {
            Smoothing::Weighted => MAX_WEIGHTED,
            Smoothing::Stabilizer => MAX_STABILIZER,
            Smoothing::Basic | Smoothing::None => return,
        };
        let past = past_dead_zone(a);
        // Inside the dead zone it stays exactly as it was, even outside the
        // slider's range.
        o.distance_max = if past == 0.0 {
            max
        } else {
            (max * (past / SIZE_PX_PER_DOUBLING).exp2()).clamp(MIN_SMOOTH, hi)
        };
        // Carried along unless the two were split, as the slider does.
        if (min - max).abs() < 0.01 {
            o.distance_min = o.distance_max;
        }
    }
}

/// The pixels `steps` rungs of [`SEL_LADDER`] along, signed like `steps`.
fn sel_rung(steps: i32) -> i32 {
    let n = (steps.unsigned_abs() as usize).min(SEL_LADDER.len());
    if n == 0 {
        0
    } else {
        SEL_LADDER[n - 1] as i32 * steps.signum()
    }
}

/// `m` grown by `grow` px, or shrunk when negative. `None` once a shrink
/// leaves nothing.
fn edged(m: &SelectionMask, grow: i32) -> Option<SelectionMask> {
    match grow {
        0 => Some(m.clone()),
        g if g > 0 => m.grow(g as u32),
        g => m.shrink(g.unsigned_abs()),
    }
}

/// The frame of the drawing `steps` key drawings away from the one showing on
/// `from`, on the active layer — counting its linked layer's drawings, as the
/// key jumps do ([`Project::jumps_at`]). Clamps at the first and last drawing;
/// no drawing that way stays on `from`.
fn key_steps(p: &Project, from: usize, steps: i32) -> usize {
    let li = p.current_layer;
    if p.layers.get(li).is_none() {
        return from;
    }
    let is_key = |f: usize| p.jumps_at(li, f);
    let n = p.frame_count;
    if steps > 0 {
        let after: Vec<usize> = (from + 1..n).filter(|&f| is_key(f)).collect();
        after
            .get(steps as usize - 1)
            .or(after.last())
            .copied()
            .unwrap_or(from)
    } else if steps < 0 {
        // Back from the drawing that is showing, not from `from` itself: on a
        // held frame the drawing started earlier.
        let showing = (0..=from.min(n.saturating_sub(1))).rev().find(|&f| is_key(f));
        let Some(showing) = showing else {
            return from;
        };
        let before: Vec<usize> = (0..showing).rev().filter(|&f| is_key(f)).collect();
        before
            .get((-steps) as usize - 1)
            .or(before.last())
            .copied()
            .unwrap_or(showing)
    } else {
        from
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    /// Twelve frames, with drawings on frames 0, 3, 6 and 9 of the active
    /// layer and holds between.
    fn timeline() -> AppState {
        let mut st = AppState::for_test();
        while st.project.frame_count < 12 {
            st.project.add_frame();
        }
        let (w, h) = (st.project.width, st.project.height);
        for f in [0, 3, 6, 9] {
            let id = st.project.cells.len();
            st.project.cells.push(crate::doc::canvas::Canvas::marked(w, h).into());
            st.project.layers[0].set_key(f, id);
        }
        for f in [1, 2, 4, 5, 7, 8, 10, 11] {
            assert!(!st.project.layers[0].is_key(f), "frame {f} should hold");
        }
        st.project.goto(0);
        st
    }

    const AT: egui::Pos2 = pos2(400.0, 300.0);

    #[test]
    fn scrubbing_moves_a_frame_every_ten_points_and_stays() {
        let mut st = timeline();
        st.begin_button_drag(ButtonDrag::Scrub, AT);
        st.button_drag_to(AT + vec2(9.0, 0.0));
        assert_eq!(st.project.current_frame, 0);
        st.button_drag_to(AT + vec2(35.0, 40.0));
        assert_eq!(st.project.current_frame, 3);
        st.button_drag_to(AT + vec2(900.0, 0.0));
        assert_eq!(st.project.current_frame, 11, "clamps at the end");
        st.button_drag_to(AT + vec2(-50.0, 0.0));
        assert_eq!(st.project.current_frame, 0, "and at the start");
        st.button_drag_to(AT + vec2(52.0, 0.0));
        st.end_button_drag();
        assert_eq!(st.project.current_frame, 5);
        assert!(st.button_drag.is_none());
    }

    #[test]
    fn shift_scrubs_key_to_key_from_where_it_went_down() {
        let mut st = timeline();
        st.project.goto(4);
        st.begin_button_drag(ButtonDrag::Scrub, AT);
        st.button_drag_to(AT + vec2(20.0, 0.0));
        assert_eq!(st.project.current_frame, 6);
        // Shift down: counting starts afresh from here, a drawing per 24.
        st.shift_held = true;
        st.button_drag_to(AT + vec2(20.0, 0.0));
        assert_eq!(st.project.current_frame, 6);
        st.button_drag_to(AT + vec2(44.0, 0.0));
        assert_eq!(st.project.current_frame, 9);
        st.button_drag_to(AT + vec2(-40.0, 0.0));
        assert_eq!(st.project.current_frame, 0, "back two drawings from 6, then clamped");
    }

    /// A scrub held on Shift: Shift is the gesture's own key there, so it
    /// keeps scrubbing frames rather than jumping key to key.
    #[test]
    fn a_scrub_started_by_a_shift_hold_ignores_shift() {
        let mut st = timeline();
        st.shift_held = true;
        st.begin_held_drag(ButtonDrag::Scrub, AT, true);
        st.button_drag_to(AT + vec2(25.0, 0.0));
        assert_eq!(st.project.current_frame, 2, "frames, not keys");
        st.end_button_drag();
        // Held on a key without Shift, Shift still means keys.
        st.project.goto(0);
        st.begin_held_drag(ButtonDrag::Scrub, AT, false);
        st.button_drag_to(AT + vec2(25.0, 0.0));
        assert_eq!(st.project.current_frame, 3, "the next key");
    }

    #[test]
    fn flipping_goes_drawing_to_drawing_and_lets_go_back_home() {
        let mut st = timeline();
        st.project.goto(7);
        st.begin_button_drag(ButtonDrag::Flip, AT);
        // Back one from the drawing showing on 7 (frame 6's) is frame 3's.
        st.button_drag_to(AT + vec2(-30.0, 0.0));
        assert_eq!(st.project.current_frame, 3);
        st.button_drag_to(AT + vec2(30.0, 0.0));
        assert_eq!(st.project.current_frame, 9);
        assert_eq!(st.button_drag_readout().as_deref(), Some("9 / 12 · keys"));
        st.end_button_drag();
        assert_eq!(st.project.current_frame, 7);
    }

    /// Flipping on an empty cleanup layer linked to the rough flips through
    /// the rough's drawings, as Shift+A / Shift+S do.
    #[test]
    fn flipping_a_linked_layer_follows_the_linked_drawings() {
        let mut st = timeline();
        st.project.add_layer();
        let clean = st.project.current_layer;
        assert_ne!(clean, 0);
        st.project.layers[clean].keys_from = Some(st.project.layers[0].uid);
        st.project.goto(4);
        st.begin_button_drag(ButtonDrag::Flip, AT);
        st.button_drag_to(AT + vec2(30.0, 0.0));
        assert_eq!(st.project.current_frame, 6);
        st.button_drag_to(AT + vec2(-30.0, 0.0));
        assert_eq!(st.project.current_frame, 0, "back one from frame 3's drawing");
        st.end_button_drag();
    }

    #[test]
    fn tool_adjust_sizes_and_fades_a_brush() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolInk);
        st.brush.radius = 4.0;
        st.brush.opacity = 0.5;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(8.0 + SIZE_PX_PER_DOUBLING, -(8.0 + 60.0)));
        assert!((st.brush.radius - 8.0).abs() < 1e-3, "{}", st.brush.radius);
        assert!((st.brush.opacity - 0.7).abs() < 1e-3, "{}", st.brush.opacity);
        st.button_drag_to(AT + vec2(-2000.0, 2000.0));
        assert_eq!((st.brush.radius, st.brush.opacity), (MIN_RADIUS, MIN_OPACITY));
        st.end_button_drag();
        assert_eq!(st.brush.radius, MIN_RADIUS, "the new size stays");
    }

    #[test]
    fn a_remapped_pen_moves_what_settings_puts_on_each_way() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolInk);
        st.brush.mode = BrushMode::Ribbon;
        st.brush.radius = 4.0;
        st.brush.opacity = 0.5;
        st.brush.hardness = 0.2;
        {
            let o = st.smoothing_mut().unwrap();
            o.kind = Smoothing::Weighted;
            o.distance_max = 50.0;
            o.distance_min = 50.0;
        }
        st.tool_adjust.set(AdjustTool::Pens, true, AdjustValue::Hardness);
        st.tool_adjust.set(AdjustTool::Pens, false, AdjustValue::Smoothing);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(8.0 + 60.0, -(8.0 + SIZE_PX_PER_DOUBLING)));
        assert!((st.brush.hardness - 0.4).abs() < 1e-3, "{}", st.brush.hardness);
        let o = *st.smoothing().unwrap();
        assert!((o.distance_max - 100.0).abs() < 1e-3, "{}", o.distance_max);
        assert_eq!(o.distance_min, o.distance_max, "the linked fast distance follows");
        assert_eq!((st.brush.radius, st.brush.opacity), (4.0, 0.5), "size and opacity are off the map");
        assert_eq!(st.button_drag_readout().as_deref(), Some("Hardness 40% · Smoothing 100 px"));
        // Esc puts everything back.
        assert!(st.cancel_button_drag());
        assert_eq!(st.brush.hardness, 0.2);
        assert_eq!(st.smoothing().unwrap().distance_max, 50.0);
        st.end_button_drag();
        // Another pen slot reads the same row.
        st.dispatch(crate::input::shortcuts::Action::ToolPencil);
        assert_eq!(st.adjust_row(), Some(AdjustTool::Pens));
    }

    #[test]
    fn a_krita_brush_keeps_its_flow_and_basic_smoothing_its_nothing() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolInk);
        st.brush.mode = BrushMode::Krita;
        st.brush.flow = 0.3;
        st.smoothing_mut().unwrap().kind = Smoothing::Basic;
        let before = st.smoothing().unwrap().distance_max;
        st.tool_adjust.set(AdjustTool::Pens, true, AdjustValue::Smoothing);
        st.tool_adjust.set(AdjustTool::Pens, false, AdjustValue::Flow);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(300.0, -300.0));
        assert_eq!(st.brush.flow, 0.3);
        assert_eq!(st.smoothing().unwrap().distance_max, before);
        assert_eq!(
            st.button_drag_readout().as_deref(),
            Some("Smoothing Basic: no distance · Flow: Krita brush keeps its own")
        );
        st.end_button_drag();
    }

    #[test]
    fn nothing_on_either_way_moves_nothing_and_says_where_to_set_it() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolFill);
        st.brush.fill_gap = 3;
        st.brush.fill_expand = 1;
        st.tool_adjust.set(AdjustTool::Fill, true, AdjustValue::Nothing);
        st.tool_adjust.set(AdjustTool::Fill, false, AdjustValue::Nothing);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(200.0, -200.0));
        assert_eq!((st.brush.fill_gap, st.brush.fill_expand), (3, 1));
        assert_eq!(
            st.button_drag_readout().as_deref(),
            Some("Nothing to adjust (Settings: Tool adjust)")
        );
        st.end_button_drag();
    }

    #[test]
    fn the_bucket_and_the_wand_take_their_extra_values() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolFill);
        st.brush.fill_tolerance = 0;
        st.brush.fill_expand = 0;
        st.tool_adjust.set(AdjustTool::Fill, false, AdjustValue::Tolerance);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(0.0, -(8.0 + 12.0 * 5.0)));
        assert_eq!(st.brush.fill_tolerance, 6);
        assert_eq!(st.brush.fill_expand, 0, "expand is off the map now");
        st.end_button_drag();

        st.dispatch(crate::input::shortcuts::Action::ToolLasso);
        st.sel_shape = SelShape::Wand;
        st.wand.expand = 0;
        st.tool_adjust.set(AdjustTool::MagicSelect, false, AdjustValue::Expand);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(0.0, -(8.0 + 24.0)));
        assert_eq!(st.wand.expand, 2);
        assert!(st.cancel_button_drag());
        assert_eq!(st.wand.expand, 0, "Esc puts it back");
        st.end_button_drag();
    }

    /// The size drag holds a moment on a pinned size, says so, then goes on
    /// past it: a hair over the pin is in reach.
    #[test]
    fn tool_adjust_holds_on_a_pinned_size_then_goes_on_past() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolInk);
        st.toggle_pinned_size(8.0);
        st.brush.radius = 4.0;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(8.0 + SIZE_PX_PER_DOUBLING + 5.0, 0.0));
        assert_eq!(st.brush.radius, 8.0, "held");
        assert!(st.button_drag_readout().unwrap().contains("Size 8.0 (pinned)"));
        st.button_drag_to(AT + vec2(8.0 + SIZE_PX_PER_DOUBLING + SIZE_DETENT_PX + 2.0, 0.0));
        assert!(st.brush.radius > 8.0 && st.brush.radius < 8.1, "{}", st.brush.radius);
        st.end_button_drag();
    }

    #[test]
    fn tool_adjust_steps_the_buckets_gap_and_expand_without_filling() {
        let mut st = AppState::for_test();
        st.dispatch(crate::input::shortcuts::Action::ToolFill);
        st.brush.fill_gap = 0;
        st.brush.fill_expand = 0;
        let cells = st.project.cells.len();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(8.0 + 12.0 * 13.0, -(8.0 + 24.0)));
        assert_eq!((st.brush.fill_gap, st.brush.fill_expand), (14, 2));
        assert_eq!(
            st.button_drag_readout().as_deref(),
            Some("Gap 14 · Expand 2")
        );
        st.end_button_drag();
        assert_eq!(st.project.cells.len(), cells, "nothing was painted");
        assert_eq!(st.history.undo_len(), 0);
    }

    #[test]
    fn the_pie_picks_the_swatch_it_is_let_go_over() {
        let mut st = AppState::for_test();
        st.palette = (0..10u8).map(|i| [i * 20, 0, 0]).collect();
        st.begin_button_drag(ButtonDrag::SwatchPie, AT);
        // Inner ring, pointing right: swatch 2 of 8.
        st.button_drag_to(AT + vec2(50.0, 0.0));
        assert_eq!(st.button_drag.unwrap().pie_hover, Some(2));
        st.end_button_drag();
        assert_eq!(st.brush.color, [40, 0, 0, 255]);

        // Let go in the hole: the colour stays.
        st.begin_button_drag(ButtonDrag::SwatchPie, AT);
        st.button_drag_to(AT + vec2(50.0, 0.0));
        st.button_drag_to(AT + vec2(4.0, 4.0));
        st.end_button_drag();
        assert_eq!(st.brush.color, [40, 0, 0, 255]);
    }

    /// Pressed in a corner, the swatch pie moves in to show whole too.
    #[test]
    fn the_swatch_pie_stays_on_screen() {
        let mut st = AppState::for_test();
        st.palette = vec![[10, 0, 0], [20, 0, 0], [30, 0, 0], [40, 0, 0]];
        st.canvas_rect = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1200.0, 800.0));
        let at = egui::pos2(3.0, 3.0);
        st.begin_button_drag(ButtonDrag::SwatchPie, at);
        let c = st.button_drag.unwrap().ring.centre;
        assert!(c.x >= crate::input::button_drag::PIE_OUTER && c.y >= crate::input::button_drag::PIE_OUTER, "{c:?}");
        st.button_drag_to(at);
        assert_eq!(st.button_drag.unwrap().pie_hover, None);
        // Flicked right: the second of four, as from anywhere.
        st.button_drag_to(at + vec2(50.0, 0.0));
        assert_eq!(st.button_drag.unwrap().pie_hover, Some(1));
    }

    /// With the wheel pinned its set has the inner ring to itself, and the
    /// pinned swatches move out round it.
    #[test]
    fn a_pinned_wheel_s_set_leads_the_pie() {
        let mut st = AppState::for_test();
        st.palette = vec![[10, 10, 10], [20, 20, 20], [30, 30, 30]];
        st.harmony.set_scheme(crate::color::Harmony::Complementary);
        st.set_brush_color([200, 40, 40]);
        st.set_wheel_pinned(true);
        let (colors, cap) = st.pie_colors();
        let set: Vec<[u8; 3]> = st.harmony.members().iter().map(|m| m.to_rgb()).collect();
        assert_eq!(cap, set.len());
        assert_eq!(&colors[..cap], &set[..]);
        assert_eq!(&colors[cap..], &st.palette[..]);

        // A fifth of the way round the inner ring: the second of the five.
        let a = 72f32.to_radians();
        st.begin_button_drag(ButtonDrag::SwatchPie, AT);
        st.button_drag_to(AT + vec2(a.sin(), -a.cos()) * 50.0);
        st.end_button_drag();
        let [r, g, b] = set[1];
        assert_eq!(st.brush.color, [r, g, b, 255]);

        // Out on the outer ring, straight up: the first pinned swatch.
        st.begin_button_drag(ButtonDrag::SwatchPie, AT);
        st.button_drag_to(AT + vec2(0.0, -100.0));
        st.end_button_drag();
        assert_eq!(st.brush.color, [10, 10, 10, 255]);

        st.set_wheel_pinned(false);
        assert_eq!(st.pie_colors().0, st.palette, "unpinned, the swatches alone");
    }

    #[test]
    fn esc_puts_everything_back_and_swallows_the_rest() {
        let mut st = timeline();
        st.begin_button_drag(ButtonDrag::Scrub, AT);
        st.button_drag_to(AT + vec2(60.0, 0.0));
        assert_eq!(st.project.current_frame, 6);
        assert!(st.cancel_button_drag());
        assert_eq!(st.project.current_frame, 0);
        st.button_drag_to(AT + vec2(90.0, 0.0));
        assert_eq!(st.project.current_frame, 0, "the rest of the drag is ignored");
        st.end_button_drag();
        assert!(st.button_drag.is_none());

        st.brush.radius = 4.0;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(300.0, 0.0));
        assert!(st.cancel_button_drag());
        assert_eq!(st.brush.radius, 4.0);
    }

    /// Screen points out from the press to `n` steps of a stepped value.
    fn steps(n: f32) -> f32 {
        8.0 + 12.0 * n
    }

    /// The Lasso drawing rectangles, with pixels 10..30 both ways selected.
    fn selected() -> AppState {
        let mut st = AppState::for_test();
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = SelShape::Rect;
        let path = crate::tools::select_mask::rect_path((10.0, 10.0), (30.0, 30.0));
        let m = SelectionMask::from_path(&path, (0, 0, 200, 200));
        assert!(m.is_some());
        st.set_mask(m, true);
        st
    }

    fn sel_at(st: &AppState, x: i32, y: i32) -> u8 {
        st.sel_mask.as_ref().map_or(0, |m| m.at(x, y))
    }

    #[test]
    fn tool_adjust_grows_and_shrinks_a_selection_as_one_undo_step() {
        let mut st = selected();
        let before = st.sel_mask.clone();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(3.0), 0.0));
        assert_eq!(st.button_drag_readout().as_deref(), Some("Grow 3 px · Feather 0 px"));
        assert_eq!(sel_at(&st, 31, 20), 255, "grown");
        assert_eq!(sel_at(&st, 36, 20), 0);
        // Back past the press: in from the selection as it was, not the grown
        // one.
        st.button_drag_to(AT + vec2(-steps(2.0), 0.0));
        assert_eq!(st.button_drag_readout().as_deref(), Some("Shrink 2 px · Feather 0 px"));
        assert_eq!(sel_at(&st, 11, 20), 0, "shrunk");
        assert_eq!(sel_at(&st, 20, 20), 255);
        st.end_button_drag();
        assert_ne!(st.sel_mask, before);
        st.undo();
        assert_eq!(st.sel_mask, before, "the whole drag is one step");
    }

    #[test]
    fn tool_adjust_feathers_a_selection_going_up_and_not_down() {
        let mut st = selected();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(0.0, steps(4.0)));
        assert_eq!(sel_at(&st, 9, 20), 0, "down feathers nothing");
        st.button_drag_to(AT + vec2(0.0, -steps(4.0)));
        assert_eq!(st.button_drag_readout().as_deref(), Some("Grow 0 px · Feather 4 px"));
        let (out, edge) = (sel_at(&st, 9, 20), sel_at(&st, 10, 20));
        assert!(out > 0 && edge < 255, "soft edge: {out} {edge}");
        st.end_button_drag();
    }

    #[test]
    fn esc_puts_back_a_selection_shrunk_away_and_a_still_press_records_nothing() {
        let mut st = selected();
        let before = st.sel_mask.clone();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(-steps(12.0), 0.0));
        assert!(st.sel_mask.is_none(), "shrunk to nothing");
        assert_eq!(st.button_drag_readout().as_deref(), Some("Shrink 25 px · Feather 0 px"));
        assert!(st.cancel_button_drag());
        assert_eq!(st.sel_mask, before);
        st.end_button_drag();

        // In the dead zone, nothing changes and nothing is recorded: one undo
        // takes off the setup's own selection.
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(5.0, -5.0));
        st.end_button_drag();
        assert_eq!(st.sel_mask, before);
        st.undo();
        assert!(st.sel_mask.is_none());
    }

    #[test]
    fn tool_adjust_with_nothing_selected_says_so() {
        let mut st = selected();
        st.set_mask(None, false);
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(3.0), -steps(3.0)));
        assert!(st.sel_mask.is_none());
        assert_eq!(st.button_drag_readout().as_deref(), Some("No selection"));
        st.end_button_drag();
    }

    #[test]
    fn tool_adjust_tunes_the_magic_select_before_its_click() {
        let mut st = AppState::for_test();
        st.set_tool(ActiveTool::Lasso);
        st.sel_shape = SelShape::Wand;
        st.wand.tolerance = 24;
        st.wand.gap = 0;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(2.0), -steps(1.0)));
        assert_eq!(st.wand.tolerance, wand::step_tolerance(24, 2));
        assert_eq!(st.wand.gap, step_gap(0, 1));
        assert_ne!((st.wand.tolerance, st.wand.gap), (24, 0));
        let text = format!("Tolerance {} · Gap {}", st.wand.tolerance, st.wand.gap);
        assert_eq!(st.button_drag_readout(), Some(text));
        assert!(st.cancel_button_drag());
        assert_eq!((st.wand.tolerance, st.wand.gap), (24, 0));
        assert!(st.sel_mask.is_none(), "it picks nothing");
    }

    /// How long each step of a selection tool adjust takes on a big
    /// ellipse: grow, shrink and feather, outline included.
    /// `cargo test --release perf_selection_adjust -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn perf_selection_adjust() {
        for (w, h) in [(1920, 1080), (3840, 2160)] {
            let mut st = AppState::for_test();
            st.set_tool(ActiveTool::Lasso);
            st.sel_shape = SelShape::Ellipse;
            let (a, b) = ((w as f32 * 0.05, h as f32 * 0.05), (w as f32 * 0.95, h as f32 * 0.95));
            let path = crate::tools::select_mask::ellipse_path(a, b);
            st.set_mask(SelectionMask::from_path(&path, (0, 0, w, h)), true);
            st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
            for (name, to) in [
                ("grow 1", vec2(steps(1.0), 0.0)),
                ("grow 4", vec2(steps(4.0), 0.0)),
                ("grow 20", vec2(steps(11.0), 0.0)),
                ("shrink 4", vec2(-steps(4.0), 0.0)),
                ("feather 4", vec2(0.0, -steps(4.0))),
                ("grow 4 feather 4", vec2(steps(4.0), -steps(4.0))),
            ] {
                let t = std::time::Instant::now();
                st.button_drag_to(AT + to);
                println!("{w}x{h} {name}: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            }
            st.end_button_drag();
            // The parts of a step on their own.
            let m = st.sel_mask.clone().unwrap();
            let t = std::time::Instant::now();
            let g = m.grow(4).unwrap();
            println!("  grow alone: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            let _ = m.feather(4);
            println!("  feather alone: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
            let t = std::time::Instant::now();
            let _ = g.contours();
            println!("  outline: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
        }
    }

    /// The Perspective tool with one fresh guide of `kind`, active.
    fn guide(kind: GridKind) -> AppState {
        let mut st = AppState::for_test();
        st.set_tool(ActiveTool::Perspective);
        st.perspective.grids = vec![PerspectiveGrid::fresh(kind)];
        st.perspective.active = 0;
        st
    }

    #[test]
    fn tool_adjust_sets_a_guides_lines_and_opacity() {
        let mut st = guide(GridKind::Flat);
        let g0 = st.perspective.grids[0].clone();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        // Down fades it.
        st.button_drag_to(AT + vec2(steps(3.0), 8.0 + 60.0));
        let g = &st.perspective.grids[0];
        assert_eq!((g.cols, g.rows), (g0.cols + 3, g0.rows + 3));
        assert!((g.opacity - (g0.opacity - 0.2)).abs() < 1e-4, "{}", g.opacity);
        let text = format!("Columns {} · Rows {} · Opacity {:.0}%", g.cols, g.rows, g.opacity * 100.0);
        assert_eq!(st.button_drag_readout(), Some(text));
        st.end_button_drag();
        // Undo puts back the opacity, as for a handle drag; the line counts
        // stay, as the panel's do.
        st.undo();
        let g = &st.perspective.grids[0];
        assert_eq!(g.opacity, g0.opacity);
        assert_eq!(g.rows, g0.rows + 3);
    }

    #[test]
    fn tool_adjust_steps_each_guides_own_count() {
        let mut st = guide(GridKind::Point);
        let rays = st.perspective.grids[0].fan_rays;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(2.0), 0.0));
        assert_eq!(st.perspective.grids[0].fan_rays, rays + 2 * RAYS_PER_STEP as u32);
        st.end_button_drag();

        let mut st = guide(GridKind::Ruler);
        st.perspective.grids[0].divisions = 1;
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(-steps(5.0), 0.0));
        assert_eq!(st.perspective.grids[0].divisions, 0, "down to none, no further");
        assert!(st.button_drag_readout().unwrap().starts_with("Divisions 0 · "));
        st.end_button_drag();
    }

    #[test]
    fn tool_adjust_leaves_a_locked_guide_alone_and_esc_puts_one_back() {
        let mut st = guide(GridKind::Flat);
        st.perspective.grids[0].locked = true;
        let g0 = st.perspective.grids[0].clone();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(3.0), -100.0));
        assert_eq!(st.perspective.grids[0], g0);
        assert_eq!(st.button_drag_readout().as_deref(), Some("Guide locked"));
        st.end_button_drag();

        st.perspective.grids[0].locked = false;
        let g0 = st.perspective.grids[0].clone();
        st.begin_button_drag(ButtonDrag::ToolAdjust, AT);
        st.button_drag_to(AT + vec2(steps(3.0), -100.0));
        assert_ne!(st.perspective.grids[0], g0);
        assert!(st.cancel_button_drag());
        assert_eq!(st.perspective.grids[0], g0);
    }
}
