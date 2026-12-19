# `src/ui/brush_picker.rs` — the brush picker grid

> **Source:** [src/ui/brush_picker.rs](../../../src/ui/brush_picker.rs) · **Module:** `crate::ui::brush_picker` · **Size:** 734 lines · Line links as of commit `a106d60`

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

### `const PLAIN_ERASER`
[src/ui/brush_picker.rs:25](../../../src/ui/brush_picker.rs#L25)

```rust
const PLAIN_ERASER: &str = "tool/eraser";
```

The eraser as it comes, which no library brush is.

### `enum SaveAsk`
[src/ui/brush_picker.rs:272](../../../src/ui/brush_picker.rs#L272)

What the row under a brush's name was asked for.

| Variant | Meaning |
|---|---|
| `Reset` | Back to the brush as it came. |
| `Save` | Into the brush itself. |
| `SaveAs(String)` | As a new brush, of this name. |

### `enum Ask`
[src/ui/brush_picker.rs:368](../../../src/ui/brush_picker.rs#L368)

What a right-click on one of the user's own brushes asked for.

| Variant | Meaning |
|---|---|
| `Delete(String)` | Delete this brush, once confirmed. |
| `Rename(String)` | Give this brush another name. |

## Free functions

### `tile`
[src/ui/brush_picker.rs:30](../../../src/ui/brush_picker.rs#L30)

```rust
fn tile(
    ui: &mut egui::Ui,
    thumb: Option<&egui::TextureHandle>,
    name: &str,
    selected: bool,
    enabled: bool,
    edited: bool,
) -> egui::Response
```

One brush in the grid: a fixed-size tile, so the grid lines up however long the names are. A brush that cannot paint is drawn faded.

### `sync_thumbs`
[src/ui/brush_picker.rs:75](../../../src/ui/brush_picker.rs#L75)

```rust
fn sync_thumbs(state: &mut AppState, ctx: &egui::Context)
```

Upload the thumbnails the library has decoded and the picker has not.

### `brush_for`
[src/ui/brush_picker.rs:94](../../../src/ui/brush_picker.rs#L94)

```rust
fn brush_for(state: &AppState, id: &str, color: [u8; 4]) -> Option<BrushSettings>
```

The brush `id` makes, in `color`: an app preset as it is, a Krita preset on the Krita engine at the preset's own size.

### `brush_id`
[src/ui/brush_picker.rs:117](../../../src/ui/brush_picker.rs#L117)

```rust
fn brush_id(b: &BrushSettings, tool: ActiveTool) -> Option<String>
```

The library brush `b`, in `tool`'s hand, was picked as. One from before that was noted is the Krita preset it names, the plain eraser, or for a pen the app preset it is nearest to. `None` for a tool with no brush of its own to pick.

### `nearest_app_preset`
[src/ui/brush_picker.rs:132](../../../src/ui/brush_picker.rs#L132)

```rust
fn nearest_app_preset(b: &BrushSettings) -> String
```

The app preset of `b`'s kind that differs from it in the fewest settings.

### `fresh`
[src/ui/brush_picker.rs:153](../../../src/ui/brush_picker.rs#L153)

```rust
fn fresh(state: &AppState, id: &str, like: &BrushSettings) -> Option<BrushSettings>
```

Library brush `id` as it comes, with the colour and the tool settings of `like`.

### `edited`
[src/ui/brush_picker.rs:163](../../../src/ui/brush_picker.rs#L163)

```rust
fn edited(state: &AppState, b: &BrushSettings, tool: ActiveTool) -> bool
```

Whether `b`, in `tool`'s hand, is its library brush changed: its size and opacity apart.

### `swap`
[src/ui/brush_picker.rs:171](../../../src/ui/brush_picker.rs#L171)

```rust
fn swap(state: &mut AppState, old: &BrushSettings, tool: ActiveTool, id: &str) -> Option<BrushSettings>
```

The brush to put in `tool`'s hand for picking `id` over `old`: as it was left, if it was left changed, or else as it comes. What `old` had changed is kept for when it is picked again. `None` when `old` is that brush already: picking it again takes nothing away.

### `pick`
[src/ui/brush_picker.rs:193](../../../src/ui/brush_picker.rs#L193)

```rust
pub fn pick(state: &mut AppState, id: &str)
```

Pick `id`: an app preset replaces the brush, a Krita preset sets the Krita engine on it at the preset's own size. The colour stays, and so do changes not saved: those made to the brush being left are kept in `AppState::kept_brushes` and come back when it is picked again. Picking the brush already in hand does nothing. The work is in `swap`.

### `pick_for_pen`
[src/ui/brush_picker.rs:201](../../../src/ui/brush_picker.rs#L201)

```rust
pub fn pick_for_pen(state: &mut AppState, slot: usize, id: &str)
```

Pick `id` into pen slot `slot`, as `pick` does into the brush in hand.

### `brush_head`
[src/ui/brush_picker.rs:212](../../../src/ui/brush_picker.rs#L212)

```rust
pub fn brush_head(state: &mut AppState, ui: &mut egui::Ui)
```

Over a Ribbon or Dabs brush's settings: which brush it is, whether it was changed, and Reset. A Krita brush's editor has its own. And for an eraser given another brush, the way back to the plain one.

### `save_row`
[src/ui/brush_picker.rs:284](../../../src/ui/brush_picker.rs#L284)

```rust
pub(crate) fn save_row(
    ui: &mut egui::Ui,
    key: &str,
    head: impl FnOnce(&mut egui::Ui),
    name: &str,
    reset: Option<&str>,
    save: Option<bool>,
) -> Option<SaveAsk>
```

Reset (with what it does, when there is something to undo), Save for one of the user's own brushes (and whether there is anything to save), and Save as new with its name field, kept under `key`. After whatever `head` puts first, on one row as long as it all fits.

### `slot_brush`
[src/ui/brush_picker.rs:343](../../../src/ui/brush_picker.rs#L343)

```rust
fn slot_brush(state: &AppState, slot: usize) -> &BrushSettings
```

Pen slot `slot`'s brush as it is now: the live one while it's in hand.

### `edited_ids`
[src/ui/brush_picker.rs:354](../../../src/ui/brush_picker.rs#L354)

```rust
fn edited_ids(state: &AppState, b: &BrushSettings, tool: ActiveTool) -> Vec<String>
```

The library brushes with changes not saved: those kept, and `b` in `tool`'s hand if it is one, for the grid to mark.

### `brush_grid`
[src/ui/brush_picker.rs:373](../../../src/ui/brush_picker.rs#L373)

```rust
pub fn brush_grid(state: &mut AppState, ui: &mut egui::Ui)
```

Draws the search box and the grid of brush groups, then applies a click (`pick`) after drawing.

### `rename_row`
[src/ui/brush_picker.rs:401](../../../src/ui/brush_picker.rs#L401)

```rust
fn rename_row(state: &mut AppState, ui: &mut egui::Ui, asked: Option<String>)
```

Renaming a brush, once asked: a row under the grid with its name to type over. Everything that paints with it goes on doing so.

### `delete_confirm`
[src/ui/brush_picker.rs:450](../../../src/ui/brush_picker.rs#L450)

```rust
fn delete_confirm(state: &mut AppState, ui: &mut egui::Ui, asked: Option<String>)
```

Deleting a brush, once asked: a row under the grid naming it, to say yes or no. Deleted, its folder is gone for good, and anything that painted with it falls back to the built-in Pencil-5 (see `forget_brush`).

### `forget_brush`
[src/ui/brush_picker.rs:497](../../../src/ui/brush_picker.rs#L497)

```rust
pub fn forget_brush(state: &mut AppState, id: &str)
```

Every brush that painted with library brush `id` (the one in hand, the pen slots', the other tools') stops naming it: it paints the built-in Pencil-5, as one whose brush has gone missing would anyway. Changes kept for it go too.

### `new_brush_menu`
[src/ui/brush_picker.rs:520](../../../src/ui/brush_picker.rs#L520)

```rust
pub fn new_brush_menu(state: &mut AppState, ui: &mut egui::Ui)
```

A menu button making a brush whose tip is a picture or the selection: a new Krita preset under Imported that turns its tip to the stroke's direction (see `BrushLibrary::new_brush`), picked at once so the editor shows it. One button, so it shares a row with Import.

### `brush_from_picture`
[src/ui/brush_picker.rs:564](../../../src/ui/brush_picker.rs#L564)

```rust
fn brush_from_picture(state: &mut AppState, path: &std::path::Path) -> anyhow::Result<String>
```

**New brush ▸ From picture…**: opens the picture, turns it into tip coverage (`tips::coverage_of_picture`),
saves it as one of the user's tips and makes a new brush on it named after the file. Returns the new brush's
library id, or why it couldn't (unreadable picture, nothing in it to paint).

### `brush_from_selection`
[src/ui/brush_picker.rs:572](../../../src/ui/brush_picker.rs#L572)

```rust
fn brush_from_selection(state: &mut AppState) -> anyhow::Result<String>
```

**New brush ▸ From selection**: the same as [`brush_from_picture`](#brush_from_picture), but the tip is what is
selected on the current layer (`AppState::selection_coverage`): the more opaque a pixel, the more it paints.

### `pen_brush_grid`
[src/ui/brush_picker.rs:582](../../../src/ui/brush_picker.rs#L582)

```rust
pub fn pen_brush_grid(state: &mut AppState, ui: &mut egui::Ui, slot: usize)
```

The grid in a pen slot's right-click menu: the same brushes, picked into that slot whether it is in hand or not, with a search box of its own.

### `search_box`
[src/ui/brush_picker.rs:600](../../../src/ui/brush_picker.rs#L600)

```rust
fn search_box(ui: &mut egui::Ui, text: &mut String)
```

A magnifying glass and a one-line text field bound to `text`, filling the row. Shared by the Brush
panel's grid (`state.brush_search`) and a pen slot's menu (`state.pen_menu_search`), so each keeps
its own search.

### `groups`
[src/ui/brush_picker.rs:612](../../../src/ui/brush_picker.rs#L612)

```rust
fn groups(
    state: &AppState,
    ui: &mut egui::Ui,
    needle: &str,
    current: Option<&str>,
    changed: &[String],
    picked: &mut Option<String>,
    mut ask: Option<&mut Option<Ask>>,
)
```

Draws each library group whose brushes match the search text, as rows of tiles; records a clicked id in
`picked`. `current` is the Krita preset of the brush being picked for, which its tile is marked as.

### `sensor_name`
[src/ui/brush_picker.rs:675](../../../src/ui/brush_picker.rs#L675)

```rust
fn sensor_name(k: SensorKind) -> &'static str
```

A sensor's human name for the summary ("pressure", "tilt direction", …).

### `describe`
[src/ui/brush_picker.rs:692](../../../src/ui/brush_picker.rs#L692)

```rust
pub fn describe(b: &PixelBrush) -> Vec<String>
```

What a library preset does, in a few lines.
