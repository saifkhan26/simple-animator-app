# `src/app/reach.rs` — which drawings an edit lands on

> **Source:** [src/app/reach.rs](../../../src/app/reach.rs) · **Module:** `crate::app::reach` · **Size:** 311 lines · Line links as of commit `119096d`

## What this file is for

The **Apply to: This / Picked / All** choice in the Tools panel (Liquify and the Lasso) and in the
Symmetrize window. One setting, `AppState::reach`, shared by every edit that can land on more than the
drawing in front of you:

| Edit | Where |
|---|---|
| a Liquify warp | [app/liquify.rs](liquify.md) |
| a moved, scaled, turned or flipped selection | [app/select.rs](select.md) |
| Flip and Rotate with nothing selected | [app/orient.rs](orient.md) |
| Symmetrize | [app/symmetry.rs](symmetry.md) |

- **This** — the drawing on this frame, on each layer picked in the Layers panel.
- **Picked** — that, and the drawings picked in the Timeline, on whatever layer they are.
- **All** — every drawing on each layer picked.

**Example.** A walk cycle has a head that is too big in drawings 1–6, and the scene changes at 7. Pick
1–6 in the Timeline (click the first, Shift+click the last), set *Apply to* to **Picked**, push the head
in with Liquify on any of them and press Enter. The line under the choice said "Applies to 6 drawings";
7 onwards is as it was.

## Picks that outlive the next click

Two things would otherwise lose the picks just when they are needed:

