# `src/ui/color_mix.rs` — the Color mix panel

> **Source:** [src/ui/color_mix.rs](../../../src/ui/color_mix.rs) · **Module:** `crate::ui::color_mix` · **Size:** 295 lines · Line links as of commit `ce06659`

## What this file is for

A floating panel with a colour at each of four corners and a **grid of the colours between them**, like Clip
Studio's Intermediate Color palette. You put two to four colours you already like in the corners, then paint with
the ones in between: shadow ramps, skin tones, a light fading into a dark.

Only the drawing and the clicks are here. The corners, the grid's size and the mixing itself are
[`ColorMix`](../color.md#struct-colormix) in color.rs, which knows nothing about the UI.

**The brush colour is all that joins the panel to the wheel.** A corner click copies the brush's colour into the
corner; a press on the grid calls `AppState::set_brush_color`. The wheel already notices when the brush changed
somewhere else and follows it (or, pinned, leaves its set alone), so neither panel knows the other exists.

```
┌──────────────────────────────┐
│ [TL]   hsl(332, 8%, 68%) [TR]│  the colour under the pen, or the brush's
│ ┌──────────────────────────┐ │
│ │  cols × rows cells       │ │  press or drag = paint with that cell
│ └──────────────────────────┘ │
│ [BL]      12 × 10        [BR]│  columns and rows, 2 to 40 each
└──────────────────────────────┘
```

## How it connects

- **Used by:** [ui/shell.rs](shell.md) (`panel_content` draws it, `beside_brush` says where it first opens).
- **Opened from:** the grid button in [ui/color_wheel.rs](color_wheel.md), and the Panels menu.
- **Uses:** [color.rs](../color.md) (`ColorMix`, `fmt_rgb`), [app.rs](../app.md) (`AppState::color_mix`,
  `set_brush_color`).

## Rust concepts in this file

**An array of `&mut` borrows.** The two number fields are drawn by one loop over
`[(&mut state.color_mix.cols, …), (&mut state.color_mix.rows, …)]`. Rust allows two `&mut` at once here because
they point at different fields of the struct; two to the same field would not compile.
More: [Ownership and borrowing](../../rust-primer.md#ownership-and-borrowing)

**An "out" parameter.** `grid_cells(…, picked: &mut Option<[u8; 3]>)` writes the picked colour into the caller's
variable, since its return value already says something else (the colour under the pen).

## Types

### `const WELL`
[src/ui/color_mix.rs:16](../../../src/ui/color_mix.rs#L16)

```rust
const WELL: Vec2 = vec2(30.0, 24.0);
```

A corner's colour button.

### `const GAP`
[src/ui/color_mix.rs:18](../../../src/ui/color_mix.rs#L18)

```rust
const GAP: f32 = 6.0;
```

Between the grid and the corners over and under it.

### `const COUNT_W`
[src/ui/color_mix.rs:20](../../../src/ui/color_mix.rs#L20)

```rust
const COUNT_W: f32 = 34.0;
```

A field for the columns or the rows.

### `const MIN_GRID`
[src/ui/color_mix.rs:22](../../../src/ui/color_mix.rs#L22)

```rust
const MIN_GRID: Vec2 = vec2(150.0, 80.0);
```

The grid is never drawn smaller than this; a panel pulled in further stops.

### `const OPEN_W`
[src/ui/color_mix.rs:25](../../../src/ui/color_mix.rs#L25)

```rust
pub const OPEN_W: f32 = 220.0;
```

The panel's opening size, inside its frame.

### `const OPEN_H`
[src/ui/color_mix.rs:26](../../../src/ui/color_mix.rs#L26)

```rust
pub const OPEN_H: f32 = 250.0;
```

The panel's opening height inside its frame. Its width is `OPEN_W`.

### `const CORNERS`
[src/ui/color_mix.rs:28](../../../src/ui/color_mix.rs#L28)

```rust
const CORNERS: [&str; 4] = ["Top left", "Top right", "Bottom left", "Bottom right"];
```

What each corner is called in its hover text, in the order `ColorMix::corners` keeps them.

## Free functions

### `color_mix_panel`
[src/ui/color_mix.rs:32](../../../src/ui/color_mix.rs#L32)

```rust
pub fn color_mix_panel(state: &mut AppState, ui: &mut Ui, spare: f32)
```

The panel's body. `spare` is height to leave unused at the bottom, for egui's title bar (see `shell::title_shortfall`).

### `grid_cells`
[src/ui/color_mix.rs:87](../../../src/ui/color_mix.rs#L87)

```rust
fn grid_cells(state: &mut AppState, ui: &mut Ui, rect: Rect, brush: [u8; 3], picked: &mut Option<[u8; 3]>) -> Option<[u8; 3]>
```

Paint the grid in `rect` and take a press or drag on it, which picks the cell under the pen, or the nearest once the drag has left the grid. Returns the colour under the pen, if it is over the grid.

### `corner`
[src/ui/color_mix.rs:132](../../../src/ui/color_mix.rs#L132)

```rust
fn corner(state: &mut AppState, ui: &mut Ui, i: usize, row: Rect, brush: [u8; 3])
```

Corner `i`'s button, at its end of `row`: a click gives it the brush's colour, and a right-click puts back the one it had.

## Tests

### `mod tests`

Run with `cargo test ui::color_mix::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`a_press_paints_with_the_cell_under_it_and_a_drag_goes_on`](../../../src/ui/color_mix.rs#L208) | A click paints with the cell under it; a drag with each it crosses, and past the grid's edge with the nearest. The corners never change. |
| [`a_corner_takes_the_brush_colour_and_gives_it_back`](../../../src/ui/color_mix.rs#L230) | A click puts the brush's colour in a corner, a right-click what it held before, and neither touches the brush. |
| [`only_the_primary_button_picks`](../../../src/ui/color_mix.rs#L245) | A right press on the grid is no pick. |
| [`the_grid_has_the_columns_and_rows_set`](../../../src/ui/color_mix.rs#L254) | As many cells are painted as set, filling the grid edge to edge. |
| [`the_wheel_follows_a_pick_unless_pinned`](../../../src/ui/color_mix.rs#L274) | Picking from the grid moves an unpinned wheel with it, and leaves a pinned one's set alone. |

**Test helpers** (used only by the tests above):

- [`run`](../../../src/ui/color_mix.rs#L168) — Run.
- [`button`](../../../src/ui/color_mix.rs#L177) — Button.
- [`click`](../../../src/ui/color_mix.rs#L181) — Click.
- [`setup`](../../../src/ui/color_mix.rs#L187) — Setup.
- [`rgb`](../../../src/ui/color_mix.rs#L194) — Rgb.
- [`cell`](../../../src/ui/color_mix.rs#L200) — The middle of a cell of the default 12 × 10 grid.

**Test-only types and constants:** [`SCREEN`](../../../src/ui/color_mix.rs#L164), [`GRID`](../../../src/ui/color_mix.rs#L166)
