# `src/app/pie.rs` — opening a pie menu and picking from it

> **Source:** [src/app/pie.rs](../../../src/app/pie.rs) · **Module:** `crate::app::pie` · **Size:** 590 lines · Line links as of commit `82d81b9`

## What this file is for

The app's side of the pie menus: which pie is open and where ([`PieOpen`](#struct-pieopen)), the
wedge under the pen, and what a pick does. Like the other `app/` children it is an `impl AppState`
split out of `app.rs` so it can reach `AppState`'s private state.

A pie opens three ways ([`PieVia`](#enum-pievia)): its key held, where letting go over a wedge
picks it and a quick tap leaves the pie open for a click; tapped open (sticky); or a middle- or
right-button drag set to it in Settings, where the release picks. The middle of the ring, Esc and
a right-click close it without doing anything.

It also holds the "mode" actions the Tool options pie uses (shape kinds, selection shapes, fill
modes, smoothing kinds, guides to add — [`AppState::dispatch_mode`](#appstatedispatch_mode)), and
the two questions the ring asks of every action: is it on now ([`AppState::action_on`](#appstateaction_on))
and can it run now ([`AppState::action_ready`](#appstateaction_ready)).

## Types

### `enum PieVia`
[src/app/pie.rs:21](../../../src/app/pie.rs#L21)

How an open pie was opened, which says what picks from it.

| Variant | Meaning |
|---|---|
| `Key { key: egui::Key, at: f64 }` | Its key is held down: letting go of `key` picks. `at` is when it opened, in egui's seconds. |
| `Sticky` | Tapped open: the next click picks. |
| `Button` | A button drag: the button's release picks. |

### `struct PieOpen`
[src/app/pie.rs:33](../../../src/app/pie.rs#L33)

The pie that is open.

| Field | Type | Meaning |
|---|---|---|
| `id` | `PieId` | Which pie. |
| `anchor` | `egui::Pos2` | Its centre, in screen points. |
| `hover` | `Option<usize>` | The wedge under the pen, if it is out of the middle. |
| `via` | `PieVia` | How it was opened, which says what picks from it. |

### `enum PieItem`
[src/app/pie.rs:44](../../../src/app/pie.rs#L44)

What a wedge holds.

| Variant | Meaning |
|---|---|
| `Action(Action)` | An action, run through `dispatch` like its key. |
| `Size(f32)` | A brush radius, on the Brush sizes pie. |

## `impl AppState`

### `AppState::pie_key`
[src/app/pie.rs:53](../../../src/app/pie.rs#L53)

```rust
pub(super) fn pie_key(&mut self, id: PieId)
```

A pie's key went down: open it at the pen on the next frame (see `AppState::take_pie_request`), or close it if it is the one open.

### `AppState::take_pie_request`
[src/app/pie.rs:67](../../../src/app/pie.rs#L67)

```rust
pub fn take_pie_request(&mut self, ctx: &egui::Context)
```

Open the pie whose key went down this frame, at the pen. Never while a button is down: a pie can't open over a stroke or a drag.

### `AppState::open_pie`
[src/app/pie.rs:85](../../../src/app/pie.rs#L85)

```rust
pub fn open_pie(&mut self, id: PieId, at: egui::Pos2, via: PieVia)
```

Open pie `id` centred on `at`, opened the way `via` says, with nothing under the pen yet.

### `AppState::pie_hover`
[src/app/pie.rs:90](../../../src/app/pie.rs#L90)

```rust
pub fn pie_hover(&mut self, at: egui::Pos2)
```

The pen is at screen point `at`: the wedge under it lights.

### `AppState::pie_key_held`
[src/app/pie.rs:100](../../../src/app/pie.rs#L100)

```rust
pub fn pie_key_held(&mut self, held: bool, now: f64)
```

Each frame a key-held pie is open: has its key come up? Let go over a wedge picks it; a quick tap in the middle leaves the pie open for a click; anything else closes it. `now` is egui's time.

### `AppState::pie_release`
[src/app/pie.rs:118](../../../src/app/pie.rs#L118)

```rust
pub fn pie_release(&mut self)
```

Pick the wedge under the pen, if any, and close the pie.

### `AppState::close_pie`
[src/app/pie.rs:128](../../../src/app/pie.rs#L128)

```rust
pub fn close_pie(&mut self) -> bool
```

Close the pie, picking nothing. `true` if one was open.

### `AppState::remove_pie`
[src/app/pie.rs:135](../../../src/app/pie.rs#L135)

```rust
pub fn remove_pie(&mut self, pie: PieId)
```

Take `pie` away, built-in or the user's, with its key, and set back to Nothing a button that opened it. The last pie left stays.

### `AppState::pie_items`
[src/app/pie.rs:157](../../../src/app/pie.rs#L157)

```rust
pub fn pie_items(&self, id: PieId) -> [Option<PieItem>; WEDGES]
```

What pie `id`'s wedges hold now.

### `AppState::pie_pick`
[src/app/pie.rs:182](../../../src/app/pie.rs#L182)

```rust
pub fn pie_pick(&mut self, id: PieId, w: usize)
```

Run wedge `w` of pie `id`. An empty wedge, or one that can't run now, does nothing.

### `AppState::pie_item_on`
[src/app/pie.rs:199](../../../src/app/pie.rs#L199)

```rust
pub fn pie_item_on(&self, item: PieItem) -> bool
```

Whether `item` is what is set now: the tool in hand, a mode picked, a switch that is on. Lit on its wedge.

### `AppState::action_on`
[src/app/pie.rs:208](../../../src/app/pie.rs#L208)

```rust
pub fn action_on(&self, a: Action) -> Option<bool>
```

Whether `a` is on, for the actions that set something that stays: `None` for the rest, which only do something once.

### `AppState::action_ready`
[src/app/pie.rs:273](../../../src/app/pie.rs#L273)

```rust
pub fn action_ready(&self, a: Action) -> bool
```

Whether `a` can do anything now. A wedge that can't is drawn faint and picks nothing.

### `AppState::dispatch_mode`
[src/app/pie.rs:310](../../../src/app/pie.rs#L310)

```rust
pub(super) fn dispatch_mode(&mut self, a: Action)
```

The modes and switches the Tool options pie holds, for the actions that name them. A mode of another tool takes that tool first.

### `AppState::add_guide`
[src/app/pie.rs:377](../../../src/app/pie.rs#L377)

```rust
fn add_guide(&mut self, g: PerspectiveGrid)
```

Add guide `g` as the active one, and show the guides.

## Tests

### `mod tests`

Run with `cargo test app::pie::tests` · 14 tests

| Test | What it checks |
|---|---|
| [`letting_go_over_a_wedge_runs_it`](../../../src/app/pie.rs#L398) | Letting go over a wedge runs it. |
| [`a_tap_in_the_middle_stays_open_and_a_slow_one_closes`](../../../src/app/pie.rs#L410) | A tap in the middle stays open and a slow one closes. |
| [`the_middle_and_an_empty_wedge_pick_nothing`](../../../src/app/pie.rs#L428) | The middle and an empty wedge pick nothing. |
| [`the_same_key_closes_its_pie_and_another_swaps`](../../../src/app/pie.rs#L439) | The same key closes its pie and another swaps. |
| [`tool_options_follow_the_tool_and_light_the_mode_set`](../../../src/app/pie.rs#L451) | Tool options follow the tool and light the mode set. |
| [`a_mode_key_takes_its_tool`](../../../src/app/pie.rs#L468) | A mode key takes its tool. |
| [`smoothing_modes_set_the_pen_and_stand_for_nothing_off_it`](../../../src/app/pie.rs#L479) | Smoothing modes set the pen and stand for nothing off it. |
| [`selection_and_track_wedges_wait_for_something_to_work_on`](../../../src/app/pie.rs#L494) | Selection and track wedges wait for something to work on. |
| [`a_guide_wedge_adds_that_guide_and_shows_the_guides`](../../../src/app/pie.rs#L503) | A guide wedge adds that guide and shows the guides. |
| [`the_sizes_pie_sets_the_brush_radius`](../../../src/app/pie.rs#L514) | The sizes pie sets the brush radius. |
| [`a_custom_pie_opens_only_once_added_and_leaves_no_trace_removed`](../../../src/app/pie.rs#L526) | A custom pie opens only once added and leaves no trace removed. |
| [`a_removed_built_in_pie_neither_opens_nor_answers_its_button`](../../../src/app/pie.rs#L549) | A removed built in pie neither opens nor answers its button. |
| [`the_last_pie_left_stays`](../../../src/app/pie.rs#L567) | The last pie left stays. |
| [`picking_fill_from_a_pie_keeps_the_fill_mode`](../../../src/app/pie.rs#L582) | Picking fill from a pie keeps the fill mode. |

**Test helpers** (used only by the tests above):

- [`at`](../../../src/app/pie.rs#L388) — At.
- [`open`](../../../src/app/pie.rs#L393) — Open.
