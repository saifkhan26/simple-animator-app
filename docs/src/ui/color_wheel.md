# `src/ui/color_wheel.rs` — the HSL colour wheel and Color panel

> **Source:** [src/ui/color_wheel.rs](../../../src/ui/color_wheel.rs) · **Module:** `crate::ui::color_wheel` · **Size:** 1548 lines · Line links as of commit `a106d60`

## What this file is for

The app's colour picker: an **HSL disc** (hue around the circle, saturation from the centre outwards) beside a
vertical **lightness bar**, plus fields for the exact colour — H/S/L, R/G/B or hex, as Settings › Appearance has
it ([`ColorFormat`](../color.md#enum-colorformat)). It appears in two forms: the **Brush panel's wheel** (with a
harmony set — five related colours shown as numbered dots on the disc, ticks on the bar and swatches under it,
each with a lock, see [color.rs](../color.md)),
and a **compact picker** behind every other colour button in the app (replacing egui's own colour button).

**HSL ↔ RGB, worked example.** Hue 210°, saturation 50%, lightness 40%:
`c = (1 − |2·0.4 − 1|)·0.5 = 0.4`, hue sector 3 (180–240°) gives `(r,g,b) = (0, x, c)` with `x = 0.2`, add
`m = 0.4 − 0.2 = 0.2` → `(0.2, 0.4, 0.6)` → RGB `(51, 102, 153)`, i.e. `#336699`.

On the disc, hue 0 (red) is at the top and runs clockwise; the disc itself is drawn as a mesh of coloured
vertices (`SEGMENTS` × `RINGS`) that the GPU blends between.

## How it connects

- **Used by:** [ui/shell.rs](shell.md) (Brush/Color panel, settings colour buttons).
- **Uses:** [color.rs](../color.md) (`Hsl`, `HarmonySet`), [app.rs](../app.md) (`AppState::harmony`, brush colour,
  palette).

## Rust concepts in this file

**Keeping widget state between frames in egui.** `hsl_edit_button` stores the picker's `Hsl` in egui's temporary
memory (`ui.data_mut(...)`) keyed by the widget id, so a grey keeps its hue between frames — immediate-mode widgets
have no instance fields, so persistent bits go in egui's memory or in `AppState`.
More: [egui and immediate mode UI](../../rust-primer.md#egui-and-immediate-mode-ui)

**Returning `Option` for "the user changed something".** `disc(...) -> Option<DiscDrag>` is `None` when nothing
was pressed or dragged this frame.

## Types

### `const SEGMENTS`
[src/ui/color_wheel.rs:14](../../../src/ui/color_wheel.rs#L14)

```rust
pub(crate) const SEGMENTS: usize = 72;
```

Disc mesh resolution around (segments of hue).

### `const RINGS`
[src/ui/color_wheel.rs:15](../../../src/ui/color_wheel.rs#L15)

```rust
pub(crate) const RINGS: usize = 8;
```

Disc mesh resolution outward (rings of saturation).

### `const BAR_W`
[src/ui/color_wheel.rs:17](../../../src/ui/color_wheel.rs#L17)

```rust
pub const BAR_W: f32 = 16.0;
```

Width of the lightness bar.

### `const LANE_W`
[src/ui/color_wheel.rs:19](../../../src/ui/color_wheel.rs#L19)

```rust
pub const LANE_W: f32 = 13.0;
```

Room to the right of the lightness bar for its ticks' labels.

### `const LABEL_H`
[src/ui/color_wheel.rs:21](../../../src/ui/color_wheel.rs#L21)

```rust
const LABEL_H: f32 = 12.0;
```

How far apart, at the least, the labels' centres sit in that lane.

### `const SET_ADD_W`
[src/ui/color_wheel.rs:23](../../../src/ui/color_wheel.rs#L23)

```rust
const SET_ADD_W: f32 = 22.0;
```

The + that adds the set to the pinned swatches, at the end of its row.

### `const SET_RESET_W`
[src/ui/color_wheel.rs:25](../../../src/ui/color_wheel.rs#L25)

```rust
const SET_RESET_W: f32 = 18.0;
```

The reset beside the +.

### `const DISC_MAX`
[src/ui/color_wheel.rs:29](../../../src/ui/color_wheel.rs#L29)

```rust
const DISC_MAX: f32 = 159.0;
```

The disc at its largest when nothing says how tall it may be (the tests' bare `color_panel`): what the Brush
panel's 200-point opening width leaves for it. In the Brush panel, height and width size it instead.

### `const DISC_MIN`
[src/ui/color_wheel.rs:31](../../../src/ui/color_wheel.rs#L31)

```rust
pub const DISC_MIN: f32 = 100.0;
```

The disc at its smallest.

### `const GRAB_R`
[src/ui/color_wheel.rs:33](../../../src/ui/color_wheel.rs#L33)

```rust
const GRAB_R: f32 = 10.0;
```

How near a dot or tick a press has to land to grab it.

### `const POPUP_DISC`
[src/ui/color_wheel.rs:35](../../../src/ui/color_wheel.rs#L35)

```rust
const POPUP_DISC: f32 = 168.0;
```

Disc size in the compact picker.

### `const POINT_LABELS`
[src/ui/color_wheel.rs:39](../../../src/ui/color_wheel.rs#L39)

```rust
const POINT_LABELS: [&str; POINTS] = ["1", "2", egui_phosphor::regular::STAR, "4", "5"];
```

What each point of a harmony set is called on the disc and its swatch: numbers, and a star for the base.

### `struct Marker`
[src/ui/color_wheel.rs:52](../../../src/ui/color_wheel.rs#L52)

A dot on the disc: one harmony member.

| Field | Type | Meaning |
|---|---|---|
| `index` | `usize` | Which member. |
| `hsl` | `Hsl` | Its colour. |
| `active` | `bool` | Whether the brush paints with it. |
| `label` | `&'static str` | Drawn on the dot, which is larger for it; empty for none. |

### `struct DiscDrag`
[src/ui/color_wheel.rs:62](../../../src/ui/color_wheel.rs#L62)

A press or drag on the disc: the dot it grabbed (`None` for bare disc) and where that dot should now sit.

| Field | Type | Meaning |
|---|---|---|
| `index` | `Option<usize>` | The grabbed dot, or `None` for bare disc. |
| `h` | `f32` | Where it should now sit: hue. |
| `s` | `f32` | Saturation. |
| `moved` | `bool` | The pointer has moved since the press: a dot only pressed stays where it is. |

### `struct Grab`
[src/ui/color_wheel.rs:75](../../../src/ui/color_wheel.rs#L75)

What a press grabbed, held for the rest of the drag. The offset is from the pointer to the grabbed dot's centre, so taking hold of a dot a few pixels off-centre doesn't make it jump.

| Field | Type | Meaning |
|---|---|---|
| `index` | `Option<usize>` | The dot grabbed (`None` for bare disc). |
| `offset` | `Vec2` | Pointer-to-dot offset, so grabbing a dot off-centre doesn't make it jump. |

### `struct Tick`
[src/ui/color_wheel.rs:205](../../../src/ui/color_wheel.rs#L205)

A tick on the lightness bar: one member's lightness.

| Field | Type | Meaning |
|---|---|---|
| `index` | `usize` | Which member. |
| `l` | `f32` | Its lightness. |
| `active` | `bool` | Whether the brush paints with it. |
| `label` | `&'static str` | Written in a lane beside the bar; empty for none, and with none the bar has no lane. |

### `struct Channel`
[src/ui/color_wheel.rs:348](../../../src/ui/color_wheel.rs#L348)

One of the three numbers a colour is edited as.

| Field | Type | Meaning |
|---|---|---|
| `label` | `&'static str` | The letter before the field. Left out when the row is too narrow. |
| `max` | `f32` | Its highest value; the lowest is 0. |
| `suffix` | `&'static str` | The unit after the number (`°`, `%`), or nothing. |
| `tip` | `&'static str` | Its hover text. |

### `struct HexEdit`
[src/ui/color_wheel.rs:382](../../../src/ui/color_wheel.rs#L382)

What the hex box holds while it is being typed in.

| Field | Type | Meaning |
|---|---|---|
| `text` | `String` | What is in the box so far, colour or not. |
| `from` | `[u8; 3]` | The colour it opened on. |
| `opening` | `bool` | The click that opened it is still down: let go, it picks the whole text, so typing or pasting replaces it. |

### `struct WheelFit`
[src/ui/color_wheel.rs:586](../../../src/ui/color_wheel.rs#L586)

How tall the Brush panel lets its wheel be: the height of everything under the wheel's row, measured the frame before, and the title-bar shortfall its body leaves unused (see `shell::title_shortfall`).

| Field | Type | Meaning |
|---|---|---|
| `below` | `f32` | Height of everything under the wheel's row, from that row's bottom to the panel content's end, as last drawn. |
| `shortfall` | `f32` | What the panel's body leaves unused under egui's title-bar budget; the wheel leaves it too, or a sideways drag would grow the panel. |

## Free functions

### `point_name`
[src/ui/color_wheel.rs:42](../../../src/ui/color_wheel.rs#L42)

```rust
fn point_name(i: usize) -> String
```

Point `i` in a tooltip.

### `disc_pos`
[src/ui/color_wheel.rs:82](../../../src/ui/color_wheel.rs#L82)

```rust
fn disc_pos(center: Pos2, r: f32, h: f32, s: f32) -> Pos2
```

Where `(h, s)` sits on a disc at `center` with radius `r`. Hue 0 (red) is at the top and runs clockwise.

### `disc_hs`
[src/ui/color_wheel.rs:88](../../../src/ui/color_wheel.rs#L88)

```rust
fn disc_hs(center: Pos2, r: f32, p: Pos2) -> (f32, f32)
```

The `(h, s)` under `p`; past the rim reads as the rim.

### `contrast`
[src/ui/color_wheel.rs:96](../../../src/ui/color_wheel.rs#L96)

```rust
fn contrast(c: Hsl) -> Color32
```

Black or white, whichever reads against `c`.

### `disc`
[src/ui/color_wheel.rs:107](../../../src/ui/color_wheel.rs#L107)

```rust
pub fn disc(ui: &mut Ui, diameter: f32, l: f32, markers: &[Marker]) -> Option<DiscDrag>
```

Paint the hue/saturation disc at lightness `l` with `markers` on it, and report a press or drag. A press within reach of a dot grabs that dot, preferring the active one when they overlap; anywhere else is bare disc.

### `spread`
[src/ui/color_wheel.rs:217](../../../src/ui/color_wheel.rs#L217)

```rust
fn spread(want: &[f32], gap: f32, lo: f32, hi: f32) -> Vec<f32>
```

Where labels wanting to sit at heights `want` go so that no two are closer than `gap`, each as near its own height as the others let it, between `lo` and `hi` while there is room. Ties go in the order given.

### `l_bar`
[src/ui/color_wheel.rs:251](../../../src/ui/color_wheel.rs#L251)

```rust
pub fn l_bar(ui: &mut Ui, height: f32, h: f32, s: f32, ticks: &[Tick]) -> Option<(usize, f32)>
```

A vertical lightness bar for hue `h`, saturation `s` — white at the top, black at the bottom — with `ticks` on it. A press takes the nearest tick (the active one when stacked) and drags it; one beyond reach of every tick jumps the active one (else the nearest) to the pointer. Returns the tick's index and its new lightness.

Labelled ticks get a lane `LANE_W` wide to the right of the bar. Each label sits level with its tick unless
another is too close; then [`spread`](#spread) pushes them apart and a faint line runs back to the tick. A press
on a label grabs that label's tick, with the offset to the tick kept so it doesn't jump. That is how ticks stacked
at one lightness are picked apart.

### `color_fields`
[src/ui/color_wheel.rs:358](../../../src/ui/color_wheel.rs#L358)

```rust
pub fn color_fields(ui: &mut Ui, c: Hsl) -> Option<Hsl>
```

The colour as fields sharing the row's width, in the format picked in Settings: H, S and L, or R, G and B, or one hex box. Returns the edited colour when it changed.

### `hex_field`
[src/ui/color_wheel.rs:395](../../../src/ui/color_wheel.rs#L395)

```rust
fn hex_field(ui: &mut Ui, rgb: [u8; 3]) -> Option<[u8; 3]>
```

The colour as hex in a text box as wide as the row. Takes what was typed on Enter or a click away, in any form `parse_color` reads; Esc, or text that is no colour, leaves the colour as it was. So does a colour picked elsewhere in the meantime: that one is the newer.

### `number_fields`
[src/ui/color_wheel.rs:429](../../../src/ui/color_wheel.rs#L429)

```rust
fn number_fields(ui: &mut Ui, v: &mut [f32; 3], channels: [Channel; 3], widest: &str) -> bool
```

Three drag fields sharing the row's width; whether one moved. Their letters go when the row is too narrow for them; the tooltips still say which is which. A field must hold `widest`.

### `quiet_icon`
[src/ui/color_wheel.rs:472](../../../src/ui/color_wheel.rs#L472)

```rust
fn quiet_icon(ui: &Ui, rect: egui::Rect, resp: &Response, icon: &str, enabled: bool)
```

An icon painted in `rect`, for the buttons that share the set's swatches' widths: a real button pads itself wider, and a row that comes out over widens the panel.

### `swatch_button`
[src/ui/color_wheel.rs:488](../../../src/ui/color_wheel.rs#L488)

```rust
fn swatch_button(ui: &mut Ui, rgb: [u8; 3], open: bool) -> Response
```

A flat colour swatch that reads as a button.

### `compact_picker`
[src/ui/color_wheel.rs:504](../../../src/ui/color_wheel.rs#L504)

```rust
fn compact_picker(ui: &mut Ui, c: &mut Hsl) -> bool
```

The compact picker: disc, lightness bar and fields, no harmonies.

### `hsl_edit_button`
[src/ui/color_wheel.rs:536](../../../src/ui/color_wheel.rs#L536)

```rust
pub fn hsl_edit_button(ui: &mut Ui, rgb: &mut [u8; 3]) -> Response
```

A colour button that opens the HSL picker — the app's replacement for egui's own `color_edit_button_*`. The picker keeps its HSL between frames, so a grey keeps its hue and nothing drifts through the 8-bit round trip; it only re-reads the bytes when they change from outside.

### `hsl_edit_button_f32`
[src/ui/color_wheel.rs:573](../../../src/ui/color_wheel.rs#L573)

```rust
pub fn hsl_edit_button_f32(ui: &mut Ui, rgb: &mut [f32; 3]) -> Response
```

`hsl_edit_button` for a colour held as `0..=1` floats.

### `color_panel`
[src/ui/color_wheel.rs:595](../../../src/ui/color_wheel.rs#L595)

```rust
pub fn color_panel(state: &mut AppState, ui: &mut Ui)
```

The Brush panel's colour section: the harmony scheme, the wheel with every point on it as a numbered dot,
the points as swatches (right-click one to lock it: a padlock takes its number's place), the + that pins the set
and Reset at the end of their row, and exact numbers for the one being painted
with. Pressing a dot picks it. Dragging the base moves it anywhere and takes the set with it; dragging any other dot
slides it along its own line from the centre (its hue stays, only its saturation changes), the pointer read as
`s · cos(angle off the line)`. Pressing bare disc moves the base there. A brush colour that changed elsewhere picks the point that has it, or else moves the base onto it
(unless the wheel is pinned).

### `color_panel_fit`
[src/ui/color_wheel.rs:604](../../../src/ui/color_wheel.rs#L604)

```rust
pub fn color_panel_fit(state: &mut AppState, ui: &mut Ui, fit: Option<WheelFit>) -> f32
```

`color_panel`, its wheel as big as `fit` leaves room for: as tall as the panel's height allows and as wide as its width does, whichever is less, so the wheel stays round. With no `fit`, width alone sizes it, up to the Brush panel's opening size. Returns the bottom of the wheel's row, for measuring what is under it.

## Tests

### `mod tests`

Run with `cargo test ui::color_wheel::tests` · 24 tests

| Test | What it checks |
|---|---|
| [`a_press_on_bare_disc_paints_with_what_is_under_it`](../../../src/ui/color_wheel.rs#L997) | A press on bare disc paints with what is under it. |
| [`a_press_on_a_dot_paints_with_it_and_leaves_the_set`](../../../src/ui/color_wheel.rs#L1009) | A press on a dot paints with it and leaves the set. |
| [`dragging_a_dot_slides_it_along_its_line`](../../../src/ui/color_wheel.rs#L1025) | A point other than the base slides along its own line: dragged out it keeps its hue, and a drag off to one side moves it as far as the pointer is along that line. Nothing else moves. |
| [`a_monochrome_set_is_one_dot_and_its_ticks_set_the_spacing`](../../../src/ui/color_wheel.rs#L1047) | Monochromatic: one dot on the disc, a tick per lightness on the bar and no locks; dragging the top tick spreads the whole ladder. |
| [`labels_spread_apart_only_as_far_as_they_must`](../../../src/ui/color_wheel.rs#L1077) | Labels keep to their ticks where there is room, and push apart where there isn't, staying on the bar. |
| [`a_tick_s_label_picks_it_out_of_a_stack`](../../../src/ui/color_wheel.rs#L1088) | Ticks stacked together (a near-black brush puts every point at the bottom) are told apart by their labels, which don't overlap; pressing one drags its own tick. |
| [`dragging_the_base_dot_turns_every_point`](../../../src/ui/color_wheel.rs#L1126) | Dragging the base dot turns every point. |
| [`the_points_are_numbered`](../../../src/ui/color_wheel.rs#L1137) | Every point is numbered on the disc and on its swatch, the base with a star. |
| [`a_right_click_on_a_swatch_locks_it_and_reset_sits_beside_the_plus`](../../../src/ui/color_wheel.rs#L1153) | A right-click on a swatch locks its point, which shows a padlock for its number and holds when the base turns; Reset beside the + puts the others back and leaves it. Another right-click unlocks it. The base has no lock, and a right-click never paints. |
| [`the_base_follows_the_brush_when_it_changes_elsewhere`](../../../src/ui/color_wheel.rs#L1216) | The base follows the brush when it changes elsewhere. |
| [`a_colour_from_the_set_picks_its_point`](../../../src/ui/color_wheel.rs#L1233) | A brush colour that is one of the set picks that point, pinned or not, rather than moving the base onto it. |
| [`pin_set_pins_every_member_once`](../../../src/ui/color_wheel.rs#L1244) | Pin set pins every member once. |
| [`a_pinned_wheel_keeps_its_set_whatever_picks_a_colour`](../../../src/ui/color_wheel.rs#L1261) | Pinned, colours picked elsewhere (the swatch pie, a swatch) never move the set: one of its own selects that member, any other leaves it be. Unpinned, it follows the brush again. |
| [`the_pin_pins_the_wheel_and_lets_it_go`](../../../src/ui/color_wheel.rs#L1286) | The pin pins the wheel and lets it go. |
| [`the_colour_button_opens_an_hsl_picker`](../../../src/ui/color_wheel.rs#L1300) | The colour button opens an hsl picker. |
| [`the_fields_are_in_the_format_picked`](../../../src/ui/color_wheel.rs#L1373) | Each format has its own fields, letters and all at the width the Brush panel opens at, beside Copy and Paste. |
| [`a_typed_hex_is_the_brush_colour_exactly`](../../../src/ui/color_wheel.rs#L1395) | Typing in the hex box replaces what it held, and nothing changes until Enter. The brush then has exactly that colour. |
| [`esc_or_no_colour_leaves_the_hex_box_as_it_was`](../../../src/ui/color_wheel.rs#L1415) | Esc or no colour leaves the hex box as it was. |
| [`a_click_away_takes_the_typed_hex`](../../../src/ui/color_wheel.rs#L1431) | A click away takes what was typed, as Enter does, in the panel and in a colour button's picker, which the same click closes. |
| [`an_open_hex_box_gives_way_to_a_colour_picked_elsewhere`](../../../src/ui/color_wheel.rs#L1468) | A colour picked elsewhere while the hex box is open stands: the box closing doesn't bring the one it held back. |
| [`an_rgb_field_moves_its_own_channel`](../../../src/ui/color_wheel.rs#L1485) | Dragging one RGB field changes that channel and no other. |
| [`copy_writes_the_colour_in_the_format_picked`](../../../src/ui/color_wheel.rs#L1504) | Copy puts the colour on the clipboard as the fields show it. |
| [`the_grid_button_shows_and_hides_the_mix`](../../../src/ui/color_wheel.rs#L1522) | The button in the scheme's row opens the Color mix panel and closes it again. |
| [`disc_positions_round_trip`](../../../src/ui/color_wheel.rs#L1538) | Disc positions round trip. |

**Test helpers** (used only by the tests above):

- [`run`](../../../src/ui/color_wheel.rs#L909) — Run one frame of `ui_fn` across a narrow panel-sized screen.
- [`disc_geom`](../../../src/ui/color_wheel.rs#L922) — Centre and radius of the disc painted in `out`, found by its mesh.
- [`text_pos`](../../../src/ui/color_wheel.rs#L937) — Where the text `label` was painted in `out`.
- [`press`](../../../src/ui/color_wheel.rs#L947) — Press.
- [`release`](../../../src/ui/color_wheel.rs#L959) — Release.
- [`brush_rgb`](../../../src/ui/color_wheel.rs#L968) — Brush rgb.
- [`state_on`](../../../src/ui/color_wheel.rs#L974) — A state whose brush and harmony set start on `rgb` under `scheme`.
- [`drag_panel`](../../../src/ui/color_wheel.rs#L982) — Press at `from`, drag through to `to`, let go; returns the disc.
- [`themed`](../../../src/ui/color_wheel.rs#L1334) — The panel in the real theme, as wide inside as it opens.
- [`themed_ctx`](../../../src/ui/color_wheel.rs#L1345) — Themed ctx.
- [`has_text`](../../../src/ui/color_wheel.rs#L1351) — Has text.
- [`key`](../../../src/ui/color_wheel.rs#L1355) — Key.
- [`type_hex`](../../../src/ui/color_wheel.rs#L1360) — Click the hex box and type over what it holds.
