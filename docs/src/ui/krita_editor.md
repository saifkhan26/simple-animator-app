# `src/ui/krita_editor.rs` — the Krita brush editor

> **Source:** [src/ui/krita_editor.rs](../../../src/ui/krita_editor.rs) · **Module:** `crate::ui::krita_editor` · **Size:** 816 lines · Line links as of commit `105fb23`

## What this file is for

The **Krita brush editor** section of Brush settings, laid out after Krita's own brush editor but trimmed to what
this engine paints: painting mode (build-up or wash, wash flow), the tip (which tip; for a generated tip its
shape, ratio, fade, spikes; angle and spacing), the paper texture, and each **curve option** (Size, Opacity, Flow,
Rotation, Scatter, …) with its on/off switch, strength, the sensors it reads, how they combine, and the curve of the
picked sensor (drawn with [ui/curve_editor.rs](curve_editor.md)).

Edits are not written into the preset: they're kept as **overrides** — `(parameter, value)` pairs applied over the
preset (`BrushSettings::krita_overrides`), so **Reset** simply clears them, and **Save as new** writes a new preset.

## How it connects

- **Used by:** [ui/shell.rs](shell.md) (Brush settings window).
- **Uses:** [tools/krita/kpp.rs](../tools/krita/kpp.md) (`Preset`, `OptionData`, `with_overrides`),
  [tools/krita/edit.rs](../tools/krita/edit.md) (option specs), [ui/curve_editor.rs](curve_editor.md),
  [brush_library/mod.rs](../brush_library/mod.md) (saving as new), [app.rs](../app.md) (`AppState::brush`).

## Rust concepts in this file

**Diffing against a base.** Each control reads the current value from `cur` (preset with overrides) and, when the
user changes it, writes an override only if it differs from `base` (the preset itself) — so overrides stay minimal.

## Types

