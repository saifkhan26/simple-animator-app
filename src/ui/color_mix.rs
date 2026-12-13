//! The Color mix panel: a colour at each corner and a grid of the colours
//! between them, to paint with the ones in between.
//!
//! It goes with the wheel in the Brush panel, and the brush colour is all
//! that joins the two: a corner takes the colour in the brush, a cell gives
//! the brush its own, and the wheel follows the brush as it always does.

use egui::epaint::Mesh;
use egui::{pos2, vec2, Align2, Color32, Pos2, Rect, Sense, Shape, Stroke, TextStyle, TextWrapMode, Ui, Vec2};

use crate::app::AppState;
use crate::color::{fmt_rgb, MIX_CELLS};
use crate::ui::theme;

/// A corner's colour button.
const WELL: Vec2 = vec2(30.0, 24.0);
/// Between the grid and the corners over and under it.
const GAP: f32 = 6.0;
/// A field for the columns or the rows.
const COUNT_W: f32 = 34.0;
/// The grid is never drawn smaller than this; a panel pulled in further stops.
const MIN_GRID: Vec2 = vec2(150.0, 80.0);

/// The panel's opening size, inside its frame.
pub const OPEN_W: f32 = 220.0;
pub const OPEN_H: f32 = 250.0;

const CORNERS: [&str; 4] = ["Top left", "Top right", "Bottom left", "Bottom right"];

/// The panel's body. `spare` is height to leave unused at the bottom, for
/// egui's title bar (see `shell::title_shortfall`).
pub fn color_mix_panel(state: &mut AppState, ui: &mut Ui, spare: f32) {
    let brush = {
        let c = state.brush.color;
        [c[0], c[1], c[2]]
    };
    // The grid takes whatever the panel has beyond the two rows of corners,
    // so a bigger panel has bigger cells, and the count stays as set.
    // Floored, so it can't creep.
    let rows_h = 2.0 * (WELL.y + GAP);
    let size = vec2(
        ui.available_width().floor().max(MIN_GRID.x),
        (ui.available_height() - spare).floor().max(MIN_GRID.y + rows_h),
    );
    let (body, _) = ui.allocate_exact_size(size, Sense::hover());
    let grid = Rect::from_min_max(
        body.min + vec2(0.0, WELL.y + GAP),
        body.max - vec2(0.0, WELL.y + GAP),
    );
    let top = Rect::from_min_size(body.min, vec2(body.width(), WELL.y));
    let bottom = Rect::from_min_max(pos2(body.left(), body.bottom() - WELL.y), body.max);

    let mut picked = None;
    let under = grid_cells(state, ui, grid, brush, &mut picked);
    for i in 0..4 {
        corner(state, ui, i, if i < 2 { top } else { bottom }, brush);
    }

    // Between the top corners, the colour under the pen, or the brush's.
    let room = top.width() - 2.0 * (WELL.x + GAP);
    let text = egui::WidgetText::from(egui::RichText::new(fmt_rgb(under.unwrap_or(brush))).color(theme::text_muted()));
    let galley = text.into_galley(ui, Some(TextWrapMode::Truncate), room, TextStyle::Small);
    let at = Align2::CENTER_CENTER.align_size_within_rect(galley.size(), top).min;
    ui.painter().galley(at, galley, theme::text_muted());

    // Between the bottom ones, how many columns and rows.
    let mid = bottom.center();
    let field = |dx: f32| Rect::from_center_size(mid + vec2(dx, 0.0), vec2(COUNT_W, 22.0));
    let dx = COUNT_W / 2.0 + 8.0;
    for (n, dx, tip) in [
        (&mut state.color_mix.cols, -dx, "Columns: how many steps from left to right"),
        (&mut state.color_mix.rows, dx, "Rows: how many steps from top to bottom"),
    ] {
        ui.put(field(dx), egui::DragValue::new(n).range(MIX_CELLS).speed(0.1)).on_hover_text(tip);
    }
    let font = TextStyle::Body.resolve(ui.style());
    ui.painter().text(mid, Align2::CENTER_CENTER, "×", font, theme::text_muted());

    if let Some(rgb) = picked {
        state.set_brush_color(rgb);
    }
}

