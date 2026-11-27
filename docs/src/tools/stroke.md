# `src/tools/stroke.rs` — building a stroke from pen samples

> **Source:** [src/tools/stroke.rs](../../../src/tools/stroke.rs) · **Module:** `crate::tools::stroke` · **Size:** 2263 lines · Line links as of commit `e026e91`

## What this file is for

`StrokeBuilder` turns the stream of pen samples of one pen-down…pen-up into a painted line. Its model is
ported from Krita's freehand tool (`kis_tool_freehand_helper.cpp`):

```text
pen samples ──► smoothing ──► curve fit ──► spine nodes / dabs ──► rasterise ──► composite onto canvas
 (x, y,          (Basic /       (cubic        (points every         (ribbon.rs    (over the pre-stroke
 pressure,        Weighted /     Bezier        `spacing` along       coverage)     snapshot, opacity)
 tilt, time)      Stabilizer)    between       the curve, each
                                 samples)      with radius/flow)
```

1. **Smoothing** (`smooth`): Krita's weighted filter averages recent samples by *distance travelled*; the
   Stabilizer (see [stabilizer.rs](stabilizer.md)) instead paints on a timer.
2. **Curve fitting** (`paint_bezier_segment`): between consecutive samples a cubic Bezier is fitted to the
   tangents, then subdivided until flat (`paint_bezier_curve`). Because a segment's shape needs the sample
   *after* it, painting always trails input by one sample — hidden by the "live tail" overlay.
3. **Walking** (`paint_line`, `next_point_position`): the curve is walked at fixed spacing, emitting **spine
   nodes** (ribbon mode) or **dabs** (dab mode), each with pressure-driven radius and flow.
4. **Rasterising and compositing** (`flush`, `drain`, `composite`): new geometry is rendered into a coverage
   buffer ([ribbon.rs](ribbon.md)) and composited over the snapshot of the drawing from before the stroke, so
   re-compositing never double-darkens. `flush` returns the changed rectangle for a partial texture upload.
5. **Ends** (`finish`, `recut`): at pen-up the last segment is painted; with flat caps the start and end are
   re-cut square to the stroke.

In **Krita mode** the builder instead feeds the ported Krita engine ([tools/krita/mod.rs](krita/mod.md)),
which paints dabs straight onto the layer.

## How it connects

- **Used by:** [app.rs](../app.md) (`AppState::stroke: Option<StrokeBuilder>`; pointer_down/move/up,
  `flush_stroke`, `tick_stroke`, `stream_stroke`), [ui/shell.rs](../ui/shell.md) (`live_tail`, stabilizer circle).
- **Uses:** [tools/ribbon.rs](ribbon.md) (`SpineNode`, `StrokeWorkspace`, rasterising, `CapPlane`),
  [tools/dab.rs](dab.md), [tools/stabilizer.rs](stabilizer.md), [tools/krita/mod.rs](krita/mod.md),
  [tools/mod.rs](mod.md) (`BrushSettings`, `SmoothingOptions`), [doc/canvas.rs](../doc/canvas.md).

## Rust concepts in this file

