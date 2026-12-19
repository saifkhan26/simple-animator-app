# `src/io/png_import.rs` — importing a PNG sequence as a layer

> **Source:** [src/io/png_import.rs](../../../src/io/png_import.rs) · **Module:** `crate::io::png_import` · **Size:** 100 lines · Line links as of commit `a106d60`

## What this file is for

Imports a folder of PNG files (an image sequence like `frame_0001.png`, `frame_0002.png`, …) as a **new
layer** with one drawing per file, keyed on consecutive frames — the reverse of PNG-sequence export
([io/png_seq.rs](png_seq.md)).

## How it connects

- **Used by:** [app.rs](../app.md) (`AppState::import_png_sequence`, File → Import PNG sequence), which
  runs `add_as_layer` inside one undo step and shows a message when `read_folder` fails.
- **Uses:** [doc/project.rs](../doc/project.md), [doc/canvas.rs](../doc/canvas.md), the `image` crate, `rfd`.

## Rust concepts in this file

**`let … else` for an early return.**
```rust
let Some(path) = dialog.pick_file() else { return; };
```
If the dialog was cancelled (`None`), leave the function; otherwise `path` holds the file. The
caller here uses the shorter `if let Some(dir) = pick_folder() { … }`.
More: [Enums and match](../../rust-primer.md#enums-and-match)

**`anyhow::bail!`** returns an error immediately: `bail!("No PNG files found in {:?}", dir)` is like
`throw new Error(...)`.

## Free functions

### `pick_folder`
[src/io/png_import.rs:12](../../../src/io/png_import.rs#L12)

```rust
pub fn pick_folder() -> Option<PathBuf>
```

Ask for the folder to import. `None` when the picker is cancelled.

### `read_folder`
[src/io/png_import.rs:20](../../../src/io/png_import.rs#L20)

```rust
pub fn read_folder(dir: &Path, project_w: u32, project_h: u32) -> Result<Vec<Canvas>>
```

Every PNG in `dir`, in file-name order, sized to `project_w`×`project_h`. Touches no project, so a folder that can't be read changes nothing.

### `add_as_layer`
[src/io/png_import.rs:68](../../../src/io/png_import.rs#L68)

```rust
pub fn add_as_layer(project: &mut Project, dir: &Path, cells: Vec<Canvas>)
```

Lay `cells`, one a frame from frame 0, on a new layer at the top named after `dir`, growing the timeline to fit them.
