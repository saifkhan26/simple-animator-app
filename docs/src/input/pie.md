# `src/input/pie.rs` — what the pie menus hold and where

> **Source:** [src/input/pie.rs](../../../src/input/pie.rs) · **Module:** `crate::input::pie` · **Size:** 445 lines · Line links as of commit `7ae5d12`

## What this file is for

A pie menu is a ring of eight actions that opens around the pen. This file is the part that
needs no app state: which pies there are ([`PieId`](#enum-pieid)), what each holds out of the box
([`PieId::defaults`](#pieiddefaults)), what the Tool options pie holds for each tool
([`tool_options`](#tool_options)), which wedge a pen position falls in ([`wedge_at`](#wedge_at)), and how a
pie's wedges are written as one line of `shortcuts.toml` ([`wedges_text`](#wedges_text) /
[`parse_wedges`](#parse_wedges)).

The wedges sit at the compass points, N first and on clockwise, and never move: an empty wedge
stays empty, so a hand that has learnt where an action is can flick to it without looking.

Opening, following the pen and picking are `app/pie.rs`; drawing the ring and Settings ▸ Pies
are in `ui/shell.rs`.

## Types

### `const WEDGES`
[src/input/pie.rs:19](../../../src/input/pie.rs#L19)

```rust
pub const WEDGES: usize = 8;
```

Wedges in a pie.

### `type Wedges`
[src/input/pie.rs:22](../../../src/input/pie.rs#L22)

```rust
pub type Wedges = [Option<Action>; WEDGES];
```

One pie's wedges, N first and on clockwise.

### `const WEDGE_NAMES`
[src/input/pie.rs:25](../../../src/input/pie.rs#L25)

```rust
pub const WEDGE_NAMES: [&str; WEDGES] = ["N", "NE", "E", "SE", "S", "SW", "W", "NW"];
```

The compass point each wedge sits at, as Settings labels them.

### `const PIE_LABEL_R`
[src/input/pie.rs:29](../../../src/input/pie.rs#L29)

```rust
pub const PIE_LABEL_R: f32 = 84.0;
```

Screen points from the pie's centre to where its labels sit, and to its rim. Past the rim still picks, by direction alone.

### `const PIE_RIM`
[src/input/pie.rs:30](../../../src/input/pie.rs#L30)

```rust
pub const PIE_RIM: f32 = 128.0;
```

The ring's outer edge, in screen points from its centre. A pen past it still picks, by direction alone.

### `const TAP_SECS`
[src/input/pie.rs:34](../../../src/input/pie.rs#L34)

```rust
pub const TAP_SECS: f64 = 0.3;
```

Seconds a pie key may be held and let go with the pen still in the middle for it to count as a tap, which leaves the pie open.

### `enum PieId`
[src/input/pie.rs:37](../../../src/input/pie.rs#L37)

Which pie: the eight action pies, whose wedges the user sets, and the two that fill themselves.

| Variant | Meaning |
|---|---|
| `Tools` | The tools: both pens, Fill, Shape, Eraser, Liquify, Lasso, Guides. |
| `Timing` | Frame and key edits: add, duplicate, delete, insert, blank, copy, hold, in-between. |
| `Layers` | New layer, cleanup layer, clip, alpha lock, delete, visible, group, pick. |
| `Selection` | Select all, deselect, invert, fill, clear inside, grow, shrink, feather. |
| `Transform` | "Transform art": flips and turns, transform mode and its keys. |
| `View` | View flips and resets, panels, onion, fade others, look through the camera. |
| `Aids` | "Drawing aids": symmetry and the perspective guides. |
| `Picked` | "Picked drawings": the Timeline's range edits on the drawings picked there. |
| `ToolOptions` | What the active tool can be set to: its modes and toggles. |
| `Sizes` | The active brush's pinned and recent sizes. |

### `const PieId::ALL`
[src/input/pie.rs:53](../../../src/input/pie.rs#L53)

```rust
pub const ALL: [PieId; 10] = [
    PieId::Tools,
    PieId::Timing,
    PieId::Layers,
    PieId::Selection,
    PieId::Transform,
// …
```

Every pie, in the order Settings lists them.

### `const PieId::EDITABLE`
[src/input/pie.rs:67](../../../src/input/pie.rs#L67)

```rust
pub const EDITABLE: [PieId; 8] = [
    PieId::Tools,
    PieId::Timing,
    PieId::Layers,
    PieId::Selection,
    PieId::Transform,
// …
```

The pies whose wedges Settings ▸ Pies lets the user change.

## `impl PieId`

### `PieId::label`
[src/input/pie.rs:78](../../../src/input/pie.rs#L78)

```rust
pub fn label(self) -> &'static str
```

The name shown above the open ring and in Settings ▸ Pies.

### `PieId::key`
[src/input/pie.rs:94](../../../src/input/pie.rs#L94)

```rust
pub fn key(self) -> &'static str
```

The name it goes by in the prefs and shortcuts.toml.

### `PieId::from_key`
[src/input/pie.rs:109](../../../src/input/pie.rs#L109)

```rust
pub fn from_key(key: &str) -> Option<PieId>
```

The pie a saved name stands for, or `None` for a name this build doesn't know.

### `PieId::wedges_key`
[src/input/pie.rs:114](../../../src/input/pie.rs#L114)

```rust
pub fn wedges_key(self) -> String
```

The line its wedges are saved as in shortcuts.toml.

### `PieId::from_wedges_key`
[src/input/pie.rs:118](../../../src/input/pie.rs#L118)

```rust
pub fn from_wedges_key(name: &str) -> Option<PieId>
```

The pie a shortcuts.toml line's name is for (`pie_tools_wedges` → Tools). Only the editable pies have such a line.

### `PieId::editable`
[src/input/pie.rs:123](../../../src/input/pie.rs#L123)

```rust
pub fn editable(self) -> bool
```

Whether Settings lets the user set its wedges: every pie but Tool options and Brush sizes.

### `PieId::action`
[src/input/pie.rs:128](../../../src/input/pie.rs#L128)

```rust
pub fn action(self) -> Action
```

The key action that opens it.

### `PieId::of_action`
[src/input/pie.rs:143](../../../src/input/pie.rs#L143)

```rust
pub fn of_action(a: Action) -> Option<PieId>
```

The pie an action opens, if it is a pie key.

### `PieId::defaults`
[src/input/pie.rs:150](../../../src/input/pie.rs#L150)

```rust
pub fn defaults(self) -> Wedges
```

The wedges it starts with. Opposites face each other (rotate clockwise E, anticlockwise W; grow NE, shrink SW), the most used sit on the four main points, and nothing that throws work away sits at N.

## Free functions

### `wedge_action`
[src/input/pie.rs:240](../../../src/input/pie.rs#L240)

```rust
pub fn wedge_action(a: Action) -> bool
```

Whether `a` may sit on a wedge: anything pressed, but not a hold (read as a drag starts, so it can't be run from a pie) and not another pie.

### `tool_options`
[src/input/pie.rs:246](../../../src/input/pie.rs#L246)

```rust
pub fn tool_options(tool: ActiveTool) -> Wedges
```

The Tool options pie for `tool`: the modes and switches it has, fixed per tool.

### `wedge_at`
[src/input/pie.rs:316](../../../src/input/pie.rs#L316)

```rust
pub fn wedge_at(off: [f32; 2]) -> Option<usize>
```

The wedge under a pen `off` screen points from the pie's centre, N = 0 and on clockwise, or `None` over the middle. Past the rim counts too.

### `wedge_dir`
[src/input/pie.rs:325](../../../src/input/pie.rs#L325)

```rust
pub fn wedge_dir(i: usize) -> [f32; 2]
```

The centre of wedge `i`'s label, from the pie's centre.

### `size_wedges`
[src/input/pie.rs:332](../../../src/input/pie.rs#L332)

```rust
pub fn size_wedges(pinned: &[f32], recent: &[f32]) -> Vec<f32>
```

The Brush sizes pie: the pinned sizes, then the recent ones, up to eight, smallest at N and growing clockwise.

### `wedges_text`
[src/input/pie.rs:345](../../../src/input/pie.rs#L345)

```rust
pub fn wedges_text(w: &Wedges, name: impl Fn(Action) -> String) -> String
```

Wedges as a shortcuts.toml line: action names in compass order, `-` for an empty one.

### `parse_wedges`
[src/input/pie.rs:351](../../../src/input/pie.rs#L351)

```rust
pub fn parse_wedges(text: &str, named: impl Fn(&str) -> Option<Action>) -> Option<Wedges>
```

`wedges_text` read back. `None` unless it names eight wedges, each an action that may sit on one, or `-`.

## Tests

### `mod tests`

Run with `cargo test input::pie::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`wedges_run_clockwise_from_north_and_the_middle_is_none`](../../../src/input/pie.rs#L375) | Wedges run clockwise from north and the middle is none. |
| [`every_default_wedge_is_a_wedge_action_and_no_pie_repeats_one`](../../../src/input/pie.rs#L393) | Every default wedge is a wedge action and no pie repeats one. |
| [`keys_and_wedge_lines_name_each_pie_once`](../../../src/input/pie.rs#L412) | Keys and wedge lines name each pie once. |
| [`wedge_text_round_trips_and_a_bad_line_does_not_read`](../../../src/input/pie.rs#L423) | Wedge text round trips and a bad line does not read. |
| [`sizes_are_pinned_first_then_recent_up_to_eight_smallest_at_north`](../../../src/input/pie.rs#L437) | Sizes are pinned first then recent up to eight smallest at north. |
