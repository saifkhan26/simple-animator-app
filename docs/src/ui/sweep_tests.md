# `src/ui/sweep_tests.rs` — TITLE

> **Source:** [src/ui/sweep_tests.rs](../../../src/ui/sweep_tests.rs) · **Module:** `crate::ui::sweep_tests` · **Size:** 1706 lines · Line links as of commit `a106d60`

## What this file is for

Test code that opens **every window the UI shows** — each panel, the Tools panel with each tool, the menu, the
mini timeline, Settings, Brush settings, grid settings, the Krita import window, New project, every Export kind,
the import range dialog, the save error — one at a time in a fresh headless egui context, and hunts for **layout
faults**:

- a window that creeps or ratchets larger frame after frame;
- text drawn over other text, or cut off at the window's edge;
- dragging one edge changing the other dimension;
- combo-box lists opening off screen;
- egui ID clashes between windows;
- all of that at rest, at the narrowest width, with every folded section open, with a busy project, and at common
  screen sizes.

It's compiled only for tests: [ui/shell.rs](shell.md) declares it as
`#[cfg(test)] #[path = "sweep_tests.rs"] mod sweep_tests;`, so it is the module `crate::ui::shell::sweep_tests` and
can use `shell`'s private functions (`use super::*;`). Run it with:

```bash
cargo test sweep_tests
```

How it works: a `Rig` holds one window, an `AppState::for_test()` and an `egui::Context`; `Rig::frame` runs one egui
frame with synthetic input events and returns the shapes egui would paint; the checks then walk those shapes
(text runs with their clip rectangles, collapsing-header arrows, combo arrows) to find faults. No real window or
GPU is involved.

## How it connects

- **Uses:** [ui/shell.rs](shell.md) (draws each window), [app.rs](../app.md) (`AppState::for_test`, export/import
  types).

## Rust concepts in this file

