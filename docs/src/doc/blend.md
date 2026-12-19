# `src/doc/blend.rs` — layer blend modes

> **Source:** [src/doc/blend.rs](../../../src/doc/blend.rs) · **Module:** `crate::doc::blend` · **Size:** 667 lines · Line links as of commit `a106d60`

## What this file is for

**Layer blend modes**: how a layer's colours mix with what is under it — 26 of them, in the menu's six groups:
Normal, Darken, Lighten, Contrast, Difference and Color components. This file is the one place that defines them: the
enum stored on each [`Layer`](layer.md), the groups, each mode's name and hint for the Layers panel, its Krita
`compositeop` name, and its formula.

Most modes are *separable*: red, green and blue mix one at a time through `BlendMode::mix(cb, cs)` — `cb` the
backdrop's channel, `cs` the layer's, both unmultiplied 0–1. Hue, Saturation, Color, Luminosity, Darker Color and
Lighter Color need the whole colour; `BlendMode::mix_rgb` handles those and passes the rest to `mix`. Either way the
result is composited the way the W3C Compositing spec, Krita and Photoshop do it:

```text
αo = αs + αb·(1 − αs)
co = (αs·(1 − αb)·cs + αb·(1 − αs)·cb + αs·αb·B(cb, cs)) / αo
```

So a layer over nothing shows as itself, and its transparent pixels leave the backdrop alone. `blend_px` is that
formula for one RGBA8 pixel, used by the CPU compositor ([io/composite.rs](../io/composite.md)) for export, merged
group images and merge down. The canvas runs the same formula on the GPU in `ui/canvas_blend.wgsl`, which keeps a
copy of `mix` in step with this one ([ui/canvas_gpu.rs](../ui/canvas_gpu.md)).

- **Stored as:** the variant's index in the `.anim` (postcard). New modes go at the end, never in between; a test
  pins the numbers. The menu's order is separate: `GROUPS`.
- **Same as Krita:** where programs differ, a mode is the one Krita gives the same name (Soft Light and Hard Mix are
  the Photoshop kinds). `kra_blend_check` in [io/kra/mod.rs](../io/kra/mod.md) writes a `.kra` per mode to compare
  with Krita's own render; every mode was within 2 levels of 255 of Krita 5.2.9 (2026-12-19).
- **Groups:** always Normal. A blend mode inside a group mixes with the group's own layers only.
- **To add a mode:** a variant at the end, a place in `GROUPS` and `ALL`, a row in each `match`, a case in the
  shader's `mix_channel` (or `mix_rgb`, for one that needs the whole colour), an icon in `ui::shell::blend_icon`, and
  the tests' expected values.

## How it connects

