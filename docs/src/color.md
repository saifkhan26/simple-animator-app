# `src/color.rs` — HSL colours and colour harmonies

> **Source:** [src/color.rs](../../src/color.rs) · **Module:** `crate::color` · **Size:** 750 lines · Line links as of commit `4d6fee6`

## What this file is for

The UI talks about colours in **HSL** (hue, saturation, lightness) — the same `hsl(210, 50%, 40%)`
you know from CSS, computed directly on the sRGB byte values exactly as browsers do. Everything else
in the app (pixels, the palette, preferences, exports, Krita) stores plain 8-bit RGB bytes, because
that's what the GPU and file formats want; this file converts between the two.

It also builds **colour harmonies** for the Color panel: given a base colour, a scheme such as
*Complementary* or *Triadic* lays out related colours around the colour wheel, and you can paint with
any member.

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
[src/color.rs:251](../../src/color.rs#L251)

Which colours the Color panel offers alongside the base.

| Variant | Meaning |
|---|---|
| `Complementary` | The base and the hue opposite it. |
| `Monochromatic` | Five lightnesses of the base hue, darkest first. |
| `Analogous` | The base flanked by its neighbours on the wheel. |
| `Triadic` | Three hues a third of the wheel apart. |
| `Tetradic` | Two complementary pairs: the base, a hue beside it, and their opposites — a rectangle on the wheel. |

### `const Harmony::ALL`
[src/color.rs:268](../../src/color.rs#L268)

```rust
pub const ALL: [Harmony; 5] = [
    Harmony::Complementary,
    Harmony::Monochromatic,
    Harmony::Analogous,
    Harmony::Triadic,
    Harmony::Tetradic,
// …
```

Every harmony scheme, in the order the scheme picker lists them.

### `const ANALOG_SPREAD`
[src/color.rs:308](../../src/color.rs#L308)

```rust
pub const ANALOG_SPREAD: std::ops::RangeInclusive<f32> = 5.0..=90.0;
```

Spread limits, in degrees for the hue schemes and lightness for the monochrome step. The lower ends keep members from collapsing onto the base.

### `const TETRA_SPREAD`
[src/color.rs:309](../../src/color.rs#L309)

```rust
pub const TETRA_SPREAD: std::ops::RangeInclusive<f32> = 15.0..=165.0;
```

The allowed range of `tetra_spread`, in degrees.

### `const MONO_STEP`
[src/color.rs:310](../../src/color.rs#L310)

```rust
pub const MONO_STEP: std::ops::RangeInclusive<f32> = 0.02..=0.3;
```

The allowed range of `mono_step`, in lightness units.

### `const MONO_L`
[src/color.rs:313](../../src/color.rs#L313)

```rust
const MONO_L: std::ops::RangeInclusive<f32> = 0.03..=0.97;
```

How far from black and white the monochrome steps may go, so the ends of a set stay colours rather than all turning into the same black.

### `struct HarmonySet`
[src/color.rs:322](../../src/color.rs#L322)

A harmony laid around a base colour, and which member the brush is on.

The set is its own thing, not a view of the brush: picking a member sets the brush but leaves the set where it is, so you can hop between its colours while painting. It moves when you drag on the wheel, or when the brush colour changes from somewhere else (`HarmonySet::rebase`).

| Field | Type | Meaning |
|---|---|---|
| `scheme` | `Harmony` | Which harmony this set uses. |
| `base` | `Hsl` | The colour the set is built around. |
| `active` | `usize` | The member the brush is painting with. |
| `analog_spread` | `f32` | Degrees between the base and each neighbour in the Analogous scheme (5–90). |
| `tetra_spread` | `f32` | Degrees between the base and the hue beside it in the Tetradic scheme (15–165). |
| `mono_step` | `f32` | Lightness step between neighbours in the Monochromatic scheme (0.02–0.3). |

### `const MIX_CELLS`
[src/color.rs:452](../../src/color.rs#L452)

```rust
pub const MIX_CELLS: std::ops::RangeInclusive<usize> = 2..=40;
```

How many columns, and how many rows, a `ColorMix` can have.

### `struct ColorMix`
[src/color.rs:458](../../src/color.rs#L458)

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
[src/color.rs:276](../../src/color.rs#L276)

```rust
pub fn label(self) -> &'static str
```

The scheme's display name.

### `Harmony::base_index`
[src/color.rs:288](../../src/color.rs#L288)

```rust
pub fn base_index(self) -> usize
```

Which member of the scheme is the base colour. Analogous and Monochromatic put it in the middle, so the
swatch row reads left to right around it.

### `Harmony::len`
[src/color.rs:296](../../src/color.rs#L296)

```rust
pub fn len(self) -> usize
```

How many colours the scheme has (2, 3, 4 or 5).

## `impl HarmonySet`

### `HarmonySet::new`
[src/color.rs:333](../../src/color.rs#L333)

```rust
pub fn new(scheme: Harmony, rgb: [u8; 3]) -> Self
```

A new set around RGB colour `rgb` with default spreads (30° analogous, 60° tetradic, 0.15 monochrome
step), painting with the base.

### `HarmonySet::len`
[src/color.rs:344](../../src/color.rs#L344)

```rust
pub fn len(&self) -> usize
```

How many members the set has.

### `HarmonySet::set_scheme`
[src/color.rs:349](../../src/color.rs#L349)

```rust
pub fn set_scheme(&mut self, scheme: Harmony)
```

Switches to another scheme around the same base; the brush goes back to the base member.

### `HarmonySet::offset`
[src/color.rs:355](../../src/color.rs#L355)

```rust
fn offset(&self, i: usize) -> f32
```

The hue offset of member `i` from the base: e.g. Complementary `[0, 180]`, Triadic `[0, 120, 240]`,
Analogous `[−spread, 0, +spread]`, Tetradic a rectangle `[0, spread, 180, 180+spread]`.

### `HarmonySet::members`
[src/color.rs:371](../../src/color.rs#L371)

```rust
pub fn members(&self) -> Vec<Hsl>
```

Every colour of the set. For Monochromatic: five lightnesses of the base hue (base unclamped so a black
base still matches the brush; the others kept between 3% and 97%). For the others: the base with each
member's hue offset applied.

### `HarmonySet::member`
[src/color.rs:392](../../src/color.rs#L392)

```rust
pub fn member(&self, i: usize) -> Hsl
```

Member `i` (clamped to the last member).

### `HarmonySet::active_rgb`
[src/color.rs:396](../../src/color.rs#L396)

```rust
pub fn active_rgb(&self) -> [u8; 3]
```

The RGB colour of the member the brush is painting with.

### `HarmonySet::pick`
[src/color.rs:401](../../src/color.rs#L401)

```rust
pub fn pick(&mut self, i: usize)
```

Paints with member `i`; the set itself doesn't move.

### `HarmonySet::move_member`
[src/color.rs:409](../../src/color.rs#L409)

```rust
pub fn move_member(&mut self, i: usize, h: f32, s: f32)
```

Member `i` dragged on the wheel to hue `h`, saturation `s`. Fixed shapes rotate as a whole; dragging an
Analogous or Tetradic flank changes the spread instead, keeping the base. Saturation is shared, so it
moves every member.

### `HarmonySet::set_member_lightness`
[src/color.rs:431](../../src/color.rs#L431)

```rust
pub fn set_member_lightness(&mut self, i: usize, l: f32)
```

Sets member `i`'s lightness. Hue schemes share one lightness; for a monochrome step other than the base
it changes the step size instead.

### `HarmonySet::rebase`
[src/color.rs:445](../../src/color.rs#L445)

```rust
pub fn rebase(&mut self, rgb: [u8; 3])
```

The brush colour changed from outside the panel (eyedropper, swatch, paste, tool switch): rebuilds the
set around the new colour (keeping hue/saturation where RGB can't say them) and selects the base.

## `impl Default for ColorMix`

### `ColorMix::default`
[src/color.rs:471](../../src/color.rs#L471)

```rust
fn default() -> Self
```

White, orange, blue and black in the corners, on a grid of 12 columns and 10 rows.

## `impl ColorMix`

### `ColorMix::clamped`
[src/color.rs:484](../../src/color.rs#L484)

```rust
pub fn clamped(mut self) -> Self
```

With the grid held to `MIX_CELLS`, for one read from the prefs.

### `ColorMix::at`
[src/color.rs:493](../../src/color.rs#L493)

```rust
pub fn at(&self, col: usize, row: usize) -> [u8; 3]
```

The colour of a cell. Mixed on the sRGB bytes, as the canvas blends paint: half way between two corners is what one at 50% opacity over the other comes out as. The corner cells are the corners exactly.

### `ColorMix::pick`
[src/color.rs:506](../../src/color.rs#L506)

```rust
pub fn pick(&mut self, col: usize, row: usize) -> [u8; 3]
```

Paint with a cell: remembers it as the one picked, and returns its colour.

### `ColorMix::lit`
[src/color.rs:512](../../src/color.rs#L512)

```rust
pub fn lit(&self, brush: [u8; 3]) -> Option<(usize, usize)>
```

The cell last picked, while `brush` is still its colour.

### `ColorMix::set_corner`
[src/color.rs:518](../../src/color.rs#L518)

```rust
pub fn set_corner(&mut self, i: usize, rgb: [u8; 3])
```

Give corner `i` a colour, keeping the one it had for `ColorMix::restore_corner`. Its own colour again changes nothing.

### `ColorMix::can_restore`
[src/color.rs:525](../../src/color.rs#L525)

```rust
pub fn can_restore(&self, i: usize) -> bool
```

Whether corner `i` has an earlier colour to go back to.

### `ColorMix::restore_corner`
[src/color.rs:530](../../src/color.rs#L530)

```rust
pub fn restore_corner(&mut self, i: usize)
```

Put back what corner `i` held before. Again, and it swaps back.

## Tests

### `mod tests`

Run with `cargo test color::tests` · 16 tests

| Test | What it checks |
|---|---|
| [`every_8_bit_colour_survives_the_round_trip`](../../src/color.rs#L546) | Every 8 bit colour survives the round trip. |
| [`primaries_land_where_css_puts_them`](../../src/color.rs#L559) | Primaries land where css puts them. |
| [`greys_black_and_white_keep_the_previous_hue`](../../src/color.rs#L569) | Greys black and white keep the previous hue. |
| [`a_value_that_already_rounds_to_the_bytes_does_not_drift`](../../src/color.rs#L581) | A value that already rounds to the bytes does not drift. |
| [`every_format_writes_what_paste_reads`](../../src/color.rs#L589) | Every format writes a colour its own way, and reads back as the colour it was. |
| [`a_mix_runs_evenly_between_its_corners`](../../src/color.rs#L607) | The corners come out exactly, the cells between them step evenly, and half way is the average of the bytes. |
| [`a_corner_goes_back_to_what_it_held`](../../src/color.rs#L621) | A corner goes back to what it held. |
| [`the_picked_cell_is_lit_while_the_brush_has_its_colour`](../../src/color.rs#L637) | A cell stays lit only while the brush has its colour, so a changed corner, grid or brush puts it out. |
| [`pasted_colours_in_every_form`](../../src/color.rs#L647) | Pasted colours in every form. |
| [`each_scheme_lays_its_hues_around_the_base`](../../src/color.rs#L667) | Each scheme lays its hues around the base. |
| [`picking_a_member_leaves_the_set_in_place`](../../src/color.rs#L685) | Picking a member leaves the set in place. |
| [`dragging_a_fixed_member_turns_the_whole_set`](../../src/color.rs#L694) | Dragging a fixed member turns the whole set. |
| [`dragging_a_flank_opens_the_spread_and_holds_the_base`](../../src/color.rs#L704) | Dragging a flank opens the spread and holds the base. |
| [`a_monochrome_tick_sets_the_step`](../../src/color.rs#L722) | A monochrome tick sets the step. |
| [`a_black_monochrome_base_still_matches_the_brush`](../../src/color.rs#L734) | A black monochrome base still matches the brush. |
| [`rebase_moves_the_set_onto_the_new_colour`](../../src/color.rs#L741) | Rebase moves the set onto the new colour. |

**Test helpers** (used only by the tests above):

- [`close`](../../src/color.rs#L541) — Close.
- [`hues`](../../src/color.rs#L662) — Hues.
