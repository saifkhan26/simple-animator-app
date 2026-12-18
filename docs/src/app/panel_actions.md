# `src/app/panel_actions.rs` — keys and pie wedges for options set in panels

> **Source:** [src/app/panel_actions.rs](../../../src/app/panel_actions.rs) · **Module:** `crate::app::panel_actions` · **Size:** 472 lines · Line links as of commit `119096d`

## What this file is for

Some settings only had a control in a panel: a guide's switches in its Grid settings, the onion's
counts, the lock and blend mode on a layer's row, the timeline's loop and step, the camera guide.
This file gives each of them an `Action`, so a key or a pie wedge can reach it without opening the
panel.

Each action does what its control does — a switch flips the same field, a blend mode or an opacity
is the same undo step — and asks the same question the panel asks before showing it: a guide's
switch only applies to the guide kinds whose settings show it
([`guide_has`](#guide_has)). [`AppState::panel_on`](#appstatepanel_on) and
[`AppState::panel_ready`](#appstatepanel_ready) answer the pie ring's "is it on?" and "can it run?"
for these actions; `app/pie.rs` asks them for anything it doesn't know itself.

## Types

### `const OPACITY_STEP`
[src/app/panel_actions.rs:16](../../../src/app/panel_actions.rs#L16)

```rust
const OPACITY_STEP: f32 = 0.1;
```

What one press of an opacity key moves a layer's opacity by.

## `impl AppState`

### `AppState::dispatch_panel`
[src/app/panel_actions.rs:21](../../../src/app/panel_actions.rs#L21)

```rust
pub(super) fn dispatch_panel(&mut self, a: Action)
```

Run one of the panel options' actions. One that can't apply now (no guide, a guide of a kind without that setting) does nothing.

### `AppState::panel_on`
[src/app/panel_actions.rs:101](../../../src/app/panel_actions.rs#L101)

```rust
pub(super) fn panel_on(&self, a: Action) -> Option<bool>
```

Whether a panel option's action is on now, for the ones that set something that stays. `None` for every other action.

### `AppState::panel_ready`
[src/app/panel_actions.rs:132](../../../src/app/panel_actions.rs#L132)

```rust
pub(super) fn panel_ready(&self, a: Action) -> Option<bool>
```

Whether a panel option's action can do anything now: a guide's needs a guide of a kind that has that setting, a layer's a layer. `None` for every other action.

## Free functions

### `is_guide_switch`
[src/app/panel_actions.rs:171](../../../src/app/panel_actions.rs#L171)

```rust
fn is_guide_switch(a: Action) -> bool
```

Whether `a` flips one of a guide's switches.

### `guide_switch`
[src/app/panel_actions.rs:177](../../../src/app/panel_actions.rs#L177)

```rust
fn guide_switch(a: Action, g: &mut PerspectiveGrid) -> Option<&mut bool>
```

The switch on guide `g` that action `a` flips, if `a` is one of the guide switches. Whether `g`'s kind shows that switch is `guide_has`.

### `guide_has`
[src/app/panel_actions.rs:198](../../../src/app/panel_actions.rs#L198)

```rust
fn guide_has(a: Action, g: &PerspectiveGrid) -> bool
```

Whether guide `g` has the switch action `a` flips: the same rule as the grid's settings, which show each switch only for the kinds it means something to.

## Tests

### `mod tests`

Run with `cargo test app::panel_actions::tests` · 13 tests

| Test | What it checks |
|---|---|
| [`guide_switches_flip_the_active_guide_and_only_where_the_kind_has_them`](../../../src/app/panel_actions.rs#L230) | Guide switches flip the active guide and only where the kind has them. |
| [`a_whole_canvas_fan_has_no_floor_to_extend`](../../../src/app/panel_actions.rs#L254) | A whole canvas fan has no floor to extend. |
| [`guide_duplicate_remove_and_reset`](../../../src/app/panel_actions.rs#L266) | Guide duplicate remove and reset. |
| [`onion_counts_step_within_their_range`](../../../src/app/panel_actions.rs#L284) | Onion counts step within their range. |
| [`layer_row_actions_match_the_row_and_blend_and_opacity_undo`](../../../src/app/panel_actions.rs#L301) | Layer row actions match the row and blend and opacity undo. |
| [`timeline_and_view_switches_flip_their_settings`](../../../src/app/panel_actions.rs#L323) | Timeline and view switches flip their settings. |
| [`go_to_jumps_to_the_ends_and_the_loop_start`](../../../src/app/panel_actions.rs#L347) | Go to jumps to the ends and the loop start. |
| [`duplicate_layer_copies_its_drawings_above_it_in_one_undo_step`](../../../src/app/panel_actions.rs#L361) | Duplicate layer copies its drawings above it in one undo step. |
| [`duplicate_layer_stays_in_its_group_and_a_group_header_does_nothing`](../../../src/app/panel_actions.rs#L392) | Duplicate layer stays in its group and a group header does nothing. |
| [`merge_down_runs_where_the_button_would`](../../../src/app/panel_actions.rs#L413) | Merge down runs where the button would. |
| [`pin_frame_pins_this_frame_and_a_second_press_unpins_it`](../../../src/app/panel_actions.rs#L423) | Pin frame pins this frame and a second press unpins it. |
| [`fill_switches_flip_and_sit_in_the_fill_pie`](../../../src/app/panel_actions.rs#L440) | Fill switches flip and sit in the fill pie. |
| [`blender_actions_wait_for_a_linked_blender_and_say_why`](../../../src/app/panel_actions.rs#L461) | Blender actions wait for a linked blender and say why. |

**Test helpers** (used only by the tests above):

- [`with_guide`](../../../src/app/panel_actions.rs#L222) — With guide.
