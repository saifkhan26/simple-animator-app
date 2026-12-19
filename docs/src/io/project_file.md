# `src/io/project_file.rs` — saving and opening `.anim` projects

> **Source:** [src/io/project_file.rs](../../../src/io/project_file.rs) · **Module:** `crate::io::project_file` · **Size:** 1326 lines · Line links as of commit `a106d60`

## What this file is for

This is Animator's native **Save** and **Open**. A whole project — every cell (drawing),
every layer with its exposures (which drawing shows on which frame), the timeline length,
the camera and its keyframes — is turned into bytes and written to one `.anim` file, and
read back again later.

The recipe has three layers, like an envelope inside an envelope:

1. **A tiny header** — the 4 bytes `ANIM` (a "magic number" so a random file is rejected
   straight away) and a 4-byte version number, so files written by older builds can still
   be recognised and opened.
2. **zlib compression** (the [`flate2`](https://docs.rs/flate2) crate). Cells are RGBA8
   pixels and line art is mostly transparent — four zero bytes per empty pixel — so the
   data is long runs of zeros and shrinks by one to two orders of magnitude. zlib is
   lossless, so pixels come back bit-identical.
3. **postcard** — a compact binary format for [serde](../../rust-primer.md#serde-and-file-formats).
   serde is Rust's standard "turn a struct into data and back" system; postcard is one
   output format for it. If you know `JSON.stringify` / `JSON.parse`, it is the same idea,
   but binary and without field names (see the byte sketch below).

Every older format version (2 to 9) can still be opened. Versions 2–5 were not
compressed; 6 to 8 were compressed but had fewer layer fields. The old layouts live in
[legacy.rs](legacy.md) as frozen "mirror" structs, and this file picks the right one
from the version number.

Loading **streams**: the decompressor feeds postcard directly, and pixel data goes
through one reused scratch buffer, so the app never holds the whole uncompressed file
and the finished project in memory at the same time.

## How it connects

- **Used by:**
  - [app.rs](../app.md) — `save_project` / `save_project_as` / `write_project` call
    [`ask_save_path`](#ask_save_path) and run [`save_to`](#save_to)
    on a background thread; the `Action::OpenProject` shortcut calls
    [`load_dialog`](#load_dialog) and hands the result to `load_project`;
    the `perf_big_canvas_stroke` probe test calls [`load_from`](#load_from).
  - [ui/shell.rs](../ui/shell.md) — the File menu's "Open project…" item calls
    [`load_dialog`](#load_dialog).
  - [webp_export.rs](webp_export.md) — a test loads a real project with
    [`load_from`](#load_from).
- **Uses:**
  - [doc/project.rs](../doc/project.md) — the `Project` struct that is saved, and
    `normalize_groups` (from [doc/groups.rs](../doc/groups.md)) run after loading.
  - [doc/canvas.rs](../doc/canvas.md) — `Canvas` has a hand-written serde
    implementation that writes each cell's pixels as one byte string.
  - [legacy.rs](legacy.md) — `ProjectV2` … `ProjectV8`, the old layouts.
  - [composite.rs](composite.md) — only in tests (`pins::scene`, `pins::fnv`).
  - External crates: `flate2` (zlib), `postcard` + `serde` (encoding), `rfd` (native file
    dialogs), `anyhow` (errors), `log`.

```text
SAVE                                             OPEN
app.rs save_project / save_project_as            app.rs Action::OpenProject, ui/shell.rs File menu
  └ ask_save_path() ─ rfd "Save" dialog            └ load_dialog() ─ rfd "Open" dialog
  └ write_project(): clone Project,                    └ load_from(path)
      spawn a thread ──► save_to(&project, path)            └ File ─► BufReader ─► decode_from()
                          └ encode()                             ├ check "ANIM", read version
                             header ─► ZlibEncoder               ├ v9–10: stream::<Project>
                                ◄─ BufWriter                     ├ v8–v6: stream::<ProjectV8/V7/V6>().into()
                                ◄─ postcard::to_io               ├ v2–v5: decode_uncompressed()
                          └ std::fs::write, log ratio            └ normalize_groups()
  poll_save_job(): remember path + toast,          └ AppState::load_project(project, Some(path))
      or show the error
```

## The `.anim` file, byte by byte

```text
offset  size   content
------  -----  ---------------------------------------------------------------
0       4      41 4E 49 4D            "ANIM"  (MAGIC)
4       4      08 00 00 00            the version as a little-endian u32: 8, 9 or 10, see below
8       rest   zlib stream, level 1 (versions 6 to 10)
               ├ 2-byte zlib header
               ├ deflate-compressed data   ── inflates to the postcard body ↓
               └ 4-byte Adler-32 checksum
               (versions 2–5: the postcard body sits here uncompressed)
```

The postcard body is the `Project` struct's fields **in the order they are declared in
the Rust source**, with no names and no type tags. Integers bigger than one byte
(`u32`, `usize`) are *varints* — 7 bits per byte, high bit set means "another byte
follows" — so small numbers take one byte. `f32` is 4 little-endian bytes, `bool` is one
byte `00`/`01`, a `String` or `Vec` is a varint length followed by its items, an
`Option` is `00` (None) or `01` followed by the value, and an enum is a varint variant
index.

```text
Project (formats v9 and v10; v8 is the same without `blend`)
  width                     varint            e.g. 1920 → 80 0F
  height                    varint
  fps                       f32               e.g. 12.0 → 00 00 40 41
  cells                     varint count, then per cell (Canvas):
      width, height           varint, varint
      pixels                  varint length (= width*height*4), then that many raw RGBA8 bytes
  layers                    varint count, then per layer (Layer):
      name                    varint length + UTF-8 bytes
      opacity                 f32
      visible, locked, reference   1 byte each
      exposures               varint count; each: 00 (no drawing) | 01 varint cell id
      transform               4 × f32 (tx, ty, scale, rot)
      transform_keys          varint count; each: varint frame, 4 × f32, varint ease
      track_points            varint count; each: two Option<[f32; 2]>
      cell_w, cell_h          varint, varint                   (v4+)
      clip, alpha_lock        1 byte each                      (v7+)
      kind, in_group, collapsed   varint enum, 1 byte, 1 byte  (v8+)
      blend                   varint enum                      (v9+)
  frame_count, current_frame, current_layer, loop_start, loop_end   varint each
  camera                    4 × f32 (tx, ty, zoom, rot)         (v4+)
  camera_keys               varint count; each: varint frame, 4 × f32, varint ease
```

Fields marked `#[serde(skip)]` in the source are not in the file at all: on `Layer`
that is `lines_from`, `onion_pins`, `onion`, `keys_from` and `uid`; on `Project` it is
`camera_opts`. They are "session-only" and come back as defaults after a load. A cell's
pixels are always written as the full `width × height × 4` bytes even when the cell is
stored packed (cropped) in memory; the zeros outside the drawing are what zlib squeezes
away. A freed cell ("tombstone") is 0×0 and writes no pixel bytes.

**Why the version number matters so much.** Because the body has no field names, the
reader must know the exact field list the writer used. Adding a field to `Layer` shifts
every byte after it. So each time a field is appended, `VERSION` goes up and the old
layout is frozen in [legacy.rs](legacy.md). The version history is written in a comment
above `VERSION`:

| Version | What changed |
|---|---|
| 1 | Original layout. No longer readable ("rejected cleanly"). |
| 2 | Per-layer `transform` + `transform_keys`. |
| 3 | Per-layer stabilization `track_points`. |
| 4 | Project `camera` + `camera_keys`; per-layer `cell_w` / `cell_h`. |
| 5 | `ease` on each layer transform key. |
| 6 | Same postcard layout as v5, but the body is now zlib-compressed. |
| 7 | `clip` and `alpha_lock` on each layer. |
| 8 | `kind`, `in_group`, `collapsed` on each layer (layer groups). Still written when every layer is Normal. |
| 9 | `blend` on each layer (blend modes). Written when a project uses only the first five modes. |
| 10 | Same layout as v9, for a project using one of the later blend modes. Current. |

A save uses the oldest of 8, 9 and 10 that can hold the project, so older builds open what they can. A build that
reads v9 has only five modes and would call a file with another one damaged; v10 it refuses by its number.

## Rust concepts in this file

**serde + postcard instead of `JSON.stringify` / `JSON.parse`.** A struct that says
`#[derive(serde::Serialize, serde::Deserialize)]` (like `Project`) can be written to and
read from any serde format. postcard is the binary one used here.
```rust
let bytes: Vec<u8> = postcard::to_stdvec(&project)?;          // like JSON.stringify
let back: Project  = postcard::from_bytes(&bytes)?;           // like JSON.parse
```
```js
const text = JSON.stringify(project);   // {"width":4,"height":3,...} - names included
const back = JSON.parse(text);          // any shape; no check it matches
```
Two big differences: postcard writes no field names (so it is small, but the layout is
fixed by field order), and `from_bytes::<Project>` checks the data really is a `Project`
— a missing byte or wrong length is an error, not a half-filled object.
More: [Serde and file formats](../../rust-primer.md#serde-and-file-formats)

**`Result`, `?` and `anyhow` context.** Every step that can fail returns
`Result<T>`. `?` means "if this is an error, return it from this function now";
`.context("…")` wraps the error with a human sentence, the way you would re-throw with a
better message in JS.
```rust
let file = std::fs::File::open(path).with_context(|| format!("reading {path:?}"))?;
```
```js
let file;
try { file = fs.openSync(path); } catch (e) { throw new Error(`reading ${path}`, { cause: e }); }
```
`bail!("…")` is `return Err(anyhow!("…"))` — like `throw new Error("…")`.
More: [Option and Result](../../rust-primer.md#option-and-result)

**Byte strings and little-endian numbers.** `b"ANIM"` is a byte array (`&[u8; 4]`), not
a text string. `VERSION.to_le_bytes()` turns a `u32` into its 4 bytes, lowest byte first.
```rust
const MAGIC: &[u8; 4] = b"ANIM";
out.extend_from_slice(&VERSION.to_le_bytes());     // 8 → [8, 0, 0, 0]
```
```js
const MAGIC = new TextEncoder().encode("ANIM");
const v = new Uint8Array(4); new DataView(v.buffer).setUint32(0, 8, true); // true = little-endian
```
More: [Numbers and casts](../../rust-primer.md#numbers-and-casts)

**`impl Read` arguments: "anything you can read bytes from".** `decode_from(input: impl
Read)` accepts a file, a byte slice, a decompressor… anything that implements the
`Read` trait. It is like a JS function that accepts any object with a `read()` method
(duck typing), except the compiler checks it.
```rust
fn decode_from(mut input: impl Read) -> Result<Project> { /* … */ }
decode_from(&bytes[..])?;                          // a slice is Read
decode_from(BufReader::new(file))?;                // so is a buffered file
```
More: [Generics](../../rust-primer.md#generics)

**Implementing someone else's trait for your own type.** postcard reads input through a
trait called `Flavor`. This file writes `impl Flavor for Stream<R>` so postcard can pull
bytes from a stream. It is like handing a library an object that fulfils an interface
(`{ pop(), takeN(), finalize() }`).
```rust
impl<'de, R: Read + 'de> postcard::de_flavors::Flavor<'de> for Stream<R> {
    fn pop(&mut self) -> postcard::Result<u8> { /* read one byte */ }
}
```
The `'de` and `'a` names are *lifetimes* — compile-time labels for "how long a borrowed
slice stays valid". Here they say the slice handed back by `try_take_n_temp` only lives
until the next call.
More: [Traits and derive](../../rust-primer.md#traits-and-derive),
[Lifetimes](../../rust-primer.md#lifetimes)

**`let … else` for an early return.** In `load_dialog`, `let Some(path) = … else { return
Ok(None); };` means "if the dialog gave a path, bind it; otherwise leave the function".
```js
const path = pickFile();
if (path == null) return null;
```
More: [Enums and match](../../rust-primer.md#enums-and-match)

## impl `Stream<R>`

## impl `postcard::de_flavors::Flavor<'de> for Stream<R>`

These four methods are the interface postcard calls to get bytes. The associated types
`Remainder` and `Source` are both `R`: when parsing ends, the reader is what is left over.

## Types

### `const MAGIC`
[src/io/project_file.rs:25](../../../src/io/project_file.rs#L25)

```rust
const MAGIC: &[u8; 4] = b"ANIM";
```

`&[u8; 4] = b"ANIM"`. The first four bytes of every `.anim` file. A file that does not
start with them is refused with "not an Animator project file".

### `const VERSION`
[src/io/project_file.rs:45](../../../src/io/project_file.rs#L45)

```rust
const VERSION: u32 = 10;
```

`u32 = 10`. The newest format version this build writes and reads; a project that doesn't need it
is written as `FIRST_FIVE_VERSION` or `PLAIN_VERSION`. The comment above it is the version
history (see the table above). A test in `pins` fails if it changes, so a format bump is
always deliberate.

### `const FIRST_FIVE_VERSION`
[src/io/project_file.rs:47](../../../src/io/project_file.rs#L47)

```rust
const FIRST_FIVE_VERSION: u32 = 9;
```

What a project using only the first five blend modes is written as.

### `const PLAIN_VERSION`
[src/io/project_file.rs:49](../../../src/io/project_file.rs#L49)

```rust
const PLAIN_VERSION: u32 = 8;
```

What a project with no blend mode is written as: see `VERSION`.

### `const EXT`
[src/io/project_file.rs:50](../../../src/io/project_file.rs#L50)

```rust
const EXT: &str = "anim";
```

`&str = "anim"`. The file extension used in the Save / Open dialog filters.

### `const BUF`
[src/io/project_file.rs:64](../../../src/io/project_file.rs#L64)

```rust
const BUF: usize = 256 * 1024;
```

`usize = 256 * 1024` (256 KiB). Size of the in-memory buffer placed between postcard
and the compressor (on save) and between the file / decompressor and postcard (on
load). The comment says it is "generous on purpose": one allocation per save, and it is
the difference between a save you notice and one you do not.

### `struct Extras`
[src/io/project_file.rs:180](../../../src/io/project_file.rs#L180)

What a file can carry after the project itself: sections of `tag | length (u32 LE) | postcard`, inside the deflated body, after the last byte of the project.

No build before them reads past the project — postcard stops at its end — so writing them moves no version: an older build opens the file as if they weren't there (and drops them if it saves). A file with nothing to carry is written exactly as before. An unknown tag is skipped, so later sections can join without another format change.

| Field | Type | Meaning |
|---|---|---|
| `blank_keys` | `Vec<(u32, u32)>` | (layer, frame) of each key showing a blank drawing made on purpose (`Project::blank_drawings`) and still blank, so a reopened file shows them as drawings, not gaps. |

### `const BLANK_KEYS`
[src/io/project_file.rs:188](../../../src/io/project_file.rs#L188)

```rust
const BLANK_KEYS: &[u8; 4] = b"BLNK";
```

Tag of `Extras::blank_keys`.

### `const EXTRAS_MAX`
[src/io/project_file.rs:192](../../../src/io/project_file.rs#L192)

```rust
const EXTRAS_MAX: u64 = 64 << 20;
```

The most a file's extras are read to: a bad length can't make a load swallow the disk.

### `struct Stream`
[src/io/project_file.rs:258](../../../src/io/project_file.rs#L258)

A postcard *flavor* (input adapter) that reads from any `Read` stream instead of from a
byte slice already in memory. The `<R>` means it works for any reader type.

| Field | Type | Meaning |
|---|---|---|
| `input` | `R` | Where bytes come from — on load, a buffered zlib decompressor. |
| `scratch` | `Vec<u8>` | One reusable buffer. Each cell's pixel bytes are read into it, then turned into a `Canvas`; the next cell reuses it. So memory holds at most the project being built plus the largest single cell. |

### `const MAX_BYTES`
[src/io/project_file.rs:275](../../../src/io/project_file.rs#L275)

```rust
const MAX_BYTES: usize = 16384 * 16384 * 4;
```

`usize = 16384 * 16384 * 4` (1 GiB). The longest byte string a file may claim. A
damaged length field larger than this is treated as an error rather than an attempt to
allocate that much memory. 16384² is the largest texture a GPU takes.

### `type Stream::Remainder`
[src/io/project_file.rs:278](../../../src/io/project_file.rs#L278)

```rust
type Remainder = R;
```

postcard's `Flavor` trait asks what is left over when decoding ends; for `Stream` it is the reader `R` itself, handed back.

### `type Stream::Source`
[src/io/project_file.rs:279](../../../src/io/project_file.rs#L279)

```rust
type Source = R;
```

The other associated type of postcard's `Flavor`: where bytes come from — the same reader `R`.

### `struct HashWriter`
[src/io/project_file.rs:1159](../../../src/io/project_file.rs#L1159)

Feeds what postcard writes straight into a hasher, so hashing a layer never builds its bytes in memory.

| Field | Type | Meaning |
|---|---|---|
| `0` | `&'a mut H` |  |

## Free functions

### `level`
[src/io/project_file.rs:57](../../../src/io/project_file.rs#L57)

```rust
fn level() -> Compression
```

**What it does.** Returns the zlib compression level used for saving:
`Compression::fast()`, which is level 1 (the zlib default is 6). The comment explains
why: the data is mostly runs of zeros, where even the fastest setting finds long
matches immediately, so level 1 gets nearly all of level 6's shrinkage for a fraction of
the CPU time. Saving a few hundred MB must not stall on the compressor.

**Used by:** [`encode`](#encode); the v6 / v7 tests that hand-build
compressed files.

### `encode`
[src/io/project_file.rs:71](../../../src/io/project_file.rs#L71)

```rust
fn encode(project: &Project) -> Result<(Vec<u8>, u64)>
```

**What it does.** Turns a `Project` into the exact bytes of a `.anim` file:
`MAGIC | version (little-endian) | zlib(postcard body)`.

**Parameters.**
- `project` — the project to save, borrowed read-only (`&`).

**Returns.** `Ok((bytes, raw_len))`: the whole file as a byte vector, and how long the
postcard body was *before* compression (so the caller can log the ratio). An error if
serialising, flushing or compressing failed.

**How it works.**
1. Pick the version from the layers' blend modes: 8 if all are Normal, 9 if none is newer than the first
   five, else 10. Make an empty `Vec<u8>` and push the 4 magic bytes and the 4 version bytes into it.
2. Wrap that vector in a `ZlibEncoder` (the compressor). The compressor appends its
   output after the header, so nothing has to be copied afterwards.
3. Wrap the compressor in a 256 KiB `BufWriter` and let `postcard::to_io` write the
   project into it. Two design choices, both explained in comments:
   - `to_io` (stream out) rather than `to_stdvec` (build a full `Vec` first): building the
     uncompressed body first would need hundreds of MB extra on exactly the big files
     compression is for.
   - The `BufWriter` is "not optional": postcard writes one byte at a time and the
     compressor has no input buffer of its own, so without it saving was measured at
     3 MiB/s, about thirty times slower.
4. `w.into_inner()` flushes the buffer into the compressor and hands the compressor back;
   a write error shows up here instead of being lost when the buffer is dropped.
5. Read `enc.total_in()` (bytes fed in = raw body length), then `enc.finish()` to end
   the zlib stream and get the finished vector back.

**Example.** The same pipeline in Node.js terms:
```js
const header = Buffer.concat([Buffer.from("ANIM"), u32le(8)]);
const body = binaryEncode(project);                 // postcard
const file = Buffer.concat([header, zlib.deflateSync(body, { level: 1 })]);
// (the Rust version streams instead of building `body` in memory first)
```

**Used by:** [`save_to`](#save_to); many tests.

### `decode`
[src/io/project_file.rs:117](../../../src/io/project_file.rs#L117)

```rust
fn decode(bytes: &[u8]) -> Result<Project>
```

**What it does.** Decodes a `.anim` file that is already in memory. It just calls
[`decode_from`](#decode_from) with the byte slice (a slice implements
`Read`). It only exists when compiling tests (`#[cfg(test)]`), so tests can round-trip
without touching the disk.

**Used by:** the tests in this file.

### `decode_from`
[src/io/project_file.rs:125](../../../src/io/project_file.rs#L125)

```rust
fn decode_from(mut input: impl Read) -> Result<Project>
```

**What it does.** Reads a whole project from a byte stream, whatever format version it
was written in, and returns the current-version `Project`.

**Parameters.**
- `input` — any reader positioned at the start of the file (on load: a buffered file).

**Returns.** The project, or an error: "not an Animator project file" (bad magic or fewer
than 8 bytes), "unsupported project version …", or a parse error wrapped with which
version's body failed.

**How it works.**
1. Read exactly 8 bytes. If that fails or the first 4 are not `ANIM`, bail.
2. Rebuild the version number from bytes 4–7 (`u32::from_le_bytes`).
3. `match` on the version:
   - `9` or `10` → [`stream`](#stream)`::<Project>` — inflate and parse at the same
     time, straight into the current struct.
   - `8` → `stream::<ProjectV8>` then `.into()` (the `From` conversion in
     [legacy.rs](legacy.md)) to turn the old mirror into a `Project`.
   - `7` and `6` → the same with `ProjectV7` and `ProjectV6`.
   - anything else → read the rest of the input into memory and hand it to
     [`decode_uncompressed`](#decode_uncompressed), which handles 2–5 and
     rejects the rest.
4. Call `project.normalize_groups()`: a file from another build, or a damaged one, could
   break the layer-group rules the rest of the app relies on, so they are repaired here.

The comment explains the streaming: inflating the whole body first would hold the raw
postcard (every pixel of every cell) *and* the project built from it — twice the
project's size at once.

**Used by:** [`load_from`](#load_from), [`decode`](#tests).

### `stream`
[src/io/project_file.rs:163](../../../src/io/project_file.rs#L163)

```rust
fn stream<T: serde::de::DeserializeOwned, R: Read>(body: R) -> Result<(T, BufReader<ZlibDecoder<R>>)>
```

**What it does.** Parses a zlib-compressed postcard body *as it is being decompressed*,
into any type `T` that serde can build without borrowing from the input
(`DeserializeOwned`). `T` is `Project`, `ProjectV8`, `ProjectV7` or `ProjectV6`.

**How it works.** `ZlibDecoder::new(body)` decompresses; a 256 KiB `BufReader` sits on top
so postcard's one-byte reads are cheap; that is wrapped in a [`Stream`](#struct-stream)
flavor and a `postcard::Deserializer`; then `T::deserialize(&mut de)` builds the value.

**Example.**
```rust
let p: Project = stream(file_after_header)?;                 // v9, v10
let old: ProjectV7 = stream(file_after_header)?;             // v7, then old.into()
```

**Used by:** [`decode_from`](#decode_from).

## `impl Extras`

### `Extras::of`
[src/io/project_file.rs:195](../../../src/io/project_file.rs#L195)

```rust
fn of(project: &Project) -> Self
```

Collects what a save should carry beyond the project itself. Today that is one list: the (layer, frame) of every key whose drawing is in `project.blank_drawings` (a blank key the user inserted on purpose) and still has nothing painted on it. Drawn-on ones are left out — they are ordinary drawings and need no mark. Positions rather than cell ids are stored, so the list stays right however the cells get renumbered.

### `Extras::apply`
[src/io/project_file.rs:209](../../../src/io/project_file.rs#L209)

```rust
fn apply(self, project: &mut Project)
```

The reverse of `Extras::of`, run right after a file is read: each stored (layer, frame) is looked up, and the cell keyed there goes back into `project.blank_drawings`, so the timeline shows it as a blank drawing rather than a gap. Positions that no longer hold a key (a damaged or hand-edited file) are skipped quietly.

## Free functions

### `write_extras`
[src/io/project_file.rs:221](../../../src/io/project_file.rs#L221)

```rust
fn write_extras(w: &mut impl Write, project: &Project) -> Result<()>
```

Append `project`'s `Extras` after its body; nothing at all when it has none.

### `read_extras`
[src/io/project_file.rs:234](../../../src/io/project_file.rs#L234)

```rust
fn read_extras(rest: impl Read) -> Extras
```

The `Extras` after a project's body. A damaged or cut-short tail is ignored rather than refusing the drawings before it.

## `impl<R> Stream<R>`

### `Stream::new`
[src/io/project_file.rs:264](../../../src/io/project_file.rs#L264)

```rust
fn new(input: R) -> Self
```

Wraps a reader in a `Stream` with an empty scratch buffer.

**Used by:** [`stream`](#stream).

## `impl<'de, R: Read + 'de> postcard::de_flavors::Flavor<'de> for Stream<R>`

### `Stream::pop`
[src/io/project_file.rs:281](../../../src/io/project_file.rs#L281)

```rust
fn pop(&mut self) -> postcard::Result<u8>
```

Reads and returns the next single byte. Any read failure (including end of input) is
reported to postcard as `DeserializeUnexpectedEnd`, which is how a truncated file becomes
an error.

### `Stream::try_take_n`
[src/io/project_file.rs:291](../../../src/io/project_file.rs#L291)

```rust
fn try_take_n(&mut self, _ct: usize) -> postcard::Result<&'de [u8]>
```

postcard calls this when a value wants to *borrow* bytes straight from the input for the
whole parse. This flavor always says no (`DeserializeUnexpectedEnd`): nothing in a project
borrows from its file, and a stream has no long-lived buffer to lend.

### `Stream::try_take_n_temp`
[src/io/project_file.rs:295](../../../src/io/project_file.rs#L295)

```rust
fn try_take_n_temp<'a>(&'a mut self, ct: usize) -> postcard::Result<&'a [u8]>
where
    'de: 'a,
```

**What it does.** Reads the next `ct` bytes into the reusable scratch buffer and lends
them out only until the next call. This is the path a cell's pixel byte string takes.

**How it works.**
1. If `ct` is larger than [`MAX_BYTES`](#const-max_bytes), fail — a corrupt length must
   not trigger a giant allocation.
2. Grow `scratch` to `ct` bytes if it is smaller (it never shrinks, so after the biggest
   cell no more allocation happens).
3. `read_exact` into the first `ct` bytes; failure → `DeserializeUnexpectedEnd`.
4. Return that slice.

The `where 'de: 'a` line says "the input lifetime outlives this temporary borrow".

### `Stream::finalize`
[src/io/project_file.rs:312](../../../src/io/project_file.rs#L312)

```rust
fn finalize(self) -> postcard::Result<R>
```

Called when parsing is done; gives back the underlying reader.

## Free functions

### `decode_uncompressed`
[src/io/project_file.rs:318](../../../src/io/project_file.rs#L318)

```rust
fn decode_uncompressed(version: u32, body: &[u8]) -> Result<Project>
```

**What it does.** Decodes the body of a file from before compression existed (versions
2–5), already fully in memory.

**Parameters.**
- `version` — the number from the header.
- `body` — every byte after the 8-byte header.

**Returns.** The migrated `Project`, or `unsupported project version {v} (this build reads
2–8)` for anything else (version 1, or a version from a newer build).

**How it works.** `match version`: 5 → `postcard::from_bytes::<ProjectV6>` (v5 has the
same layout as v6, it just was not compressed); 4 → `ProjectV4`; 3 → `ProjectV3`;
2 → `ProjectV2`; each followed by `.into()` to convert the mirror into a current
`Project` (see [legacy.rs](legacy.md)).

**Used by:** [`decode_from`](#decode_from).

### `save_to`
[src/io/project_file.rs:1062](../../../src/io/project_file.rs#L1062)

```rust
pub fn save_to(project: &Project, path: &Path) -> Result<()>
```

**What it does.** Writes `project` to `path`, overwriting any file there. Kept separate
from [`ask_save_path`](#ask_save_path) so the caller can remember the path
and save to it again without a dialog.

**Parameters.**
- `project` — what to save.
- `path` — the destination file.

**Returns.** `Ok(())` on success, or an error such as `writing "C:\\…\\x.anim"` with the
OS error inside.

**How it works.**
1. [`encode`](#encode) the project.
2. `std::fs::write` the bytes in one go.
3. Log a line like `Saved project → path (3.2 MiB from 180.0 MiB, 56x)`. The comment says
   why: a format change that quietly stopped compressing would otherwise only be noticed
   as a surprise in the file manager. (`packed.max(1)` avoids dividing by zero.)

**Used by:** [app.rs](../app.md) `write_project`, on a background thread with a cloned
project so drawing can continue; the result is sent back over a channel and collected by
`poll_save_job`. Also the `saves_and_loads_a_real_file_losslessly` test.

### `write_replacing`
[src/io/project_file.rs:1087](../../../src/io/project_file.rs#L1087)

```rust
pub fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()>
```

Write `bytes` to `path` without ever leaving a half-written file there.

They go to a sibling `<name>.saving` first, are flushed to the disk, and only then renamed over `path` — on Windows a rename replaces the target in one step. Writing straight into `path` would truncate the last good save before the first new byte landed: a crash, a power cut or a full disk part-way through would leave neither version. On failure the `.saving` file is removed and `path` is untouched.

### `sibling`
[src/io/project_file.rs:1106](../../../src/io/project_file.rs#L1106)

```rust
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf
```

`path` with `suffix` added to its file name: `a.anim` → `a.anim.saving`.

### `content_key`
[src/io/project_file.rs:1129](../../../src/io/project_file.rs#L1129)

```rust
pub fn content_key(project: &Project) -> u64
```

A number that changes whenever what `save_to` would write changes, and otherwise stays put: compare it with the one taken at the last save to know whether there is unsaved work.

Cheap enough to take every few minutes on any project. It never reads a pixel: a cell's `rev` names its pixels exactly (every write gives a new one, and packing or cloning keeps it), so the revs of the cells on the timeline stand in for them. Everything else the file holds is small and is hashed as it would be written.

Left out on purpose, because they move without the work changing:
* where the playhead and the active layer are;
* a layer's `transform` when it has transform keys, and the `camera` when there are camera keys — those are working buffers rewritten from the keys on every frame change, and scrubbing is not an edit;
* cells nothing on the timeline shows (undo still holds them; the file gets them back only by an undo, which changes the exposures anyway).

## `impl<H: Hasher> std::io::Write for HashWriter<'_, H>`

### `HashWriter::write`
[src/io/project_file.rs:1162](../../../src/io/project_file.rs#L1162)

```rust
fn write(&mut self, buf: &[u8]) -> std::io::Result<usize>
```

Hands the bytes to the hasher and reports all of them taken.

### `HashWriter::flush`
[src/io/project_file.rs:1166](../../../src/io/project_file.rs#L1166)

```rust
fn flush(&mut self) -> std::io::Result<()>
```

Nothing to flush: a hasher keeps no buffer.

## Free functions

### `ask_save_path`
[src/io/project_file.rs:1174](../../../src/io/project_file.rs#L1174)

```rust
pub fn ask_save_path(current: Option<&Path>) -> Option<PathBuf>
```

**What it does.** Shows the operating system's "Save" dialog (via the `rfd` crate),
filtered to `.anim` files.

**Parameters.**
- `current` — the file the project was last saved to or opened from, if any. When set,
  the dialog opens in that file's folder with its name filled in, so "Save As" starts
  where the project already lives. When `None`, the name is pre-filled as
  `project.anim`.

**Returns.** `Some(path)` the user chose, or `None` if they cancelled.

**Used by:** [app.rs](../app.md) `save_project_as` (and `save_project` through it when no
path is remembered yet).

### `load_from`
[src/io/project_file.rs:1195](../../../src/io/project_file.rs#L1195)

```rust
pub fn load_from(path: &Path) -> Result<Project>
```

**What it does.** Opens the file at `path`, wraps it in a 256 KiB `BufReader`, decodes it
with [`decode_from`](#decode_from), and logs `Loaded project ← path`. It is
the read half of [`save_to`](#save_to), split out of
[`load_dialog`](#load_dialog) so tests can do a real on-disk round trip
without a file picker.

**Returns.** The project, or an error (`reading "…"` if the file cannot be opened, or any
decode error).

**Used by:** [`load_dialog`](#load_dialog); [app.rs](../app.md)
`perf_big_canvas_stroke` (reads the project named by `ANIM_PROBE`);
[webp_export.rs](webp_export.md) tests; this file's tests.

### `load_dialog`
[src/io/project_file.rs:1204](../../../src/io/project_file.rs#L1204)

```rust
pub fn load_dialog() -> Result<Option<(Project, PathBuf)>>
```

**What it does.** Shows the OS "Open" dialog filtered to `.anim`, then loads the chosen
file with [`load_from`](#load_from).

**Returns.** Three outcomes, nested like an onion:
- `Ok(Some((project, path)))` — loaded; `path` is returned so the caller can remember it
  for the next Save.
- `Ok(None)` — the user cancelled the dialog.
- `Err(e)` — the file could not be read or decoded.

```rust
match project_file::load_dialog() {
    Ok(Some((p, path))) => state.load_project(p, Some(path)),
    Ok(None) => {}                                   // cancelled
    Err(e) => log::error!("Open project failed: {e:#}"),
}
```

**Used by:** [app.rs](../app.md) (`Action::OpenProject`, the keyboard shortcut) and
[ui/shell.rs](../ui/shell.md) (File ▸ Open project…), both exactly as in the snippet.

## Tests

Run with `cargo test io::project_file`. There are two test modules: `tests` (format and
migration) and `pins` (byte-exact "nothing changed by accident" checks).

| Test | What it checks |
|---|---|
| [`decodes_v2_project`](../../../src/io/project_file.rs#L347) | A hand-built v2 file (no `track_points`) decodes and migrates: frame count, layer name and exposures kept, `track_points` empty. |
| [`decodes_v3_project`](../../../src/io/project_file.rs#L386) | A v3 file keeps its track points and gets an identity camera, no camera keys and a 0×0 (use project size) cell size. |
| [`decodes_v4_project`](../../../src/io/project_file.rs#L428) | A v4 file keeps its camera and cell size, and its transform keys come back with `Ease::Linear` (same playback as before `ease` existed). |
| [`saves_a_project_with_freed_cells`](../../../src/io/project_file.rs#L491) | A project with a freed (0×0 tombstone) cell saves and loads; this once panicked and crashed the app during a background save. |
| [`round_trips_current_project`](../../../src/io/project_file.rs#L676) | `encode` stamps `VERSION`, and track points, cell size, camera, camera keys and key eases all survive a round trip. |
| [`pixels_survive_the_round_trip_exactly`](../../../src/io/project_file.rs#L723) | A cell filled with a pattern that has no long runs comes back byte-identical (guards against a lossy or truncating codec). |
| [`decodes_v5_project`](../../../src/io/project_file.rs#L746) | An uncompressed v5 file opens with name, cell size, camera keys and fps intact and nothing clipped. |
| [`decodes_v6_project`](../../../src/io/project_file.rs#L808) | A compressed v6 file opens with both layers and no clip / alpha lock. |
| [`clipping_and_alpha_lock_survive_a_save`](../../../src/io/project_file.rs#L828) | `clip` and `alpha_lock` flags come back on the right layers. |
| [`groups_survive_a_save`](../../../src/io/project_file.rs#L842) | A collapsed, half-opaque group keeps its header, members, `collapsed` flag and opacity. |
| [`a_v7_file_opens_without_groups`](../../../src/io/project_file.rs#L858) | A v7 file keeps its clipping and opens with every layer ungrouped. |
| [`compression_actually_shrinks_sparse_cells`](../../../src/io/project_file.rs#L912) | Five blank 256×256 cells pack more than 100× smaller than the raw postcard body, and the reported raw size is the true body size. |
| [`rejects_a_truncated_body`](../../../src/io/project_file.rs#L937) | A file cut short, or a header with no body, is an error, not a panic or a half-built project. |
| [`measure_ratio_and_time`](../../../src/io/project_file.rs#L948) | `#[ignore]` measurement harness: 12 cells of 1080p fake line art; prints raw / packed size and encode / decode times. Run with `-- --ignored --nocapture`. |
| [`saves_and_loads_a_real_file_losslessly`](../../../src/io/project_file.rs#L1000) | `save_to` + `load_from` through a real temp file: pixels byte-identical and the file smaller than the raw body. |
| [`rejects_unsupported_version`](../../../src/io/project_file.rs#L1034) | A version newer than `VERSION` gives "unsupported project version"; a file starting `NOPE` is refused. |
| [`a_saved_project_is_byte_for_byte_what_it_was`](../../../src/io/project_file.rs#L1222) | (`pins`) The postcard body of the shared test scene (`composite::pins::scene`) still has the same length and FNV hash — any layout change fails here. |
| [`the_format_version_has_not_moved`](../../../src/io/project_file.rs#L1229) | (`pins`) `VERSION` is still 10, `FIRST_FIVE_VERSION` 9 and `PLAIN_VERSION` 8. |
| [`the_camera_s_session_options_stay_out_of_the_file`](../../../src/io/project_file.rs#L1236) | (`pins`) Setting a session-only camera size does not change the saved bytes, and a load brings back default `camera_opts`. |

**Test helpers:** `v6_mirror` ([line 772](../../../src/io/project_file.rs#L772)) —
copies a `Project` into the v5/v6 mirror `ProjectV6`, field by field, the way a file of
that era was written; used by `decodes_v5_project` and `decodes_v6_project`.

### `mod tests`

Run with `cargo test io::project_file::tests` · 23 tests

| Test | What it checks |
|---|---|
| [`decodes_v2_project`](../../../src/io/project_file.rs#L347) | A v2-era file (no `track_points`) must decode and migrate cleanly. |
| [`decodes_v3_project`](../../../src/io/project_file.rs#L386) | A v3-era file (no camera, no per-layer cell size) must decode and migrate to an identity camera, which composites exactly as v3 did. |
| [`decodes_v4_project`](../../../src/io/project_file.rs#L428) | A v4-era file (transform keys without `ease`) must decode with its keys intact and default to Linear, which reproduces v4 playback exactly. |
| [`saves_a_project_with_freed_cells`](../../../src/io/project_file.rs#L491) | A freed cell is 0×0 and holds nothing; saving one must still work. Saves panicked here once, which on a background save took the whole app down: reading a 0-wide canvas row by row asked for 0-byte rows. |
| [`without_blend_modes_a_project_saves_as_v8_for_older_builds`](../../../src/io/project_file.rs#L512) | A project with no blend mode is written as v8 — the bytes builds from before blend modes wrote — so those builds still open it. |
| [`blend_modes_come_back_from_the_oldest_version_that_has_them`](../../../src/io/project_file.rs#L532) | Every mode comes back, in a file of the version that can hold it: v10 with one of the later modes anywhere, v9 — which builds with five modes open — with only those five, v8 with none. |
| [`blank_keys_made_on_purpose_survive_a_reopen`](../../../src/io/project_file.rs#L589) | A blank key inserted to draw on comes back from the file as one, not as a gap; one drawn on since needs no mark, and gets none. |
| [`a_file_with_no_extras_is_unchanged`](../../../src/io/project_file.rs#L606) | With nothing to carry, the file is byte for byte what it was before extras existed. |
| [`an_older_build_opens_a_file_with_extras`](../../../src/io/project_file.rs#L620) | What older builds do with a file that has extras: read the project and stop, both ways they have read — streamed and from a slice — so they open it, the blank key reading as a gap there. |
| [`a_damaged_tail_is_ignored`](../../../src/io/project_file.rs#L642) | A damaged tail costs the extras, never the drawings. |
| [`the_v8_writer_and_reader_agree`](../../../src/io/project_file.rs#L660) | The v8 written for a plain project and the v8 an older build wrote are one layout: what the owned mirror reads, the borrowed one writes. |
| [`round_trips_current_project`](../../../src/io/project_file.rs#L676) | Current-version round trip through encode/decode. |
| [`pixels_survive_the_round_trip_exactly`](../../../src/io/project_file.rs#L723) | Fill a cell with a pattern no compressor can fake its way through, and demand every byte back. Compression is lossless, so a drawing that survives a save is bit-identical — this is the test that keeps it that way if the codec is ever swapped. |
| [`decodes_v5_project`](../../../src/io/project_file.rs#L746) | An uncompressed v5 file — everything written before compression landed — must still open. Hand-built rather than produced by `encode`, because `encode` only writes the current version now. |
| [`decodes_v6_project`](../../../src/io/project_file.rs#L808) | A v6 file — deflated, no clipping yet — opens with nothing clipped. |
| [`clipping_and_alpha_lock_survive_a_save`](../../../src/io/project_file.rs#L828) | Clipping and alpha lock survive a save. |
| [`groups_survive_a_save`](../../../src/io/project_file.rs#L842) | Groups survive a save. |
| [`a_v7_file_opens_without_groups`](../../../src/io/project_file.rs#L858) | A v7 file — clipping, no groups — opens with every layer ungrouped. |
| [`compression_actually_shrinks_sparse_cells`](../../../src/io/project_file.rs#L912) | The point of the whole format bump. Blank cells are runs of zero bytes, so they must collapse to a tiny fraction of the raw postcard — if this ever fails, something has stopped compressing. |
| [`rejects_a_truncated_body`](../../../src/io/project_file.rs#L937) | A half-copied file must fail, not panic or hand back a half-built project. Truncation is the realistic corruption for a save interrupted partway through. |
| [`measure_ratio_and_time`](../../../src/io/project_file.rs#L948) | Measure ratio and time. |
| [`saves_and_loads_a_real_file_losslessly`](../../../src/io/project_file.rs#L1000) | The whole thing through a real file: write it, read it back, and demand the pixels byte for byte. `encode`/`decode` alone would not catch a framing or truncation bug that only shows up once bytes hit the disk. |
| [`rejects_unsupported_version`](../../../src/io/project_file.rs#L1034) | A file from a future build is refused with the supported range, rather than being fed to a parser that would read it as garbage. |

**Test helpers** (used only by the tests above):

- [`version_of`](../../../src/io/project_file.rs#L505) — Version of.
- [`with_blank_key`](../../../src/io/project_file.rs#L570) — Two frames with a blank key inserted on frame 1 — a blank drawing made to draw on — over a drawing on frame 0.
- [`body_of`](../../../src/io/project_file.rs#L580) — The deflated body of a file: what follows the header, inflated.
- [`v6_mirror`](../../../src/io/project_file.rs#L772) — `p` in the v5/v6 layout, as a file of that era wrote it.

### `mod pins`

Run with `cargo test io::project_file::pins` · 3 tests

| Test | What it checks |
|---|---|
| [`a_saved_project_is_byte_for_byte_what_it_was`](../../../src/io/project_file.rs#L1222) | A saved project is byte for byte what it was. |
| [`the_format_version_has_not_moved`](../../../src/io/project_file.rs#L1229) | The format version has not moved. |
| [`the_camera_s_session_options_stay_out_of_the_file`](../../../src/io/project_file.rs#L1236) | The camera s session options stay out of the file. |

### `mod replace_and_key_tests`

Run with `cargo test io::project_file::replace_and_key_tests` · 4 tests

| Test | What it checks |
|---|---|
| [`a_save_replaces_the_old_file_and_leaves_no_temp_behind`](../../../src/io/project_file.rs#L1261) | A save replaces the old file and leaves no temp behind. |
| [`a_failed_replace_leaves_what_was_there`](../../../src/io/project_file.rs#L1274) | A failed replace leaves what was there. |
| [`the_content_key_follows_the_work_and_nothing_else`](../../../src/io/project_file.rs#L1286) | The content key follows the work and nothing else. |
| [`keyed_working_buffers_are_not_edits`](../../../src/io/project_file.rs#L1312) | Keyed working buffers are not edits. |

**Test helpers** (used only by the tests above):

- [`scratch`](../../../src/io/project_file.rs#L1253) — Scratch.
