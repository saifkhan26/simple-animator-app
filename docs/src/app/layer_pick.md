# `src/app/layer_pick.rs` — picking a layer by clicking it on the canvas

> **Source:** [src/app/layer_pick.rs](../../../src/app/layer_pick.rs) · **Module:** `crate::app::layer_pick` · **Size:** 287 lines · Line links as of commit `d88e8f4`

## What this file is for

The **Pick layer** key (unbound until you set it in Settings) arms a one-shot mode: the next press on
the canvas makes the topmost layer that shows ink under the pointer the active layer. Tapping the key or
holding it both arm it; the press itself ends it, whether it picked a layer or landed on bare paper, and
Esc or the key again put it away without a press. While it is armed the canvas shows a crosshair and a
small tag naming the layer a press would pick, and the press never draws.

"Shows ink" follows what the canvas shows: hidden layers (or layers in a hidden group) and layers at zero
opacity are skipped, a clipped layer counts only where its base has ink too, and the faint fringe of a
soft edge doesn't count. Ink within a few screen pixels of the pointer counts, so thin or grainy pencil
lines are easy to hit at any zoom. Picking a layer inside a folded group unfolds the group so its row
shows in the Layers panel.

The hit test reads one pixel per layer per probe point straight from each drawing (`Canvas::px`, which
works on packed cells without unpacking them), so running it every frame for the hover tag is cheap.

A child module of `app` so it can call `AppState`'s private `select_layer`.

## How it connects

- **Used by:** [app.rs](../app.md) `dispatch` (`Action::PickLayer`) and `handle_keys` (Esc puts the pick
  away first), [ui/shell.rs](../ui/shell.md) (the canvas press and the hover tag).
- **Uses:** [doc/transform.rs](../doc/transform.md) (`doc_to_cell`, through each layer's transform),
  [doc/groups.rs](../doc/groups.md) (`shows`, `group_of`, `children`),
  [doc/project.rs](../doc/project.md) (`clip_base`), [doc/canvas.rs](../doc/canvas.md) (`px`).

## Types

### `const REACH`
[src/app/layer_pick.rs:13](../../../src/app/layer_pick.rs#L13)

```rust
const REACH: f32 = 3.0;
```

How near the pointer, in screen pixels, ink counts as under it: enough to land on a thin line, or on a grainy pencil line between its grains.

### `const MIN_INK`
[src/app/layer_pick.rs:17](../../../src/app/layer_pick.rs#L17)

```rust
const MIN_INK: f32 = 24.0;
```

Alpha a pixel needs, after its layer's opacity, to count as ink: the faint fringe of a soft edge doesn't.

### `const MAX_REACH`
[src/app/layer_pick.rs:20](../../../src/app/layer_pick.rs#L20)

```rust
const MAX_REACH: f32 = 16.0;
```

Furthest the reach goes in document pixels, however far out the view is.

## `impl AppState`

### `AppState::toggle_layer_pick`
[src/app/layer_pick.rs:24](../../../src/app/layer_pick.rs#L24)

```rust
pub fn toggle_layer_pick(&mut self)
```

Arm the layer pick, or put it away if it is armed.

### `AppState::layer_pick_at`
[src/app/layer_pick.rs:32](../../../src/app/layer_pick.rs#L32)

```rust
pub fn layer_pick_at(&mut self, doc: (f32, f32)) -> bool
```

The press that ends an armed pick, at document point `doc`: the layer with ink there becomes the active one, its group unfolded so its row shows. A press on bare paper leaves the active layer as it was. Returns whether a layer was picked.

### `AppState::layer_pick_label`
[src/app/layer_pick.rs:46](../../../src/app/layer_pick.rs#L46)

```rust
pub fn layer_pick_label(&self, doc: (f32, f32)) -> Option<String>
```

What a press at `doc` would pick, named for the tag beside the pointer: the layer's name, after its group's. `None` over bare paper.

### `AppState::layer_pick_reach`
[src/app/layer_pick.rs:57](../../../src/app/layer_pick.rs#L57)

```rust
fn layer_pick_reach(&self) -> f32
```

`REACH` in document pixels at the current zoom.

### `AppState::layer_under`
[src/app/layer_pick.rs:65](../../../src/app/layer_pick.rs#L65)

```rust
pub fn layer_under(&self, doc: (f32, f32), reach: f32) -> Option<usize>
```

The topmost layer on the canvas with ink within `reach` document pixels of `doc`, on the current frame. Hidden layers, and layers in a hidden group, are passed over, as are layers at no opacity; a clipped layer has ink only where its base does too.

### `AppState::shown_opacity`
[src/app/layer_pick.rs:86](../../../src/app/layer_pick.rs#L86)

```rust
fn shown_opacity(&self, li: usize) -> f32
```

Layer `li`'s opacity on the canvas, its group's included. Nothing for a hidden layer, or for a group's header, which has no ink of its own.

### `AppState::ink_at`
[src/app/layer_pick.rs:97](../../../src/app/layer_pick.rs#L97)

```rust
fn ink_at(&self, li: usize, f: usize, doc: (f32, f32), opacity: f32) -> bool
```

Whether layer `li` shows ink at `doc` on frame `f`, drawn at `opacity`: its own pixel there, and a clipped layer's base's too.

### `AppState::alpha_at`
[src/app/layer_pick.rs:121](../../../src/app/layer_pick.rs#L121)

```rust
fn alpha_at(&self, li: usize, f: usize, doc: (f32, f32)) -> u8
```

The alpha of layer `li`'s drawing on frame `f` at document point `doc`, through the layer's transform. Nothing off its canvas, or on a frame without a drawing.

## Tests

### `mod tests`

Run with `cargo test app::layer_pick::tests` · 9 tests

| Test | What it checks |
|---|---|
| [`the_topmost_layer_with_ink_is_picked`](../../../src/app/layer_pick.rs#L182) | The topmost layer with ink is picked. |
| [`a_press_on_bare_paper_keeps_the_layer_and_ends_the_pick`](../../../src/app/layer_pick.rs#L195) | A press on bare paper keeps the layer and ends the pick. |
| [`the_key_again_puts_it_away`](../../../src/app/layer_pick.rs#L205) | The key again puts it away. |
| [`hidden_and_clear_layers_are_passed_over`](../../../src/app/layer_pick.rs#L213) | Hidden and clear layers are passed over. |
| [`a_soft_fringe_is_not_ink`](../../../src/app/layer_pick.rs#L225) | A soft fringe is not ink. |
| [`the_reach_finds_a_line_just_beside_the_pointer`](../../../src/app/layer_pick.rs#L238) | The reach finds a line just beside the pointer. |
| [`a_moved_layer_is_hit_where_it_shows`](../../../src/app/layer_pick.rs#L247) | A moved layer is hit where it shows. |
| [`a_clipped_layer_has_ink_only_over_its_base`](../../../src/app/layer_pick.rs#L257) | A clipped layer has ink only over its base. |
| [`a_layer_in_a_folded_group_is_picked_and_shown`](../../../src/app/layer_pick.rs#L268) | A layer in a folded group is picked and shown. |

**Test helpers** (used only by the tests above):

- [`ink`](../../../src/app/layer_pick.rs#L145) — Layer `li`'s drawing on frame 0 replaced by one inked opaque black over the square `x0..x1` × `y0..y1`.
- [`three`](../../../src/app/layer_pick.rs#L161) — Three layers, bottom up: "paper fill" inked all over the left half, "lines" over a square in the middle, and an empty "top".
- [`mid`](../../../src/app/layer_pick.rs#L177) — Mid.
