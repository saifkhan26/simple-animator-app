# `src/io/passes.rs` — Exporting layers as separate passes

> **Source:** [src/io/passes.rs](../../../src/io/passes.rs) · **Module:** `crate::io::passes` · **Size:** 285 lines · Line links as of commit `119096d`

## What this file is for

Lets one export write the layer stack in **passes**: each top-level row (a group, or a layer in no group)
on its own, so a compositor can lay a background and a foreground back together. The export dialog's
Layers section turns it on ("Each group and loose layer on its own") and ticks which rows to write.

A pass is just the project with every *other* top-level row set to opacity 0, handed to the same exporter
the flat export uses. That keeps the camera, the output size and the frame numbering identical, so the
pass files line up frame for frame. Opacity is used rather than the eye (`visible`) on purpose: hiding a
clip base hides what is clipped to it, but its opacity never counts for the clip, so a layer clipped to a
row of another pass still comes out cut by that row, which itself isn't drawn.

PNG sequences write a folder per pass inside the picked folder (`Background/frame_0010.png`); every other
format writes `<stem>_<pass>.<ext>` beside the picked file. A blend mode on a row that mixes with rows
under it can't survive the split, and [`mixes_outside`](#mixes_outside) names those for the dialog to warn.

## How it connects

- **Used by:** [app/export.rs](../app/export.md) (`Plan::run` runs [`write`](#write) on the worker thread),
  [app.rs](../app.md) (`export_passes` lists the ticked rows), [ui/shell.rs](../ui/shell.md) (the export dialog's Layers section).
- **Uses:** [doc/groups.rs](../doc/groups.md) (`group_of`, `shows`), [io/composite.rs](composite.md) (in
  tests; the flatten skips opacity-0 layers), [io/png_seq.rs](png_seq.md) (in tests).

## Rust concepts in this file

**A closure as a parameter.** `write` takes `run: impl FnMut(&Project, &Path) -> anyhow::Result<()>`:
any function or closure with that shape, like passing a callback in JavaScript. The caller hands in "export
this project to this path" for the chosen format, and `write` calls it once for the flat export and once per
pass. More: [Closures](../../rust-primer.md#closures)

## Types

### `const NAME_MAX`
[src/io/passes.rs:71](../../../src/io/passes.rs#L71)

```rust
const NAME_MAX: usize = 64;
```

Longest name a pass takes from its row, in characters, so a long layer name can't push a frame's path past what Windows opens.

## Free functions

### `rows`
[src/io/passes.rs:25](../../../src/io/passes.rs#L25)

```rust
pub fn rows(p: &Project) -> Vec<usize>
```

The rows an export can split into, top first: every group and every layer in no group that the export would draw — shown, and no reference.

### `top_level`
[src/io/passes.rs:34](../../../src/io/passes.rs#L34)

```rust
fn top_level(p: &Project, li: usize) -> bool
```

A row of its own in the stack rather than one of a group's layers — the same test the flat export draws by.

### `only`
[src/io/passes.rs:39](../../../src/io/passes.rs#L39)

```rust
pub fn only(p: &Project, row: usize) -> Project
```

`p` with only top-level row `row` drawn: every other one at opacity 0.

### `file_names`
[src/io/passes.rs:52](../../../src/io/passes.rs#L52)

```rust
pub fn file_names(p: &Project, rows: &[usize]) -> Vec<String>
```

A name for each of `rows` that can be a file or folder name: the row's name with what Windows won't take swapped for `_`, and a number added to any that would land on another (case aside, as Windows has it).

### `file_safe`
[src/io/passes.rs:73](../../../src/io/passes.rs#L73)

```rust
fn file_safe(name: &str) -> String
```

One layer name made safe as a Windows file or folder name: characters Windows refuses (`<>:"/\|?*` and
control characters) become `_`, it is cut to `NAME_MAX` characters, trailing dots and spaces go (Windows
drops them, so "BG." would land on "BG"), an empty name becomes "Layer", and a device name such as `CON`
or `COM1` gets a `_` added.

### `target`
[src/io/passes.rs:100](../../../src/io/passes.rs#L100)

```rust
pub fn target(picked: &Path, folder: bool, name: &str) -> PathBuf
```

Where the pass `name` of an export to `picked` goes: a folder of that name inside a PNG sequence's folder, else `<stem>_<name>.<ext>` beside the picked file.

### `write`
[src/io/passes.rs:120](../../../src/io/passes.rs#L120)

```rust
pub fn write(
    project: &Project,
    picked: &Path,
    folder: bool,
    flat: bool,
    passes: &[(usize, String)],
    mut run: impl FnMut(&Project, &Path) -> anyhow::Result<()>,
) -> anyhow::Result<()>
```

Run an export of `project` to `picked` as passes: the flat export there first when `flat`, then each of `passes` — a row and its `file_names` name — at its `target`. `run` is the format's exporter; `folder` says whether `picked` is a PNG sequence's folder. Stops at the first pass that fails, naming it.

### `mixes_outside`
[src/io/passes.rs:142](../../../src/io/passes.rs#L142)

```rust
pub fn mixes_outside(p: &Project, shown: &[usize], picked: &[usize]) -> Vec<usize>
```

Those of `picked` whose blend mode mixes with a row under them, which a pass of their own leaves them without — so they won't come out as they look. `shown` is `rows`.

## Tests

### `mod tests`

Run with `cargo test io::passes::tests` · 7 tests

| Test | What it checks |
|---|---|
| [`the_rows_are_groups_and_loose_layers_that_export`](../../../src/io/passes.rs#L187) | The rows are groups and loose layers that export. |
| [`the_passes_add_up_to_the_flat_export`](../../../src/io/passes.rs#L199) | The passes laid back over one another, bottom up, are the flat export. |
| [`a_pass_draws_its_row_alone_and_keeps_its_clip`](../../../src/io/passes.rs#L214) | A pass leaves the other rows out, and a layer clipped to a row of another pass is still cut by it. |
| [`names_are_safe_and_apart`](../../../src/io/passes.rs#L229) | Names are safe and apart. |
| [`a_pass_goes_in_a_folder_or_beside_the_file`](../../../src/io/passes.rs#L245) | A pass goes in a folder or beside the file. |
| [`a_png_sequence_writes_a_folder_a_pass`](../../../src/io/passes.rs#L255) | A PNG sequence in passes: the flat frames in the picked folder, each pass's in a folder of its own, all numbered alike. |
| [`a_blend_over_another_row_is_named`](../../../src/io/passes.rs#L277) | Only a blend mode over another row is lost; the bottom row's has nothing under it either way. |

**Test helpers** (used only by the tests above):

- [`paint`](../../../src/io/passes.rs#L156) — Paint.
- [`scene`](../../../src/io/passes.rs#L171) — Sky and Hills in a Background group, Char and Shade in no group, Shade clipped to Char: rows Shade, Char, Background, top first.