- **A press on the canvas** used to clear them, so that Delete wouldn't delete drawings while you draw.
  With the reach at *Picked* they stay lit instead, and only Delete is let go of
  ([`AppState::canvas_pressed`](#appstatecanvas_pressed)).
- **What ends a warp or a float** is often a click in the Timeline, which changes the picks and the frame
  in one go. So while one is in hand, what it reaches is noted every frame
  ([`AppState::hold_reach`](#appstatehold_reach)), and landing uses the note.

## A drawing used twice

Two keys can show one drawing (see [app/substitute.rs](substitute.md)). Changing it changes it everywhere
it is used, picked or not. [`AppState::reach_count`](#appstatereach_count) counts the picked ones that
are, and the line under the choice turns orange to say so.

## How it connects

- **Used by:** the four files above, and [ui/shell.rs](../ui/shell.md) (`reach_row` draws the choice and
  its count).
- **Uses:** [app/select.rs](select.md) (`sel_layers`, `lift_layers`, `layer_drawings`),
  [app.rs](../app.md) (`track_selection`, `known_gap`).

## Types

### `enum Reach`
[src/app/reach.rs:19](../../../src/app/reach.rs#L19)

How far an edit reaches past the drawing on show.

| Variant | Meaning |
|---|---|
| `This` | The drawing on this frame, on each layer picked. |
| `Picked` | And the drawings picked in the Timeline, whatever layer they are on. |
| `All` | Every drawing on each layer picked. |

### `struct Target`
[src/app/reach.rs:32](../../../src/app/reach.rs#L32)

A drawing an edit lands on, with its layer and a frame it shows on, which say where it sits.

| Field | Type | Meaning |
|---|---|---|
| `cell` | `CellId` | The drawing. |
| `li` | `usize` | The layer it is on. |
| `f` | `usize` | A frame it shows on: with the layer, what its transform is read at. |

### `struct Held`
[src/app/reach.rs:42](../../../src/app/reach.rs#L42)

What an edit in hand will widen to when it lands. Read while it is under way: what ends it is often a click on another layer, or another drawing in the Timeline, and by then the picks are no longer the ones it was made for.

| Field | Type | Meaning |
|---|---|---|
| `layers` | `Vec<usize>` | The layers it works on, for *All*. |
| `picks` | `Vec<(usize, usize)>` | The Timeline's picks as (layer, key frame), for *Picked*. |

### `struct ReachCount`
[src/app/reach.rs:49](../../../src/app/reach.rs#L49)

How much an edit would change now, for the line under the choice.

| Field | Type | Meaning |
|---|---|---|
| `drawings` | `usize` | Drawings an edit changes, each counted once. |
| `layers` | `usize` | Layers they are on. |
| `picked` | `usize` | Drawings picked in the Timeline. |
| `reused` | `usize` | Picked drawings also used on frames that weren't: those change too. |

## Free functions

### `once`
[src/app/reach.rs:59](../../../src/app/reach.rs#L59)

```rust
fn once(targets: impl IntoIterator<Item = Target>, seen: impl IntoIterator<Item = CellId>) -> Vec<Target>
```

`targets` with each drawing once, where it first came up.

## `impl AppState`

### `AppState::reach_now`
[src/app/reach.rs:65](../../../src/app/reach.rs#L65)

```rust
fn reach_now(&self) -> Held
```

What an edit would reach as things stand: the layers it works on, and the Timeline's picks.

### `AppState::hold_reach`
[src/app/reach.rs:73](../../../src/app/reach.rs#L73)

```rust
pub(super) fn hold_reach(&mut self)
```

Note what the edit in hand reaches, while it still is in hand.

### `AppState::reach_adds`
[src/app/reach.rs:79](../../../src/app/reach.rs#L79)

```rust
fn reach_adds(&self, held: &Held) -> Vec<Target>
```

The drawings `held` adds to the ones on show. Gaps are left out: there is nothing in them to change.

### `AppState::reach_targets`
[src/app/reach.rs:104](../../../src/app/reach.rs#L104)

```rust
pub fn reach_targets(&self) -> Vec<Target>
```

Every drawing an edit made now lands on, each once: the one on this frame on each layer it works on, then those the reach adds.

### `AppState::reach_rest`
[src/app/reach.rs:115](../../../src/app/reach.rs#L115)

```rust
pub(super) fn reach_rest(&self, live: &[CellId]) -> Vec<Target>
```

The drawings the edit in hand still has to land on, `live` being the ones it already shows on.

### `AppState::reach_count`
[src/app/reach.rs:119](../../../src/app/reach.rs#L119)

```rust
pub fn reach_count(&self) -> ReachCount
```

How many drawings on how many layers an edit changes now, for the line under the choice. `picked` and
`reused` are only counted at *Picked*: at *This* there is nothing to warn about that isn't true of any
stroke, and at *All* a reused drawing is reached anyway.

### `AppState::target_placement`
[src/app/reach.rs:144](../../../src/app/reach.rs#L144)

```rust
pub(super) fn target_placement(&self, t: &Target) -> Option<Placement>
```

Where target `t`'s drawing sits in the document.

### `AppState::clip_at`
[src/app/reach.rs:157](../../../src/app/reach.rs#L157)

```rust
pub(super) fn clip_at(&self, at: &Placement) -> Option<Mask>
```

The selection as a drawing placed `at` sees it; `None` with nothing, or everything, selected.

### `AppState::canvas_pressed`
[src/app/reach.rs:168](../../../src/app/reach.rs#L168)

```rust
pub fn canvas_pressed(&mut self)
```

A press on the canvas hands the keyboard back to it: Delete stops meaning "delete the drawings picked in the Timeline". The picks go with it, unless edits are set to reach them: then they stay, lit, and only Delete is let go of.

### `AppState::tracks_have_keys`
[src/app/reach.rs:178](../../../src/app/reach.rs#L178)

```rust
pub(super) fn tracks_have_keys(&self) -> bool
```

Whether Delete is the Timeline's: something is picked there, and the canvas hasn't been touched since.

### `AppState::picks_aside`
[src/app/reach.rs:184](../../../src/app/reach.rs#L184)

```rust
pub(super) fn picks_aside(&self) -> Vec<(usize, usize, CellId)>
```

The picks, with the drawing each is, to put back after an edit that clears them. Only while edits reach them; nothing otherwise.

### `AppState::pick_again`
[src/app/reach.rs:194](../../../src/app/reach.rs#L194)

```rust
pub(super) fn pick_again(&mut self, was: Vec<(usize, usize, CellId)>)
```

Pick again what `AppState::picks_aside` kept, where the same drawing is still keyed. Delete stays the canvas's.

## Tests

### `mod tests`

Run with `cargo test app::reach::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`the_reach_says_which_drawings_and_how_many`](../../../src/app/reach.rs#L237) | The reach says which drawings and how many. |
| [`a_picked_drawing_used_elsewhere_is_told_of_once`](../../../src/app/reach.rs#L252) | A picked drawing used elsewhere is told of once. |
| [`locked_and_hidden_layers_are_not_reached`](../../../src/app/reach.rs#L266) | Locked and hidden layers are not reached. |
| [`a_canvas_press_keeps_the_picks_only_when_edits_reach_them`](../../../src/app/reach.rs#L281) | A canvas press keeps the picks only when edits reach them. |
| [`undo_keeps_the_picks_an_edit_reaches`](../../../src/app/reach.rs#L297) | Undo keeps the picks an edit reaches. |

**Test helpers** (used only by the tests above):

- [`four`](../../../src/app/reach.rs#L215) — Four drawings on frames 0-3 of one layer, a dot in each; the playhead on frame 0.
- [`frames`](../../../src/app/reach.rs#L232) — Frames.

**Test-only types and constants:** [`RED`](../../../src/app/reach.rs#L211)
