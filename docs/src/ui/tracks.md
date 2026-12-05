# `src/ui/tracks.rs` — the timeline's layer tracks

> **Source:** [src/ui/tracks.rs](../../../src/ui/tracks.rs) · **Module:** `crate::ui::tracks` · **Size:** 2281 lines · Line links as of commit `044619c`

## What this file is for

Draws and handles the **Timeline panel's tracks**: a frame ruler on top, one row per layer, and every drawing
shown as a **bar** from its key to the next key. The bars are where timing is edited:

- click a bar to select it (Shift for a rectangle of bars, Ctrl to toggle);
- drag a bar's body to **move** it (Ctrl at release to copy) — onto other frames or layers, with the "magnetic"
  rules of `Project::move_blocks` (nothing overwritten);
- drag a bar's **right edge** to change how long that drawing holds;
- right-click for a context menu (clear, close gap, timing "on N"…);
- the ruler: scrub, drag camera keys, see the loop range and the playhead;
- the mouse wheel zooms frames, pans, or scrubs (per the wheel map in Settings).

```text
       0    1    2    3    4    5    6    7     ← ruler (playhead pill)
Ink   [  A     ][  B     ][  C          ]       ← bars: drawing A holds 2 frames, …
Color [  X                    ][  Y     ]
```

While dragging, the result is **previewed** (a retime is run on a copy of the layer) and a label beside the pointer
says what letting go will do.

## How it connects

- **Used by:** [ui/shell.rs](shell.md) (the Timeline panel calls `show`), [app.rs](../app.md) (`AppState::track_sel`,
  `track_drag`, `track_scroll`, `track_frame_w` hold the state).
- **Uses:** [doc/project.rs](../doc/project.md) (`Block`, `blocks`, `move_blocks`, `retime_block`, `layer_retime`,
  `set_timing`, `clear_blocks`, `close_blocks`), [ui/theme.rs](theme.md), [input/shortcuts.rs](../input/shortcuts.md)
  (wheel map).

## Rust concepts in this file