- **Used by:** [doc/layer.rs](layer.md) (`Layer::blend`), [io/composite.rs](../io/composite.md),
  [ui/canvas_gpu.rs](../ui/canvas_gpu.md), [io/kra/mod.rs](../io/kra/mod.md), [krita_link.rs](../krita_link.md),
  [ui/shell.rs](../ui/shell.md) (the Layers panel's menu and row marks), [app.rs](../app.md) (`set_selected_blend`).

## Rust concepts in this file

**`#[derive(Default)]` with `#[default]`.** Marks which enum variant `BlendMode::default()` returns — Normal — so a
layer read from an older file, where the field is missing, gets it.
More: [Traits and derive](../../rust-primer.md#traits-and-derive)

## Types

### `enum BlendMode`
[src/doc/blend.rs:38](../../../src/doc/blend.rs#L38)

How a layer mixes with what is under it. Groups are always Normal.

The `.anim` file stores the variant's index, so new modes go at the end, never in between, and none is ever removed. The menu's order is `BlendMode::GROUPS`'s.

In the formulas `cb` is the backdrop's channel and `cs` the layer's, 0–1.

| Variant | Meaning |
|---|---|
| `Normal` | Covers what is under it. |
| `Multiply` | Darkens: `cb × cs`. White vanishes. For shadows. |
| `Screen` | Lightens: `cb + cs − cb × cs`. Black vanishes. For light. |
| `Add` | **Linear Dodge** in the menu. Lightens harder: `cb + cs`, clamped to white. For glows. |
| `Overlay` | Contrast: multiply where the backdrop is dark, screen where it is light; mid grey vanishes. |
| `Darken` | The darker of the two: `min(cb, cs)`. White vanishes. |
| `ColorBurn` | Darkens with richer colour: `1 − (1 − cb) / cs`, see [`burn`](#burn). White vanishes. |
| `LinearBurn` | Darkens harder than Multiply: `cb + cs − 1`, clamped to black. White vanishes. |
| `DarkerColor` | Whichever whole colour has the lower [`luma`](#luma), unmixed. |
| `Lighten` | The lighter of the two: `max(cb, cs)`. Black vanishes. |
| `ColorDodge` | Lightens with richer colour: `cb / (1 − cs)`, see [`dodge`](#dodge). Black vanishes. |
| `LighterColor` | Whichever whole colour has the higher [`luma`](#luma), unmixed. |
| `SoftLight` | A gentler Overlay, Photoshop's kind: `cb − (1 − 2cs) × cb × (1 − cb)` for a dark layer, `cb + (2cs − 1) × (√cb − cb)` for a light one; mid grey vanishes. |
| `HardLight` | Overlay with the two swapped: the layer decides, see [`hard_light`](#hard_light). Mid grey vanishes. |
| `VividLight` | Color Burn by `2cs` where the layer is dark, Color Dodge by `2cs − 1` where it is light; mid grey vanishes. |
| `LinearLight` | `cb + 2cs − 1`, clamped: Linear Burn with the layer's darks, Linear Dodge with its lights. Mid grey vanishes. |
| `PinLight` | `cb` held between `2cs − 1` and `2cs`; mid grey vanishes. |
| `HardMix` | Each channel fully on where `cb + cs` passes 1, else fully off: see [`HARD_MIX_AT`](#const-hard_mix_at). |
| `Difference` | `. Black vanishes, white inverts. |
| `Exclusion` | `cb + cs − 2 × cb × cs`. Black vanishes, white inverts, mid grey turns everything grey. |
| `Subtract` | `cb − cs`, clamped to black. Black vanishes. |
| `Divide` | `cb / cs`, clamped to white; black stays black. White vanishes. |
| `Hue` | The layer's hue, with the [`spread`](#spread) and [`luma`](#luma) of what is under it. |
| `Saturation` | The layer's spread, with the hue and luma of what is under it. |
| `Color` | The layer's hue and spread, with the luma of what is under it. For colouring a grey drawing. |
| `Luminosity` | The layer's luma, with the hue and spread of what is under it. |

### `const BlendMode::GROUPS`
[src/doc/blend.rs:71](../../../src/doc/blend.rs#L71)

```rust
pub const GROUPS: [(&'static str, &'static [BlendMode]); 6] = [
    ("Normal", &[BlendMode::Normal]),
    (
        "Darken",
        &[
            BlendMode::Darken,
// …
```

The modes as the menu shows them: each group's heading and its modes.

### `const BlendMode::ALL`
[src/doc/blend.rs:126](../../../src/doc/blend.rs#L126)

```rust
pub const ALL: [BlendMode; 26] = [
    BlendMode::Normal,
    BlendMode::Darken,
    BlendMode::Multiply,
    BlendMode::ColorBurn,
    BlendMode::LinearBurn,
// …
```

Every mode, in the order the menu lists them.

### `const HARD_MIX_AT`
[src/doc/blend.rs:363](../../../src/doc/blend.rs#L363)

```rust
const HARD_MIX_AT: f32 = 1.0 + 0.5 / 255.0;
```

Hard Mix turns a channel on past a sum of 1. Half a level above it, so two 8-bit colours that add up to exactly white land on the same side however the sum rounds, here and on the GPU.

## `impl BlendMode`

### `BlendMode::label`
[src/doc/blend.rs:155](../../../src/doc/blend.rs#L155)

```rust
pub fn label(self) -> &'static str
```

The mode's name, as the Layers panel's menu shows it.

### `BlendMode::hint`
[src/doc/blend.rs:187](../../../src/doc/blend.rs#L187)

```rust
pub fn hint(self) -> &'static str
```

What the mode is for, in a sentence: the menu's hover text.

### `BlendMode::krita_id`
[src/doc/blend.rs:219](../../../src/doc/blend.rs#L219)

```rust
pub fn krita_id(self) -> &'static str
```

Krita's name for the mode, its `compositeop` in a `.kra`.

### `BlendMode::from_krita`
[src/doc/blend.rs:252](../../../src/doc/blend.rs#L252)

```rust
pub fn from_krita(id: &str) -> Option<BlendMode>
```

The mode Krita's `compositeop` names, or `None` for one this app doesn't have. Krita's Addition is the same sum as its Linear Dodge, so both come in as `Add`.

### `BlendMode::shader_index`
[src/doc/blend.rs:260](../../../src/doc/blend.rs#L260)

```rust
pub fn shader_index(self) -> u32
```

The number the canvas shader knows the mode by: the file's, the variant's index in the enum.

### `BlendMode::in_first_five`
[src/doc/blend.rs:267](../../../src/doc/blend.rs#L267)

```rust
pub fn in_first_five(self) -> bool
```

Whether builds from when there were only five modes know this one. They read a file using any other as damaged, so it is written as a version they refuse by name (see `io::project_file`).

### `BlendMode::mix`
[src/doc/blend.rs:275](../../../src/doc/blend.rs#L275)

```rust
pub fn mix(self, cb: f32, cs: f32) -> f32
```

`B(cb, cs)` for a separable mode: one channel of the layer, `cs`, mixed with the same channel under it, `cb`, both unmultiplied in 0..=1. A mode that needs the whole colour gives the layer's own channel back; [`mix_rgb`](#blendmodemix_rgb) handles every mode.

### `BlendMode::mix_rgb`
[src/doc/blend.rs:335](../../../src/doc/blend.rs#L335)

```rust
pub fn mix_rgb(self, cb: [f32; 3], cs: [f32; 3]) -> [f32; 3]
```

`B(cb, cs)` for any mode: the layer's colour `cs` mixed with the one under it, `cb`, both unmultiplied in 0..=1.

## Free functions

### `screen`
[src/doc/blend.rs:365](../../../src/doc/blend.rs#L365)

```rust
fn screen(cb: f32, cs: f32) -> f32
```

Screen's mix, `cb + cs − cb × cs`: Multiply of the two negatives, turned back. Its own function because `hard_light` uses it too.

### `hard_light`
[src/doc/blend.rs:369](../../../src/doc/blend.rs#L369)

```rust
fn hard_light(cb: f32, cs: f32) -> f32
```

Hard Light's mix: Multiply by `2cs` where the layer is dark (`cs` up to 0.5), Screen by `2cs − 1` where it is light. Overlay is the same with the two arguments swapped.

### `burn`
[src/doc/blend.rs:378](../../../src/doc/blend.rs#L378)

```rust
fn burn(cb: f32, cs: f32) -> f32
```

Color Burn: the backdrop's distance from white, divided by the layer.

### `dodge`
[src/doc/blend.rs:389](../../../src/doc/blend.rs#L389)

```rust
fn dodge(cb: f32, cs: f32) -> f32
```

Color Dodge: the backdrop divided by the layer's distance from white.

### `luma`
[src/doc/blend.rs:400](../../../src/doc/blend.rs#L400)

```rust
fn luma(c: [f32; 3]) -> f32
```

How bright a colour looks, 0..=1.

### `spread`
[src/doc/blend.rs:405](../../../src/doc/blend.rs#L405)

```rust
fn spread(c: [f32; 3]) -> f32
```

How strong a colour is: its largest channel less its smallest.

### `with_spread`
[src/doc/blend.rs:411](../../../src/doc/blend.rs#L411)

```rust
fn with_spread(c: [f32; 3], s: f32) -> [f32; 3]
```

`c` stretched or squeezed to a `spread` of `s`, its smallest channel at nothing: its hue at that strength. A grey has no hue and goes to black.

### `with_luma`
[src/doc/blend.rs:422](../../../src/doc/blend.rs#L422)

```rust
fn with_luma(c: [f32; 3], l: f32) -> [f32; 3]
```

`c` made as bright as `l` (`luma`) by moving every channel alike, then pulled towards that grey as far as it takes to fit in 0..=1.

### `blend_px`
[src/doc/blend.rs:441](../../../src/doc/blend.rs#L441)

```rust
pub fn blend_px(mode: BlendMode, d: &mut [u8], s: &[u8], sa: f32)
```

Lay one pixel `s` over one pixel `d` in `mode`, with `s`'s coverage taken as `sa` (its alpha times the layer's opacity, 0..=1). Both unmultiplied RGBA8, as canvases hold them; `d` is written. Rounds as the plain "over" in `io::composite` does.

## Tests

### `mod tests`

Run with `cargo test doc::blend::tests` · 11 tests

| Test | What it checks |
|---|---|
| [`the_file_s_numbers_never_move`](../../../src/doc/blend.rs#L472) | Each variant's index is the one older files already use, and only the first five count as `in_first_five`. |
| [`the_menu_s_groups_hold_every_mode_once_in_order`](../../../src/doc/blend.rs#L511) | `GROUPS` read end to end is `ALL`, with no mode, label or Krita name twice. |
| [`each_mode_mixes_as_its_formula_says`](../../../src/doc/blend.rs#L521) | Normal, Multiply, Screen, Add and Overlay at a few values worked out by hand. |
| [`the_darkening_and_lightening_modes_mix_as_their_formulas_say`](../../../src/doc/blend.rs#L545) | Darken, Lighten, the burns and Color Dodge at hand-worked values, pure black and white included. |
| [`the_contrast_modes_mix_as_their_formulas_say`](../../../src/doc/blend.rs#L556) | Soft Light to Hard Mix at hand-worked values; mid grey vanishes under all but Hard Mix, and two bytes that add up to 255 are off under that, every pair of them. |
| [`the_difference_modes_mix_as_their_formulas_say`](../../../src/doc/blend.rs#L586) | Difference, Exclusion, Subtract and Divide at hand-worked values. |
| [`the_whole_colour_modes_keep_what_they_say_they_keep`](../../../src/doc/blend.rs#L594) | Over 125 colours on each other: Hue, Saturation and Color keep the backdrop's luma, Luminosity takes the layer's, none leaves 0–1, a colour over itself is itself; Darker and Lighter Color return one of the two whole. |
| [`over_nothing_a_layer_shows_as_itself_and_transparent_leaves_the_backdrop`](../../../src/doc/blend.rs#L631) | In every mode, a layer over nothing shows as itself, and a transparent pixel leaves the backdrop alone. |
| [`opaque_over_opaque_is_the_mix`](../../../src/doc/blend.rs#L639) | With both opaque, `blend_px` gives the mode's bare formula, rounded to bytes. |
| [`opacity_fades_toward_the_backdrop`](../../../src/doc/blend.rs#L650) | Multiply at half opacity lands half way; at none it changes nothing. |
| [`krita_names_round_trip`](../../../src/doc/blend.rs#L659) | Every mode comes back from its own Krita name; `add` reads as Linear Dodge, and a mode this app lacks as `None`. |

**Test helpers** (used only by the tests above):

- [`over`](../../../src/doc/blend.rs#L465) — `blend_px` on one pixel, the layer's alpha times an opacity.
- [`mixes`](../../../src/doc/blend.rs#L537) — `mix` at a few (backdrop, layer) pairs, to a millionth.
