# `src/tools/krita/mod.rs` — Krita's pixel brush engine, ported

> **Source:** [src/tools/krita/mod.rs](../../../../src/tools/krita/mod.rs) · **Module:** `crate::tools::krita` · **Size:** 1999 lines · Line links as of commit `a106d60`

## What this file is for

A port of **Krita's pixel brush** (the `paintbrush` paint operation of the C++ painting program Krita 5.2),
faithful enough that a Krita preset (`.kpp`) paints here the way it paints in Krita — down to the bit, which
the [golden tests](../golden_tests.md) check. Only the features the shipped and importable presets use are
ported; a preset needing anything else is refused with a reason (`MUST_BE_OFF`).

This file holds the two central types:

- **`PixelBrush`** — a loaded, checked preset: its tip (bitmap, generated "auto" tip, or image pipe), the
  sensor curves for size/rotation/opacity/flow/ratio/softness/scatter/texture, spacing, precision, wash vs
  build-up mode.
- **`KritaStroke`** — one stroke painting with a `PixelBrush`: for each dab position the path walker reaches,
  it evaluates sensors (pressure, tilt, speed, distance…), decides the dab's size, angle, opacity, scatter and
  texture (`dab_at`), builds or reuses the dab's alpha mask (`dab`, with Krita's cache rules), and paints it
  (`render` for build-up straight onto the layer, or `darken` into a stroke buffer then `merge` for wash).

```text
pen samples ──► StrokeBuilder (Krita mode) ──► KritaStroke::paint_at(s)  (one per spacing step)
                                                  │  sensors → size, angle, opacity, scatter
                                                  ▼
                                               DabRequest queued
   each frame: KritaStroke::drain ──► dab mask (tip + texture) ──► render / darken+merge ──► canvas
```

### Module map of `tools/krita/`

| Page | Ports |
|---|---|
| [kpp.md](kpp.md) | reading `.kpp` preset files |
| [kpp_write.md](kpp_write.md) | writing them back |
| [edit.md](edit.md) | the brush editor's parameter overrides |
| [defaults.md](defaults.md) | Krita's default option values |
| [options.md](options.md) | the option names this port knows |
| [curve.md](curve.md) | Krita's cubic-spline sensor curves |
| [sensors.md](sensors.md) | pressure, tilt, speed, distance… sensors and `CurveOption` |
| [spacing.md](spacing.md) | dab spacing |
| [distance.md](distance.md) | the path walker that places dabs |
| [speed.md](speed.md) | the speed sensor's smoothing |
| [random.md](random.md) | Krita's random source |
| [texture.md](texture.md) | paper textures |
| [composite.md](composite.md) | blending dabs onto pixels |
| [qt.md](qt.md) | Qt's painting/rounding maths Krita relies on |
| [tip/mod.md](tip/mod.md) | brush tips: bitmap ([gbr](tip/gbr.md)), auto ([auto](tip/auto.md)), fast maths ([simd_math](tip/simd_math.md)) |

## How it connects

- **Used by:** [tools/stroke.rs](../stroke.md) (Krita-mode strokes own a `KritaStroke`), [tools/mod.rs](../mod.md)
  (`KritaPreset`, `BrushMode::Krita`), [brush_library/mod.rs](../../brush_library/mod.md) (loads presets),
  [app.rs](../../app.md) (`krita_brush`), [ui/krita_editor.rs](../../ui/krita_editor.md).
- **Uses:** every file in this folder, [tools/ribbon.rs](../ribbon.md) (`StrokeWorkspace` wash buffer, clip).

## Rust concepts in this file

**Embedded files.** `PENCIL5_KPP` and `GRADIENT_PNG` are `include_bytes!` constants — the preset and its tip are
compiled into the app.

