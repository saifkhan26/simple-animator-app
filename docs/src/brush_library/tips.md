# `src/brush_library/tips.rs` — turning a picture or a selection into a brush tip

> **Source:** [src/brush_library/tips.rs](../../../src/brush_library/tips.rs) · **Module:** `crate::brush_library::tips` · **Size:** 171 lines · Line links as of commit `a106d60`

## What this file is for

When you make a brush of your own (Brush settings ▸ **New brush**, or the **+** beside the tip list in the
brush editor), the picture you pick or the pixels you selected have to become a *tip*: the little image every
dab of the brush is stamped from. A Krita brush tip is an opaque grey picture where black paints fully and
white paints nothing, so this file does that conversion and nothing else. It has no state; the brush library
(`mod.rs`) calls it and saves the result.

Three steps, each its own function:

1. **What is ink** — [`coverage_of_picture`](#coverage_of_picture) reads any picture as *coverage* (0 = nothing,
   255 = paint fully). A picture with transparency is its alpha channel, so white-on-clear works; an opaque one is
   its darkness, turned over when most of it is dark (some apps export tips white on black). A selection comes in
   already as coverage (its pixels' opacity), from `AppState::selection_coverage` in `app/select.rs`.
2. **Crop and size** — [`tip_from_coverage`](#tip_from_coverage) trims the picture to its ink plus a pixel, so
   the dab centres on what was drawn, shrinks anything over [`MAX_TIP`](#const-max_tip) pixels, and flips the
   values into Krita's convention (255 − coverage).
3. **Save** — [`tip_png`](#tip_png) encodes it, and [`tip_file_name`](#tip_file_name) picks a tidy file name
   that is not taken yet.

## Types

### `const MAX_TIP`
[src/brush_library/tips.rs:12](../../../src/brush_library/tips.rs#L12)

```rust
pub const MAX_TIP: u32 = 1024;
```

A tip's longest side, at most.

## Free functions

### `coverage_of_picture`
[src/brush_library/tips.rs:21](../../../src/brush_library/tips.rs#L21)

```rust
pub fn coverage_of_picture(img: &DynamicImage) -> GrayImage
```

The ink of a picture, as coverage (255 paints fully).

A picture with any transparency is its alpha: the shape is what is there, whatever its colour, so white ink on clear works as well as black. An opaque picture is its darkness, turned over when most of it is dark: a tip is a mark on a ground, and the ground is the larger part (white-on-black tips, as some apps export them, come out right).

### `tip_from_coverage`
[src/brush_library/tips.rs:51](../../../src/brush_library/tips.rs#L51)

```rust
pub fn tip_from_coverage(cov: &GrayImage) -> Option<GrayImage>
```

Coverage as a Krita tip: cropped to the ink with a pixel of margin, scaled to fit `MAX_TIP`, and stored the way Krita holds a mask tip (255 − coverage, opaque grey). `None` when there is no ink at all.

### `tip_png`
[src/brush_library/tips.rs:85](../../../src/brush_library/tips.rs#L85)

```rust
pub fn tip_png(tip: &GrayImage) -> anyhow::Result<Vec<u8>>
```

A tip as PNG bytes (8-bit grey, which a Krita preset can embed).

### `tip_file_name`
[src/brush_library/tips.rs:92](../../../src/brush_library/tips.rs#L92)

```rust
pub fn tip_file_name(hint: &str, taken: impl Fn(&str) -> bool) -> String
```

A file name for a tip called `hint`, not yet taken in `taken`.

## Tests

### `mod tests`

Run with `cargo test brush_library::tips::tests` · 6 tests

| Test | What it checks |
|---|---|
| [`black_ink_on_white_is_the_ink`](../../../src/brush_library/tips.rs#L118) | Black ink on white is the ink. |
| [`white_ink_on_black_is_turned_over`](../../../src/brush_library/tips.rs#L126) | White ink on black is turned over. |
| [`a_clear_picture_is_its_alpha_whatever_the_colour`](../../../src/brush_library/tips.rs#L134) | A clear picture is its alpha whatever the colour. |
| [`the_tip_is_cropped_to_its_ink_and_stored_as_krita_does`](../../../src/brush_library/tips.rs#L142) | The tip is cropped to its ink and stored as krita does. |
| [`a_big_tip_is_scaled_to_fit`](../../../src/brush_library/tips.rs#L158) | A big tip is scaled to fit. |
| [`tip_names_are_tidy_and_unique`](../../../src/brush_library/tips.rs#L165) | Tip names are tidy and unique. |

**Test helpers** (used only by the tests above):

- [`picture`](../../../src/brush_library/tips.rs#L113) — Picture.
