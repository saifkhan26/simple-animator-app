# `src/color.rs` — HSL colours and colour harmonies

> **Source:** [src/color.rs](../../src/color.rs) · **Module:** `crate::color` · **Size:** 1074 lines · Line links as of commit `a106d60`

## What this file is for

The UI talks about colours in **HSL** (hue, saturation, lightness) — the same `hsl(210, 50%, 40%)`
you know from CSS, computed directly on the sRGB byte values exactly as browsers do. Everything else
in the app (pixels, the palette, preferences, exports, Krita) stores plain 8-bit RGB bytes, because
that's what the GPU and file formats want; this file converts between the two.

It also builds **colour harmonies** for the Brush panel's wheel: given a base colour, a scheme such as
*Complementary* or *Triad* lays out five related colours (points 1, 2, the base, 4 and 5) around the
wheel, and you can paint with any of them. After that every point moves on its own (on the wheel, a point
other than the base slides only along its own line from the centre, see [ui/color_wheel.rs](ui/color_wheel.md)): each one stores
where it sits *relative to the base* (hue, saturation and lightness offsets), so moving the base carries
the whole set along with its shape, while moving any other point changes only that point. A locked point
stores its colour outright instead and stays put.

And it parses colours typed or pasted as text — `hsl(…)`, `rgb(…)` or hex `#RRGGBB` — so a colour
copied from another app lands correctly.

**How a colour is written is a setting.** [`ColorFormat`](#enum-colorformat) (HSL, RGB or Hex, under
Settings › Appearance) decides what `fmt_rgb` and `Hsl::shown` return, and so every readout in the app. It
only changes text and fields: the wheel stays an HSL wheel, and what is stored stays RGB bytes.

