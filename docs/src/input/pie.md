# `src/input/pie.rs` — what the pie menus hold and where

> **Source:** [src/input/pie.rs](../../../src/input/pie.rs) · **Module:** `crate::input::pie` · **Size:** 535 lines · Line links as of commit `9524108`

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
| `Custom(u8)` | One of the user's own pies, slot 0 to `CUSTOM_PIES` - 1. It exists while `ShortcutMap::pies` holds its wedges. |

### `const CUSTOM_PIES`
[src/input/pie.rs:56](../../../src/input/pie.rs#L56)

```rust
pub const CUSTOM_PIES: usize = 16;
```

Slots for the user's own pies.

### `const PIE_NAME_MAX`
[src/input/pie.rs:59](../../../src/input/pie.rs#L59)

```rust
pub const PIE_NAME_MAX: usize = 32;
```

The longest a pie's name may be.

### `const CUSTOM_KEYS`
[src/input/pie.rs:61](../../../src/input/pie.rs#L61)

```rust
const CUSTOM_KEYS: [&str; CUSTOM_PIES] = [
    "custom_1",
    "custom_2",
    "custom_3",
    "custom_4",
    "custom_5",
// …
```

The names each custom slot goes by in the prefs and shortcuts.toml: `custom_1` to `custom_16`.

### `const CUSTOM_LABELS`
[src/input/pie.rs:79](../../../src/input/pie.rs#L79)

```rust
const CUSTOM_LABELS: [&str; CUSTOM_PIES] = [
    "Pie 1",
    "Pie 2",
    "Pie 3",
    "Pie 4",
    "Pie 5",
// …
```

What a custom pie is called until the user names it: "Pie 1" to "Pie 16".

### `const CUSTOM_ACTIONS`
[src/input/pie.rs:97](../../../src/input/pie.rs#L97)

```rust
const CUSTOM_ACTIONS: [Action; CUSTOM_PIES] = [
    Action::PieCustom1,
    Action::PieCustom2,
    Action::PieCustom3,
    Action::PieCustom4,
    Action::PieCustom5,
// …
```

The key action that opens each custom slot.

### `const PieId::ALL`
[src/input/pie.rs:118](../../../src/input/pie.rs#L118)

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
[src/input/pie.rs:132](../../../src/input/pie.rs#L132)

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
[src/input/pie.rs:143](../../../src/input/pie.rs#L143)

```rust
pub fn label(self) -> &'static str
```

The name shown above the open ring and in Settings ▸ Pies.

### `PieId::key`
[src/input/pie.rs:160](../../../src/input/pie.rs#L160)

```rust
pub fn key(self) -> &'static str
```

The name it goes by in the prefs and shortcuts.toml.

### `PieId::customs`
[src/input/pie.rs:177](../../../src/input/pie.rs#L177)

```rust
pub fn customs() -> impl Iterator<Item = PieId>
```

Every custom slot, filled or not.

### `PieId::from_key`
[src/input/pie.rs:181](../../../src/input/pie.rs#L181)

```rust
pub fn from_key(key: &str) -> Option<PieId>
```

The pie a saved name stands for, or `None` for a name this build doesn't know.

### `PieId::wedges_key`
[src/input/pie.rs:186](../../../src/input/pie.rs#L186)

```rust
pub fn wedges_key(self) -> String
```

The line its wedges are saved as in shortcuts.toml.

### `PieId::from_wedges_key`
[src/input/pie.rs:190](../../../src/input/pie.rs#L190)

```rust
pub fn from_wedges_key(name: &str) -> Option<PieId>
```

The pie a shortcuts.toml line's name is for (`pie_tools_wedges` → Tools). Only the editable pies have such a line.

### `PieId::name_key`
[src/input/pie.rs:196](../../../src/input/pie.rs#L196)

```rust
pub fn name_key(self) -> String
```

The line a name the user gave it is saved as in shortcuts.toml.

### `PieId::from_name_key`
[src/input/pie.rs:200](../../../src/input/pie.rs#L200)

```rust
pub fn from_name_key(name: &str) -> Option<PieId>
```

The pie a `pie_<key>_name` line of shortcuts.toml names. Any pie can have one, the built-in ones too.

### `PieId::is_custom`
[src/input/pie.rs:204](../../../src/input/pie.rs#L204)

```rust
pub fn is_custom(self) -> bool
```

Whether it is one of the user's own pies.

### `PieId::editable`
[src/input/pie.rs:208](../../../src/input/pie.rs#L208)

```rust
pub fn editable(self) -> bool
```

Whether Settings lets the user set its wedges: every pie but Tool options and Brush sizes.

### `PieId::action`
[src/input/pie.rs:213](../../../src/input/pie.rs#L213)

```rust
pub fn action(self) -> Action
```

The key action that opens it.

### `PieId::of_action`
[src/input/pie.rs:229](../../../src/input/pie.rs#L229)

```rust
pub fn of_action(a: Action) -> Option<PieId>
```

The pie an action opens, if it is a pie key.

### `PieId::defaults`
[src/input/pie.rs:236](../../../src/input/pie.rs#L236)

```rust
pub fn defaults(self) -> Wedges
```

The wedges it starts with. Opposites face each other (rotate clockwise E, anticlockwise W; grow NE, shrink SW), the most used sit on the four main points, and nothing that throws work away sits at N.

## Free functions

### `wedge_action`
[src/input/pie.rs:326](../../../src/input/pie.rs#L326)

```rust
pub fn wedge_action(a: Action) -> bool
```

Whether `a` may sit on a wedge: anything pressed, but not a hold (read as a drag starts, so it can't be run from a pie) and not another pie.

### `tool_options`
[src/input/pie.rs:332](../../../src/input/pie.rs#L332)

```rust
pub fn tool_options(tool: ActiveTool) -> Wedges
```

The Tool options pie for `tool`: the modes and switches it has, fixed per tool.

### `wedge_at`
[src/input/pie.rs:402](../../../src/input/pie.rs#L402)

```rust
pub fn wedge_at(off: [f32; 2]) -> Option<usize>
```

The wedge under a pen `off` screen points from the pie's centre, N = 0 and on clockwise, or `None` over the middle. Past the rim counts too.

### `wedge_dir`
[src/input/pie.rs:411](../../../src/input/pie.rs#L411)

```rust
pub fn wedge_dir(i: usize) -> [f32; 2]
```

The centre of wedge `i`'s label, from the pie's centre.

### `size_wedges`
[src/input/pie.rs:418](../../../src/input/pie.rs#L418)

```rust
pub fn size_wedges(pinned: &[f32], recent: &[f32]) -> Vec<f32>
```

The Brush sizes pie: the pinned sizes, then the recent ones, up to eight, smallest at N and growing clockwise.

### `wedges_text`
[src/input/pie.rs:431](../../../src/input/pie.rs#L431)

```rust
pub fn wedges_text(w: &Wedges, name: impl Fn(Action) -> String) -> String
```

Wedges as a shortcuts.toml line: action names in compass order, `-` for an empty one.

### `parse_wedges`
[src/input/pie.rs:437](../../../src/input/pie.rs#L437)

```rust
pub fn parse_wedges(text: &str, named: impl Fn(&str) -> Option<Action>) -> Option<Wedges>
```

`wedges_text` read back. `None` unless it names eight wedges, each an action that may sit on one, or `-`.

## Tests

### `mod tests`

Run with `cargo test input::pie::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`wedges_run_clockwise_from_north_and_the_middle_is_none`](../../../src/input/pie.rs#L461) | Wedges run clockwise from north and the middle is none. |
| [`every_default_wedge_is_a_wedge_action_and_no_pie_repeats_one`](../../../src/input/pie.rs#L479) | Every default wedge is a wedge action and no pie repeats one. |
| [`keys_and_wedge_lines_name_each_pie_once`](../../../src/input/pie.rs#L499) | Keys and wedge lines name each pie once. |
| [`wedge_text_round_trips_and_a_bad_line_does_not_read`](../../../src/input/pie.rs#L513) | Wedge text round trips and a bad line does not read. |
| [`sizes_are_pinned_first_then_recent_up_to_eight_smallest_at_north`](../../../src/input/pie.rs#L527) | Sizes are pinned first then recent up to eight smallest at north. |
