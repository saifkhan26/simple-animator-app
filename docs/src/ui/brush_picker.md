# `src/ui/brush_picker.rs` — the brush picker grid

> **Source:** [src/ui/brush_picker.rs](../../../src/ui/brush_picker.rs) · **Module:** `crate::ui::brush_picker` · **Size:** 420 lines · Line links as of commit `88f969c`

## What this file is for

The brush picker inside the Brush settings window: a **searchable grid of thumbnails** in the brush library's
three groups (the app's own presets, the Krita presets the app ships, and imported Krita presets), plus a short
plain-language summary of the Krita preset in use ("tip: gradient bar, size from pressure, opacity from tilt…").
Brushes this engine can't paint are shown faded.

## How it connects

- **Used by:** [ui/shell.rs](shell.md) (Brush settings window).
- **Uses:** [brush_library/mod.rs](../brush_library/mod.md) (entries, thumbnails), [tools/krita/mod.rs](../tools/krita/mod.md)
  (`PixelBrush`), [tools/krita/sensors.rs](../tools/krita/sensors.md) (`SensorKind`), [app.rs](../app.md)
  (`AppState::brush`, `brush_thumbs`, `brush_search`).

## Rust concepts in this file

**Out-parameter for a deferred action.** `groups(state, ui, needle, &mut picked)` records the clicked brush id in
`picked` instead of acting immediately — because `state` is only borrowed *immutably* while the grid is drawn;
after drawing, `pick(state, id)` runs with a mutable borrow. A common pattern for satisfying the borrow checker
in immediate-mode UI. More: [Ownership and borrowing](../../rust-primer.md#ownership-and-borrowing)

## Types

### `const TILE`
[src/ui/brush_picker.rs:16](../../../src/ui/brush_picker.rs#L16)

```rust
const TILE: f32 = 48.0;
```

Thumbnail size on screen.

### `const TILE_W`
[src/ui/brush_picker.rs:18](../../../src/ui/brush_picker.rs#L18)

```rust
const TILE_W: f32 = TILE + 16.0;
```

A tile's footprint: the thumbnail with a margin, and two lines of name.

### `const TILE_H`
[src/ui/brush_picker.rs:19](../../../src/ui/brush_picker.rs#L19)

```rust
const TILE_H: f32 = TILE + 32.0;
```

A tile's height (thumbnail plus two lines of name); see `TILE_W`.

### `const PAPER`
[src/ui/brush_picker.rs:22](../../../src/ui/brush_picker.rs#L22)

```rust
pub(crate) const PAPER: egui::Color32 = egui::Color32::from_rgb(226, 226, 222);
```

What thumbnails sit on: a paper colour, so dark strokes read on the dark theme.

## Free functions

### `tile`
[src/ui/brush_picker.rs:26](../../../src/ui/brush_picker.rs#L26)

```rust
fn tile(ui: &mut egui::Ui, thumb: Option<&egui::TextureHandle>, name: &str, selected: bool, enabled: bool) -> egui::Response
```

One brush in the grid: a fixed-size tile, so the grid lines up however long the names are. A brush that cannot paint is drawn faded.

### `sync_thumbs`
[src/ui/brush_picker.rs:61](../../../src/ui/brush_picker.rs#L61)

```rust
fn sync_thumbs(state: &mut AppState, ctx: &egui::Context)
```

Upload the thumbnails the library has decoded and the picker has not.

### `brush_for`
[src/ui/brush_picker.rs:79](../../../src/ui/brush_picker.rs#L79)

```rust
fn brush_for(state: &AppState, id: &str, color: [u8; 4]) -> Option<BrushSettings>
```

The brush `id` makes, in `color`: an app preset as it is, a Krita preset on the Krita engine at the preset's own size.

### `pick`
[src/ui/brush_picker.rs:99](../../../src/ui/brush_picker.rs#L99)

```rust
pub fn pick(state: &mut AppState, id: &str)
```

Pick `id`: an app preset replaces the brush, a Krita preset sets the Krita engine on it at the preset's own size. The colour stays.

### `pick_for_pen`
[src/ui/brush_picker.rs:106](../../../src/ui/brush_picker.rs#L106)

```rust
pub fn pick_for_pen(state: &mut AppState, slot: usize, id: &str)
```

Pick `id` into pen slot `slot`, as `pick` does into the brush in hand.

### `slot_brush`
[src/ui/brush_picker.rs:114](../../../src/ui/brush_picker.rs#L114)

```rust
fn slot_brush(state: &AppState, slot: usize) -> &BrushSettings
```

Pen slot `slot`'s brush as it is now: the live one while it's in hand.

### `krita_id`
[src/ui/brush_picker.rs:124](../../../src/ui/brush_picker.rs#L124)

```rust
fn krita_id(b: &BrushSettings) -> Option<String>
```

The Krita preset `b` paints with, for the grid to mark it.

### `brush_grid`
[src/ui/brush_picker.rs:128](../../../src/ui/brush_picker.rs#L128)

```rust
pub fn brush_grid(state: &mut AppState, ui: &mut egui::Ui)
```

Draws the search box and the grid of brush groups, then applies a click (`pick`) after drawing.

### `delete_confirm`
[src/ui/brush_picker.rs:151](../../../src/ui/brush_picker.rs#L151)

```rust
fn delete_confirm(state: &mut AppState, ui: &mut egui::Ui, asked: Option<String>)
```

Deleting a brush, once asked: a row under the grid naming it, to say yes or no. Deleted, its folder is gone for good, and anything that painted with it falls back to the built-in Pencil-5 (see `forget_brush`).

### `forget_brush`
[src/ui/brush_picker.rs:197](../../../src/ui/brush_picker.rs#L197)

```rust
pub fn forget_brush(state: &mut AppState, id: &str)
```

Every brush that painted with library brush `id` (the one in hand, the pen slots', the other tools') stops naming it: it paints the built-in Pencil-5, as one whose brush has gone missing would anyway.

### `new_brush_menu`
[src/ui/brush_picker.rs:218](../../../src/ui/brush_picker.rs#L218)

```rust
pub fn new_brush_menu(state: &mut AppState, ui: &mut egui::Ui)
```

A menu button making a brush whose tip is a picture or the selection: a new Krita preset under Imported that turns its tip to the stroke's direction (see `BrushLibrary::new_brush`), picked at once so the editor shows it. One button, so it shares a row with Import.

### `brush_from_picture`
[src/ui/brush_picker.rs:262](../../../src/ui/brush_picker.rs#L262)

```rust
fn brush_from_picture(state: &mut AppState, path: &std::path::Path) -> anyhow::Result<String>
```

**New brush ▸ From picture…**: opens the picture, turns it into tip coverage (`tips::coverage_of_picture`),
saves it as one of the user's tips and makes a new brush on it named after the file. Returns the new brush's
library id, or why it couldn't (unreadable picture, nothing in it to paint).

### `brush_from_selection`
[src/ui/brush_picker.rs:270](../../../src/ui/brush_picker.rs#L270)

```rust
fn brush_from_selection(state: &mut AppState) -> anyhow::Result<String>
```

**New brush ▸ From selection**: the same as [`brush_from_picture`](#brush_from_picture), but the tip is what is
selected on the current layer (`AppState::selection_coverage`): the more opaque a pixel, the more it paints.

### `pen_brush_grid`
[src/ui/brush_picker.rs:280](../../../src/ui/brush_picker.rs#L280)

```rust
pub fn pen_brush_grid(state: &mut AppState, ui: &mut egui::Ui, slot: usize)
```

The grid in a pen slot's right-click menu: the same brushes, picked into that slot whether it is in hand or not, with a search box of its own.

### `search_box`
[src/ui/brush_picker.rs:296](../../../src/ui/brush_picker.rs#L296)

```rust
fn search_box(ui: &mut egui::Ui, text: &mut String)
```

A magnifying glass and a one-line text field bound to `text`, filling the row. Shared by the Brush
panel's grid (`state.brush_search`) and a pen slot's menu (`state.pen_menu_search`), so each keeps
its own search.

### `groups`
[src/ui/brush_picker.rs:308](../../../src/ui/brush_picker.rs#L308)

```rust
fn groups(
    state: &AppState,
    ui: &mut egui::Ui,
    needle: &str,
    current: Option<&str>,
    picked: &mut Option<String>,
    mut delete: Option<&mut Option<String>>,
)
```

Draws each library group whose brushes match the search text, as rows of tiles; records a clicked id in
`picked`. `current` is the Krita preset of the brush being picked for, which its tile is marked as.

### `sensor_name`
[src/ui/brush_picker.rs:361](../../../src/ui/brush_picker.rs#L361)

```rust
fn sensor_name(k: SensorKind) -> &'static str
```

A sensor's human name for the summary ("pressure", "tilt direction", …).

### `describe`
[src/ui/brush_picker.rs:378](../../../src/ui/brush_picker.rs#L378)

```rust
pub fn describe(b: &PixelBrush) -> Vec<String>
```

What a library preset does, in a few lines.