**A geometry helper struct with borrowed slices.** `Geo<'a>` bundles the frame's screen mapping and borrows
`rows: &'a [usize]` from the caller, so converting between frames/layers and screen positions doesn't copy
anything. More: [Lifetimes](../../rust-primer.md#lifetimes)

**Enums describing "what would happen".** `Target::Body { dl, df, moved, ok }` / `Target::Edge { … }` are computed
every frame of a drag and used both for the preview and the actual edit on release.

## Types

### `const DEFAULT_FRAME_W`
[src/ui/tracks.rs:27](../../../src/ui/tracks.rs#L27)

```rust
pub const DEFAULT_FRAME_W: f32 = 16.0;
```

Frame column width for a fresh install.

### `const MIN_FRAME_W`
[src/ui/tracks.rs:28](../../../src/ui/tracks.rs#L28)

```rust
const MIN_FRAME_W: f32 = 6.0;
```

Narrowest frame column (zoomed out).

### `const MAX_FRAME_W`
[src/ui/tracks.rs:29](../../../src/ui/tracks.rs#L29)

```rust
const MAX_FRAME_W: f32 = 48.0;
```

Widest frame column (zoomed in).

### `const ROW_H`
[src/ui/tracks.rs:30](../../../src/ui/tracks.rs#L30)

```rust
const ROW_H: f32 = 24.0;
```

Height of one layer row.

### `const RULER_H`
[src/ui/tracks.rs:31](../../../src/ui/tracks.rs#L31)

```rust
const RULER_H: f32 = 20.0;
```

Height of the frame ruler.

### `const HEADER_W`
[src/ui/tracks.rs:32](../../../src/ui/tracks.rs#L32)

```rust
const HEADER_W: f32 = 132.0;
```

Width of the layer-name column.

### `const BAR_INSET`
[src/ui/tracks.rs:34](../../../src/ui/tracks.rs#L34)

```rust
const BAR_INSET: f32 = 5.0;
```

Space between a bar and the top and bottom of its row.

### `const EDGE_GRAB`
[src/ui/tracks.rs:36](../../../src/ui/tracks.rs#L36)

```rust
const EDGE_GRAB: f32 = 5.0;
```

Width of the grab zone at a bar's right end, in points.

### `const AUTOSCROLL_ZONE`
[src/ui/tracks.rs:38](../../../src/ui/tracks.rs#L38)

```rust
const AUTOSCROLL_ZONE: f32 = 20.0;
```

How close to an edge a drag gets before the tracks scroll that way.

### `const FOLLOW_MARGIN`
[src/ui/tracks.rs:40](../../../src/ui/tracks.rs#L40)

```rust
const FOLLOW_MARGIN: f32 = 3.0;
```

Frames kept between the playhead and the edge when following it.

### `const END_SLACK`
[src/ui/tracks.rs:43](../../../src/ui/tracks.rs#L43)

```rust
const END_SLACK: f32 = 4.0;
```

Frames of room past the end, so the last drawing's edge can be dragged out beyond it.

### `const PREVIEW_BLANK`
[src/ui/tracks.rs:45](../../../src/ui/tracks.rs#L45)

```rust
const PREVIEW_BLANK: CellId = CellId::MAX;
```

Stand-in id for the blank cell a previewed retime would allocate.

### `const HOVER_DELAY`
[src/ui/tracks.rs:47](../../../src/ui/tracks.rs#L47)

```rust
const HOVER_DELAY: f32 = 0.5;
```

How long the pointer rests on a bar before its details show, in seconds.

### `const HEADER_RECT_KEY`
[src/ui/tracks.rs:49](../../../src/ui/tracks.rs#L49)

```rust
const HEADER_RECT_KEY: &str = "tracks_header_rect";
```

Where `show` leaves this frame's header rect for the wheel scrubber.

### `const WELL_ROUNDING`
[src/ui/tracks.rs:54](../../../src/ui/tracks.rs#L54)

```rust
const WELL_ROUNDING: f32 = 6.0;
```

Corner rounding of the tracks well.

### `const BAR_ROUNDING`
[src/ui/tracks.rs:55](../../../src/ui/tracks.rs#L55)

```rust
const BAR_ROUNDING: f32 = 4.0;
```

Corner rounding of drawing bars.

### `const THUMB`
[src/ui/tracks.rs:57](../../../src/ui/tracks.rs#L57)

```rust
const THUMB: f32 = 4.0;
```

Thickness of the scroll thumbs along the bottom and right edges.

### `enum TrackDrag`
[src/ui/tracks.rs:66](../../../src/ui/tracks.rs#L66)

A drag in progress in the tracks (kept in `AppState::track_drag`).

| Variant | Meaning |
|---|---|
| `Body { grab: (usize, usize) }` | Moving the selection — or copying it, if Ctrl is down at release — picked up at this (layer, frame). |
| `Edge { block: Block }` | Stretching one drawing's hold by its right edge. |

### `struct Geo`
[src/ui/tracks.rs:83](../../../src/ui/tracks.rs#L83)

Screen mapping for this frame.

| Field | Type | Meaning |
|---|---|---|
| `tracks` | `Rect` | The tracks area on screen. |
| `fw` | `f32` | Frame column width in points. |
| `scroll` | `egui::Vec2` | Scroll offset. |
| `n_layers` | `usize` | Number of layers. |
| `frame_count` | `usize` | Timeline length. |
| `rows` | `&'a [usize]` | The layers that get a row, top first, as the Layers panel lists them: a folded group's layers have none. |
| `row_of` | `&'a [usize]` | Each layer's row: its own, or for a folded group's layer, the group's. |

### `struct Hit`
[src/ui/tracks.rs:153](../../../src/ui/tracks.rs#L153)

What the pointer is over in the tracks.

| Field | Type | Meaning |
|---|---|---|
| `layer` | `usize` | Layer under the pointer. |
| `frame` | `usize` | Frame under the pointer. |
| `block` | `Option<Block>` | The drawing (bar) under it, if any. |
| `edge` | `bool` | On the grab zone at the block's right end. |

### `enum Target`
[src/ui/tracks.rs:209](../../../src/ui/tracks.rs#L209)

What releasing the current drag would do.

| Variant | Meaning |
|---|---|
| `Body { dl, df, moved, ok }` | Move (or copy) the selection by `dl` layers and `df` frames; `moved` lists where they'd land, `ok` whether allowed. |
| `Edge { block: Block, old_len: usize, new_len: usize, }` | Retime `block` from `old_len` to `new_len` frames. |

### `const KEY_GRAB_H`
[src/ui/tracks.rs:667](../../../src/ui/tracks.rs#L667)

```rust
const KEY_GRAB_H: f32 = 8.0;
```

Height of the strip along the ruler's bottom edge where a camera key's dot is picked up, in points. The dots sit 3 up from the edge.

### `struct BarPaint`
[src/ui/tracks.rs:1050](../../../src/ui/tracks.rs#L1050)

One bar ready to paint.

| Field | Type | Meaning |
|---|---|---|
| `layer` | `usize` | Its layer. |
| `start` | `usize` | First frame. |
| `end` | `usize` | One past the last frame. |
| `cell` | `CellId` | The drawing. |
| `preview` | `bool` | Drawn from a previewed retime rather than the real sheet. |

### `const PICK_THUMB`
[src/ui/tracks.rs:1669](../../../src/ui/tracks.rs#L1669)

```rust
const PICK_THUMB: f32 = 64.0;
```

Displayed size of a thumbnail's longer side in the Drawing picker.

### `const PICK_COLUMNS`
[src/ui/tracks.rs:1672](../../../src/ui/tracks.rs#L1672)

```rust
const PICK_COLUMNS: usize = 4;
```

Thumbnails to a row in the Drawing picker.

## Free functions

### `active_tint`
[src/ui/tracks.rs:60](../../../src/ui/tracks.rs#L60)

```rust
fn active_tint() -> Color32
```

The active layer's row, lifted just enough to find.

### `header_rect`
[src/ui/tracks.rs:76](../../../src/ui/tracks.rs#L76)

```rust
pub fn header_rect(ctx: &egui::Context) -> Option<Rect>
```

This frame's header column, if the tracks drew one. The wheel scrolls the rows there instead of scrubbing.

## `impl Geo<'_>`

### `Geo::x`
[src/ui/tracks.rs:97](../../../src/ui/tracks.rs#L97)

```rust
fn x(&self, frame: f32) -> f32
```

Screen x of frame position `frame`.

### `Geo::frame_at`
[src/ui/tracks.rs:102](../../../src/ui/tracks.rs#L102)

```rust
fn frame_at(&self, x: f32) -> isize
```

Frame under screen `x`, unclamped.

### `Geo::frame_on_sheet`
[src/ui/tracks.rs:107](../../../src/ui/tracks.rs#L107)

```rust
fn frame_on_sheet(&self, x: f32) -> usize
```

Frame under screen `x`, clamped onto the timeline.

### `Geo::boundary_at`
[src/ui/tracks.rs:112](../../../src/ui/tracks.rs#L112)

```rust
fn boundary_at(&self, x: f32) -> isize
```

Frame boundary nearest screen `x`.

### `Geo::row_y`
[src/ui/tracks.rs:118](../../../src/ui/tracks.rs#L118)

```rust
fn row_y(&self, layer: usize) -> f32
```

Top of layer `layer`'s row. The top layer is drawn first, matching the Layers panel.

### `Geo::row`
[src/ui/tracks.rs:124](../../../src/ui/tracks.rs#L124)

```rust
fn row(&self, layer: usize) -> Rect
```

The screen rectangle of a layer's row.

### `Geo::layer_at`
[src/ui/tracks.rs:130](../../../src/ui/tracks.rs#L130)

```rust
fn layer_at(&self, y: f32) -> Option<usize>
```

Layer under screen `y`, or `None` off the rows.

### `Geo::layer_on_sheet`
[src/ui/tracks.rs:136](../../../src/ui/tracks.rs#L136)

```rust
fn layer_on_sheet(&self, y: f32) -> usize
```

Layer under screen `y`, clamped onto the sheet.

### `Geo::bar`
[src/ui/tracks.rs:142](../../../src/ui/tracks.rs#L142)

```rust
fn bar(&self, layer: usize, start: usize, end: usize) -> Rect
```

Bar for frames `start..end` on `layer`.

## Free functions

### `hit_test`
[src/ui/tracks.rs:161](../../../src/ui/tracks.rs#L161)

```rust
fn hit_test(state: &AppState, g: &Geo, p: Pos2) -> Option<Hit>
```

What the pointer at `p` is over: layer, frame, the bar there, and whether it's on the bar's right-edge grab zone.

### `is_gap`
[src/ui/tracks.rs:193](../../../src/ui/tracks.rs#L193)

```rust
fn is_gap(state: &AppState, layer: usize, start: usize) -> bool
```

Whether the key on `start` of `layer` is a gap — a blank cell, not one made on purpose to draw on — which the tracks show as the empty space it is. Known blanks only (`AppState::known_gap`): `paint` scans what is on show.

### `drawing_key`
[src/ui/tracks.rs:203](../../../src/ui/tracks.rs#L203)

```rust
fn drawing_key(state: &AppState, layer: usize, frame: usize) -> bool
```

Whether `layer` has a key on `frame` that shows a drawing, not a gap.

### `drag_target`
[src/ui/tracks.rs:225](../../../src/ui/tracks.rs#L225)

```rust
fn drag_target(state: &AppState, g: &Geo, drag: TrackDrag, p: Pos2, copy: bool) -> Option<Target>
```

Works out the `Target` for a drag at pointer `p`: for a body drag, the layer/frame offset and whether
`can_move_blocks` allows it; for an edge drag, the new hold length.

### `bars`
[src/ui/tracks.rs:277](../../../src/ui/tracks.rs#L277)

```rust
fn bars(exposures: &[Option<CellId>]) -> Vec<(usize, usize, CellId)>
```

(start, end, cell) for every drawing in one layer's exposures.

### `show`
[src/ui/tracks.rs:291](../../../src/ui/tracks.rs#L291)

```rust
pub fn show(state: &mut AppState, ui: &mut egui::Ui)
```

The tracks: ruler, layer headers and drawing bars. Fills the width it is given.

### `click`
[src/ui/tracks.rs:470](../../../src/ui/tracks.rs#L470)

```rust
fn click(state: &mut AppState, h: Hit, mods: egui::Modifiers)
```

A plain click selects the drawing under it, Shift-click selects every drawing in the rectangle back to the last plain click, Ctrl-click toggles one. All three move the cursor there.

### `wheel`
[src/ui/tracks.rs:504](../../../src/ui/tracks.rs#L504)

```rust
fn wheel(state: &mut AppState, ui: &egui::Ui, frames: Rect, header: Rect)
```

The wheel over the tracks, where the wheel map gives it to them: Zoom widens the frames about the pointer, Pan timeline scrolls them sideways, as a sideways trackpad swipe does too. Any wheel over the layer names scrolls the rows. The rest over the frames is left alone — that is `shell::wheel_map`'s.

### `follow_cursor`
[src/ui/tracks.rs:556](../../../src/ui/tracks.rs#L556)

```rust
fn follow_cursor(state: &mut AppState, ui: &egui::Ui, tracks: Rect, id: Id)
```

Bring the playhead and the active layer into view when either changes — only then, so the tracks can still be scrolled away from them freely.

### `clamp_scroll`
[src/ui/tracks.rs:586](../../../src/ui/tracks.rs#L586)

```rust
fn clamp_scroll(state: &mut AppState, tracks: Rect, fc: usize, n_layers: usize)
```

Keeps the scroll offset within the content.

### `autoscroll`
[src/ui/tracks.rs:596](../../../src/ui/tracks.rs#L596)

```rust
fn autoscroll(state: &mut AppState, ctx: &egui::Context, tracks: Rect, p: Pos2, rows: bool)
```

Scroll toward whichever edge a drag is pressing against. Rows only for a move: a retime stays on its own layer.

### `corner_ui`
[src/ui/tracks.rs:620](../../../src/ui/tracks.rs#L620)

```rust
fn corner_ui(state: &mut AppState, ui: &mut egui::Ui, corner: Rect, id: Id)
```

Above the layer names: a label, and zoom buttons — the wheel can do the same, but a gesture nobody can see is one nobody finds.

### `ruler_ui`
[src/ui/tracks.rs:673](../../../src/ui/tracks.rs#L673)

```rust
fn ruler_ui(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, ruler: Rect, id: Id)
```

Frame numbers, camera keys, a loop range that isn't the whole timeline, and the playhead as an accent pill carrying its frame number. Click or drag to scrub — except a drag that starts on a camera key's dot, which takes the key along the timeline instead (Alt leaves a copy behind).

### `header_ui`
[src/ui/tracks.rs:829](../../../src/ui/tracks.rs#L829)

```rust
fn header_ui(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, header: Rect, id: Id)
```

One row per layer: visibility, lock and name, the active layer marked by an accent edge the way the active tool is underlined. Clicking the name selects the layer; the Layers panel keeps everything else.

### `well_lines`
[src/ui/tracks.rs:985](../../../src/ui/tracks.rs#L985)

```rust
fn well_lines(ui: &egui::Ui, outer: Rect, header: Rect, ruler: Rect)
```

The well's edges, drawn over everything inside it: its outline, and the hairlines under the ruler and beside the names.

### `scrollbars`
[src/ui/tracks.rs:996](../../../src/ui/tracks.rs#L996)

```rust
fn scrollbars(state: &mut AppState, ui: &mut egui::Ui, g: &Geo, id: Id)
```

Thin scroll thumbs along the bottom and right edges, only while there is more to see. The plain wheel scrubs here, so these are the one way to scroll the tracks without a modifier key.

### `paint`
[src/ui/tracks.rs:1059](../../../src/ui/tracks.rs#L1059)

```rust
fn paint(
    state: &mut AppState,
    ui: &egui::Ui,
    g: &Geo,
    target: Option<Target>,
    copy: bool,
    hover: Option<Hit>,
)
```

Paints the tracks: row backgrounds, every bar (from the real sheet or a previewed retime/move), selection
highlight, hover, drop target, the playhead line, and onion/grid key marks.

### `drag_label`
[src/ui/tracks.rs:1387](../../../src/ui/tracks.rs#L1387)

```rust
fn drag_label(state: &AppState, t: Target, copy: bool) -> Option<String>
```

The text shown beside the pointer during a drag ("Move 2 drawings +3 frames", "Hold 4 frames", "Can't drop on a
locked layer"…).

### `pointer_label`
[src/ui/tracks.rs:1421](../../../src/ui/tracks.rs#L1421)

```rust
fn pointer_label(ctx: &egui::Context, id: Id, p: Pos2, text: String)
```

A small label beside the pointer. Painted straight onto a tooltip layer rather than laid out as widgets: widgets are hit-tested, and one sitting under the pointer for even a frame would take the press meant for a bar.

### `hover_text`
[src/ui/tracks.rs:1439](../../../src/ui/tracks.rs#L1439)

```rust
fn hover_text(state: &AppState, b: Block) -> String
```

The tooltip for a bar: which drawing, its frames and hold length.

### `context_menu`
[src/ui/tracks.rs:1469](../../../src/ui/tracks.rs#L1469)

```rust
fn context_menu(state: &mut AppState, ui: &mut egui::Ui)
```

The right-click menu on the tracks: delete drawings (leave a gap / close gap), set timing "on N", select and similar
actions. Its **Range** submenu reworks each run of selected drawings — Reverse, Swing, Repeat ×N and Stretch to a
length typed as frames or as the frame box's arithmetic (`*1.5`) — through the `AppState::*_track_selection` commands
in [app.rs](../app.md) and `Project::rework_runs` in [doc/project.rs](../doc/project.md). Its **Drawing** submenu
([`drawing_picker`](#drawing_picker)) shows another of the layer's drawings on the picked keys, shared, and
**Make independent** gives a shared one a copy of its own; both are in [app/substitute.rs](../app/substitute.md).

### `drawing_picker`
[src/ui/tracks.rs:1679](../../../src/ui/tracks.rs#L1679)

```rust
fn drawing_picker(state: &mut AppState, ui: &mut egui::Ui)
```

The Drawing submenu: the active layer's drawings as numbered thumbnails. A click shows that drawing on the layer's picked keys — or from the playhead when none are — shared, not copied. The ones those keys show now are outlined.

## Tests

### `mod tests`

Run with `cargo test ui::tracks::tests` · 10 tests

| Test | What it checks |
|---|---|
| [`a_drawing_picked_on_a_held_frame_starts_there`](../../../src/ui/tracks.rs#L1821) | A right-click partway through a hold, then a drawing picked from the menu: it starts on the frame clicked, and the drawing held there keeps the frames before it. |
| [`delete_from_a_held_frame_then_a_click_in_the_gap_picks_nothing`](../../../src/ui/tracks.rs#L1844) | A click on a held frame picks the drawing and puts the playhead there; Delete then keeps the frames before it. What's left is empty space: a click there picks nothing. |
| [`an_inserted_blank_key_shows_and_can_be_picked`](../../../src/ui/tracks.rs#L1878) | Insert blank key makes a drawing to draw on: it shows — a ring for its key — and a click picks it, where a gap would show nothing. |
| [`a_key_dot_sits_under_its_frame_number`](../../../src/ui/tracks.rs#L1922) | The key's dot sits in the middle of its frame — under that frame's number on the ruler — not tucked against the bar's left end. |
| [`a_plain_drag_moves_the_drawing`](../../../src/ui/tracks.rs#L1953) | A plain drag moves the drawing. |
| [`a_group_row_takes_no_drawings_and_folding_hides_its_layers`](../../../src/ui/tracks.rs#L1963) | A group's row takes no drawings, and a folded group's layers have no rows at all. |
| [`shift_partway_keeps_a_drag_on_its_layer`](../../../src/ui/tracks.rs#L1984) | Shift pressed partway through a drag that has gone further along than across keeps the drawing on its own layer. |
| [`a_ctrl_drag_copies_the_drawing`](../../../src/ui/tracks.rs#L2022) | A ctrl drag copies the drawing. |
| [`no_plain_drag_ever_duplicates`](../../../src/ui/tracks.rs#L2038) | Every plain drag of every drawing, grabbed at every one of its frames, to every frame of both layers: a move never leaves the drawing showing on more frames than it had. |
| [`a_drag_after_resting_on_a_bar_still_moves_it`](../../../src/ui/tracks.rs#L2093) | Resting on a bar until its details show, then dragging it, still drags. egui's at-pointer tooltip used to appear over the pointer and take the press. |

**Test helpers** (used only by the tests above):

- [`sheet`](../../../src/ui/tracks.rs#L1754) — One layer, a distinct drawing keyed on each of `keys`, marked with its key frame + 1 in its first byte (alpha set, so it is not blank).
- [`row`](../../../src/ui/tracks.rs#L1768) — The mark of the drawing showing on every frame of `layer`.
- [`frame`](../../../src/ui/tracks.rs#L1775) — Run one frame of the tracks, laid out from the top-left corner.
- [`at`](../../../src/ui/tracks.rs#L1790) — Centre of `frame` on the top row, at the default zoom with no scroll.
- [`drag`](../../../src/ui/tracks.rs#L1799) — Press at `from`, drag through to `to`, release — each step its own frame, as a real drag arrives.
- [`frames_showing`](../../../src/ui/tracks.rs#L2030) — How many frames of `layer` show the drawing marked `mark`.

### `mod camera_key_drag_tests`

Run with `cargo test ui::tracks::camera_key_drag_tests` · 6 tests

| Test | What it checks |
|---|---|
| [`dragging_a_key_s_dot_retimes_the_key_and_leaves_the_playhead`](../../../src/ui/tracks.rs#L2206) | Dragging a key s dot retimes the key and leaves the playhead. |
| [`alt_dragging_leaves_a_copy_behind`](../../../src/ui/tracks.rs#L2219) | Alt dragging leaves a copy behind. |
| [`a_key_dropped_on_another_takes_its_place`](../../../src/ui/tracks.rs#L2226) | A key dropped on another takes its place. |
| [`a_drag_from_anywhere_else_on_the_ruler_still_scrubs`](../../../src/ui/tracks.rs#L2235) | The pins for the ruler as it was: everything that isn't a drag from a dot still scrubs, and moves no key. |
| [`a_click_on_a_dot_still_goes_to_its_frame`](../../../src/ui/tracks.rs#L2251) | A click on a dot still goes to its frame. |
| [`a_key_dragged_back_to_where_it_was_changes_nothing`](../../../src/ui/tracks.rs#L2265) | A key dragged back to where it was changes nothing. |

**Test helpers** (used only by the tests above):

- [`keyed`](../../../src/ui/tracks.rs#L2139) — Twelve frames, camera keys on 2 (ease in) and 8.
- [`keys`](../../../src/ui/tracks.rs#L2156) — Keys.
- [`frame`](../../../src/ui/tracks.rs#L2160) — Frame.
- [`dot`](../../../src/ui/tracks.rs#L2175) — The dot of a key on `frame`, at the default zoom with no scroll.
- [`number`](../../../src/ui/tracks.rs#L2180) — The same frame's number, up in the ruler clear of the dots.
- [`button`](../../../src/ui/tracks.rs#L2184) — Button.
- [`drag`](../../../src/ui/tracks.rs#L2193) — Drag.