/// Paint the grid in `rect` and take a press or drag on it, which picks the
/// cell under the pen, or the nearest once the drag has left the grid.
/// Returns the colour under the pen, if it is over the grid.
fn grid_cells(state: &mut AppState, ui: &mut Ui, rect: Rect, brush: [u8; 3], picked: &mut Option<[u8; 3]>) -> Option<[u8; 3]> {
    let resp = ui.interact(rect, ui.id().with("mix_grid"), Sense::click_and_drag());
    let mix = &mut state.color_mix;
    let (cols, rows) = (mix.cols, mix.rows);
    let cell_at = |p: Pos2| {
        let of = |t: f32, n: usize| ((t * n as f32).max(0.0) as usize).min(n - 1);
        (of((p.x - rect.left()) / rect.width(), cols), of((p.y - rect.top()) / rect.height(), rows))
    };
    let pressed = resp.is_pointer_button_down_on() && ui.input(|i| i.pointer.primary_down());
    let mut under = resp.hover_pos().map(cell_at);
    let mut brush = brush;
    if let Some(p) = resp.interact_pointer_pos().filter(|_| pressed || resp.clicked()) {
        let (c, r) = cell_at(p);
        brush = mix.pick(c, r);
        *picked = Some(brush);
        under = Some((c, r));
    }

    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect.expand(1.0));
        // Edges on whole pixels, or a row of cells would blur into the next.
        let x = |c: usize| painter.round_to_pixel(rect.left() + rect.width() * c as f32 / cols as f32);
        let y = |r: usize| painter.round_to_pixel(rect.top() + rect.height() * r as f32 / rows as f32);
        let cell = |c: usize, r: usize| Rect::from_min_max(pos2(x(c), y(r)), pos2(x(c + 1), y(r + 1)));
        let mut mesh = Mesh::default();
        for r in 0..rows {
            for c in 0..cols {
                let [red, green, blue] = mix.at(c, r);
                mesh.add_colored_rect(cell(c, r), Color32::from_rgb(red, green, blue));
            }
        }
        painter.add(Shape::mesh(mesh));
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme::stroke_thin()));
        // Black and white, so one of them shows on any colour.
        if let Some((c, r)) = mix.lit(brush) {
            let cell = cell(c, r);
            painter.rect_stroke(cell.shrink(0.5), 0.0, Stroke::new(1.0, Color32::BLACK));
            painter.rect_stroke(cell.shrink(1.5), 0.0, Stroke::new(1.0, Color32::WHITE));
        }
    }
    under.map(|(c, r)| mix.at(c, r))
}

