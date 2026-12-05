# `src/app/spring.rs` — holding a tool key to use a tool for a moment

> **Source:** [src/app/spring.rs](../../../src/app/spring.rs) · **Module:** `crate::app::spring` · **Size:** 250 lines · Line links as of commit `99f5455`

## What this file is for

Spring-loaded tools: hold a tool's key (Eraser, Fill, Lasso, a pen slot…), use the tool, let go, and the
tool you had before is back. A tap still just switches tools, and so does a hold that never touches the
canvas.

The point is that nothing has to wait to tell a tap from a hold. The tool changes on the key's first
key-down, exactly as a tap always did, so there is no delay before the first stroke. Only letting go
decides: if the tool took a press on the canvas while the key was down, the old tool comes back; if not,
the switch stays. A key let go of in the middle of a stroke (or of a polygon lasso) waits until the pen
lifts (or the polygon closes). Losing the window counts as letting go, because the key-up can be sent to
another window.

`handle_keys` in [app.rs](../app.md) sends tool keys through `dispatch_tool_key` instead of `dispatch`,
and calls `spring_tick` once a frame after the keys; the canvas in [ui/shell.rs](../ui/shell.md) calls
`spring_used` on each press that reaches the tool. Tool keys also fire on their first key-down only
(`Action::fires_once` in [input/shortcuts.rs](../input/shortcuts.md)), since auto-repeat while held would
otherwise keep re-pressing them.

A child module of `app` so it can save and restore `prev_pen`, which is private.

## How it connects

- **Used by:** [app.rs](../app.md) `handle_keys`, [ui/shell.rs](../ui/shell.md) (the canvas press).
- **Uses:** [input/shortcuts.rs](../input/shortcuts.md) (`KeyCombo::still_held`, `Action`),
  [app/select.rs](select.md) (`set_tool`, `polygon_active`), [app/lasso_fill.rs](lasso_fill.md)
  (`fill_polygon_active`).

## Types

### `struct Spring`
[src/app/spring.rs:20](../../../src/app/spring.rs#L20)

A tool key held down since it changed the tool.

| Field | Type | Meaning |
|---|---|---|
| `combo` | `KeyCombo` | The binding that changed it. |
| `tool` | `ActiveTool` | The tool it changed to; changed again some other way, it is over. |
| `back` | `ActiveTool` | The tool to go back to, and the pen memory as it was then, so a pen slot held for a moment doesn't become the one the swap key goes to. |
| `last_pen` | `ActiveTool` | `AppState::last_pen` when the key went down, put back on the way back. |
| `prev_pen` | `Option<ActiveTool>` | `AppState::prev_pen` when the key went down, put back on the way back: the pen slot the swap key goes to. |
| `used` | `bool` | The tool took a press on the canvas while the key was down. |
| `released` | `bool` | The key came up while the tool was still busy. |

## `impl AppState`

### `AppState::dispatch_tool_key`
[src/app/spring.rs:40](../../../src/app/spring.rs#L40)

```rust
pub(crate) fn dispatch_tool_key(&mut self, action: Action)
```

A tool key's press: the tool changes now, and if it did, the tool before it is remembered for when the key comes up. Held over another held tool key, it goes back to where that one would have.

### `AppState::spring_used`
[src/app/spring.rs:70](../../../src/app/spring.rs#L70)

```rust
pub fn spring_used(&mut self)
```

The tool in hand took a press on the canvas.

### `AppState::spring_tick`
[src/app/spring.rs:78](../../../src/app/spring.rs#L78)

```rust
pub(crate) fn spring_tick(&mut self, ctx: &egui::Context)
```

Once a frame, after the keys: a tool key let go of after its tool was used brings back the tool before, once nothing is under way.

### `AppState::spring_step`
[src/app/spring.rs:86](../../../src/app/spring.rs#L86)

```rust
fn spring_step(&mut self, held: bool, down: bool)
```

`AppState::spring_tick` with the key's state read: `held` while the key is down, `down` while a pointer button is.

## Tests

### `mod tests`

Run with `cargo test app::spring::tests` · 10 tests

| Test | What it checks |
|---|---|
| [`a_tap_switches_for_good`](../../../src/app/spring.rs#L128) | A tap switches for good. |
| [`held_and_used_it_goes_back_on_letting_go`](../../../src/app/spring.rs#L138) | Held and used it goes back on letting go. |
| [`held_but_never_used_it_stays`](../../../src/app/spring.rs#L151) | Held but never used it stays. |
| [`let_go_mid_stroke_it_waits_for_the_pen_to_lift`](../../../src/app/spring.rs#L160) | Let go mid stroke it waits for the pen to lift. |
| [`pressed_again_before_the_pen_lifts_it_is_held_again`](../../../src/app/spring.rs#L173) | Pressed again before the pen lifts it is held again. |
| [`another_way_of_changing_tool_ends_it`](../../../src/app/spring.rs#L186) | Another way of changing tool ends it. |
| [`fills_second_press_is_no_spring`](../../../src/app/spring.rs#L197) | Fills second press is no spring. |
| [`a_held_pen_slot_leaves_the_swap_key_alone`](../../../src/app/spring.rs#L207) | A held pen slot leaves the swap key alone. |
| [`a_key_held_over_another_goes_back_to_the_first_tool`](../../../src/app/spring.rs#L223) | A key held over another goes back to the first tool. |
| [`a_polygon_under_way_is_finished_first`](../../../src/app/spring.rs#L234) | A polygon under way is finished first. |

**Test helpers** (used only by the tests above):

- [`state`](../../../src/app/spring.rs#L120) — State.