**A trait with blanket-ish impls.** `trait Resources { fn tip(&self, name) -> Option<Cow<[u8]>> }` is
implemented for slices and fixed arrays of `(name, bytes)` pairs (`impl<const N: usize> Resources for [...; N]`
— generic over the array *length*), and by the brush library for folders and bundles.
More: [Traits and derive](../../../rust-primer.md#traits-and-derive)

**`?Sized` bounds.** `load<R: Resources + ?Sized>` accepts unsized types like slices directly.

**Shared mutable state with `Rc<RefCell<…>>`.** `random: Rc<RefCell<RandomSource>>` lets several sensors share
one random generator and mutate it (checked at run time) — single-threaded shared ownership.
More: [Smart pointers](../../../rust-primer.md#smart-pointers)

## Types

### `const PENCIL5_KPP`
[src/tools/krita/mod.rs:67](../../../../src/tools/krita/mod.rs#L67)

```rust
pub(crate) const PENCIL5_KPP: &[u8] = include_bytes!("assets/Pencil-5_Tilted.kpp");
```

Krita's `Pencil-5_Tilted.kpp` preset bytes, embedded.

### `const GRADIENT_PNG`
[src/tools/krita/mod.rs:68](../../../../src/tools/krita/mod.rs#L68)

```rust
pub(crate) const GRADIENT_PNG: &[u8] = include_bytes!("assets/gradient.png");
```

The gradient tip image that preset uses, embedded.

### `enum KritaPreset`
[src/tools/krita/mod.rs:72](../../../../src/tools/krita/mod.rs#L72)

The Krita presets this app carries.

| Variant | Meaning |
|---|---|
| `Pencil5Tilted` | Krita's Pencil-5 Tilted. |

### `struct Precision`
[src/tools/krita/mod.rs:98](../../../../src/tools/krita/mod.rs#L98)

`precisionLevels` in kis_dab_cache_base.cpp: how far a dab may drift from the last one generated before its mask is made afresh.

| Field | Type | Meaning |
|---|---|---|
| `angle` | `f64` | Angle drift allowed before a new mask (radians). |
| `size_frac` | `f64` | Size drift allowed, as a fraction. |
| `sub_pixel` | `f64` | Sub-pixel position drift allowed. |
| `softness` | `f64` | Softness drift allowed. |
| `ratio` | `f64` | Aspect-ratio drift allowed. |

### `const PRECISION_LEVELS`
[src/tools/krita/mod.rs:106](../../../../src/tools/krita/mod.rs#L106)

```rust
const PRECISION_LEVELS: [Precision; 5] = [
    Precision {
        angle: std::f64::consts::PI / 180.0,
        size_frac: 0.05,
        sub_pixel: 1.0,
        softness: 0.01,
// …
```

Krita's table of the five precision levels.

### `struct PrecisionOption`
[src/tools/krita/mod.rs:147](../../../../src/tools/krita/mod.rs#L147)

`KisPrecisionOption`: the preset's precision level, or with auto precision one chosen per dab from its size.

| Field | Type | Meaning |
|---|---|---|
| `level` | `i32` | 1..=5. |
| `auto` | `bool` | Pick the level per dab from its size. |
| `imprecise` | `bool` | Scatter, rotation or a texture is on: dab positions are imprecise anyway, so auto precision may reuse masks more freely. |

### `enum Tip`
[src/tools/krita/mod.rs:172](../../../../src/tools/krita/mod.rs#L172)

A preset's brush tip.

| Variant | Meaning |
|---|---|
| `Png(PngTip)` | A bitmap, scaled to size. |
| `Auto(AutoDef)` | Generated: the size slider resizes the generator itself, so each stroke builds its own `AutoTip` from this. |
| `Pipe { cells: Vec<PngTip>, parasite: Parasite }` | A GIMP image pipe: several bitmaps, one picked per dab. |

### `struct PixelBrush`
[src/tools/krita/mod.rs:183](../../../../src/tools/krita/mod.rs#L183)

A pixel-brush preset, loaded and checked.

| Field | Type | Meaning |
|---|---|---|
| `tip` | `Tip` | The brush tip. |
| `tip_scale` | `f64` | The preset's own `KisBrush::scale`. |
| `size` | `CurveOption` | Sensor curve for size. |
| `rotation` | `CurveOption` | Sensor curve for rotation. |
| `opacity` | `CurveOption` | Sensor curve for opacity. |
| `flow` | `CurveOption` | Sensor curve for flow. |
| `ratio` | `CurveOption` | Sensor curve for the tip's aspect ratio. |
| `softness` | `CurveOption` | Sensor curve for an auto tip's softness. |
| `scatter` | `CurveOption` | Sensor curve for scatter amount. |
| `scatter_axes` | `(bool, bool)` | `Scattering/AxisX`, `AxisY`: which ways scatter throws a dab. Both is in any direction; one is along or across the stroke. |
| `texture_strength` | `CurveOption` | Sensor curve for texture strength. |
| `texture` | `Option<TextureMask>` | The paper texture, if the preset uses one. |
| `mirror` | `CurveOption` | The Mirror option: when its sensors read half or more, the dab is flipped on the axes `mirror_axes` turns on (horizontal, vertical). |
| `mirror_axes` | `(bool, bool)` | Which ways the Mirror option flips: left/right, up/down. |
| `hue` | `CurveOption` | Colour jitter: the Hue, Saturation and Value options (`hsv`). |
| `saturation` | `CurveOption` | The Saturation option of colour jitter. |
| `value` | `CurveOption` | The Value option of colour jitter. |
| `spacing` | `f64` | Dab spacing as a fraction of the tip size. |
| `auto_spacing` | `Option<f64>` | Krita's auto spacing coefficient, if on. |
| `isotropic_spacing` | `bool` | Spacing measured the same in x and y (ignoring tip shape). |
| `precision` | `PrecisionOption` | Mask reuse precision. |
| `wash` | `bool` | Wash mode: dabs build up in a stroke buffer with alpha darken, and the buffer is merged onto the layer. Otherwise build-up: each dab goes straight onto the layer. |
| `erase` | `bool` | The preset erases (its blend is `erase`, or it was saved in eraser mode), whatever tool paints with it. |

### `const MUST_BE_OFF`
[src/tools/krita/mod.rs:222](../../../../src/tools/krita/mod.rs#L222)

```rust
const MUST_BE_OFF: &[&str] = &[
    "PressureSharpness",
    "PressureDarken",
    "PressureMix",
    "PressureSpacing",
    "PressureRate",
// …
```

Krita options a preset may only carry switched off (features this port doesn't paint).

### `trait Resources`
[src/tools/krita/mod.rs:239](../../../../src/tools/krita/mod.rs#L239)

Where a preset's tip files come from if the preset doesn't embed them.

### `struct DabRequest`
[src/tools/krita/mod.rs:622](../../../../src/tools/krita/mod.rs#L622)

What the stroke asked for at one dab position, decided when the path walker reaches it and painted when the stroke next flushes.

| Field | Type | Meaning |
|---|---|---|
| `x` | `f64` | Dab position x (canvas pixels). |
| `y` | `f64` | Dab position y. |
| `shape` | `DabShape` | Size, angle and ratio of the dab. |
| `opacity` | `f64` | Dab opacity. |
| `flow` | `f64` | Wash mode's alpha-darken flow; build-up ignores it. |
| `cell` | `usize` | A pipe tip's cell for this dab. |
| `softness` | `f64` | The Softness option's factor for an auto tip's fade. |
| `texture_strength` | `f64` | How strongly the texture applies to this dab. |
| `mirror` | `MirrorProps` | The Mirror option's verdict for this dab. |
| `color` | `[u8; 3]` | The paint colour, after colour jitter. |

### `struct MirrorProps`
[src/tools/krita/mod.rs:643](../../../../src/tools/krita/mod.rs#L643)

`MirrorProperties`: flip the dab this way and that, and whether that turns its coordinate system over (one axis, not both).

| Field | Type | Meaning |
|---|---|---|
| `horizontal` | `bool` | Flip the dab left to right. |
| `vertical` | `bool` | Flip it top to bottom. |
| `flipped` | `bool` | Exactly one of the two: the dab's rotation runs the other way. |

### `struct DabParams`
[src/tools/krita/mod.rs:651](../../../../src/tools/krita/mod.rs#L651)

`SavedDabParameters`: what decides whether the last mask can be reused.

| Field | Type | Meaning |
|---|---|---|
| `color` | `[u8; 3]` | The paint colour: a new one makes a new dab. |
| `angle` | `f64` | Dab angle. |
| `w` | `i32` | Mask width. |
| `h` | `i32` | Mask height. |
| `sub_x` | `f64` | Sub-pixel x offset. |
| `sub_y` | `f64` | Sub-pixel y offset. |
| `softness` | `f64` | Softness factor. |
| `ratio` | `f64` | Aspect ratio. |
| `index` | `i32` | A pipe tip's cell. |
| `mirror_h` | `bool` | The last mask was flipped left to right; a reuse must be too. |
| `mirror_v` | `bool` | The same, top to bottom. |

### `struct CachedDab`
[src/tools/krita/mod.rs:684](../../../../src/tools/krita/mod.rs#L684)

The last mask generated, before texture: Krita's "original device".

| Field | Type | Meaning |
|---|---|---|
| `params` | `DabParams` | The parameters it was made for. |
| `alpha` | `Vec<u8>` | The mask's alpha bytes. |
| `w` | `usize` | Mask width. |
| `h` | `usize` | Mask height. |

### `struct KritaStroke`
[src/tools/krita/mod.rs:692](../../../../src/tools/krita/mod.rs#L692)

One stroke with a Krita brush.

| Field | Type | Meaning |
|---|---|---|
| `brush` | `Arc<PixelBrush>` | The preset painting this stroke. |
| `brush_scale` | `f64` | Krita's tip scale for this stroke's size. |
| `color` | `[u8; 3]` | Paint colour. |
| `opacity` | `CurveOption` | The preset's opacity option with the app's opacity slider as its strength, which is what Krita's own opacity slider sets. |
| `erase` | `bool` | Whether this stroke erases. |
| `average_opacity` | `f64` | Wash mode's running `averageOpacity`, dab to dab. |
| `canvas_rotation` | `f64` | View rotation (degrees) for tilt-direction correction. |
| `mirrored` | `(bool, bool)` | Whether the view is mirrored on each axis. |
| `distance` | `Distance` | The path walker placing dabs (spacing). |
| `history` | `DabHistory` | The dabs painted so far, for the sensors that read the stroke's history. Set by `start` at pen-down. |
| `last_dab` | `Option<PointerSample>` | The last dab painted: where a fan round a corner starts from. |
| `speed` | `speed::SpeedSmoother` | The speed sensor's input, fed every raw sample. |
| `random` | `Rc<RefCell<RandomSource>>` | Shared random source for sensors and scatter. |
| `auto_tip` | `Option<AutoTip>` | An auto tip, built at this stroke's size. |
| `pipe` | `PipeState` | A pipe tip's walk through its cells, and the dabs queued so far (`KisDabRenderingQueue`'s sequence number). |
| `queued` | `i32` | How many dabs have been queued so far. |
| `pending` | `Vec<DabRequest>` | Dabs decided but not yet painted. |
| `cache` | `Option<CachedDab>` | The last generated mask, for reuse. |
| `copies` | `Vec<crate::tools::symmetry::Affine>` | Symmetry: the copies each dab is also painted through, in the cell's pixels. A copy's dab is the same request moved and turned, so scatter and every sensor match on both sides; only the tip is turned rather than flipped, which a round or near-round tip does not show. |
| `copy_caches` | `Vec<Option<CachedDab>>` | Each copy's own last mask, as `cache` is the stroke's: copies are turned differently, so sharing one would remake it every dab. |

## `impl KritaPreset`

### `KritaPreset::brush`
[src/tools/krita/mod.rs:80](../../../../src/tools/krita/mod.rs#L80)

```rust
pub fn brush(self) -> Arc<PixelBrush>
```

The loaded preset. Built once; the embedded files are checked by the tests, so a failure here is a build that should never have shipped.

## `impl PrecisionOption`

### `PrecisionOption::for_dab`
[src/tools/krita/mod.rs:159](../../../../src/tools/krita/mod.rs#L159)

```rust
fn for_dab(&self, dab_size: i32) -> &'static Precision
```

`effectivePrecisionLevel`, as the index `SavedDabParameters::compare` takes. `dab_size` is the smaller side of the dab's mask.

## `trait Resources`

### `Resources::tip`
[src/tools/krita/mod.rs:241](../../../../src/tools/krita/mod.rs#L241)

```rust
fn tip(&self, filename: &str) -> Option<Cow<'_, [u8]>>
```

A tip file's bytes by the name the preset gives.

## `impl Resources for [(&str, &[u8])]`

### `Resources::tip`
[src/tools/krita/mod.rs:245](../../../../src/tools/krita/mod.rs#L245)

```rust
fn tip(&self, filename: &str) -> Option<Cow<'_, [u8]>>
```

For a slice of `(name, bytes)` pairs: finds the entry with that name.

## `impl<const N: usize> Resources for [(&str, &[u8]); N]`

### `Resources::tip`
[src/tools/krita/mod.rs:251](../../../../src/tools/krita/mod.rs#L251)

```rust
fn tip(&self, filename: &str) -> Option<Cow<'_, [u8]>>
```

The same for a fixed-size array of pairs.

## `impl PixelBrush`

### `PixelBrush::load`
[src/tools/krita/mod.rs:259](../../../../src/tools/krita/mod.rs#L259)

```rust
pub fn load<R: Resources + ?Sized>(kpp: &[u8], resources: &R) -> Result<Self>
```

Load a `.kpp`. A tip the preset embeds (a Krita 5 preset carries its own) is used first; otherwise `resources` supplies it.

### `PixelBrush::from_preset`
[src/tools/krita/mod.rs:264](../../../../src/tools/krita/mod.rs#L264)

```rust
pub fn from_preset<R: Resources + ?Sized>(p: &Preset, resources: &R) -> Result<Self>
```

Builds a `PixelBrush` from a parsed preset: checks every option is supported (or switched off), loads the tip
(embedded, or via `resources`), reads each sensor curve option, the texture, spacing and precision settings, and
wash/erase modes. Errors explain what isn't supported.

### `PixelBrush::diameter`
[src/tools/krita/mod.rs:465](../../../../src/tools/krita/mod.rs#L465)

```rust
pub fn diameter(&self) -> f64
```

The preset's own brush size, in pixels. For a picture tip (or a pipe's first cell) it is the tip's
[`sized_side`](#pixelbrushsized_side) times the preset's scale, so a tip that turns with the stroke is sized by
how thick it paints, not by its longer side. [`brush_scale`](#pixelbrushbrush_scale) divides by the same side, so
the size slider and the preset agree.

### `PixelBrush::sized_side`
[src/tools/krita/mod.rs:485](../../../../src/tools/krita/mod.rs#L485)

```rust
fn sized_side(&self, w: i32, h: i32) -> f64
```

The side of a `w` × `h` picture tip that the brush's size measures. For a tip that turns with the stroke it is the tip's extent across the stroke, as that is how thick it paints: a flat smudge lying along the stroke is a size as high as it is. For any other tip it is the longer side.

### `PixelBrush::angle_to_stroke`
[src/tools/krita/mod.rs:496](../../../../src/tools/krita/mod.rs#L496)

```rust
fn angle_to_stroke(&self) -> Option<f64>
```

The angle a dab keeps to the way the stroke goes, radians, when its rotation follows the drawing direction and nothing else (pressure, tilt …) turns it further. `None` for a tip that keeps its own angle.

### `PixelBrush::brush_scale`
[src/tools/krita/mod.rs:520](../../../../src/tools/krita/mod.rs#L520)

```rust
fn brush_scale(&self, diameter: f64) -> f64
```

`KisBrush::scale` for a brush `diameter` pixels across. At the preset's own size this is the preset's scale, not one recomputed from a rounded diameter, so an untouched brush is the preset. An auto tip is resized through its generator instead, so its scale stays 1.

### `PixelBrush::outline`
[src/tools/krita/mod.rs:545](../../../../src/tools/krita/mod.rs#L545)

```rust
pub fn outline(
    &self,
    diameter: f64,
    pressure: f32,
    tilt: (f32, f32),
    rotation_deg: f64,
    mirrored: (bool, bool),
    drawing_angle: f64,
    screen_scale: f64,
) -> Vec<Vec<(f64, f64)>>
```

The brush outline for the pen as it is now: the tip's footprint, sized and turned by the same sensors a dab would be, as corners around the pointer in canvas pixels. Krita's cursor does the same (`KisCurrentOutlineFetcher`), so leaning the pen turns and grows it.

## Free functions

### `off_option`
[src/tools/krita/mod.rs:582](../../../../src/tools/krita/mod.rs#L582)

```rust
fn off_option(spec: &options::OptionSpec) -> CurveOption
```

A checkable option the preset leaves off.

### `kpp_base64`
[src/tools/krita/mod.rs:595](../../../../src/tools/krita/mod.rs#L595)

```rust
fn kpp_base64(text: &[u8]) -> Vec<u8>
```

Decodes base64 text embedded in a preset (Krita stores some resources that way).

## `impl DabParams`

### `DabParams::matches`
[src/tools/krita/mod.rs:668](../../../../src/tools/krita/mod.rs#L668)

```rust
fn matches(&self, last: &DabParams, prec: &Precision) -> bool
```

Whether the last mask can be reused for these parameters under the precision limits.

## Free functions

### `mix_krita`
[src/tools/krita/mod.rs:735](../../../../src/tools/krita/mod.rs#L735)

```rust
fn mix_krita(t: f64, a: &PointerSample, b: &PointerSample) -> PointerSample
```

`KisPaintInformation::mix(t, pi1, pi2)`: pressure, tilt, tangential pressure, speed and time lerped in double precision, barrel rotation the short way round.

### `qt_tilt`
[src/tools/krita/mod.rs:760](../../../../src/tools/krita/mod.rs#L760)

```rust
pub fn qt_tilt(t: f32) -> f32
```

Qt hands tilt to Krita in whole degrees, truncated.

### `split`
[src/tools/krita/mod.rs:765](../../../../src/tools/krita/mod.rs#L765)

```rust
fn split(c: f64) -> (i32, f64)
```

`KisPaintOp::splitCoordinate`.

### `mirror_mask`
[src/tools/krita/mod.rs:771](../../../../src/tools/krita/mod.rs#L771)

```rust
fn mirror_mask(alpha: &mut [u8], w: usize, h: usize, horizontal: bool, vertical: bool)
```

`KisFixedPaintDevice::mirror`: flip a `w`×`h` mask in place.

## `impl KritaStroke`

### `KritaStroke::new`
[src/tools/krita/mod.rs:788](../../../../src/tools/krita/mod.rs#L788)

```rust
pub fn new(
    brush: Arc<PixelBrush>,
    diameter: f64,
    color: [u8; 4],
    opacity: f64,
    erase: bool,
    rotation_deg: f64,
    mirrored: (bool, bool),
) -> Self
```

`diameter` is the brush size in canvas pixels, `rotation_deg` the view's rotation, positive clockwise on screen.

### `KritaStroke::set_copies`
[src/tools/krita/mod.rs:831](../../../../src/tools/krita/mod.rs#L831)

```rust
pub fn set_copies(&mut self, copies: Vec<crate::tools::symmetry::Affine>)
```

Paint every dab through each of `copies` as well (cell space).

### `KritaStroke::through`
[src/tools/krita/mod.rs:837](../../../../src/tools/krita/mod.rs#L837)

```rust
fn through(&self, req: &DabRequest, k: usize) -> DabRequest
```

The request `req` makes through copy `k` (0 is the stroke itself).

### `KritaStroke::start`
[src/tools/krita/mod.rs:855](../../../../src/tools/krita/mod.rs#L855)

```rust
pub fn start(&mut self, s: &PointerSample)
```

Pen-down at `s`: the history starts there. Krita's starting angle comes from the hover path before the press, which the app does not keep; it only shows if the first dab lands exactly on the press.

### `KritaStroke::seed`
[src/tools/krita/mod.rs:861](../../../../src/tools/krita/mod.rs#L861)

```rust
pub fn seed(&mut self, seed: u32)
```

Fix the stroke's random source, so a test sees the same stroke twice.

### `KritaStroke::png`
[src/tools/krita/mod.rs:871](../../../../src/tools/krita/mod.rs#L871)

```rust
fn png(&self) -> &PngTip
```

The bitmap tip in use: the tip, or the pipe's current cell.

### `KritaStroke::png_cell`
[src/tools/krita/mod.rs:875](../../../../src/tools/krita/mod.rs#L875)

```rust
fn png_cell(&self, cell: usize) -> &PngTip
```

The bitmap tip for pipe cell `cell` (or the single tip).

### `KritaStroke::tip_size`
[src/tools/krita/mod.rs:884](../../../../src/tools/krita/mod.rs#L884)

```rust
fn tip_size(&self) -> (i32, i32)
```

`KisBrush::width` / `height`: a pipe's are its first cell's.

### `KritaStroke::characteristic_size`
[src/tools/krita/mod.rs:891](../../../../src/tools/krita/mod.rs#L891)

```rust
fn characteristic_size(&self, shape: DabShape) -> (f64, f64)
```

The tip's characteristic size for a dab shape (Krita's `characteristicSize`), used for spacing.

### `KritaStroke::hot_spot`
[src/tools/krita/mod.rs:898](../../../../src/tools/krita/mod.rs#L898)

```rust
fn hot_spot(&self, shape: DabShape) -> (f64, f64)
```

The tip's hot spot (anchor point) for a dab shape.

### `KritaStroke::mask_size`
[src/tools/krita/mod.rs:905](../../../../src/tools/krita/mod.rs#L905)

```rust
fn mask_size(&self, shape: DabShape, sub_x: f64, sub_y: f64) -> (i32, i32)
```

The pixel size of the dab mask for a shape and sub-pixel offset.

### `KritaStroke::tip_mask`
[src/tools/krita/mod.rs:912](../../../../src/tools/krita/mod.rs#L912)

```rust
fn tip_mask(&self, shape: DabShape, sub_x: f64, sub_y: f64, softness: f64) -> (Vec<u8>, usize, usize)
```

Generates the dab's alpha mask from the tip for a shape, sub-pixel offset and softness.

### `KritaStroke::supports_caching`
[src/tools/krita/mod.rs:919](../../../../src/tools/krita/mod.rs#L919)

```rust
fn supports_caching(&self) -> bool
```

Whether masks may be reused (not for pipes or anything random per dab).

### `KritaStroke::brush`
[src/tools/krita/mod.rs:924](../../../../src/tools/krita/mod.rs#L924)

```rust
pub fn brush(&self) -> &Arc<PixelBrush>
```

The preset this stroke paints with.

### `KritaStroke::note_speed`
[src/tools/krita/mod.rs:931](../../../../src/tools/krita/mod.rs#L931)

```rust
pub fn note_speed(&mut self, s: &mut PointerSample, view_scale: f32)
```

The speed sensor's reading for a raw pen sample (`view_scale` screen pixels per canvas pixel), as `KisPaintingInformationBuilder` takes it before smoothing.

### `KritaStroke::info_with`
[src/tools/krita/mod.rs:940](../../../../src/tools/krita/mod.rs#L940)

```rust
fn info_with(&self, s: &PointerSample, angle: Option<f64>) -> PaintInfo
```

`angle`: a fan dab's drawing angle, overriding the stroke's.

### `KritaStroke::next_point`
[src/tools/krita/mod.rs:960](../../../../src/tools/krita/mod.rs#L960)

```rust
pub fn next_point(&mut self, start: (f32, f32), end: (f32, f32)) -> f32
```

Where along `start → end` the next dab falls (0..=1), or negative.

### `KritaStroke::paint_at`
[src/tools/krita/mod.rs:969](../../../../src/tools/krita/mod.rs#L969)

```rust
pub fn paint_at(&mut self, s: &PointerSample)
```

`KisBrushOp::paintAt`: decide the dab at `s` and the spacing to the next one. The dab is painted by the next `drain`.

### `KritaStroke::paint_one`
[src/tools/krita/mod.rs:981](../../../../src/tools/krita/mod.rs#L981)

```rust
fn paint_one(&mut self, s: &PointerSample, angle: Option<f64>)
```

`KisPaintInformation::paintAt`: decide the dab, then register it, even one too small to paint.

### `KritaStroke::paint_fan`
[src/tools/krita/mod.rs:993](../../../../src/tools/krita/mod.rs#L993)

```rust
fn paint_fan(&mut self, pi1: PointerSample, pi2: PointerSample, step: f64)
```

`KisPaintOpUtils::paintFan`: dabs every `step` radians from the last dab's angle round to the new one, walked from the last dab towards the new one.

### `KritaStroke::scatter`
[src/tools/krita/mod.rs:1010](../../../../src/tools/krita/mod.rs#L1010)

```rust
fn scatter(&self, info: &PaintInfo, w: i32, h: i32) -> (f64, f64)
```

`KisScatterOption::apply`: where scatter throws the dab, given its unscattered mask size.

### `KritaStroke::mirror`
[src/tools/krita/mod.rs:1039](../../../../src/tools/krita/mod.rs#L1039)

```rust
fn mirror(&self, info: &PaintInfo) -> MirrorProps
```

`KisMirrorOption::apply`: flip the dab when the option's sensors read half or more. Krita also flips every dab on a mirrored canvas; this port never has (the canvas's mirroring only turns the rotation), so only the option's own flip is here.

### `KritaStroke::dab_color`
[src/tools/krita/mod.rs:1055](../../../../src/tools/krita/mod.rs#L1055)

```rust
fn dab_color(&self, info: &PaintInfo) -> [u8; 3]
```

The dab's paint colour: the stroke's, recoloured by whichever of the Hue, Saturation and Value options are on, in that order.

### `KritaStroke::dab_at`
[src/tools/krita/mod.rs:1073](../../../../src/tools/krita/mod.rs#L1073)

```rust
fn dab_at(&mut self, s: &PointerSample, info: PaintInfo)
```

Decides one dab at sample `s`: evaluates every sensor curve (size, rotation with tilt direction and canvas
rotation, ratio, opacity, flow, softness, scatter, texture strength), computes the dab shape, applies scatter,
queues a `DabRequest`, records it in the history, and updates spacing for the next dab.

### `KritaStroke::drain_into`
[src/tools/krita/mod.rs:1165](../../../../src/tools/krita/mod.rs#L1165)

```rust
pub fn drain_into(
    &mut self,
    canvas: &mut Canvas,
    ws: &mut StrokeWorkspace,
    pre: &[u8],
    acc: &mut [Option<DirtyRect>],
)
```

Paint every dab decided since the last drain onto `canvas`. A wash stroke builds them up in `ws`'s buffer and merges the buffer over `pre`, the layer as it was before the stroke.

What the stroke and each copy changed goes into its place in `acc`, the stroke itself first.

### `KritaStroke::dab`
[src/tools/krita/mod.rs:1213](../../../../src/tools/krita/mod.rs#L1213)

```rust
fn dab(&mut self, req: &DabRequest, slot: usize) -> Option<(Vec<u8>, i32, i32, usize, usize)>
```

The dab's alpha, textured, and where it lands: `(alpha, x, y, w, h)`.

### `KritaStroke::darken`
[src/tools/krita/mod.rs:1287](../../../../src/tools/krita/mod.rs#L1287)

```rust
fn darken(&mut self, req: DabRequest, slot: usize, p: &composite::Darken, ws: &mut StrokeWorkspace) -> Option<DirtyRect>
```

Wash: alpha-darken one dab into the stroke buffer, in the order Krita's dab queue hands them over. Returns the buffer rect touched.

### `KritaStroke::merge`
[src/tools/krita/mod.rs:1338](../../../../src/tools/krita/mod.rs#L1338)

```rust
fn merge(&self, canvas: &mut Canvas, ws: &mut StrokeWorkspace, pre: &[u8], r: DirtyRect) -> DirtyRect
```

Wash: the stroke buffer merged onto the pre-stroke layer within `r` (`KisIndirectPaintingSupport::mergeToLayer`): the preset's blend at the opacity slider's strength, held to the selection and the alpha lock. A pure function of `pre` and the buffer, so redoing it every flush is exact.

### `KritaStroke::render`
[src/tools/krita/mod.rs:1367](../../../../src/tools/krita/mod.rs#L1367)

```rust
fn render(
    &mut self,
    req: DabRequest,
    slot: usize,
    canvas: &mut Canvas,
    clip: Option<&Arc<Mask>>,
    alpha_lock: bool,
) -> Option<DirtyRect>
```

Build-up: one dab straight onto the layer.

## Tests

### `mod tests`

Run with `cargo test tools::krita::tests` · 21 tests

| Test | What it checks |
|---|---|
| [`embedded_pencil_loads_as_krita_configures_it`](../../../../src/tools/krita/mod.rs#L1427) | Embedded pencil loads as krita configures it. |
| [`outline_is_the_bar_sized_and_turned_like_a_dab`](../../../../src/tools/krita/mod.rs#L1481) | The cursor outline is the bar: long and thin, a quarter size with the pen upright and full size laid flat, and it turns with the lean. |
| [`a_direction_brush_s_outline_turns_with_the_pointer`](../../../../src/tools/krita/mod.rs#L1510) | With its rotation on the Direction sensor, the cursor turns the way the pointer moves: a quarter turn of travel, a quarter turn of tip. |
| [`a_krita5_preset_brings_its_own_tip`](../../../../src/tools/krita/mod.rs#L1536) | A Krita 5 preset (`version` 5.0) carries its tip in `<resources>`, so it loads with nothing else supplied. |
| [`unsupported_settings_are_refused_by_name`](../../../../src/tools/krita/mod.rs#L1572) | Unsupported settings are refused by name. |
| [`mirror_and_colour_jitter_load`](../../../../src/tools/krita/mod.rs#L1600) | Mirror and the three colour options paint now: switched on, they load; switched off, the preset is as it was. |
| [`a_mirrored_dab_is_the_dab_flipped`](../../../../src/tools/krita/mod.rs#L1642) | A mirrored dab is the plain dab turned over about the pen. Pencil-5's bar carries its graphite at one end, so a vertical flip moves the ink to the other side of the pen by as much. |
| [`mirror_mask_flips_rows_and_columns`](../../../../src/tools/krita/mod.rs#L1670) | Mirror mask flips rows and columns. |
| [`colour_jitter_recolours_each_dab`](../../../../src/tools/krita/mod.rs#L1684) | The Value option at full strength with no sensor lifts every dab's colour all the way to white; off, the stroke's colour paints. |
| [`the_wash_presets_are_wash`](../../../../src/tools/krita/mod.rs#L1765) | The wash presets are wash. |
| [`a_wash_stroke_does_not_darken_where_it_crosses_itself`](../../../../src/tools/krita/mod.rs#L1774) | Going back over the same place within one wash stroke adds nothing: the buffer's alpha darken stops at the dab's opacity. |
| [`the_opacity_slider_sets_the_merge`](../../../../src/tools/krita/mod.rs#L1791) | The opacity slider is the merge's opacity: a stroke at half opacity lands at about half the alpha. |
| [`a_wash_stroke_stays_in_the_selection`](../../../../src/tools/krita/mod.rs#L1804) | The dabs build up unclipped; the selection holds the merge. |
| [`a_wash_stroke_honours_the_alpha_lock`](../../../../src/tools/krita/mod.rs#L1823) | Alpha locked, a wash recolours paint and adds none. |
| [`the_eraser_presets_erase`](../../../../src/tools/krita/mod.rs#L1846) | Krita's erasers carry an erase blend: they erase on any tool, in wash mode, softly at a soft edge. |
| [`the_wash_buffer_is_cleared_between_strokes`](../../../../src/tools/krita/mod.rs#L1862) | Two strokes through one workspace: the second starts with a clear buffer, so it is the same as on a fresh one. |
| [`an_auto_tip_outline_is_its_ellipse`](../../../../src/tools/krita/mod.rs#L1875) | An auto tip's cursor is its ellipse at the dab's size. |
| [`a_sharp_turn_fans_its_dabs`](../../../../src/tools/krita/mod.rs#L1898) | A sharp turn on a drawing-angle preset is filled with a fan of dabs, one every fan step of the turn. |
| [`scatter_throws_dabs_off_the_path`](../../../../src/tools/krita/mod.rs#L1919) | Scatter throws dabs off the path by up to the dab's size times the strength, both ways, the same for the same seed. |
| [`speed_changes_a_speed_driven_preset`](../../../../src/tools/krita/mod.rs#L1938) | Ink-2's size follows speed: the same line drawn faster comes out differently. |
| [`subtract_textured_presets_paint_with_grain`](../../../../src/tools/krita/mod.rs#L1970) | The subtract-textured presets paint, grainy: some pixels inside the stroke are taken back by the paper. |

**Test helpers** (used only by the tests above):

- [`b64`](../../../../src/tools/krita/mod.rs#L1537) — B64.
- [`request_at`](../../../../src/tools/krita/mod.rs#L1619) — A request for the dab at `(x, y)`, upright, at the preset's size.
- [`wash_stroke`](../../../../src/tools/krita/mod.rs#L1727) — Draw `path` with a shipped preset at full pressure, the app's way.
- [`line`](../../../../src/tools/krita/mod.rs#L1756) — Line.
- [`alpha_at`](../../../../src/tools/krita/mod.rs#L1760) — Alpha at.
- [`stroke_for`](../../../../src/tools/krita/mod.rs#L1887) — Stroke for.