/// Corner `i`'s button, at its end of `row`: a click gives it the brush's
/// colour, and a right-click puts back the one it had.
fn corner(state: &mut AppState, ui: &mut Ui, i: usize, row: Rect, brush: [u8; 3]) {
    let x = if i % 2 == 0 { row.left() } else { row.right() - WELL.x };
    let rect = Rect::from_min_size(pos2(x, row.top()), WELL);
    // Drags too, though they do nothing: near the panel's top edge, a near
    // miss on a widget that only clicks drags the panel instead.
    let resp = ui.interact(rect, ui.id().with(("mix_corner", i)), Sense::click_and_drag());
    if resp.clicked() {
        state.color_mix.set_corner(i, brush);
    } else if resp.secondary_clicked() {
        state.color_mix.restore_corner(i);
    }
    let rgb = state.color_mix.corners[i];
    let stroke = if resp.hovered() {
        Stroke::new(1.5, theme::accent())
    } else {
        Stroke::new(1.0, theme::stroke_thin())
    };
    ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
    ui.painter().rect_stroke(rect, 3.0, stroke);
    let back = if state.color_mix.can_restore(i) {
        "\nRight-click: put back the colour it had"
    } else {
        ""
    };
    resp.on_hover_text(format!("{}: {}\nClick: take the brush's colour{back}", CORNERS[i], fmt_rgb(rgb)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::PointerButton;

    const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(OPEN_W, OPEN_H));
    /// The grid in a body the size of the screen.
    const GRID: Rect = Rect::from_min_max(pos2(0.0, 30.0), pos2(OPEN_W, OPEN_H - 30.0));

    fn run(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> egui::FullOutput {
        let raw = egui::RawInput { screen_rect: Some(SCREEN), events, ..Default::default() };
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default()
                .frame(egui::Frame::none())
                .show(ctx, |ui| color_mix_panel(state, ui, 0.0));
        })
    }

    fn button(pos: Pos2, button: PointerButton, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }
    }

    fn click(ctx: &egui::Context, state: &mut AppState, at: Pos2, with: PointerButton) {
        run(ctx, state, vec![egui::Event::PointerMoved(at)]);
        run(ctx, state, vec![button(at, with, true)]);
        run(ctx, state, vec![button(at, with, false)]);
    }

    fn setup() -> (egui::Context, AppState) {
        let ctx = egui::Context::default();
        let mut state = AppState::for_test();
        run(&ctx, &mut state, vec![]);
        (ctx, state)
    }

    fn rgb(state: &AppState) -> [u8; 3] {
        let c = state.brush.color;
        [c[0], c[1], c[2]]
    }

    /// The middle of a cell of the default 12 × 10 grid.
    fn cell(c: usize, r: usize) -> Pos2 {
        let step = GRID.size() / vec2(12.0, 10.0);
        GRID.min + vec2((c as f32 + 0.5) * step.x, (r as f32 + 0.5) * step.y)
    }

    /// A click paints with the cell under it; a drag with each it crosses,
    /// and past the grid's edge with the nearest. The corners never change.
    #[test]
    fn a_press_paints_with_the_cell_under_it_and_a_drag_goes_on() {
        let (ctx, mut state) = setup();
        let corners = state.color_mix.corners;
        click(&ctx, &mut state, cell(4, 7), PointerButton::Primary);
        assert_eq!(rgb(&state), state.color_mix.at(4, 7));
        assert_eq!(state.color_mix.lit(rgb(&state)), Some((4, 7)));
        assert_eq!(state.brush_of(state.tool).color, state.brush.color, "kept for the next tool switch");

        run(&ctx, &mut state, vec![button(cell(4, 7), PointerButton::Primary, true)]);
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(cell(9, 2))]);
        assert_eq!(rgb(&state), state.color_mix.at(9, 2));
        // Out through the bottom right corner's button.
        let out = pos2(OPEN_W - 5.0, OPEN_H - 5.0);
        run(&ctx, &mut state, vec![egui::Event::PointerMoved(out)]);
        run(&ctx, &mut state, vec![button(out, PointerButton::Primary, false)]);
        assert_eq!(rgb(&state), corners[3]);
        assert_eq!(state.color_mix.corners, corners);
    }

    /// A click puts the brush's colour in a corner, a right-click what it
    /// held before, and neither touches the brush.
    #[test]
    fn a_corner_takes_the_brush_colour_and_gives_it_back() {
        let (ctx, mut state) = setup();
        let was = state.color_mix.corners;
        state.set_brush_color([200, 40, 90]);
        for (i, at) in [(1, pos2(OPEN_W - 10.0, 10.0)), (2, pos2(10.0, OPEN_H - 10.0))] {
            click(&ctx, &mut state, at, PointerButton::Primary);
            assert_eq!(state.color_mix.corners[i], [200, 40, 90]);
            click(&ctx, &mut state, at, PointerButton::Secondary);
            assert_eq!(state.color_mix.corners, was);
        }
        assert_eq!(rgb(&state), [200, 40, 90]);
    }

    /// A right press on the grid is no pick.
    #[test]
    fn only_the_primary_button_picks() {
        let (ctx, mut state) = setup();
        state.set_brush_color([200, 40, 90]);
        click(&ctx, &mut state, cell(4, 7), PointerButton::Secondary);
        assert_eq!(rgb(&state), [200, 40, 90]);
    }

    /// As many cells are painted as set, filling the grid edge to edge.
    #[test]
    fn the_grid_has_the_columns_and_rows_set() {
        let (ctx, mut state) = setup();
        for (cols, rows) in [(2, 2), (7, 3), (40, 40)] {
            (state.color_mix.cols, state.color_mix.rows) = (cols, rows);
            let out = run(&ctx, &mut state, vec![]);
            let bounds = out
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    Shape::Mesh(m) if m.vertices.len() == 4 * cols * rows => Some(m.calc_bounds()),
                    _ => None,
                })
                .expect("a cell each");
            assert_eq!(bounds, GRID);
        }
    }

    /// Picking from the grid moves an unpinned wheel with it, and leaves a
    /// pinned one's set alone.
    #[test]
    fn the_wheel_follows_a_pick_unless_pinned() {
        use crate::ui::color_wheel::color_panel;
        let (ctx, mut state) = setup();
        let wheel = |state: &mut AppState| {
            let ctx = egui::Context::default();
            let _ = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| color_panel(state, ui));
            });
        };
        click(&ctx, &mut state, cell(8, 3), PointerButton::Primary);
        wheel(&mut state);
        assert_eq!(state.harmony.active_rgb(), rgb(&state));

        state.set_wheel_pinned(true);
        let base = state.harmony.base;
        click(&ctx, &mut state, cell(2, 6), PointerButton::Primary);
        wheel(&mut state);
        assert_eq!(state.harmony.base, base);
        assert_eq!(rgb(&state), state.color_mix.at(2, 6), "the brush keeps the cell's colour");
    }
}