**`#[path]` attribute.** Lets a module live in a file whose location doesn't follow the usual rule — here
`src/ui/sweep_tests.rs` is a child of `shell`, not of `ui`. More: [Attributes and cfg](../../rust-primer.md#attributes-and-cfg)

**Implementing `Debug` by hand.** `impl std::fmt::Debug for Win` controls how a window's name prints in failure
messages. More: [Traits and derive](../../rust-primer.md#traits-and-derive)

**Nested recursive helpers.** `texts`, `closed_headers` and `down_arrows` each contain an inner `fn walk` that
recurses through egui's nested shapes.

## Types

### `type Shapes`
[src/ui/sweep_tests.rs:18](../../../src/ui/sweep_tests.rs#L18)

```rust
type Shapes = Vec<egui::epaint::ClippedShape>;
```

The shapes egui produced for one frame, with their clip rectangles.

### `const SCREEN`
[src/ui/sweep_tests.rs:20](../../../src/ui/sweep_tests.rs#L20)

```rust
const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 1000.0));
```

The headless screen size the sweep uses.

### `const PANELS`
[src/ui/sweep_tests.rs:22](../../../src/ui/sweep_tests.rs#L22)

```rust
const PANELS: [PanelId; 8] = [
    PanelId::Tools,
    PanelId::Brush,
    PanelId::Mix,
    PanelId::Layers,
    PanelId::Onion,
// …
```

Every floating panel to test.

### `enum Win`
[src/ui/sweep_tests.rs:34](../../../src/ui/sweep_tests.rs#L34)

One window the sweep can open.

| Variant | Meaning |
|---|---|
| `Panel(PanelId)` | One floating panel. |
| `ToolPanel(ActiveTool)` | The Tools panel with another tool up: its options are that tool's. |
| `Menu` | The top-bar menu. |
| `MiniTimeline` | The mini timeline bar. |
| `Settings(SettingsTab)` | The Settings window. |
| `BrushSettings` | Brush settings. |
| `GridSettings` | Perspective grid settings. |
| `KritaImport` | Import Krita brushes. |
| `NewProject` | The New project dialog. |
| `Export(ExportKind)` | An export dialog of the given kind. |
| `ExportPasses(ExportKind)` | The export dialog set to write the stack in passes, over a group, a long name and a blend mode it warns about. |
| `ImportRange` | The frame-range import dialog. |
| `BlenderGrab` | File ▸ Blender ▸ Camera frames to background… |
| `SaveError` | The save-failed dialog. |
| `ExportError` | The "Export failed" window. |
| `Unsaved` | The "Save changes before …?" prompt, with a long file name and the longest question. |
| `Recovery` | The recovery dialog with two orphans, one Discard armed and an error showing. |
| `Recolor` | Replace color, with a range, a selection and a long layer name. |
| `Symmetrize` | The Symmetrize window, with a selection so the longer scope line shows. |
| `Guides` | The canvas's guide overlay alone, over the whole screen: for `snapshots`, not the sweeps. |
| `SymmetryAxis` | The symmetry axis and its handles alone, likewise. |
| `Pie` | The open pie menu's ring alone, likewise. |
| `Progress` | The strips for work under way, likewise: an export and Blender. |

### `struct Rig`
[src/ui/sweep_tests.rs:342](../../../src/ui/sweep_tests.rs#L342)

One window, drawn on its own in a fresh UI.

| Field | Type | Meaning |
|---|---|---|
| `win` | `Win` | The window under test. |
| `ctx` | `egui::Context` | Its own egui context. |
| `state` | `AppState` | Its own app state. |

### `struct Text`
[src/ui/sweep_tests.rs:460](../../../src/ui/sweep_tests.rs#L460)

A piece of text drawn: its string, its bounds and the clip it was drawn in.

| Field | Type | Meaning |
|---|---|---|
| `text` | `String` | The string. |
| `rect` | `Rect` | Its bounds. |
| `clip` | `Rect` | The clip rectangle it was drawn within. |

### `const HANDLES`
[src/ui/sweep_tests.rs:650](../../../src/ui/sweep_tests.rs#L650)

```rust
const HANDLES: [[bool; 4]; 8] = [
    [true, false, false, false],
    [false, true, false, false],
    [false, false, true, false],
    [false, false, false, true],
    [true, false, true, false],
// …
```

A window's eight resize handles, by the sides each one moves: left, right, top, bottom.

## `impl std::fmt::Debug for Win`

### `Win::fmt`
[src/ui/sweep_tests.rs:71](../../../src/ui/sweep_tests.rs#L71)

```rust
fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result
```

Prints the window's name for failure reports (the `Debug` trait).

## Free functions

### `all`
[src/ui/sweep_tests.rs:100](../../../src/ui/sweep_tests.rs#L100)

```rust
fn all() -> Vec<Win>
```

Every window to sweep.

### `panel_width`
[src/ui/sweep_tests.rs:136](../../../src/ui/sweep_tests.rs#L136)

```rust
fn panel_width(id: PanelId) -> f32
```

The width `draw` gives each panel.

## `impl Win`

### `Win::open`
[src/ui/sweep_tests.rs:147](../../../src/ui/sweep_tests.rs#L147)

```rust
fn open(self, state: &mut AppState)
```

Puts `state` in the condition that shows this window (opens the dialog, picks the tool, sets up an import…).

### `Win::show`
[src/ui/sweep_tests.rs:279](../../../src/ui/sweep_tests.rs#L279)

```rust
fn show(self, state: &mut AppState, ctx: &egui::Context)
```

Draws just this window for one frame.

### `Win::scrolls_sideways`
[src/ui/sweep_tests.rs:324](../../../src/ui/sweep_tests.rs#L324)

```rust
fn scrolls_sideways(self) -> bool
```

Whether text running past a side edge is a list scrolled sideways rather than cut off.

### `Win::resizable`
[src/ui/sweep_tests.rs:328](../../../src/ui/sweep_tests.rs#L328)

```rust
fn resizable(self) -> bool
```

Whether the window can be resized by its edges.

## `impl Rig`

### `Rig::new`
[src/ui/sweep_tests.rs:349](../../../src/ui/sweep_tests.rs#L349)

```rust
fn new(win: Win) -> Self
```

A fresh rig: new `AppState::for_test()`, new egui context, the window opened.

### `Rig::frame`
[src/ui/sweep_tests.rs:361](../../../src/ui/sweep_tests.rs#L361)

```rust
fn frame(&mut self, events: Vec<egui::Event>) -> Shapes
```

Runs one egui frame with `events` as input and returns the painted shapes.

### `Rig::settle`
[src/ui/sweep_tests.rs:372](../../../src/ui/sweep_tests.rs#L372)

```rust
fn settle(&mut self) -> Shapes
```

Enough frames for egui's open/close and scroll animations to finish.

### `Rig::rect`
[src/ui/sweep_tests.rs:381](../../../src/ui/sweep_tests.rs#L381)

```rust
fn rect(&self) -> Rect
```

The window's outer rect. Exactly one is shown.

### `Rig::click`
[src/ui/sweep_tests.rs:393](../../../src/ui/sweep_tests.rs#L393)

```rust
fn click(&mut self, at: Pos2)
```

A synthetic press and release at `at`.

### `Rig::drag`
[src/ui/sweep_tests.rs:400](../../../src/ui/sweep_tests.rs#L400)

```rust
fn drag(&mut self, from: Pos2, to: Pos2)
```

A synthetic drag from `from` to `to` over several frames.

### `Rig::drag_right_edge`
[src/ui/sweep_tests.rs:412](../../../src/ui/sweep_tests.rs#L412)

```rust
fn drag_right_edge(&mut self, dx: f32)
```

Drags the window's right edge by `dx`.

### `Rig::drag_corner_down`
[src/ui/sweep_tests.rs:420](../../../src/ui/sweep_tests.rs#L420)

```rust
fn drag_corner_down(&mut self, dy: f32)
```

Pull the window's bottom-right corner down by `dy`: taller, for a window whose body scrolls.

### `Rig::drag_bottom_edge`
[src/ui/sweep_tests.rs:426](../../../src/ui/sweep_tests.rs#L426)

```rust
fn drag_bottom_edge(&mut self, dy: f32)
```

Drags the window's bottom edge by `dy`.

### `Rig::open_sections`
[src/ui/sweep_tests.rs:433](../../../src/ui/sweep_tests.rs#L433)

```rust
fn open_sections(&mut self)
```

Open every folded section, one click at a time, until none is left.

## Free functions

### `button`
[src/ui/sweep_tests.rs:450](../../../src/ui/sweep_tests.rs#L450)

```rust
fn button(pos: Pos2, pressed: bool) -> egui::Event
```

A primary-button pointer event at `pos`.

### `texts`
[src/ui/sweep_tests.rs:466](../../../src/ui/sweep_tests.rs#L466)

```rust
fn texts(shapes: &Shapes) -> Vec<Text>
```

Every text run in a frame's shapes.

#### `texts::walk`
[src/ui/sweep_tests.rs:467](../../../src/ui/sweep_tests.rs#L467)

```rust
fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Text>)
```

Recurses through nested shapes collecting text runs.

### `closed_headers`
[src/ui/sweep_tests.rs:491](../../../src/ui/sweep_tests.rs#L491)

```rust
fn closed_headers(shapes: &Shapes) -> Vec<Pos2>
```

Where a folded `CollapsingHeader` arrow is drawn: egui paints it as a small filled triangle pointing right. (Open, it points down, as does a combo box's.)

#### `closed_headers::walk`
[src/ui/sweep_tests.rs:492](../../../src/ui/sweep_tests.rs#L492)

```rust
fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Pos2>)
```

Recurses through shapes looking for right-pointing triangles.

### `down_arrows`
[src/ui/sweep_tests.rs:518](../../../src/ui/sweep_tests.rs#L518)

```rust
fn down_arrows(shapes: &Shapes) -> Vec<Pos2>
```

Where a combo box's arrow is drawn: a small filled triangle pointing down. (An open `CollapsingHeader`'s points down too; a click on it just folds the section.)

#### `down_arrows::walk`
[src/ui/sweep_tests.rs:519](../../../src/ui/sweep_tests.rs#L519)

```rust
fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Pos2>)
```

Recurses through shapes looking for down-pointing triangles.

### `faults`
[src/ui/sweep_tests.rs:543](../../../src/ui/sweep_tests.rs#L543)

```rust
fn faults(rig: &Rig, shapes: &Shapes, when: &str) -> Vec<String>
```

Everything wrong with one frame of one window.

### `report`
[src/ui/sweep_tests.rs:579](../../../src/ui/sweep_tests.rs#L579)

```rust
fn report(findings: Vec<String>)
```

Fails the test with every finding listed, if there are any.

### `handle_name`
[src/ui/sweep_tests.rs:661](../../../src/ui/sweep_tests.rs#L661)

```rust
fn handle_name([l, r, t, b]: [bool; 4]) -> String
```

A resize handle's name for a failure message, from the sides it moves: `top-left`, `bottom`, and so on.

### `outward`
[src/ui/sweep_tests.rs:667](../../../src/ui/sweep_tests.rs#L667)

```rust
fn outward([l, r, t, b]: [bool; 4]) -> egui::Vec2
```

The way that makes a window bigger, for the handle moving `sides`.

### `mirrored`
[src/ui/sweep_tests.rs:673](../../../src/ui/sweep_tests.rs#L673)

```rust
fn mirrored([l, r, t, b]: [bool; 4]) -> [bool; 4]
```

The handle across from the one moving `sides`.

### `moved_edge`
[src/ui/sweep_tests.rs:681](../../../src/ui/sweep_tests.rs#L681)

```rust
fn moved_edge(start: Rect, r: Rect, [l, _, t, _]: [bool; 4]) -> Option<&'static str>
```

The edge of `r` that should have stayed where `start` had it and didn't, if one: on each axis the side across from a held one, or, on an axis not held, the left or top one (a window sized by wrapped text may still change height as it narrows).

### `same`
[src/ui/sweep_tests.rs:696](../../../src/ui/sweep_tests.rs#L696)

```rust
fn same(a: Rect, b: Rect) -> bool
```

Whether two rects match to within half a point on every corner — what egui's pixel rounding leaves.

### `painted`
[src/ui/sweep_tests.rs:701](../../../src/ui/sweep_tests.rs#L701)

```rust
fn painted(shapes: &Shapes) -> Option<Rect>
```

The window's frame as painted: the biggest rect in the panel colour.

#### `painted::walk`
[src/ui/sweep_tests.rs:702](../../../src/ui/sweep_tests.rs#L702)

```rust
fn walk(shape: &egui::Shape, out: &mut Option<Rect>)
```

Goes through every shape painted, nested ones included, and keeps the biggest rect filled in the panel colour.

## `impl Rig`

### `Rig::drag_handle`
[src/ui/sweep_tests.rs:725](../../../src/ui/sweep_tests.rs#L725)

```rust
fn drag_handle(&mut self, sides: [bool; 4], by: egui::Vec2, steps: usize) -> (Vec<Rect>, Rect)
```

Press the handle moving `sides` — just outside the window, in egui's grab band and clear of the title bar — and drag it `by` over `steps` frames. The window as painted each frame of the drag, and its rect once let go.

## Free functions

### `snapshot`
[src/ui/sweep_tests.rs:1067](../../../src/ui/sweep_tests.rs#L1067)

```rust
fn snapshot(rig: &mut Rig, ppp: f32) -> image::RgbaImage
```

What `rig` draws, painted on the CPU into an image cropped to its window: egui's meshes over the theme background, at `ppp` pixels a point. For looking at a layout without starting the app, which would share the real config folder.

### `snapshot_of`
[src/ui/sweep_tests.rs:1074](../../../src/ui/sweep_tests.rs#L1074)

```rust
fn snapshot_of(rig: &mut Rig, ppp: f32, crop: Rect) -> image::RgbaImage
```

`snapshot`, cropped to `crop` rather than to the window: for a window with a menu open beside it.

### `guide_set`
[src/ui/sweep_tests.rs:1149](../../../src/ui/sweep_tests.rs#L1149)

```rust
fn guide_set() -> Vec<crate::tools::perspective::PerspectiveGrid>
```

A floor and one guide of every other kind, spread out so each shows.

## Tests

### Tests in this file

Run with `cargo test ui::sweep_tests` · 11 tests

| Test | What it checks |
|---|---|
| [`every_window_is_clean_and_steady_at_rest`](../../../src/ui/sweep_tests.rs#L586) | Shown, left alone: nothing overlaps, runs off or clashes, and the window holds its size frame after frame. |
| [`every_window_resizes_on_one_axis_at_a_time`](../../../src/ui/sweep_tests.rs#L606) | Dragging one edge leaves the other dimension alone and lands where dragged; dragging back returns the window to its size. (Wider, a window sized by wrapped text may get shorter: it wraps onto fewer lines.) |
| [`every_window_stays_clean_at_its_narrowest`](../../../src/ui/sweep_tests.rs#L637) | Pulled as narrow as it goes: what is left still doesn't overlap or spill. |
| [`every_window_resize_stops_at_its_limits`](../../../src/ui/sweep_tests.rs#L753) | Dragging an edge or a corner only ever resizes a window. Dragged on past its narrowest, its widest or the screen's edge, the held edge stops there and the rest stay put, every frame of the drag and once let go. (egui 0.29 put a window held by its left or top edge where the pointer was and then held it to its limits, so past them the far edge followed the pointer and the window moved; and an edge dragged off the screen was pushed back, moving the window the other way.) |
| [`every_handle_resizes_as_far_as_dragged`](../../../src/ui/sweep_tests.rs#L793) | Short of its limits, every handle resizes the window as far as it is dragged, the left and top ones just as the right and bottom ones do. |
| [`every_window_is_clean_with_its_sections_open`](../../../src/ui/sweep_tests.rs#L829) | Every folded section opened: nothing overlaps or spills, the window holds steady, and it gets no wider than it opened at — a section is laid out to the window, not the other way round. |
| [`a_busy_project_leaves_every_window_its_size`](../../../src/ui/sweep_tests.rs#L855) | A busier project — more layers, long names, cleanup chains, a group, faded layers, a long scene, camera keys, a brush with many sizes remembered, brush values a drag left unrounded — leaves every window the size it was, and still clean. |
| [`every_combo_box_opens_on_screen`](../../../src/ui/sweep_tests.rs#L942) | Every combo box opened, one at a time, with every section open: its list lands on the screen, and the window under it keeps its width. |
| [`the_whole_ui_fits_common_screens`](../../../src/ui/sweep_tests.rs#L996) | The whole UI at common screen sizes: every window on screen, and no ID clashes between windows. |
| [`the_brush_panel_keeps_its_rows_apart_at_its_narrowest`](../../../src/ui/sweep_tests.rs#L1041) | However narrow the Brush panel goes, the H/S/L fields stay clear of the Paste button after them, and the backdrop row keeps its colour and opacity. (Their frames, not their text, would collide, which the overlap sweep doesn't see.) |
| [`snapshots`](../../../src/ui/sweep_tests.rs#L1185) | Writes the Brush panel and Settings as PNGs into `SNAPSHOT_DIR`, for a look at the layout. `SNAPSHOT_DIR=... cargo test -- --ignored snapshots` |