### `const BUILT_IN`
[src/ui/krita_editor.rs:18](../../../src/ui/krita_editor.rs#L18)

```rust
const BUILT_IN: &str = "krita/c)_Pencil-5_Tilted";
```

What a Krita brush without a library id paints: the built-in Pencil-5.

### `const SENSORS`
[src/ui/krita_editor.rs:21](../../../src/ui/krita_editor.rs#L21)

```rust
const SENSORS: [(&str, &str); 11] = [
    ("pressure", "Pressure"),
    ("speed", "Speed"),
    ("drawingangle", "Direction"),
    ("fuzzy", "Random"),
    ("fade", "Fade"),
// …
```

The sensors this engine reads, with the names the editor shows.

### `const MODES`
[src/ui/krita_editor.rs:36](../../../src/ui/krita_editor.rs#L36)

```rust
const MODES: [&str; 5] = ["Multiply", "Add", "Maximum", "Minimum", "Difference"];
```

The ways two sensors' values can combine (multiply, add, max, min, difference).

### `enum TipChange`
[src/ui/krita_editor.rs:470](../../../src/ui/krita_editor.rs#L470)

What the tip menu did to the user's tips.

| Variant | Meaning |
|---|---|
| `Added(String)` | Made, and to be picked. |
| `Renamed(String, String)` | A tip renamed: old file name, new file name. Edits naming it follow it. |
| `Deleted(Vec<String>)` | Tips deleted, by file name. Edits naming them go back to their preset's tip. |

## Free functions

### `sensor_name`
[src/ui/krita_editor.rs:38](../../../src/ui/krita_editor.rs#L38)

```rust
fn sensor_name(id: &str) -> &str
```

The editor's display name for a sensor id.

### `r3`
[src/ui/krita_editor.rs:43](../../../src/ui/krita_editor.rs#L43)

```rust
fn r3(v: f64) -> f64
```

Round a slider's value so an override reads like Krita's own.

### `krita_editor`
[src/ui/krita_editor.rs:47](../../../src/ui/krita_editor.rs#L47)

```rust
pub fn krita_editor(state: &mut AppState, ui: &mut egui::Ui)
```

Draws the whole editor for the current Krita brush: works out the base preset and the current one with overrides,
then the save row, painting mode, tip, texture and each curve option; stores any changed overrides back on the
brush.

### `save_row`
[src/ui/krita_editor.rs:136](../../../src/ui/krita_editor.rs#L136)

```rust
fn save_row(ui: &mut egui::Ui, name: &str, o: &mut Vec<(String, String)>, save_as: &mut Option<String>)
```

Reset, and Save as new with its name field.

### `painting`
[src/ui/krita_editor.rs:180](../../../src/ui/krita_editor.rs#L180)

```rust
fn painting(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>) -> bool
```

Build-up or wash, and wash's flow. Returns whether it washes.

### `tip`
[src/ui/krita_editor.rs:216](../../../src/ui/krita_editor.rs#L216)

```rust
fn tip(
    state: &mut AppState,
    ui: &mut egui::Ui,
    base: &Preset,
    cur: &Preset,
    o: &mut Vec<(String, String)>,
    tips: &[String],
    diameter: f64,
) -> bool
```

The tip: which, its shape if generated, angle and spacing. Returns whether it is generated.

### `texture`
[src/ui/krita_editor.rs:386](../../../src/ui/krita_editor.rs#L386)

```rust
fn texture(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>) -> bool
```

The paper texture, for a preset that has one. Returns whether it is on.

### `option`
[src/ui/krita_editor.rs:429](../../../src/ui/krita_editor.rs#L429)

```rust
fn option(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>, spec: &OptionSpec, label: &str, strength: bool)
```

One curve option: on or off, strength, the sensors it reads, and the curve of the one picked.

### `write_option`
[src/ui/krita_editor.rs:459](../../../src/ui/krita_editor.rs#L459)

```rust
fn write_option(base: &Preset, o: &mut Vec<(String, String)>, spec: &OptionSpec, d: &OptionData)
```

Keep an option's changed data as overrides.

### `add_tip_menu`
[src/ui/krita_editor.rs:480](../../../src/ui/krita_editor.rs#L480)

```rust
fn add_tip_menu(state: &mut AppState, ui: &mut egui::Ui) -> Option<anyhow::Result<TipChange>>
```

The "+" beside the tip list: a tip of your own, from a picture or from what is selected (it joins the tips every brush can pick), and My tips, where the ones made so far are renamed or deleted.

### `my_tips`
[src/ui/krita_editor.rs:537](../../../src/ui/krita_editor.rs#L537)

```rust
fn my_tips(state: &mut AppState, ui: &mut egui::Ui, mine: &[String]) -> Option<anyhow::Result<TipChange>>
```

The tips the user made, each with its name to edit and a delete, and Delete all, asked first. Brushes already saved keep their own copy of a tip, so they paint on whatever happens here.

### `retip`
[src/ui/krita_editor.rs:593](../../../src/ui/krita_editor.rs#L593)

```rust
fn retip(o: &mut Vec<(String, String)>, from: &str, to: Option<&str>)
```

Overrides `o` that name tip `from` follow it to `to`, or, with `None`, are dropped, so the brush goes back to its preset's own tip.

### `retip_others`
[src/ui/krita_editor.rs:613](../../../src/ui/krita_editor.rs#L613)

```rust
fn retip_others(state: &mut AppState, from: &str, to: Option<&str>)
```

`retip` for the pen slots' and other tools' brushes; the brush in hand is the editor's to write back.

### `colour_options`
[src/ui/krita_editor.rs:624](../../../src/ui/krita_editor.rs#L624)

```rust
fn colour_options(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>)
```

Hue, Saturation and Value under one fold: the colour varying dab by dab, about the paint colour.

### `follows_stroke`
[src/ui/krita_editor.rs:644](../../../src/ui/krita_editor.rs#L644)

```rust
fn follows_stroke(d: &OptionData) -> bool
```

Whether Rotation follows the stroke's direction.

### `follow_stroke`
[src/ui/krita_editor.rs:650](../../../src/ui/krita_editor.rs#L650)

```rust
fn follow_stroke(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>)
```

The tip turned to the way the stroke goes, like a chisel or a stick of charcoal: Rotation following Direction, without digging into Response.

### `flip_axes`
[src/ui/krita_editor.rs:693](../../../src/ui/krita_editor.rs#L693)

```rust
fn flip_axes(ui: &mut egui::Ui, base: &Preset, cur: &Preset, o: &mut Vec<(String, String)>)
```

Which ways Flip turns the tip over, under its option. On with neither picked would flip nothing, so left/right is picked for it.

### `option_body`
[src/ui/krita_editor.rs:714](../../../src/ui/krita_editor.rs#L714)

```rust
fn option_body(ui: &mut egui::Ui, d: &mut OptionData, spec: &OptionSpec, strength: bool)
```

The inside of one curve option: strength slider, "use same curve" and combine mode, a checkbox per sensor, and the
curve editor for the picked sensor.

## Tests

### `mod tests`

Run with `cargo test ui::krita_editor::tests` · 1 tests

| Test | What it checks |
|---|---|
| [`edits_follow_a_renamed_tip_and_drop_a_deleted_one`](../../../src/ui/krita_editor.rs#L799) | An edit naming a tip follows it to its new name, and lets go of it once the tip is deleted; other overrides stay. |
