# `src/io/export_run.rs` — counting, stopping and safely replacing

> **Source:** [src/io/export_run.rs](../../../src/io/export_run.rs) · **Module:** `crate::io::export_run` · **Size:** 391 lines · Line links as of commit `119096d`

## What this file is for

Two things every export format shares.

**[`Progress`](#struct-progress)** is a small box of three numbers that the worker thread and the window both
hold: frames done, frames in all, and whether Stop was pressed. An exporter calls `progress.step()?` after each
frame. That counts it, and once Stop has been pressed it returns an error, which the `?` passes straight up and
out of the export.

**[`Staged`](#struct-staged)** keeps the old file safe. Exporters used to open the picked file and write over
it, so a failure half-way had already wiped the good one. Now:

```text
staged.file("walk.gif")   → write to  walk.gif.exporting
staged.folder("frames/")  → write to  frames/.animator-exporting/
staged.commit()           → rename everything into place, all at the end
(dropped without commit)  → delete what was written; the old files never changed
```

If another app has the old file open, so it can't be replaced, the export isn't thrown away: the new one gets a
free name beside it (`walk 2.gif`, or a folder `New export 2` for a sequence) and a message says so. A file that
is already locked when the export starts is refused right then, before any frame is drawn.

## How it connects

- **Used by:** [app/export.rs](../app/export.md), and every exporter for its `Progress`.
- **Uses:** `sibling` in [io/project_file.rs](project_file.md), which names the passing file. Saving a project
  uses the same idea (`write_replacing` there).

## Rust concepts in this file

**Atomics.** `AtomicUsize` and `AtomicBool` are numbers two threads may read and write at once without a lock.
In JS there is only one thread, so a plain variable would do. More:
[Threads](../../rust-primer.md)

**`Drop` as cleanup.** `impl Drop for Staged` runs whenever a `Staged` goes out of scope, however that happens —
a normal return, a `?`, even a panic. It is JS's `finally`, attached to the value instead of the call.

## Types

### `struct Stopped`
[src/io/export_run.rs:22](../../../src/io/export_run.rs#L22)

Why an export that was stopped has nothing to show for it.

| Field | Type | Meaning |
|---|---|---|
| `0` | `Debug` | Not a field: what `#[derive(Debug)]` adds, so it can be printed. |

### `struct Progress`
[src/io/export_run.rs:34](../../../src/io/export_run.rs#L34)

How far an export has got, shared between its worker and the window.

| Field | Type | Meaning |
|---|---|---|
| `done` | `AtomicUsize` | Frames written so far. |
| `total` | `AtomicUsize` | Frames to write in all; 0 until it is known. |
| `stop` | `AtomicBool` | Stop was pressed. |

### `const TEMP_DIR`
[src/io/export_run.rs:76](../../../src/io/export_run.rs#L76)

```rust
const TEMP_DIR: &str = ".animator-exporting";
```

The folder a PNG sequence's frames wait in, inside the one picked.

### `const SPARE_DIR`
[src/io/export_run.rs:79](../../../src/io/export_run.rs#L79)

```rust
const SPARE_DIR: &str = "New export";
```

Where a sequence goes when frames already there can't be replaced.

### `const PATIENCE`
[src/io/export_run.rs:83](../../../src/io/export_run.rs#L83)

```rust
const PATIENCE: Duration = Duration::from_secs(2);
```

How long a finished file waits for another app to let go of its place — a virus scanner or a synced folder looks at a new file for a moment.

### `struct Staged`
[src/io/export_run.rs:89](../../../src/io/export_run.rs#L89)

The files of one export, under names of their own until `Staged::commit`. Dropped without one — a failure, a Stop — they go, and what was there before stays as it was.

| Field | Type | Meaning |
|---|---|---|
| `items` | `Vec<Item>` | Every file and folder handed out. |
| `made` | `Vec<PathBuf>` | Folders made for this export, taken away again if it comes to nothing. |

### `struct Item`
[src/io/export_run.rs:95](../../../src/io/export_run.rs#L95)

One file or folder of the export, and where it goes.

| Field | Type | Meaning |
|---|---|---|
| `tmp` | `PathBuf` | Where it is written. |
| `to` | `PathBuf` | Where it goes in the end. |
| `folder` | `bool` | A PNG sequence's folder, whose files move one by one. |

## `impl std::fmt::Display for Stopped`

### `Stopped::fmt`
[src/io/export_run.rs:25](../../../src/io/export_run.rs#L25)

```rust
fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result
```

The message, for logs. The user sees "Export stopped" instead.

## `impl Progress`

### `Progress::set_total`
[src/io/export_run.rs:42](../../../src/io/export_run.rs#L42)

```rust
pub fn set_total(&self, frames: usize)
```

How many frames there are to write in all.

### `Progress::step`
[src/io/export_run.rs:48](../../../src/io/export_run.rs#L48)

```rust
pub fn step(&self) -> Result<()>
```

One more frame is written. Fails once Stop has been pressed: every exporter calls this after each frame and hands the failure on.

### `Progress::check`
[src/io/export_run.rs:54](../../../src/io/export_run.rs#L54)

```rust
pub fn check(&self) -> Result<()>
```

Fails once Stop has been pressed.

### `Progress::stop`
[src/io/export_run.rs:61](../../../src/io/export_run.rs#L61)

```rust
pub fn stop(&self)
```

Ask the export to stop. It does at the end of the frame it is on.

### `Progress::stopped`
[src/io/export_run.rs:65](../../../src/io/export_run.rs#L65)

```rust
pub fn stopped(&self) -> bool
```

Whether Stop was pressed.

### `Progress::count`
[src/io/export_run.rs:70](../../../src/io/export_run.rs#L70)

```rust
pub fn count(&self) -> (usize, usize)
```

Frames written, and how many there are.

## `impl Staged`

### `Staged::file`
[src/io/export_run.rs:104](../../../src/io/export_run.rs#L104)

```rust
pub fn file(&mut self, to: &Path) -> Result<PathBuf>
```

Where to write the file that will be `to`. Fails now, not after the last frame, when `to` can't be replaced.

### `Staged::folder`
[src/io/export_run.rs:114](../../../src/io/export_run.rs#L114)

```rust
pub fn folder(&mut self, to: &Path) -> Result<PathBuf>
```

Where to write the files that will go in folder `to`.

### `Staged::commit`
[src/io/export_run.rs:132](../../../src/io/export_run.rs#L132)

```rust
pub fn commit(mut self) -> Result<Vec<String>>
```

Give everything its real name, over what was there. A place another app won't let go of costs nothing: the new file goes beside it under a spare name, and the notes returned say so.

## `impl Drop for Staged`

### `Staged::drop`
[src/io/export_run.rs:145](../../../src/io/export_run.rs#L145)

```rust
fn drop(&mut self)
```

Deletes everything not committed, and any folder made for it that is still empty.

## Free functions

### `commit_file`
[src/io/export_run.rs:156](../../../src/io/export_run.rs#L156)

```rust
fn commit_file(item: &Item, until: Instant) -> Result<Option<String>>
```

Puts one file in place: flushed to the disk, then renamed over the old one, or to a free name beside it.

### `commit_folder`
[src/io/export_run.rs:175](../../../src/io/export_run.rs#L175)

```rust
fn commit_folder(item: &Item, until: Instant) -> Result<Option<String>>
```

Puts a sequence's frames in place. All are checked before any moves, so old and new frames don't end up mixed.

### `replaceable`
[src/io/export_run.rs:201](../../../src/io/export_run.rs#L201)

```rust
fn replaceable(path: &Path) -> bool
```

Whether a file could be written over the one at `path`, if there is one.

### `rename_patiently`
[src/io/export_run.rs:208](../../../src/io/export_run.rs#L208)

```rust
fn rename_patiently(from: &Path, to: &Path, until: Instant) -> std::io::Result<()>
```

Rename `from` over `to`, trying again until `until` while something has either of them open.

### `free_name`
[src/io/export_run.rs:219](../../../src/io/export_run.rs#L219)

```rust
fn free_name(path: &Path) -> PathBuf
```

`path` with a number added to its name, the first that isn't taken: `walk.mp4` gives `walk 2.mp4`.

### `name`
[src/io/export_run.rs:229](../../../src/io/export_run.rs#L229)

```rust
fn name(path: &Path) -> String
```

The file's name, as a message says it.

## Tests

### `mod tests`

Run with `cargo test io::export_run::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`a_file_replaces_the_old_one_only_once_committed`](../../../src/io/export_run.rs#L268) | A file replaces the old one only once committed. |
| [`a_sequence_s_frames_go_in_together`](../../../src/io/export_run.rs#L289) | A sequence's frames go in together, over the old ones of the same names; what else is in the folder stays. |
| [`a_folder_made_for_nothing_goes_again`](../../../src/io/export_run.rs#L316) | Folders made for an export that comes to nothing go again; ones that were there don't, empty or not. |
| [`a_file_open_elsewhere_is_never_worth_losing_the_export_over`](../../../src/io/export_run.rs#L339) | A file another app holds is refused before anything is drawn; one taken hold of meanwhile costs the new file only its name. |
| [`stop_ends_it_at_the_next_frame`](../../../src/io/export_run.rs#L380) | Stop ends it at the next frame. |

**Test helpers** (used only by the tests above):

- [`new`](../../../src/io/export_run.rs#L241) — New.
- [`list`](../../../src/io/export_run.rs#L249) — Everything in it, by name.
- [`read`](../../../src/io/export_run.rs#L256) — Read.
- [`drop`](../../../src/io/export_run.rs#L262) — Drop.

**Test-only types and constants:** [`Scratch`](../../../src/io/export_run.rs#L238)