**A long-lived builder object with `&mut self` methods.** Like a JS class instance that accumulates state across
events: `builder.push(sample)` on each move, `builder.flush(...)` each frame, `builder.finish(...)` at pen-up.
More: [Impl blocks and methods](../../rust-primer.md#impl-blocks-and-methods)

**Recursion with a depth cap.** `paint_bezier_curve(…, depth + 1)` subdivides; `MAX_BEZIER_DEPTH` stops a NaN
from recursing forever.

**Small free helper functions** (`lerp`, `mid`, `len`, …) operate on `(f32, f32)` tuples — the file's 2-D
vector type.

## Types

### `const BEZIER_FLATNESS`
[src/tools/stroke.rs:38](../../../src/tools/stroke.rs#L38)

```rust
const BEZIER_FLATNESS: f32 = 0.5;
```

A control point closer than this to the chord means the Bezier is flat enough to draw as a line. Krita's `BEZIER_FLATNESS_THRESHOLD`.

### `const MAX_BEZIER_DEPTH`
[src/tools/stroke.rs:43](../../../src/tools/stroke.rs#L43)

```rust
const MAX_BEZIER_DEPTH: u32 = 24;
```

Recursion cap for the subdivision above. The flatness test terminates on its own for any sane curve; this is here so a NaN or a wildly out-of-range control point cannot blow the stack.

### `const MIN_SPACING`
[src/tools/stroke.rs:46](../../../src/tools/stroke.rs#L46)

```rust
const MIN_SPACING: f32 = 0.5;
```

Floor on node spacing, in canvas pixels. Krita's `MIN_DISTANCE_SPACING`.

### `const SPEED_REF`
[src/tools/stroke.rs:50](../../../src/tools/stroke.rs#L50)

```rust
const SPEED_REF: f32 = 30.0;
```

Distance between samples, in screen pixels, at which the drawing-speed term saturates. See `StrokeBuilder::drawing_speed`.

### `struct StrokeBuilder`
[src/tools/stroke.rs:53](../../../src/tools/stroke.rs#L53)

Builds up a stroke as the pointer moves and rasterizes it incrementally.

| Field | Type | Meaning |
|---|---|---|
| `brush` | `BrushSettings` | The brush this stroke paints with (latched at pen-down). |
| `tool` | `ActiveTool` | The tool (decides e.g. eraser behaviour). |
| `opts` | `SmoothingOptions` | Smoothing options for this stroke. |
| `samples` | `Vec<PointerSample>` | Smoothed input samples for the whole stroke. Doubles as the weighted filter's history. |
| `distance_history` | `Vec<f32>` | Distance from the preceding sample, parallel to `samples`. The weighted filter walks distance, not time. |
| `spine` | `Vec<SpineNode>` | Committed spine nodes — append-only. Under `max()` coverage combining already-rasterized geometry can never be retracted, so nodes are only emitted for curve segments whose shape is final. |
| `arc` | `Vec<f32>` | Arc length from the first node to each spine node, parallel to `spine`. Says which segments are close enough to an end to be cut. |
| `start_cut` | `Option<CapPlane>` | The flat cuts, once known: the start's as soon as the stroke has run far enough to have a direction, the end's at pen-up. |
| `end_cut` | `Option<CapPlane>` | The flat cut at the end, set at pen-up. |
| `dabs` | `Vec<Dab>` | Stamps, in `Dab` mode. Parallel to `spine`, which that mode keeps only so the live-tail overlay has something to draw. |
| `raster_from` | `usize` | First spine (or dab) index not yet rasterized. |
| `previous` | `Option<PointerSample>` | The sample before the current one, and the one before that. Krita's `previousPaintInformation` / `olderPaintInformation`: the curve fit needs a point on each side, so painting always trails input by one sample. The gap is covered by the UI's live-tail overlay. |
| `older` | `Option<PointerSample>` | The sample before `previous` (see `previous`). |
| `have_tangent` | `bool` | Whether `previous_tangent` is valid yet. |
| `previous_tangent` | `(f32, f32)` | The tangent at `previous`, for the next Bezier segment. |
| `spacing_accum` | `f32` | Distance walked since the last spine node, carried across curve segments so spacing is uniform along the whole stroke. |
| `spacing` | `f32` | Distance between emitted points, in canvas pixels. Fixed for a ribbon; in `Dab` mode it is recomputed after every stamp, because spacing is a fraction of a dab whose size follows pressure and tilt. |
| `dot_pending` | `bool` | The pen-down node is in `spine` but has not been rasterized yet. |
| `smooth_pos` | `Option<(f32, f32)>` | Latest smoothed position and pressure, for the live-tail overlay. |
| `smooth_pressure` | `Option<f32>` | Latest smoothed pressure, for the live-tail overlay. |
| `view_scale` | `f32` | Screen pixels per canvas pixel at the time the stroke started. Samples arrive already mapped into canvas space, so this is what lets the filter specify its width in the units the hand and the device actually work in. Latched per stroke — see `AppState::cell_view_scale`. |
| `krita` | `Option<KritaStroke>` | The Krita engine's side of a `Krita`-mode stroke: its own spacing walker and the dabs waiting to be painted. |
| `painted_once` | `bool` | Some segment has been handed to the walker: Krita's `hasPaintAtLeastOnce`, which decides how a stroke ends. |
| `stabilizer` | `Option<Stabilizer>` | The Stabilizer's timer-driven line, once the pen is down. |
| `clock` | `f64` | The stroke's clock, milliseconds, as `tick` last gave it. |
| `copies` | `Vec<Affine>` | Symmetry: the copies this stroke paints of itself, in the cell's pixels, the stroke itself left out. Every node, dab and cut is painted once per map, all into the one coverage buffer, so where copies meet at an axis a ribbon stays even. |
| `last_rects` | `Vec<Option<DirtyRect>>` | Per map (the stroke itself first), what the last `flush` or `finish` changed: copies lie far apart, and one box round them all would upload and record the space between. |
| `bounds` | `Vec<Option<DirtyRect>>` | Per map, everything the stroke has changed so far. |

## `impl StrokeBuilder`

### `StrokeBuilder::new`
[src/tools/stroke.rs:128](../../../src/tools/stroke.rs#L128)

```rust
pub fn new(
    brush: BrushSettings,
    tool: ActiveTool,
    view_scale: f32,
    opts: SmoothingOptions,
) -> Self
```

A new stroke for `brush` and `tool` at the given view scale and smoothing (Krita mode uses the brush's built-in
preset).

### `StrokeBuilder::new_with_krita`
[src/tools/stroke.rs:141](../../../src/tools/stroke.rs#L141)

```rust
pub fn new_with_krita(
    brush: BrushSettings,
    tool: ActiveTool,
    view_scale: f32,
    opts: SmoothingOptions,
    krita_brush: Arc<PixelBrush>,
) -> Self
```

`new` with the Krita preset given rather than taken from `brush.krita`: for presets the app loads at run time. Ignored unless `brush.mode` is `Krita`.

### `StrokeBuilder::set_copies`
[src/tools/stroke.rs:201](../../../src/tools/stroke.rs#L201)

```rust
pub fn set_copies(&mut self, copies: Vec<Affine>)
```

Paint copies of this stroke through each of `copies` (cell space), for symmetry. Call before the first sample.

### `StrokeBuilder::copies`
[src/tools/stroke.rs:211](../../../src/tools/stroke.rs#L211)

```rust
pub fn copies(&self) -> &[Affine]
```

The copies this stroke paints, in the cell's pixels.

### `StrokeBuilder::last_rects`
[src/tools/stroke.rs:217](../../../src/tools/stroke.rs#L217)

```rust
pub fn last_rects(&self) -> Vec<DirtyRect>
```

Per map, the stroke itself first, what the last `flush` or `finish` changed. Empty boxes left out.

### `StrokeBuilder::bounds`
[src/tools/stroke.rs:222](../../../src/tools/stroke.rs#L222)

```rust
pub fn bounds(&self) -> Vec<DirtyRect>
```

Per map, everything the stroke has changed so far.

### `StrokeBuilder::maps`
[src/tools/stroke.rs:227](../../../src/tools/stroke.rs#L227)

```rust
fn maps(&self) -> Vec<Affine>
```

The stroke's maps: itself, then each copy.

### `StrokeBuilder::settle`
[src/tools/stroke.rs:236](../../../src/tools/stroke.rs#L236)

```rust
fn settle(&mut self, acc: Vec<Option<DirtyRect>>) -> Option<DirtyRect>
```

Note what one `flush` or `finish` changed, per map, and hand back the box round all of it.

### `StrokeBuilder::orient`
[src/tools/stroke.rs:254](../../../src/tools/stroke.rs#L254)

```rust
pub fn orient(&mut self, rotation_deg: f64, mirrored: (bool, bool))
```

Tell a Krita-mode stroke how the view is turned: the rotation of canvas space on screen, degrees clockwise, and whether it is mirrored. Krita's tilt-direction rotation is measured on screen and corrected by this. Call before the first sample.

### `StrokeBuilder::seed_random`
[src/tools/stroke.rs:271](../../../src/tools/stroke.rs#L271)

```rust
pub fn seed_random(&mut self, seed: u32)
```

Fix a Krita-mode stroke's random source (scatter, fuzzy sensors): for tests, which need the same stroke twice.

### `StrokeBuilder::push`
[src/tools/stroke.rs:282](../../../src/tools/stroke.rs#L282)

```rust
pub fn push(&mut self, mut s: PointerSample)
```

Push a pointer sample: smooth it, then extend the stroke.

Painting trails input by one sample, because the Bezier through `older -> previous` is only determined once the sample after `previous` has arrived.

### `StrokeBuilder::stabilizer_settings`
[src/tools/stroke.rs:360](../../../src/tools/stroke.rs#L360)

```rust
fn stabilizer_settings(&self) -> StabilizerSettings
```

The stabilizer's settings for this stroke, from Krita's options.

### `StrokeBuilder::stabilized`
[src/tools/stroke.rs:376](../../../src/tools/stroke.rs#L376)

```rust
pub fn stabilized(&self) -> bool
```

Whether this stroke paints on the stabilizer's timer, so wants `tick` every frame while the pen is down.

### `StrokeBuilder::stabilizer_delay`
[src/tools/stroke.rs:382](../../../src/tools/stroke.rs#L382)

```rust
pub fn stabilizer_delay(&self) -> Option<f32>
```

The stabilizer's string length, screen pixels, when this stroke holds its line back on one.

### `StrokeBuilder::stabilizer_end`
[src/tools/stroke.rs:387](../../../src/tools/stroke.rs#L387)

```rust
pub fn stabilizer_end(&self) -> Option<(f32, f32)>
```

The stabilized line's end, where Krita draws the delay circle.

### `StrokeBuilder::tick`
[src/tools/stroke.rs:396](../../../src/tools/stroke.rs#L396)

```rust
pub fn tick(&mut self, now: f64)
```

Tell the stroke the time, milliseconds on any steady clock. A stabilized stroke paints whatever its timer has made due since.

### `StrokeBuilder::flush`
[src/tools/stroke.rs:415](../../../src/tools/stroke.rs#L415)

```rust
pub fn flush(
    &mut self,
    canvas: &mut Canvas,
    ws: &mut StrokeWorkspace,
    pre: &[u8],
) -> Option<DirtyRect>
```

Rasterize newly committed stroke geometry and composite it into the canvas. Returns the pixel rect updated this call (for partial texture upload), or `None` if nothing changed.

### `StrokeBuilder::flush_into`
[src/tools/stroke.rs:427](../../../src/tools/stroke.rs#L427)

```rust
fn flush_into(
    &mut self,
    canvas: &mut Canvas,
    ws: &mut StrokeWorkspace,
    pre: &[u8],
    acc: &mut [Option<DirtyRect>],
)
```

`flush`, adding what each map changed to `acc`.

### `StrokeBuilder::finish`
[src/tools/stroke.rs:477](../../../src/tools/stroke.rs#L477)

```rust
pub fn finish(
    &mut self,
    canvas: &mut Canvas,
    ws: &mut StrokeWorkspace,
    pre: &[u8],
) -> Option<DirtyRect>
```

Paint the trailing segment and rasterize everything outstanding. Called on pointer-up.

### `StrokeBuilder::live_tail`
[src/tools/stroke.rs:565](../../../src/tools/stroke.rs#L565)

```rust
pub fn live_tail(&self) -> Option<(SpineNode, (f32, f32))>
```

The uncommitted stroke tail: last committed spine node plus the current smoothed pointer position. Drawn by the UI as an overlay so the one-sample paint lag is invisible.

### `StrokeBuilder::current_node`
[src/tools/stroke.rs:571](../../../src/tools/stroke.rs#L571)

```rust
pub fn current_node(&self) -> Option<SpineNode>
```

Radius / flow modulation at the current smoothed pressure, for the live-tail overlay.

### `StrokeBuilder::smooth`
[src/tools/stroke.rs:594](../../../src/tools/stroke.rs#L594)

```rust
fn smooth(&mut self, info: PointerSample) -> PointerSample
```

Krita's weighted smoothing, from `KisToolFreehandHelper::paint`.

A gaussian average of the recent samples where the weight falls off with *distance travelled* rather than with sample count or elapsed time — time measurements from real devices are too unstable to key a filter on. `Basic` and `None` return the sample untouched, which is what Krita's own default does.

### `StrokeBuilder::effective_smoothness`
[src/tools/stroke.rs:699](../../../src/tools/stroke.rs#L699)

```rust
fn effective_smoothness(&self, speed: f32) -> f32
```

Filter width for the current speed, in canvas pixels.

With `scalable_distance` the configured width means *screen* pixels, so it is divided back out by the zoom. That is the whole trick behind a zoomed-out line staying as clean as a zoomed-in one: the same hand tremor covers more canvas pixels when zoomed out, and so must the filter.

### `StrokeBuilder::drawing_speed`
[src/tools/stroke.rs:715](../../../src/tools/stroke.rs#L715)

```rust
fn drawing_speed(&self) -> f32
```

Stand-in for Krita's `KisPaintInformation::drawingSpeed()`, 0..1.

Krita derives it from device timings; ours comes from the distance between the last two samples in screen pixels, saturating at `SPEED_REF`. With the default options `distance_min == distance_max`, so this term cancels out entirely and only matters once the two are dialled apart.

### `StrokeBuilder::paint_bezier_segment`
[src/tools/stroke.rs:724](../../../src/tools/stroke.rs#L724)

```rust
fn paint_bezier_segment(
    &mut self,
    pi1: PointerSample,
    pi2: PointerSample,
    tangent1: (f32, f32),
    tangent2: (f32, f32),
)
```

Fit a cubic Bezier between two samples given the tangent at each, and paint it. Ported from `KisToolFreehandHelper::paintBezierSegment`.

### `StrokeBuilder::paint_bezier_curve`
[src/tools/stroke.rs:785](../../../src/tools/stroke.rs#L785)

```rust
fn paint_bezier_curve(
    &mut self,
    pi1: PointerSample,
    control1: (f32, f32),
    control2: (f32, f32),
    pi2: PointerSample,
    depth: u32,
)
```

Midpoint subdivision until the curve is flat to within `BEZIER_FLATNESS`, then a straight walk. Foley & Van Dam p.508, via `kis_paintop.cc`.

Subdividing on flatness rather than on a fixed step count is what keeps a big brush's curves smooth: the step count adapts to how curved the segment actually is, not to how wide the brush is.

### `StrokeBuilder::paint_line`
[src/tools/stroke.rs:826](../../../src/tools/stroke.rs#L826)

```rust
fn paint_line(&mut self, from: PointerSample, to: PointerSample)
```

Walk a straight segment at the node spacing, emitting a spine node per step. The leftover distance carries into the next call, so spacing is uniform across segment and curve boundaries alike.

### `StrokeBuilder::next_point_position`
[src/tools/stroke.rs:846](../../../src/tools/stroke.rs#L846)

```rust
fn next_point_position(&mut self, start: (f32, f32), end: (f32, f32)) -> f32
```

Krita's `getNextPointPositionIsotropic`: how far along `start -> end` the next node falls, or a negative number if the segment ends first.

### `StrokeBuilder::emit`
[src/tools/stroke.rs:872](../../../src/tools/stroke.rs#L872)

```rust
fn emit(&mut self, s: &PointerSample)
```

Emit one point of the walked curve: a spine node always, plus a dab when the brush stamps. The dab also sets the next spacing, since spacing is a fraction of a dab whose size follows pressure and tilt.

### `StrokeBuilder::drain`
[src/tools/stroke.rs:892](../../../src/tools/stroke.rs#L892)

```rust
fn drain(&mut self, ws: &mut StrokeWorkspace, maps: &[Affine], acc: &mut [Option<DirtyRect>])
```

Rasterize geometry appended since the last drain.

### `StrokeBuilder::composite_each`
[src/tools/stroke.rs:924](../../../src/tools/stroke.rs#L924)

```rust
fn composite_each(&self, canvas: &mut Canvas, ws: &StrokeWorkspace, pre: &[u8], acc: &[Option<DirtyRect>])
```

`composite` each map's box on its own: one box round copies far apart would composite the space between.

### `StrokeBuilder::composite`
[src/tools/stroke.rs:931](../../../src/tools/stroke.rs#L931)

```rust
fn composite(
    &self,
    canvas: &mut Canvas,
    ws: &StrokeWorkspace,
    pre: &[u8],
    rect: Option<DirtyRect>,
)
```

Composite the coverage inside `rect` over the pre-stroke snapshot.

### `StrokeBuilder::flat_ends`
[src/tools/stroke.rs:961](../../../src/tools/stroke.rs#L961)

```rust
fn flat_ends(&self) -> bool
```

Whether this stroke's ends are cut flat (ribbon mode with `StrokeCap::Flat`).

### `StrokeBuilder::cap_zone`
[src/tools/stroke.rs:969](../../../src/tools/stroke.rs#L969)

```rust
fn cap_zone(&self) -> f32
```

Arc length from an end within which a node's round cap can reach past that end: the full-pressure radius, plus its anti-aliasing rim, plus a margin. Anything further along that crosses back over an end is the stroke returning, and stays.

### `StrokeBuilder::total_arc`
[src/tools/stroke.rs:973](../../../src/tools/stroke.rs#L973)

```rust
fn total_arc(&self) -> f32
```

The stroke's total arc length so far.

### `StrokeBuilder::start_plane`
[src/tools/stroke.rs:980](../../../src/tools/stroke.rs#L980)

```rust
fn start_plane(&self) -> Option<CapPlane>
```

The start's cut, square to the direction the stroke leaves in: from the first node towards the first one past the cap zone (or the last, on a short stroke). `None` for a tap, which has no direction.

### `StrokeBuilder::end_plane`
[src/tools/stroke.rs:993](../../../src/tools/stroke.rs#L993)

```rust
fn end_plane(&self) -> Option<CapPlane>
```

The end's cut, the mirror image of `start_plane`: facing back along the direction the stroke arrived from.

### `StrokeBuilder::recut`
[src/tools/stroke.rs:1009](../../../src/tools/stroke.rs#L1009)

```rust
fn recut(
    &self,
    canvas: &mut Canvas,
    ws: &mut StrokeWorkspace,
    pre: &[u8],
    redraw_start: bool,
    redraw_end: bool,
) -> Vec<Option<DirtyRect>>
```

Clear and redraw the neighbourhood of the start and/or end, applying each known cut to the segments within its zone. Returns the rect recomposited.

### `StrokeBuilder::node_at`
[src/tools/stroke.rs:1101](../../../src/tools/stroke.rs#L1101)

```rust
fn node_at(&self, s: &PointerSample) -> SpineNode
```

Spine node at a curve sample: pressure-modulated radius and flow. `brush.opacity` is applied per-stroke at composite time, not here.

## Free functions

### `lerp`
[src/tools/stroke.rs:1115](../../../src/tools/stroke.rs#L1115)

```rust
fn lerp(a: f32, b: f32, t: f32) -> f32
```

Linear interpolation between two numbers: `a + (b − a)·t`.

### `lerp_pt`
[src/tools/stroke.rs:1120](../../../src/tools/stroke.rs#L1120)

```rust
fn lerp_pt(a: (f32, f32), b: (f32, f32), t: f32) -> (f32, f32)
```

Linear interpolation between two points.

### `mid`
[src/tools/stroke.rs:1125](../../../src/tools/stroke.rs#L1125)

```rust
fn mid(a: (f32, f32), b: (f32, f32)) -> (f32, f32)
```

The midpoint of two points.

### `len`
[src/tools/stroke.rs:1130](../../../src/tools/stroke.rs#L1130)

```rust
fn len(v: (f32, f32)) -> f32
```

The length of a 2-D vector.

### `is_null`
[src/tools/stroke.rs:1135](../../../src/tools/stroke.rs#L1135)

```rust
fn is_null(v: (f32, f32)) -> bool
```

Whether a vector is (nearly) zero.

### `tangent`
[src/tools/stroke.rs:1146](../../../src/tools/stroke.rs#L1146)

```rust
fn tangent(from: PointerSample, to: PointerSample) -> (f32, f32)
```

Velocity between two samples. Time is in seconds here and milliseconds in Krita, but `max(1, dt)` means both collapse to a plain position delta for any realistic sample rate — and every packet drained in one frame shares that frame's timestamp, so the delta is all there is to go on anyway. Only the ratio of two tangent lengths is ever used, so a constant factor is harmless.

### `cut_through`
[src/tools/stroke.rs:1153](../../../src/tools/stroke.rs#L1153)

```rust
fn cut_through(at: SpineNode, toward: SpineNode) -> Option<CapPlane>
```

The cut through `at`, keeping the side `toward` is on. `None` when the two are too close to say which way that is.

### `overlaps`
[src/tools/stroke.rs:1168](../../../src/tools/stroke.rs#L1168)

```rust
fn overlaps(a: DirtyRect, b: DirtyRect) -> bool
```

Whether two rectangles overlap.

### `join_each`
[src/tools/stroke.rs:1173](../../../src/tools/stroke.rs#L1173)

```rust
fn join_each(acc: &mut [Option<DirtyRect>], more: &[Option<DirtyRect>])
```

Each of `more`'s boxes added to the one in the same place in `acc`.

### `extend`
[src/tools/stroke.rs:1183](../../../src/tools/stroke.rs#L1183)

```rust
fn extend(from: (f32, f32), toward: (f32, f32), length: f32) -> (f32, f32)
```

`from` moved `length` along the direction of `toward`.

### `line_distance`
[src/tools/stroke.rs:1195](../../../src/tools/stroke.rs#L1195)

```rust
fn line_distance(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32
```

Distance from `p` to the infinite line through `a` and `b`. NaN when the line is degenerate, which the flatness test treats as "draw it straight".

### `line_intersection`
[src/tools/stroke.rs:1207](../../../src/tools/stroke.rs#L1207)

```rust
fn line_intersection(
    a1: (f32, f32),
    a2: (f32, f32),
    b1: (f32, f32),
    b2: (f32, f32),
) -> Option<(f32, f32)>
```

Intersection of the infinite lines `a1->a2` and `b1->b2`, or `None` when they are parallel.

### `segments_cross`
[src/tools/stroke.rs:1226](../../../src/tools/stroke.rs#L1226)

```rust
fn segments_cross(a1: (f32, f32), a2: (f32, f32), b1: (f32, f32), b2: (f32, f32)) -> bool
```

Whether the two *segments* properly cross, i.e. Qt's `QLineF::BoundedIntersection`.

### `mix`
[src/tools/stroke.rs:1241](../../../src/tools/stroke.rs#L1241)

```rust
pub(crate) fn mix(a: PointerSample, b: PointerSample, t: f32) -> PointerSample
```

Blend two samples. Position is included, so callers that want a different position (the Bezier midpoint) overwrite it afterwards.

### `mix_rotation`
[src/tools/stroke.rs:1258](../../../src/tools/stroke.rs#L1258)

```rust
fn mix_rotation(a: f32, b: f32, t: f32) -> f32
```

Barrel rotation between two samples the short way round, as `KisPaintInformation::mixOtherImpl` does it, degrees in -180..=180.

## Tests

### `mod tests`

Run with `cargo test tools::stroke::tests` · 27 tests

| Test | What it checks |
|---|---|
| [`weighted_smoothing_is_zoom_independent`](../../../src/tools/stroke.rs#L1367) | The same gesture at two zooms must be smoothed identically.  This guards the `1 / view_scale` term in `effective_smoothness`: without it the weighted filter would measure its width in canvas pixels, which means a different amount of smoothing at every zoom — and a line that gets wavier the further out you go.  Measured on the filtered input rather than on the emitted spine. The spine also depends on Bezier subdivision, whose flatness threshold is deliberately a canvas-pixel tolerance (that is the space being rasterized), so it is finer relative to the gesture when zoomed out and would blur what this test is asking about. |
| [`weighted_smoothing_rejects_one_pixel_jitter`](../../../src/tools/stroke.rs#L1405) | The reported bug, as a test: a straight line drawn with one screen pixel of jitter — the pointer's own quantization, not hand motion — must come out straighter than it went in, at any zoom. |
| [`a_straight_gesture_stays_straight_at_any_zoom`](../../../src/tools/stroke.rs#L1452) | The reported bug, end to end: a perfectly straight gesture must produce a perfectly straight stroke, at any zoom, with the default (Basic) smoothing that does no positional filtering at all.  This is the shape of the failure the user saw — a slow straight line coming out wavy when zoomed out. What made it wave was the input, not the curve fit: whole-screen-pixel mouse positions become a staircase several canvas pixels wide once one screen pixel covers several canvas pixels. Fed clean samples, the fit is exact. |
| [`quarter_pixel_pen_samples_stay_straight_zoomed_out`](../../../src/tools/stroke.rs#L1477) | What the tablet actually delivers: dense packets on a quarter-pixel grid. Fed only those — no whole-pixel cursor positions slipped in between — a slow straight line must stay straight however far out the view is zoomed. |
| [`dense_nearly_collinear_samples_do_not_bulge`](../../../src/tools/stroke.rs#L1508) | A tablet delivers several packets per frame, a fraction of a pixel apart. Consecutive tangents are then nearly collinear, and the meeting point of two nearly-parallel lines runs off towards infinity — so a control point placed at that meeting point drags the curve with it.  The stroke must stay where it was drawn no matter how densely it is sampled. |
| [`the_stabilizer_trails_then_lands_on_the_pen`](../../../src/tools/stroke.rs#L1542) | Krita's stabilizer: the line follows on its timer, trailing the pen, keeps catching up while the pen is held, and pen-up finishes it on the point where the pen lifted. |
| [`the_stabilizer_string_holds_a_short_stroke`](../../../src/tools/stroke.rs#L1577) | With the delay, a stroke that never leaves the string is one dot. |
| [`basic_smoothing_leaves_positions_alone`](../../../src/tools/stroke.rs#L1597) | Basic smoothing does not touch positions — that is the point of it, and of Krita choosing it as the default. Clean lines come from the curve fit and from the sample fidelity underneath it. |
| [`first_sample_is_exact`](../../../src/tools/stroke.rs#L1606) | Pen-down must land exactly where the user pressed — no filter warm-up. |
| [`spacing_is_uniform_across_segment_boundaries`](../../../src/tools/stroke.rs#L1619) | The spacing walker must emit at a uniform interval, and must carry its remainder across segment boundaries rather than restarting at each one. |
| [`bezier_subdivision_terminates_on_flatness`](../../../src/tools/stroke.rs#L1643) | Subdivision must stop once the control points are within the flatness threshold of the chord — that is what bounds the work, and a curve that never flattens would recurse to the depth cap on every segment. |
| [`large_brushes_do_not_facet`](../../../src/tools/stroke.rs#L1667) | A curved stroke drawn with a large brush must still be tessellated finely. The old fixed step count was `chord / (radius * 0.25)`, which bottomed out at two evaluations per segment once the brush got wide — visible faceting exactly where a wide brush shows it most. |
| [`flat_ends_stop_square_at_the_pen`](../../../src/tools/stroke.rs#L1739) | A flat end stops at the pen, square across. Beyond it the canvas must be exactly what it was — the round end the live stroke showed before the cut must not be left behind. |
| [`round_ends_reach_past_the_pen`](../../../src/tools/stroke.rs#L1754) | Round ends reach past the pen. |
| [`a_flat_tap_is_still_a_dot`](../../../src/tools/stroke.rs#L1768) | A tap has no direction to cut across, and a tap with a pixel or two of tremor must not become a sliver: both stay round dots. |
| [`a_stroke_returning_past_its_start_keeps_that_ink`](../../../src/tools/stroke.rs#L1784) | Only the stroke's own end is cut. A later stretch of the same stroke that runs back past the start is ink, and stays. |
| [`a_dab_brush_ignores_the_cap`](../../../src/tools/stroke.rs#L1795) | Dab coverage builds up, so it cannot be redrawn after the fact; the setting must leave a dab brush alone. |
| [`krita_pencil_paints_only_its_colour_and_is_deterministic`](../../../src/tools/stroke.rs#L1865) | Krita pencil paints only its colour and is deterministic. |
| [`krita_pencil_grows_as_the_pen_tilts`](../../../src/tools/stroke.rs#L1897) | Pencil-5's size follows tilt elevation: a quarter size upright, full size laid flat. A tap shows it without the stroke's own length. |
| [`krita_pencil_turns_with_the_lean`](../../../src/tools/stroke.rs#L1922) | The tip is a thin bar that turns with the lean: leaning towards x and towards y lays the bar at right angles to each other. |
| [`krita_pencil_starts_and_ends_like_krita`](../../../src/tools/stroke.rs#L1955) | Krita puts no dab down at pen-down: the first comes half a pixel along the first segment, and a stroke that never moves gets its one dab at pen-up. |
| [`krita_pencil_honours_selection_and_alpha_lock`](../../../src/tools/stroke.rs#L1979) | Krita pencil honours selection and alpha lock. |
| [`krita_eraser_takes_alpha_away`](../../../src/tools/stroke.rs#L2024) | Krita eraser takes alpha away. |
| [`krita_pencil_across_1080p_is_quick`](../../../src/tools/stroke.rs#L2048) | A full-tilt diagonal across a 1080p cell, timed. Spacing and the dab cache keep it well inside a frame's budget per flush. |
| [`brush_sheet`](../../../src/tools/stroke.rs#L2091) | Render every preset as a stroke on a grey ground, for eyeballing brush feel against a reference. Ignored by default — it writes a file:  ```text PREVIEW_OUT=sheet.png cargo test brush_sheet -- --ignored --nocapture ```  Tuning a brush by slider means a round trip through the GUI and a tablet. This is the short loop for the part you can judge from a picture — density, tooth, taper, how far tilt opens the dab up. |
| [`krita_preset_sheet`](../../../src/tools/stroke.rs#L2138) | Krita's shipped presets, one S-stroke each with pressure easing in and out, for comparing against the same presets in Krita. Ignored by default — it writes a file:  ```text PREVIEW_OUT=krita.png cargo test krita_preset_sheet -- --ignored ``` |
| [`the_airbrush_preset_builds_a_soft_translucent_band`](../../../src/tools/stroke.rs#L2198) | The airbrush preset sprays: one pass leaves a soft band that is densest along the stroke, fades toward its edge, and is still far from opaque — the rest comes from going over it again. |

**Test helpers** (used only by the tests above):

- [`sample`](../../../src/tools/stroke.rs#L1282) — Sample.
- [`builder`](../../../src/tools/stroke.rs#L1294) — Builder.
- [`weighted`](../../../src/tools/stroke.rs#L1303) — Weighted.
- [`spine_in_screen_px`](../../../src/tools/stroke.rs#L1317) — Run a screen-space path through the builder at a given view scale, returning the emitted spine mapped back into screen pixels.
- [`zigzag`](../../../src/tools/stroke.rs#L1345) — A zigzag with a sharp reversal — the shape whose corners are the first thing a badly-scaled filter rounds off.
- [`smoothed_in_screen_px`](../../../src/tools/stroke.rs#L1386) — Run a screen-space path through the filter at a given view scale and return the smoothed positions, back in screen pixels. Positions are divided by the scale on the way in, which is the same gesture drawn with the same on-screen pen at two different zooms.
- [`draw`](../../../src/tools/stroke.rs#L1702) — Draw `path` at full pressure with `brush` on a grey canvas, flushing after every sample as the app does. Returns the canvas and the pre-stroke pixels.
- [`ink`](../../../src/tools/stroke.rs#L1719) — Ink.
- [`px`](../../../src/tools/stroke.rs#L1726) — Px.
- [`horizontal`](../../../src/tools/stroke.rs#L1731) — Horizontal.
- [`px_of`](../../../src/tools/stroke.rs#L1760) — Px of.
- [`krita_stroke`](../../../src/tools/stroke.rs#L1812) — One straight stroke with a Krita brush: `n` samples from `from` to `to`, flushed after each like the app does. A zero-length stroke is a tap.
- [`spread`](../../../src/tools/stroke.rs#L1847) — Total alpha, and its variance along x and along y.
- [`sheet_stroke`](../../../src/tools/stroke.rs#L2233) — One stroke for `brush_sheet`: a shallow S with pressure ramping in and out, plus a little tremor so grain and smoothing both have something to work on.

**Test-only types and constants:** [`GROUND`](../../../src/tools/stroke.rs#L1697)