Last, [`ColorMix`](#struct-colormix) is the grid behind the Color mix panel: four corner colours, and the
colour of any cell between them.

## How it connects

- **Used by:** [ui/color_wheel.rs](ui/color_wheel.md) (the wheel and swatches),
  [ui/shell.rs](ui/shell.md) (colour fields, paste), [ui/color_mix.rs](ui/color_mix.md) (the mix's grid),
  [app.rs](app.md) (`AppState::harmony` holds a `HarmonySet`, `AppState::color_mix` a `ColorMix`).
- **Uses:** only egui's `Color32` type.

## Rust concepts in this file

**Array destructuring and `map`.** `let [r, g, b] = rgb.map(|c| c as f32 / 255.0);` converts all three
bytes to 0–1 floats and unpacks them — like `const [r, g, b] = rgb.map(c => c / 255)`. Arrays have
`.map` in Rust too, returning a new fixed-size array.

**`rem_euclid` vs `%`.** In both JS and Rust `-30 % 360` is `-30`. `(-30.0).rem_euclid(360.0)` is
`330.0` — always a positive remainder, which is what wrapping an angle needs.

**Struct update with `..b`.** `Hsl { l, ..b }` makes a copy of colour `b` with a different lightness —
like `{ ...b, l }` in JS. More: [Structs](../rust-primer.md#structs)

**Ranges as values.** `pub const MONO_STEP: RangeInclusive<f32> = 0.02..=0.3;` stores a range in a
constant; `(0.0..=100.0).contains(&v)` tests membership. More:
[Strings and slices](../rust-primer.md#strings-and-slices)

**Lifetimes in `func_args<'a>`.** The returned `Vec<&'a str>` points into the input text `t: &'a str`,
so no strings are copied; the `'a` tells the compiler the results live as long as the input.
More: [Lifetimes](../rust-primer.md#lifetimes)

## Types

### `struct Hsl`
[src/color.rs:19](../../src/color.rs#L19)

A colour as hue (degrees, `0..360`), saturation and lightness (`0..=1`).

| Field | Type | Meaning |
|---|---|---|
| `h` | `f32` | Hue in degrees, 0 up to (not including) 360: 0 red, 120 green, 240 blue. |
| `s` | `f32` | Saturation 0–1 (0 is grey). |
| `l` | `f32` | Lightness 0–1 (0 black, 0.5 the pure colour, 1 white). |

### `enum ColorFormat`
[src/color.rs:116](../../src/color.rs#L116)

How the app writes colours, as text and in the fields under a wheel: Settings > Appearance. `parse_color` reads all of them back.

| Variant | Meaning |
|---|---|
| `Hsl` | `hsl(210, 50%, 40%)`, with H, S and L fields. What the app always showed, and the default. |
| `Rgb` | `rgb(51, 102, 153)`, with R, G and B fields. |
| `Hex` | `#336699`, with one text box. |

### `const ColorFormat::ALL`
[src/color.rs:124](../../src/color.rs#L124)

```rust
pub const ALL: [ColorFormat; 3] = [ColorFormat::Hsl, ColorFormat::Rgb, ColorFormat::Hex];
```

Every harmony scheme, in the order the scheme picker lists them.

### `enum Harmony`
[src/color.rs:253](../../src/color.rs#L253)

Which colours the Color panel offers alongside the base.

| Variant | Meaning |
|---|---|
| `Analogous` | The base flanked by its neighbours on the wheel. |
| `Monochromatic` | Five lightnesses of the base hue, darkest first. |
| `Triad` | Three hues a third of the wheel apart. |
| `Complementary` | The base and the hue opposite it. |
| `SplitComplementary` | The base and the two hues either side of its opposite. |
| `DoubleSplit` | Two hues either side of the base, and their opposites. |
| `Square` | Four hues a quarter of the wheel apart. |
| `Compound` | A neighbour of the base, and two hues either side of its opposite. |

### `const POINTS`
[src/color.rs:274](../../src/color.rs#L274)

```rust
pub const POINTS: usize = 5;
```

How many points a harmony set has, and which one is the base.

### `const BASE`
[src/color.rs:275](../../src/color.rs#L275)

```rust
pub const BASE: usize = 2;
```

The base's index among the points: the middle one, so the swatch row reads 1, 2, base, 4, 5.

### `const Harmony::ALL`
[src/color.rs:279](../../src/color.rs#L279)

```rust
pub const ALL: [Harmony; 8] = [
    Harmony::Analogous,
    Harmony::Monochromatic,
    Harmony::Triad,
    Harmony::Complementary,
    Harmony::SplitComplementary,
// …
```

Every harmony scheme, in the order the scheme picker lists them.

### `enum LegacyHarmony`
[src/color.rs:372](../../src/color.rs#L372)

The schemes builds before free points offered, as their prefs name them. Still written, so those builds keep reading the prefs: a name they don't know would reset every other preference.

| Variant | Meaning |
|---|---|
| `Complementary` | Opens as `Harmony::Complementary`. |
| `Monochromatic` | Opens as `Harmony::Monochromatic`. |
| `Analogous` | Opens as `Harmony::Analogous`. |
| `Triadic` | Opens as `Harmony::Triad`. |
| `Tetradic` | Opens as `Harmony::Square`. |

### `const POINT_L`
[src/color.rs:383](../../src/color.rs#L383)

```rust
const POINT_L: std::ops::RangeInclusive<f32> = 0.03..=0.97;
```

How far from black and white a point other than the base goes, so the ends of a set stay colours rather than all turning into the same black.

### `const MONO_STEP`
[src/color.rs:387](../../src/color.rs#L387)

```rust
pub const MONO_STEP: std::ops::RangeInclusive<f32> = 0.02..=0.3;
```

How far apart a monochrome set's lightnesses may be, and where they start. The lower end keeps the steps from collapsing onto the base.

### `const MONO_STEP_START`
[src/color.rs:388](../../src/color.rs#L388)

```rust
const MONO_STEP_START: f32 = 0.15;
```

The step a monochrome set starts at, and goes back to on Reset: five lightnesses 15% apart, so a mid
base spans 20% to 80%.

### `struct HarmonyPoint`
[src/color.rs:393](../../src/color.rs#L393)

One of the four points beside the base: where it sits from the base, so it moves with the base and keeps its place in the set.

| Field | Type | Meaning |
|---|---|---|
| `dh` | `f32` | Hue from the base's, in degrees. |
| `ds` | `f32` | Saturation and lightness added to the base's. |
| `dl` | `f32` | Lightness added to the base's. |
| `locked` | `bool` | Held where it is: moving the base, or another scheme, leaves it. |
| `abs_h` | `f32` | The colour it is held at while locked. |
| `abs_s` | `f32` | Its saturation while locked. |
| `abs_l` | `f32` | Its lightness while locked. |

### `struct HarmonySet`
[src/color.rs:421](../../src/color.rs#L421)

A harmony laid around a base colour, and which point the brush is on.

The set is its own thing, not a view of the brush: picking a point sets the brush but leaves the set where it is, so you can hop between its colours while painting. Moving the base takes every point that isn't locked with it, keeping where each sits from the base in hue, saturation and lightness; moving any other point moves only that one. The base moves to the brush colour when that changes from somewhere else (`HarmonySet::rebase`).

| Field | Type | Meaning |
|---|---|---|
| `scheme` | `Harmony` | Which harmony this set uses. |
| `base` | `Hsl` | The colour the set is built around. |
| `points` | `[HarmonyPoint; POINTS]` | The points by number; the base's slot, `BASE`, is unused. |
| `active` | `usize` | The member the brush is painting with. |
| `mono_step` | `f32` | Lightness between a monochrome set's neighbours. |

### `struct HarmonyRepr`
[src/color.rs:652](../../src/color.rs#L652)

`HarmonySet` in prefs: plain fields, which builds from before free points skip.

| Field | Type | Meaning |
|---|---|---|
| `scheme` | `String` | `Harmony::key`; empty in prefs written before free points. |
| `base` | `[f32; 3]` | Hue, saturation and lightness. |
| `points` | `Vec<PointRepr>` | All five, by number; the base's slot is unused. |
| `mono_step` | `f32` | `HarmonySet::mono_step`; 0 where it was never written. |

### `struct PointRepr`
[src/color.rs:666](../../src/color.rs#L666)

`HarmonyPoint` in prefs.

| Field | Type | Meaning |
|---|---|---|
| `dh` | `f32` | `HarmonyPoint::dh`. |
| `ds` | `f32` | `HarmonyPoint::ds`. |
| `dl` | `f32` | `HarmonyPoint::dl`. |
| `locked` | `bool` | `HarmonyPoint::locked`. |
| `abs` | `[f32; 3]` | Hue, saturation and lightness while locked. |

### `const MIX_CELLS`
[src/color.rs:676](../../src/color.rs#L676)

```rust
pub const MIX_CELLS: std::ops::RangeInclusive<usize> = 2..=40;
```

How many columns, and how many rows, a `ColorMix` can have.

### `struct ColorMix`
[src/color.rs:682](../../src/color.rs#L682)

Four corner colours and a grid of the colours between them: the Color mix panel. The corners go top left, top right, bottom left, bottom right.

| Field | Type | Meaning |
|---|---|---|
| `corners` | `[[u8; 3]; 4]` | The four colours: top left, top right, bottom left, bottom right. |
| `cols` | `usize` | Columns in the grid, within `MIX_CELLS`. |
| `rows` | `usize` | Rows in the grid, within `MIX_CELLS`. |
| `before` | `[Option<[u8; 3]>; 4]` | What each corner held before it last changed, to put back. |
| `picked` | `Option<(usize, usize)>` | The cell last painted with, `(column, row)`. |

## `impl Hsl`

### `Hsl::new`
[src/color.rs:26](../../src/color.rs#L26)

```rust
pub fn new(h: f32, s: f32, l: f32) -> Self
```

Makes an HSL colour, wrapping the hue into 0–360 and clamping saturation and lightness into 0–1.

### `Hsl::from_rgb`
[src/color.rs:30](../../src/color.rs#L30)

```rust
pub fn from_rgb(rgb: [u8; 3]) -> Self
```

Converts 8-bit RGB to HSL with the standard (CSS) formulas: lightness is the average of the largest
and smallest channel; saturation is their difference relative to lightness; hue depends on which
channel is largest. Greys (all channels equal) get hue 0 and saturation 0.

**Example.** `[255, 0, 0]` (red) → max 1, min 0 → `l = 0.5`, `s = 1`, hue `60 × ((0−0)/1 mod 6) = 0°`.

### `Hsl::from_rgb_keeping`
[src/color.rs:55](../../src/color.rs#L55)

```rust
pub fn from_rgb_keeping(rgb: [u8; 3], prev: Hsl) -> Self
```

Converts RGB to HSL but keeps what RGB can't express from the previous value `prev`: the hue of a
grey, and the hue and saturation of black and white. Without this the colour picker would jump to red
whenever you dragged to the centre or an end of the lightness bar. If `prev` already converts to the
same bytes it is returned unchanged, so reading the colour back every frame never drifts.

### `Hsl::to_rgb`
[src/color.rs:71](../../src/color.rs#L71)

```rust
pub fn to_rgb(self) -> [u8; 3]
```

Converts HSL back to 8-bit RGB with the standard formula: chroma `c = (1 − |2l − 1|) × s`, an
intermediate `x` based on the hue's position within its 60° sector, the sector picking which channels
get `c` and `x`, then adding `m = l − c/2` and scaling to 0–255.

### `Hsl::to_color32`
[src/color.rs:89](../../src/color.rs#L89)

```rust
pub fn to_color32(self) -> Color32
```

The colour as egui's `Color32` (opaque), for drawing UI.

### `Hsl::fmt`
[src/color.rs:95](../../src/color.rs#L95)

```rust
pub fn fmt(self) -> String
```

Formats the colour as text like `hsl(210, 50%, 40%)` — the form `parse_color` reads back.

### `Hsl::shown`
[src/color.rs:103](../../src/color.rs#L103)

```rust
pub fn shown(self) -> String
```

The colour written in the format picked in Settings.

## `impl ColorFormat`

### `ColorFormat::label`
[src/color.rs:126](../../src/color.rs#L126)

```rust
pub fn label(self) -> &'static str
```

The name on its button in Settings: "HSL", "RGB" or "Hex".

### `ColorFormat::key`
[src/color.rs:137](../../src/color.rs#L137)

```rust
pub fn key(self) -> &'static str
```

The name it is kept under in the prefs. A plain string, so a format this build doesn't know reads as HSL instead of failing the prefs and resetting every other one.

### `ColorFormat::from_key`
[src/color.rs:145](../../src/color.rs#L145)

```rust
pub fn from_key(key: &str) -> ColorFormat
```

The format kept under `key`, or HSL for a key this build doesn't know.

## Free functions

### `color_format`
[src/color.rs:157](../../src/color.rs#L157)

```rust
pub fn color_format() -> ColorFormat
```

The format colours are written in now.

### `set_color_format`
[src/color.rs:163](../../src/color.rs#L163)

```rust
pub fn set_color_format(f: ColorFormat)
```

Write colours in `f` from here on. Set each frame from `AppState::color_format`, which is what Settings changes.

### `fmt_rgb`
[src/color.rs:168](../../src/color.rs#L168)

```rust
pub fn fmt_rgb(rgb: [u8; 3]) -> String
```

Formats RGB bytes as `hsl(…)` text.

### `wrap_hue`
[src/color.rs:173](../../src/color.rs#L173)

```rust
pub fn wrap_hue(h: f32) -> f32
```

Folds any angle into 0–360 (e.g. −30 → 330, 400 → 40). The special case handles a floating-point
quirk where a tiny negative number wraps to exactly 360.

### `signed_hue`
[src/color.rs:184](../../src/color.rs#L184)

```rust
fn signed_hue(d: f32) -> f32
```

Folds an angle difference into −180…180: the shortest way round from one hue to another.

### `parse_color`
[src/color.rs:197](../../src/color.rs#L197)

```rust
pub fn parse_color(text: &str) -> Option<[u8; 3]>
```

Reads a colour from text: `hsl(h, s%, l%)`, `rgb(r, g, b)` or hex (`#RGB`, `#RRGGBB`, the `#`
optional). Commas or spaces separate parts, as in CSS, and an alpha part is ignored. Returns `None`
for anything else.

**Example.**
```rust
parse_color("#ff8000")          // Some([255, 128, 0])
parse_color("rgb(255 128 0)")   // Some([255, 128, 0])
parse_color("hsl(30, 100%, 50%)") // Some([255, 128, 0])
parse_color("orange")           // None
```

### `func_args`
[src/color.rs:230](../../src/color.rs#L230)

```rust
fn func_args<'a>(t: &'a str, names: &[&str]) -> Option<Vec<&'a str>>
```

For text like `rgb(1, 2, 3)` with a name from `names`, returns the arguments `["1", "2", "3"]` (split on
commas, spaces and the alpha `/`), as slices of the original string.

### `percent`
[src/color.rs:244](../../src/color.rs#L244)

```rust
fn percent(p: &str) -> Option<f32>
```

Reads `40%` (or a bare `40`) as `0.4`; values outside 0–100 give `None`. `bool.then_some(x)` returns
`Some(x)` only when the condition holds.

## `impl Harmony`

### `Harmony::label`
[src/color.rs:290](../../src/color.rs#L290)

```rust
pub fn label(self) -> &'static str
```

The scheme's display name.

### `Harmony::key`
[src/color.rs:304](../../src/color.rs#L304)

```rust
pub fn key(self) -> &'static str
```

The name prefs keep it under.

### `Harmony::from_key`
[src/color.rs:318](../../src/color.rs#L318)

```rust
pub fn from_key(key: &str) -> Option<Harmony>
```

The scheme kept as `key`; `None` for one this build doesn't know.

### `Harmony::layout`
[src/color.rs:325](../../src/color.rs#L325)

```rust
fn layout(self) -> [(f32, f32, f32); 4]
```

Where the four points other than the base start, from the base: hue in degrees, then saturation and lightness added to the base's. In the panel's order, 1, 2, 4, 5.

### `Harmony::legacy`
[src/color.rs:345](../../src/color.rs#L345)

```rust
pub fn legacy(self) -> LegacyHarmony
```

The nearest of the five schemes builds before free points had, for the prefs field they read.

### `Harmony::from_legacy`
[src/color.rs:357](../../src/color.rs#L357)

```rust
pub fn from_legacy(old: LegacyHarmony) -> Harmony
```

The scheme an old prefs file named, for prefs written before free points: Triadic opens as Triad and
Tetradic, a rectangle, as Square.

## `impl HarmonySet`

### `HarmonySet::new`
[src/color.rs:433](../../src/color.rs#L433)

```rust
pub fn new(scheme: Harmony, rgb: [u8; 3]) -> Self
```

A new set around RGB colour `rgb`, its four other points where `scheme` starts them, painting with the
base.

### `HarmonySet::lay_out`
[src/color.rs:446](../../src/color.rs#L446)

```rust
fn lay_out(&mut self)
```

Put every point that isn't locked where the scheme starts it.

### `HarmonySet::set_scheme`
[src/color.rs:457](../../src/color.rs#L457)

```rust
pub fn set_scheme(&mut self, scheme: Harmony)
```

Switches to another scheme around the same base. Locked points stay where they are; the brush goes back
to the base.

### `HarmonySet::reset`
[src/color.rs:465](../../src/color.rs#L465)

```rust
pub fn reset(&mut self)
```

Every point that isn't locked back where the scheme starts it.

### `HarmonySet::moved`
[src/color.rs:474](../../src/color.rs#L474)

```rust
pub fn moved(&self) -> bool
```

Whether moving the points has left the scheme's layout: what Reset would change.

### `HarmonySet::mono`
[src/color.rs:484](../../src/color.rs#L484)

```rust
pub fn mono(&self) -> bool
```

A monochrome set: a ladder of the base's lightnesses.

### `HarmonySet::is_locked`
[src/color.rs:488](../../src/color.rs#L488)

```rust
pub fn is_locked(&self, i: usize) -> bool
```

Whether point `i` is locked. Never the base, which has no lock.

### `HarmonySet::steps`
[src/color.rs:493](../../src/color.rs#L493)

```rust
fn steps(i: usize) -> f32
```

A monochrome point's steps from the base, darkest first.

### `HarmonySet::member`
[src/color.rs:497](../../src/color.rs#L497)

```rust
pub fn member(&self, i: usize) -> Hsl
```

Member `i` (clamped to the last member).

### `HarmonySet::members`
[src/color.rs:517](../../src/color.rs#L517)

```rust
pub fn members(&self) -> Vec<Hsl>
```

Every colour of the set. For Monochromatic: five lightnesses of the base hue (base unclamped so a black
base still matches the brush; the others kept between 3% and 97%). For the others: the base with each
member's hue offset applied.

### `HarmonySet::active_rgb`
[src/color.rs:521](../../src/color.rs#L521)

```rust
pub fn active_rgb(&self) -> [u8; 3]
```

The RGB colour of the member the brush is painting with.

### `HarmonySet::pick`
[src/color.rs:526](../../src/color.rs#L526)

```rust
pub fn pick(&mut self, i: usize)
```

Paints with member `i`; the set itself doesn't move.

### `HarmonySet::move_member`
[src/color.rs:534](../../src/color.rs#L534)

```rust
pub fn move_member(&mut self, i: usize, h: f32, s: f32)
```

Point `i` dragged on the wheel to hue `h`, saturation `s` (or typed into the fields). The base takes
every unlocked point with it, since they are stored as offsets from it; any other point stores its new
offset (or, locked, its new colour) and moves alone.

### `HarmonySet::set_member_lightness`
[src/color.rs:552](../../src/color.rs#L552)

```rust
pub fn set_member_lightness(&mut self, i: usize, l: f32)
```

Sets point `i`'s lightness. Only that point changes, except the base's, which takes the others with it as
moving it on the wheel does.

### `HarmonySet::toggle_lock`
[src/color.rs:572](../../src/color.rs#L572)

```rust
pub fn toggle_lock(&mut self, i: usize)
```

Lock point `i` where it is, or let it move with the base again from where it is. The base has no lock: it is what the others follow.

### `HarmonySet::rebase`
[src/color.rs:590](../../src/color.rs#L590)

```rust
pub fn rebase(&mut self, rgb: [u8; 3])
```

The brush colour changed from outside the panel (eyedropper, swatch, paste, tool switch): the base moves
onto the new colour (keeping hue/saturation where RGB can't say them), the set going with it, and the
brush is on the base.

### `HarmonySet::repr`
[src/color.rs:596](../../src/color.rs#L596)

```rust
pub fn repr(&self) -> HarmonyRepr
```

The set as prefs keep it.

### `HarmonySet::from_repr`
[src/color.rs:617](../../src/color.rs#L617)

```rust
pub fn from_repr(r: &HarmonyRepr) -> Option<Self>
```

The set prefs kept, or `None` for prefs from before free points (no scheme in it) or a scheme this build doesn't know.

## `impl Default for ColorMix`

### `ColorMix::default`
[src/color.rs:695](../../src/color.rs#L695)

```rust
fn default() -> Self
```

White, orange, blue and black in the corners, on a grid of 12 columns and 10 rows.

## `impl ColorMix`

### `ColorMix::clamped`
[src/color.rs:708](../../src/color.rs#L708)

```rust
pub fn clamped(mut self) -> Self
```

With the grid held to `MIX_CELLS`, for one read from the prefs.

### `ColorMix::at`
[src/color.rs:717](../../src/color.rs#L717)

```rust
pub fn at(&self, col: usize, row: usize) -> [u8; 3]
```

The colour of a cell. Mixed on the sRGB bytes, as the canvas blends paint: half way between two corners is what one at 50% opacity over the other comes out as. The corner cells are the corners exactly.

### `ColorMix::pick`
[src/color.rs:730](../../src/color.rs#L730)

```rust
pub fn pick(&mut self, col: usize, row: usize) -> [u8; 3]
```

Paint with a cell: remembers it as the one picked, and returns its colour.

### `ColorMix::lit`
[src/color.rs:736](../../src/color.rs#L736)

```rust
pub fn lit(&self, brush: [u8; 3]) -> Option<(usize, usize)>
```

The cell last picked, while `brush` is still its colour.

### `ColorMix::set_corner`
[src/color.rs:742](../../src/color.rs#L742)

```rust
pub fn set_corner(&mut self, i: usize, rgb: [u8; 3])
```

Give corner `i` a colour, keeping the one it had for `ColorMix::restore_corner`. Its own colour again changes nothing.

### `ColorMix::can_restore`
[src/color.rs:749](../../src/color.rs#L749)

```rust
pub fn can_restore(&self, i: usize) -> bool
```

Whether corner `i` has an earlier colour to go back to.

### `ColorMix::restore_corner`
[src/color.rs:754](../../src/color.rs#L754)

```rust
pub fn restore_corner(&mut self, i: usize)
```

Put back what corner `i` held before. Again, and it swaps back.

## Tests

### `mod tests`

Run with `cargo test color::tests` · 20 tests

| Test | What it checks |
|---|---|
| [`every_8_bit_colour_survives_the_round_trip`](../../src/color.rs#L770) | Every 8 bit colour survives the round trip. |
| [`primaries_land_where_css_puts_them`](../../src/color.rs#L783) | Primaries land where css puts them. |
| [`greys_black_and_white_keep_the_previous_hue`](../../src/color.rs#L793) | Greys black and white keep the previous hue. |
| [`a_value_that_already_rounds_to_the_bytes_does_not_drift`](../../src/color.rs#L805) | A value that already rounds to the bytes does not drift. |
| [`every_format_writes_what_paste_reads`](../../src/color.rs#L813) | Every format writes a colour its own way, and reads back as the colour it was. |
| [`a_mix_runs_evenly_between_its_corners`](../../src/color.rs#L831) | The corners come out exactly, the cells between them step evenly, and half way is the average of the bytes. |
| [`a_corner_goes_back_to_what_it_held`](../../src/color.rs#L845) | A corner goes back to what it held. |
| [`the_picked_cell_is_lit_while_the_brush_has_its_colour`](../../src/color.rs#L861) | A cell stays lit only while the brush has its colour, so a changed corner, grid or brush puts it out. |
| [`pasted_colours_in_every_form`](../../src/color.rs#L871) | Pasted colours in every form. |
| [`each_scheme_lays_five_points_round_the_base`](../../src/color.rs#L891) | Each scheme lays five points round the base. |
| [`picking_a_member_leaves_the_set_in_place`](../../src/color.rs#L915) | Picking a member leaves the set in place. |
| [`dragging_the_base_takes_the_set_with_it`](../../src/color.rs#L926) | The base takes every point with it, each keeping where it sits from the base. |
| [`a_set_laid_out_round_grey_takes_colour_with_its_base`](../../src/color.rs#L946) | A set laid out round a grey brush takes colour when its base does, rather than staying grey. |
| [`dragging_a_point_moves_only_it`](../../src/color.rs#L955) | Dragging a point moves only it. |
| [`a_locked_point_stays_put`](../../src/color.rs#L972) | A locked point stays put. |
| [`a_monochrome_tick_sets_the_step`](../../src/color.rs#L995) | A monochrome point other than the base sets the step, so dragging the last one spreads the whole ladder; the base moves it all; any point takes the whole set round the wheel. No locks, and Reset brings the first step back. |
| [`reset_puts_back_every_point_but_the_locked`](../../src/color.rs#L1020) | Reset puts back every point but the locked. |
| [`a_black_base_still_matches_the_brush`](../../src/color.rs#L1035) | A black base still matches the brush. |
| [`rebase_moves_the_base_onto_the_new_colour`](../../src/color.rs#L1042) | Rebase moves the base onto the new colour. |
| [`the_set_comes_back_from_prefs`](../../src/color.rs#L1056) | Prefs keep the set as it was left; prefs from before free points have no set, and their scheme maps over. |

**Test helpers** (used only by the tests above):

- [`close`](../../src/color.rs#L765) — Close.
- [`hues`](../../src/color.rs#L886) — Hues.
