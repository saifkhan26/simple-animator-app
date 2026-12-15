# `src/tools/krita/hsv.rs` — colour jitter: a brush's colour varying dab by dab

> **Source:** [src/tools/krita/hsv.rs](../../../../src/tools/krita/hsv.rs) · **Module:** `crate::tools::krita::hsv` · **Size:** 211 lines · Line links as of commit `105fb23`

## What this file is for

Krita brushes can vary their colour as they paint: each dab's hue, saturation or value is nudged a little,
driven by a sensor (usually *Random*, so the stroke flickers around the paint colour like a real pastel or
charcoal does). In the brush editor this is the **Colour** fold (Hue, Saturation, Value).

This file is a port of the two pieces of Krita that do it: `KisHSVOption` (turns the option's sensor reading
into a number from -1 to 1, see [`hue_param`](#hue_param) and [`size_param`](#size_param)) and the
`hsv_adjustment` colour transformation (moves one colour by those numbers, see [`transform`](#transform)). The
maths is copied in single precision (`f32`) and with Krita's own rounding, so a dab comes out the same 8-bit
colour Krita would give it.

The stroke (`KritaStroke::dab_color` in `mod.rs`) calls this once per dab, starting from the stroke's own
colour each time, so the colour wanders *about* the paint colour rather than drifting away from it. Wash-mode
brushes can't use it (they pool every dab into one single-colour buffer), and the preset loader refuses that
combination by name.

## Types

### `struct Adjust`
[src/tools/krita/hsv.rs:17](../../../../src/tools/krita/hsv.rs#L17)

The transformation's `h`, `s` and `v` parameters, each -1..=1. An option that is off never sets its own, which stays at the constructor's 0.

| Field | Type | Meaning |
|---|---|---|
| `h` | `f64` | Hue shift, -1..=1: a half turn of the colour wheel either way. |
| `s` | `f64` | Saturation change, -1 (grey) ..= 1 (about four times as vivid). |
| `v` | `f64` | Value change, -1 (towards black) ..= 1 (towards white). |

## Free functions

### `size_param`
[src/tools/krita/hsv.rs:27](../../../../src/tools/krita/hsv.rs#L27)

```rust
pub fn size_param(option: &CurveOption, info: &PaintInfo) -> f64
```

`KisHSVOption::apply` for the Saturation and Value options: the size-like value, with the strength applied a second time to centre it, mapped to -1..=1. Krita does exactly this, so a strength below 1 both scales the sensor and narrows the swing about the middle.

### `hue_param`
[src/tools/krita/hsv.rs:36](../../../../src/tools/krita/hsv.rs#L36)

```rust
pub fn hue_param(option: &CurveOption, info: &PaintInfo) -> f64
```

`KisHSVOption::apply` for the Hue option: rotation-like, about no turn.

### `to_float`
[src/tools/krita/hsv.rs:41](../../../../src/tools/krita/hsv.rs#L41)

```rust
fn to_float(v: u8) -> f32
```

`KoColorSpaceMaths<quint8, float>::scaleToA`: `KoLuts::Uint8ToFloat`.

### `from_float`
[src/tools/krita/hsv.rs:47](../../../../src/tools/krita/hsv.rs#L47)

```rust
fn from_float(v: f32) -> u8
```

`KoColorSpaceMaths<float, quint8>::scaleToA`: clamped, then `float2int`, which adds a half and truncates.

### `normalize_degrees`
[src/tools/krita/hsv.rs:53](../../../../src/tools/krita/hsv.rs#L53)

```rust
fn normalize_degrees(a: f32) -> f32
```

`normalizeAngleDegrees`, in single precision.

### `write_rgb`
[src/tools/krita/hsv.rs:63](../../../../src/tools/krita/hsv.rs#L63)

```rust
fn write_rgb(rgb: &mut [f32; 3], sextant: i32, x: f32, m: f32, big_m: f32)
```

`writeRGBSimple`. A sextant out of range writes nothing.

### `hsv_transform`
[src/tools/krita/hsv.rs:76](../../../../src/tools/krita/hsv.rs#L76)

```rust
fn hsv_transform(rgb: &mut [f32; 3], dh: f32, ds: f32, dv: f32)
```

`HSVTransform<HSVPolicy>`.

### `transform`
[src/tools/krita/hsv.rs:141](../../../../src/tools/krita/hsv.rs#L141)

```rust
pub fn transform(color: [u8; 3], adjust: &Adjust) -> [u8; 3]
```

`KisHSVAdjustment::transform` on one RGBA8 pixel's colour, as the HSV options set it up: type HSV, not colorize, compatibility mode off.

## Tests

### `mod tests`

Run with `cargo test tools::krita::hsv::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`no_adjustment_keeps_the_colour`](../../../../src/tools/krita/hsv.rs#L153) | No adjustment keeps the colour. |
| [`a_half_turn_of_hue_takes_red_to_cyan`](../../../../src/tools/krita/hsv.rs#L160) | A half turn of hue takes red to cyan. |
| [`value_moves_towards_black_or_white_and_takes_chroma_with_it`](../../../../src/tools/krita/hsv.rs#L170) | Value moves towards black or white and takes chroma with it. |
| [`saturation_grows_nonlinearly_and_is_capped`](../../../../src/tools/krita/hsv.rs#L182) | Saturation grows nonlinearly and is capped. |
| [`the_size_like_options_centre_on_zero`](../../../../src/tools/krita/hsv.rs#L192) | The size like options centre on zero. |
