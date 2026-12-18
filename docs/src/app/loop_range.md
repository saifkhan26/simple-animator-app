# `src/app/loop_range.rs` — the part of the timeline playback goes round

> **Source:** [src/app/loop_range.rs](../../../src/app/loop_range.rs) · **Module:** `crate::app::loop_range` · **Size:** 171 lines · Line links as of commit `119096d`

## What this file is for

The **loop range** is the frames playback repeats: the whole timeline until you set one. Three ways to
set it end up here:

- keys at the playhead: `Ctrl+[` starts it on this frame, `Ctrl+]` ends it there;
- `L` (or **Loop** in the tracks' right-click menu) loops the drawings picked in the Timeline, from the
  first one's key to the end of the last one's hold. The same again goes back to the whole timeline;
- a right-click on the Timeline's frame numbers, which acts on the frame clicked, not the playhead.

```text
frames     0  1  2  3  4  5  6  7  8  9
loop             [──────────)              loop_start = 2, loop_end = 6: frames 2, 3, 4, 5 play
```

The range itself is two fields on `Project` (`loop_start`, and `loop_end`, one past the last frame), so it
is saved in the `.anim` file. It is **not an undo step**: setting it records nothing, and undoing something
else leaves a range set since as it is (`TimelineState::restore` in [undo.rs](../undo.md)). Frame edits on
every layer move it with its drawings (`loop_insert_frames` / `loop_remove_frames` in
[doc/project.rs](../doc/project.md)).

Setting a range also switches **Loop** on. Pressing Play with the playhead outside the range starts on the
range's first frame, and stopping still goes back to where Play was pressed.

## How it connects

- **Used by:** [app.rs](../app.md) `dispatch` (`Action::LoopStartHere`, `LoopEndHere`, `LoopPicked`,
  `LoopWhole`) and `play_pause` (`enter_loop`), [ui/tracks.rs](../ui/tracks.md) (the ruler's menu, the
  tracks' menu).
- **Uses:** [doc/project.rs](../doc/project.md) (`set_loop`, `whole_loop`, `block_at`). What plays is worked
  out in [timeline/playback.rs](../timeline/playback.md), and the export window's **Use loop range** reads
  the same two fields.

## `impl AppState`

### `AppState::loop_from`
[src/app/loop_range.rs:18](../../../src/app/loop_range.rs#L18)

```rust
pub fn loop_from(&mut self, frame: usize)
```

Start the loop on `frame`. A range that ended before it runs on to the last frame instead.

### `AppState::loop_to`
[src/app/loop_range.rs:25](../../../src/app/loop_range.rs#L25)

```rust
pub fn loop_to(&mut self, frame: usize)
```

End the loop on `frame`, playing it. A range that started after it starts from the first frame instead.

### `AppState::loop_picked`
[src/app/loop_range.rs:33](../../../src/app/loop_range.rs#L33)

```rust
pub fn loop_picked(&mut self)
```

Loop the drawings picked in the Timeline, from the first one's key to the end of the last one's hold. The same range again, or nothing picked, goes back to the whole timeline.

### `AppState::loop_whole`
[src/app/loop_range.rs:50](../../../src/app/loop_range.rs#L50)

```rust
pub fn loop_whole(&mut self)
```

Back to looping the whole timeline.

### `AppState::picked_frames`
[src/app/loop_range.rs:56](../../../src/app/loop_range.rs#L56)

```rust
fn picked_frames(&self) -> Option<(usize, usize)>
```

The frames from the first picked drawing's key to the end of the last one's hold, the end not included. `None` with none picked.

### `AppState::loop_frames`
[src/app/loop_range.rs:69](../../../src/app/loop_range.rs#L69)

```rust
fn loop_frames(&mut self, start: usize, end: usize)
```

Set the range, with Loop switched on: a range nothing goes round would look like a button that did nothing.

### `AppState::enter_loop`
[src/app/loop_range.rs:76](../../../src/app/loop_range.rs#L76)

```rust
pub(super) fn enter_loop(&mut self)
```

Put the playhead on the loop's first frame when it is outside the range, for playback to start from.

## Tests

### `mod tests`

Run with `cargo test app::loop_range::tests` · 3 tests

| Test | What it checks |
|---|---|
| [`the_keys_set_the_ends_at_the_playhead`](../../../src/app/loop_range.rs#L106) | The keys set the ends at the playhead. |
| [`loop_picked_covers_the_picked_drawings_and_again_lets_go`](../../../src/app/loop_range.rs#L132) | Pressed twice, Loop picked puts the whole timeline back. |
| [`playing_from_outside_the_range_starts_at_its_first_frame`](../../../src/app/loop_range.rs#L157) | Playback from outside the range starts on its first frame, and stopping still goes back to where Play was pressed. |

**Test helpers** (used only by the tests above):

- [`scene`](../../../src/app/loop_range.rs#L90) — Twelve frames, drawings on 0, 4 and 8.
- [`range`](../../../src/app/loop_range.rs#L101) — Range.
