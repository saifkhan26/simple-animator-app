# `src/app/export.rs` — running an export, with progress and Stop

> **Source:** [src/app/export.rs](../../../src/app/export.rs) · **Module:** `crate::app::export` · **Size:** 451 lines · Line links as of commit `a106d60`

## What this file is for

What happens between clicking **Export** and the file being there: asking where it goes, writing it on a
worker thread, showing how far it has got, and stopping it.

```text
start_export ─ asks for the file ─► export_to ─ builds a Plan ─► run_export ─► worker thread
                                                                                 │ writes frames, counts them
   each window frame:  poll_export ◄──────────── result ─────────────────────────┤
                       export_progress ◄──────── count (shared Progress) ────────┤
                       stop_export ───────────── stop flag ─────────────────────►┘
```

The worker gets a copy of the project ([`Plan`](#struct-plan)), so you can go on drawing, or open another
project, while it runs. Only one runs at a time; asking for another says so.

**Nothing on disk changes until the end.** Each file is written under a passing name and takes its real one
only once every file of the export is whole ([io/export_run.rs](../io/export_run.md)). So an export that fails
or is stopped leaves the file from last time as it was.

Closing the window while one runs keeps it open the first time and says so. Closing again stops the export,
and waits for the worker to delete what it had written.

## How it connects

- **Used by:** [ui/shell.rs](../ui/shell.md) (`export_dialog`, the File ▸ Export menu, and the progress
  strip), [app.rs](../app.md) (`poll_export` each frame, `end_export` as the app quits),
  [app/autosave.rs](autosave.md) (`export_holds_close`).
- **Uses:** [io/export_run.rs](../io/export_run.md), [io/passes.rs](../io/passes.md), and one exporter per
  format: [png_seq](../io/png_seq.md), [gif_export](../io/gif_export.md), [webp_export](../io/webp_export.md),
  [mp4_export](../io/mp4_export.md), [sprite_sheet](../io/sprite_sheet.md), [kra](../io/kra/mod.md).

## Types

### `const EXIT_WAIT`
[src/app/export.rs:32](../../../src/app/export.rs#L32)

```rust
const EXIT_WAIT: Duration = Duration::from_secs(5);
```

How long closing the app waits for a stopped export to clear up after itself.

### `struct ExportJob`
[src/app/export.rs:35](../../../src/app/export.rs#L35)

An export under way.

| Field | Type | Meaning |
|---|---|---|
| `rx` | `Receiver<Result<Exported>>` | Where the worker's answer arrives. |
| `progress` | `Arc<Progress>` | The frame count and the stop flag, shared with the worker. |
| `what` | `&'static str` | What is being exported, as the strip says it: "GIF". |
| `close_asked` | `bool` | The window was closed once while this ran, and stayed to say so. |

### `struct Exported`
[src/app/export.rs:45](../../../src/app/export.rs#L45)

What an export wrote.

| Field | Type | Meaning |
|---|---|---|
| `name` | `String` | The file's name, or the passes', for the message. |
| `notes` | `Vec<String>` | Anything that went other than asked: a file that had to take a spare name. |

### `struct Plan`
[src/app/export.rs:54](../../../src/app/export.rs#L54)

Everything the worker needs, taken from the app once.

| Field | Type | Meaning |
|---|---|---|
| `project` | `Project` | The project as it was when Export was clicked. |
| `path` | `PathBuf` | The file picked, or the folder for a PNG sequence. |
| `kind` | `ExportKind` | The format. |
| `range` | `(usize, usize)` | First and last frame, for the sprite sheet. |
| `order` | `Vec<usize>` | Timeline frames in playing order, for every other format. |
| `cams` | `Option<Vec<Camera>>` | The camera each is seen through, when its move is stretched over loops. |
| `plays` | `u16` | Times a WebP plays, 0 = forever. |
| `sheet` | `SheetOptions` | Columns and padding. |
| `mp4` | `Mp4Settings` | Quality and encoder preset. |
| `flat` | `bool` | The flat export, with every layer together. |
| `passes` | `Vec<(usize, String)>` | Rows to export on their own, with the name each file takes. |

## `impl Plan`

### `Plan::frames`
[src/app/export.rs:72](../../../src/app/export.rs#L72)

```rust
fn frames(&self) -> usize
```

Frames it writes in all, over every file.

### `Plan::run`
[src/app/export.rs:82](../../../src/app/export.rs#L82)

```rust
fn run(&self, progress: &Progress) -> Result<Vec<String>>
```

Write it all, then put it all in place. Returns the notes `Staged::commit` makes.

### `Plan::one`
[src/app/export.rs:94](../../../src/app/export.rs#L94)

```rust
fn one(&self, project: &Project, path: &Path, progress: &Progress) -> Result<()>
```

Write `project` to `path` in the plan's format.

## `impl AppState`

### `AppState::start_export`
[src/app/export.rs:108](../../../src/app/export.rs#L108)

```rust
pub fn start_export(&mut self)
```

The export window's Export: ask where to, and start.

### `AppState::export_to`
[src/app/export.rs:129](../../../src/app/export.rs#L129)

```rust
fn export_to(&mut self, path: PathBuf)
```

Export to `path` as the export window is set.

### `AppState::export_kra`
[src/app/export.rs:173](../../../src/app/export.rs#L173)

```rust
pub fn export_kra(&mut self)
```

File ▸ Export ▸ Krita document: the whole project as an animated `.kra`. One-way — this starts no link.

### `AppState::export_kra_to`
[src/app/export.rs:193](../../../src/app/export.rs#L193)

```rust
fn export_kra_to(&mut self, path: PathBuf)
```

[`export_kra`](#appstateexport_kra) once the file is picked. It counts drawings rather than frames: those are
what a `.kra` holds.

### `AppState::run_export`
[src/app/export.rs:212](../../../src/app/export.rs#L212)

```rust
fn run_export(&mut self, what: &'static str, work: impl FnOnce(&Progress) -> Result<Exported> + Send + 'static)
```

Run `work` as the export, on a worker.

### `AppState::export_busy`
[src/app/export.rs:223](../../../src/app/export.rs#L223)

```rust
fn export_busy(&mut self) -> bool
```

Whether an export is running, saying so if one is.

### `AppState::export_progress`
[src/app/export.rs:233](../../../src/app/export.rs#L233)

```rust
pub fn export_progress(&self) -> Option<(String, Option<f32>)>
```

What the export under way has got to, and how far along that is (`None` while there is nothing to count).

### `AppState::stop_export`
[src/app/export.rs:250](../../../src/app/export.rs#L250)

```rust
pub fn stop_export(&mut self)
```

Stop the export under way. Nothing of it is kept.

### `AppState::poll_export`
[src/app/export.rs:257](../../../src/app/export.rs#L257)

```rust
pub(super) fn poll_export(&mut self)
```

Per frame: land an export that is over.

### `AppState::export_holds_close`
[src/app/export.rs:287](../../../src/app/export.rs#L287)

```rust
pub(super) fn export_holds_close(&mut self) -> bool
```

Closing the window with an export running: the first time it stays open and says so. Whether it stays.

### `AppState::end_export`
[src/app/export.rs:298](../../../src/app/export.rs#L298)

```rust
pub(super) fn end_export(&mut self)
```

The app is going: stop the export, and wait for it to take its half-written files away.

## Free functions

### `file_name`
[src/app/export.rs:306](../../../src/app/export.rs#L306)

```rust
fn file_name(path: &Path) -> String
```

The last part of `path`, as a message names it.

## Tests

### `mod tests`

Run with `cargo test app::export::tests` · 5 tests

| Test | What it checks |
|---|---|
| [`every_format_counts_its_frames_and_tidies_up`](../../../src/app/export.rs#L343) | Every format but MP4, which needs ffmpeg: counted to the last frame, put in place whole, and nothing left beside it. |
| [`a_krita_document_counts_its_drawings`](../../../src/app/export.rs#L368) | A krita document counts its drawings. |
| [`a_stopped_export_leaves_the_old_files_alone`](../../../src/app/export.rs#L381) | Stopped or failed, an export leaves the file from last time as it was and nothing of its own, whichever pass it had got to. |
| [`one_export_runs_at_a_time_and_outlives_its_project`](../../../src/app/export.rs#L424) | A second export waits its turn, and another project can be opened meanwhile without losing the first. |
| [`closing_during_an_export_asks_once_then_stops_it`](../../../src/app/export.rs#L438) | Closing asks once, and quitting leaves no half-written file. |

**Test helpers** (used only by the tests above):

- [`scene`](../../../src/app/export.rs#L316) — Three layers' worth of small drawings over `frames` frames.
- [`finish`](../../../src/app/export.rs#L331) — Poll until the export is over.
