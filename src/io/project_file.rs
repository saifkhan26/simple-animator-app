//! Native project save / load (`.anim`).
//!
//! The whole `Project` (cells + layers + exposures + timeline metadata) is
//! serialised with `postcard` behind a small magic + version header so old/
//! foreign files are rejected cleanly and the format can evolve.
//!
//! Since v6 the postcard body is deflated. Cells are RGBA8 and line art is
//! mostly transparent — four zero bytes per pixel — so the payload is long runs
//! of zeros, which compresses by one to two orders of magnitude. Deflate is
//! lossless, so the pixels that come back are bit-identical to the ones saved.

use std::hash::{Hash, Hasher};
use std::io::{BufReader, BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;
use flate2::Compression;

use crate::doc::blend::BlendMode;
use crate::doc::project::Project;
use crate::doc::transform::Transform;

const MAGIC: &[u8; 4] = b"ANIM";
// v2 adds per-layer transform + transform keyframes to each Layer. postcard is
// positional, so v1 files can't be read by this build — rejected cleanly below.
// v3 appends per-layer stabilization `track_points`; v2 files are migrated via
// the mirror structs in `crate::io::legacy`.
// v4 appends the project camera + camera keys, and the per-layer cell size.
// v5 appends `ease` to each layer transform key, matching camera keys.
// v6 changes the *framing* only — the body is now zlib-deflated. The postcard
// layout is identical to v5, so both versions decode into the same mirror and
// only the inflate step differs.
// v7 appends `clip` and `alpha_lock` to each layer. Still deflated.
// v8 appends `kind`, `in_group` and `collapsed` to each layer: layer groups.
// v9 appends `blend` to each layer: blend modes. Only a project that uses
// one is written as v9; one whose layers are all Normal is written as v8,
// byte for byte as builds before blend modes wrote it, so they still
// open it.
// v10 is v9's layout exactly, for a project using a blend mode that came
// after the first five. Builds that read v9 don't have those and would call
// the file damaged; v10 they refuse by its number. A project using only the
// first five is still written as v9.
const VERSION: u32 = 10;
/// What a project using only the first five blend modes is written as.
const FIRST_FIVE_VERSION: u32 = 9;
/// What a project with no blend mode is written as: see `VERSION`.
const PLAIN_VERSION: u32 = 8;
const EXT: &str = "anim";

/// Compression level. Deliberately [`Compression::fast`] (level 1) rather than
/// the default 6: the payload is mostly runs of zeros, where the match finder
/// hits long matches straight away, so level 1 gets nearly all of level 6's
/// ratio for a fraction of the CPU. Saving a few hundred MB must not stall on
/// the compressor.
fn level() -> Compression {
    Compression::fast()
}

/// Input buffer between postcard's byte-at-a-time writes and the compressor.
/// Generous on purpose — the cost is one allocation per save, and the win is
/// the difference between a save you notice and one you don't.
const BUF: usize = 256 * 1024;

/// Encode a project into the on-disk byte layout:
/// `MAGIC | version_le | zlib(postcard)`.
///
/// Returns the bytes and the uncompressed body length, so the caller can log
/// the ratio it actually achieved.
fn encode(project: &Project) -> Result<(Vec<u8>, u64)> {
    // The header is written into the buffer *first* and the encoder appends
    // after it, so the compressed body lands in place with no second copy.
    let plain = project.layers.iter().all(|l| l.blend == BlendMode::Normal);
    let version = if plain {
        PLAIN_VERSION
    } else if project.layers.iter().all(|l| l.blend.in_first_five()) {
        FIRST_FIVE_VERSION
    } else {
        VERSION
    };
    let mut out = Vec::new();
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&version.to_le_bytes());

    // `to_io` rather than `to_stdvec`: serialising to a `Vec` first would
    // materialise the whole uncompressed project — hundreds of MB on exactly
    // the files this compression exists for — before a single byte was
    // deflated. Streaming into the encoder keeps one buffer, not two.
    //
    // The `BufWriter` is not optional. postcard writes a `Vec<u8>` one byte at
    // a time, and `ZlibEncoder` does no input buffering of its own, so without
    // it every pixel byte makes its own trip through the deflate state machine
    // — measured at 3 MiB/s, about thirty times slower than with it.
    let enc = ZlibEncoder::new(out, level());
    let buf = BufWriter::with_capacity(BUF, enc);
    let mut w = if plain {
        postcard::to_io(&crate::io::legacy::ProjectV8Ref::of(project), buf)
    } else {
        postcard::to_io(project, buf)
    }
    .context("serialising project")?;
    write_extras(&mut w, project).context("writing extras")?;
    // `into_inner` flushes on the way out, so the tail of the buffer reaches
    // the compressor; a write error surfaces here rather than being swallowed
    // by a `Drop`.
    let enc = w
        .into_inner()
        .map_err(|e| anyhow!("flushing project buffer: {}", e.error()))?;
    let raw_len = enc.total_in();
    let out = enc.finish().context("compressing project")?;
    Ok((out, raw_len))
}

/// Decode bytes produced by [`encode`] back into a `Project`.
#[cfg(test)]
fn decode(bytes: &[u8]) -> Result<Project> {
    decode_from(bytes)
}

/// Decode a project as it streams in. The deflated versions are parsed
/// straight out of the decompressor: inflating the whole body first held the
/// raw postcard (every pixel of every cell) *and* the project built from it,
/// twice the project's size at once.
fn decode_from(mut input: impl Read) -> Result<Project> {
    let mut head = [0u8; 8];
    if input.read_exact(&mut head).is_err() || &head[0..4] != MAGIC {
        bail!("not an Animator project file");
    }
    let version = u32::from_le_bytes([head[4], head[5], head[6], head[7]]);
    let (mut project, extras): (Project, Extras) = match version {
        9 | 10 => {
            let (p, rest) = stream::<Project, _>(input).context("parsing project body")?;
            (p, read_extras(rest))
        }
        8 => {
            let (p, rest) = stream::<crate::io::legacy::ProjectV8, _>(input).context("parsing v8 project body")?;
            (p.into(), read_extras(rest))
        }
        7 => {
            let (p, _) = stream::<crate::io::legacy::ProjectV7, _>(input).context("parsing v7 project body")?;
            (p.into(), Extras::default())
        }
        6 => {
            let (p, _) = stream::<crate::io::legacy::ProjectV6, _>(input).context("parsing v6 project body")?;
            (p.into(), Extras::default())
        }
        _ => {
            let mut body = Vec::new();
            input.read_to_end(&mut body).context("reading project body")?;
            (decode_uncompressed(version, &body)?, Extras::default())
        }
    };
    extras.apply(&mut project);
    // A file another build wrote, or one damaged, could break the group
    // invariants everything else relies on.
    project.normalize_groups();
    Ok(project)
}

/// Parse a deflated postcard body as it inflates. Hands back what is left
/// after it — the extras, if any ([`write_extras`]).
fn stream<T: serde::de::DeserializeOwned, R: Read>(body: R) -> Result<(T, BufReader<ZlibDecoder<R>>)> {
    let inflated = BufReader::with_capacity(BUF, ZlibDecoder::new(body));
    let mut de = postcard::Deserializer::from_flavor(Stream::new(inflated));
    let t = T::deserialize(&mut de)?;
    Ok((t, de.finalize()?))
}

/// What a file can carry after the project itself: sections of
/// `tag | length (u32 LE) | postcard`, inside the deflated body, after the
/// last byte of the project.
///
/// No build before them reads past the project — postcard stops at its end —
/// so writing them moves no version: an older build opens the file as if
/// they weren't there (and drops them if it saves). A file with nothing to
/// carry is written exactly as before. An unknown tag is skipped, so later
/// sections can join without another format change.
#[derive(Default)]
struct Extras {
    /// (layer, frame) of each key showing a blank drawing made on purpose
    /// ([`Project::blank_drawings`]) and still blank, so a reopened file
    /// shows them as drawings, not gaps.
    blank_keys: Vec<(u32, u32)>,
}

/// Tag of [`Extras::blank_keys`].
const BLANK_KEYS: &[u8; 4] = b"BLNK";

/// The most a file's extras are read to: a bad length can't make a load
/// swallow the disk.
const EXTRAS_MAX: u64 = 64 << 20;

impl Extras {
    fn of(project: &Project) -> Self {
        let mut blank_keys = Vec::new();
        for (li, l) in project.layers.iter().enumerate() {
            for (f, e) in l.exposures.iter().enumerate() {
                if let Some(id) = *e {
                    if project.blank_drawings.contains(&id) && project.cell_blank(id) {
                        blank_keys.push((li as u32, f as u32));
                    }
                }
            }
        }
        Self { blank_keys }
    }

    fn apply(self, project: &mut Project) {
        for (l, f) in self.blank_keys {
            let key = project.layers.get(l as usize).and_then(|l| l.exposures.get(f as usize).copied().flatten());
            if let Some(id) = key {
                project.blank_drawings.insert(id);
            }
        }
    }
}

/// Append `project`'s [`Extras`] after its body; nothing at all when it has
/// none.
fn write_extras(w: &mut impl Write, project: &Project) -> Result<()> {
    let extras = Extras::of(project);
    if !extras.blank_keys.is_empty() {
        let bytes = postcard::to_stdvec(&extras.blank_keys)?;
        w.write_all(BLANK_KEYS)?;
        w.write_all(&(bytes.len() as u32).to_le_bytes())?;
        w.write_all(&bytes)?;
    }
    Ok(())
}

/// The [`Extras`] after a project's body. A damaged or cut-short tail is
/// ignored rather than refusing the drawings before it.
fn read_extras(rest: impl Read) -> Extras {
    let mut bytes = Vec::new();
    if rest.take(EXTRAS_MAX).read_to_end(&mut bytes).is_err() {
        return Extras::default();
    }
    let mut extras = Extras::default();
    let mut at = &bytes[..];
    while at.len() >= 8 {
        let (tag, len) = (&at[..4], u32::from_le_bytes([at[4], at[5], at[6], at[7]]) as usize);
        let Some(body) = at.get(8..8 + len) else {
            break;
        };
        if tag == BLANK_KEYS {
            extras.blank_keys = postcard::from_bytes(body).unwrap_or_default();
        }
        at = &at[8 + len..];
    }
    extras
}

/// A postcard flavor that reads from a stream. A byte string — a cell's
/// pixels — is read into one scratch buffer reused for every cell, so the
/// whole body is never in memory at once, only the project being built and
/// the largest cell.
struct Stream<R> {
    input: R,
    scratch: Vec<u8>,
}

impl<R> Stream<R> {
    fn new(input: R) -> Self {
        Self {
            input,
            scratch: Vec::new(),
        }
    }
}

/// The longest byte string a file may claim, so a corrupt length is an error
/// rather than an attempt to allocate it: a 16384² cell, the largest texture
/// a GPU takes.
const MAX_BYTES: usize = 16384 * 16384 * 4;

impl<'de, R: Read + 'de> postcard::de_flavors::Flavor<'de> for Stream<R> {
    type Remainder = R;
    type Source = R;

    fn pop(&mut self) -> postcard::Result<u8> {
        let mut b = [0u8];
        self.input
            .read_exact(&mut b)
            .map_err(|_| postcard::Error::DeserializeUnexpectedEnd)?;
        Ok(b[0])
    }

    /// Nothing in a project borrows from its file, and a stream has nothing
    /// to lend.
    fn try_take_n(&mut self, _ct: usize) -> postcard::Result<&'de [u8]> {
        Err(postcard::Error::DeserializeUnexpectedEnd)
    }

    fn try_take_n_temp<'a>(&'a mut self, ct: usize) -> postcard::Result<&'a [u8]>
    where
        'de: 'a,
    {
        if ct > MAX_BYTES {
            return Err(postcard::Error::DeserializeUnexpectedEnd);
        }
        if self.scratch.len() < ct {
            self.scratch.resize(ct, 0);
        }
        let buf = &mut self.scratch[..ct];
        self.input
            .read_exact(buf)
            .map_err(|_| postcard::Error::DeserializeUnexpectedEnd)?;
        Ok(buf)
    }

    fn finalize(self) -> postcard::Result<R> {
        Ok(self.input)
    }
}

/// The versions from before the body was deflated.
fn decode_uncompressed(version: u32, body: &[u8]) -> Result<Project> {
    let project: Project = match version {
        // v5 shares v6's postcard layout; it just isn't compressed.
        5 => postcard::from_bytes::<crate::io::legacy::ProjectV6>(body)
            .context("parsing v5 project body")?
            .into(),
        4 => postcard::from_bytes::<crate::io::legacy::ProjectV4>(body)
            .context("parsing v4 project body")?
            .into(),
        3 => postcard::from_bytes::<crate::io::legacy::ProjectV3>(body)
            .context("parsing v3 project body")?
            .into(),
        2 => postcard::from_bytes::<crate::io::legacy::ProjectV2>(body)
            .context("parsing v2 project body")?
            .into(),
        v => bail!("unsupported project version {v} (this build reads 2–{VERSION})"),
    };
    Ok(project)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::legacy::{
        LayerV2, LayerV3, LayerV4, ProjectV2, ProjectV3, ProjectV4, TransformKeyV4,
    };

    /// A v2-era file (no `track_points`) must decode and migrate cleanly.
    #[test]
    fn decodes_v2_project() {
        let v2 = ProjectV2 {
            width: 4,
            height: 3,
            fps: 12.0,
            cells: vec![crate::doc::canvas::Canvas::new(4, 3)],
            layers: vec![LayerV2 {
                name: "L1".into(),
                opacity: 0.5,
                visible: true,
                locked: false,
                reference: false,
                exposures: vec![Some(0), None, None],
                transform: Default::default(),
                transform_keys: Vec::new(),
            }],
            frame_count: 3,
            current_frame: 1,
            current_layer: 0,
            loop_start: 0,
            loop_end: 3,
        };
        let body = postcard::to_stdvec(&v2).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&2u32.to_le_bytes());
        bytes.extend_from_slice(&body);

        let p = decode(&bytes).expect("v2 decode");
        assert_eq!(p.frame_count, 3);
        assert_eq!(p.layers.len(), 1);
        assert_eq!(p.layers[0].name, "L1");
        assert_eq!(p.layers[0].exposures, vec![Some(0), None, None]);
        assert!(p.layers[0].track_points.is_empty());
    }

    /// A v3-era file (no camera, no per-layer cell size) must decode and
    /// migrate to an identity camera, which composites exactly as v3 did.
    #[test]
    fn decodes_v3_project() {
        let v3 = ProjectV3 {
            width: 4,
            height: 3,
            fps: 12.0,
            cells: vec![crate::doc::canvas::Canvas::new(4, 3)],
            layers: vec![LayerV3 {
                name: "L1".into(),
                opacity: 1.0,
                visible: true,
                locked: false,
                reference: false,
                exposures: vec![Some(0), None],
                transform: Default::default(),
                transform_keys: Vec::new(),
                track_points: vec![crate::doc::layer::TrackSample {
                    a: Some([3.0, 4.0]),
                    b: None,
                }],
            }],
            frame_count: 2,
            current_frame: 0,
            current_layer: 0,
            loop_start: 0,
            loop_end: 2,
        };
        let body = postcard::to_stdvec(&v3).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&body);

        let p = decode(&bytes).expect("v3 decode");
        assert_eq!(p.layers[0].track_points[0].a, Some([3.0, 4.0]));
        assert!(p.camera.is_identity());
        assert!(p.camera_keys.is_empty());
        assert_eq!((p.layers[0].cell_w, p.layers[0].cell_h), (0, 0));
    }

    /// A v4-era file (transform keys without `ease`) must decode with its keys
    /// intact and default to Linear, which reproduces v4 playback exactly.
    #[test]
    fn decodes_v4_project() {
        let cam = crate::doc::camera::Camera {
            tx: 7.0,
            ty: 0.0,
            zoom: 2.0,
            rot: 0.0,
        };
        let v4 = ProjectV4 {
            width: 4,
            height: 3,
            fps: 12.0,
            cells: vec![crate::doc::canvas::Canvas::new(8, 6)],
            layers: vec![LayerV4 {
                name: "L1".into(),
                opacity: 1.0,
                visible: true,
                locked: false,
                reference: false,
                exposures: vec![Some(0), None],
                transform: Default::default(),
                transform_keys: vec![TransformKeyV4 {
                    frame: 1,
                    transform: crate::doc::transform::Transform {
                        tx: 12.0,
                        ty: 0.0,
                        scale: 2.0,
                        rot: 0.0,
                    },
                }],
                track_points: Vec::new(),
                cell_w: 8,
                cell_h: 6,
            }],
            frame_count: 2,
            current_frame: 0,
            current_layer: 0,
            loop_start: 0,
            loop_end: 2,
            camera: cam,
            camera_keys: Vec::new(),
        };
        let body = postcard::to_stdvec(&v4).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&4u32.to_le_bytes());
        bytes.extend_from_slice(&body);

        let p = decode(&bytes).expect("v4 decode");
        assert_eq!((p.layers[0].cell_w, p.layers[0].cell_h), (8, 6));
        assert_eq!(p.layers[0].transform_keys.len(), 1);
        assert_eq!(p.layers[0].transform_keys[0].transform.tx, 12.0);
        assert_eq!(
            p.layers[0].transform_keys[0].ease,
            crate::doc::transform::Ease::Linear
        );
        // The camera landed in v4, so it must survive rather than reset.
        assert_eq!(p.camera, cam);
    }

    /// A freed cell is 0×0 and holds nothing; saving one must still work.
    /// Saves panicked here once, which on a background save took the whole
    /// app down: reading a 0-wide canvas row by row asked for 0-byte rows.
    #[test]
    fn saves_a_project_with_freed_cells() {
        let mut p = Project::new(40, 30, 12.0);
        p.cells.push(std::sync::Arc::new(crate::doc::canvas::Canvas::tombstone()));
        let mut c = crate::doc::canvas::Canvas::new(40, 30);
        c.pixels_mut()[(5 * 40 + 6) * 4 + 3] = 255;
        c.pack();
        p.cells.push(c.into());
        let (bytes, _) = encode(&p).unwrap();
        let back = decode(&bytes).unwrap();
        assert_eq!(back.cells.len(), 3);
        assert!(back.cells[1].is_tombstone());
        assert_eq!(back.cells[2].px(6, 5)[3], 255);
    }

    fn version_of(bytes: &[u8]) -> u32 {
        u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]])
    }

    /// A project with no blend mode is written as v8 — the bytes builds from
    /// before blend modes wrote — so those builds still open it.
    #[test]
    fn without_blend_modes_a_project_saves_as_v8_for_older_builds() {
        let mut p = Project::new(6, 4, 24.0);
        p.add_layer();
        p.layers[1].clip = true;
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(version_of(&bytes), PLAIN_VERSION);
        // What an older build does with it: read the v8 layout, all of it.
        let mut body = Vec::new();
        ZlibDecoder::new(&bytes[8..]).read_to_end(&mut body).unwrap();
        let (_, rest) = postcard::take_from_bytes::<crate::io::legacy::ProjectV8>(&body).unwrap();
        assert!(rest.is_empty(), "nothing a v8 reader would trip over");
        let q = decode(&bytes).unwrap();
        assert!(q.layers[1].clip);
        assert!(q.layers.iter().all(|l| l.blend == BlendMode::Normal));
    }

    /// Every mode comes back, in a file of the version that can hold it: v10
    /// with one of the later modes anywhere, v9 — which builds with five
    /// modes open — with only those five, v8 with none.
    #[test]
    fn blend_modes_come_back_from_the_oldest_version_that_has_them() {
        let mut p = Project::new(6, 4, 24.0);
        for _ in 1..BlendMode::ALL.len() {
            p.add_layer();
        }
        for (l, m) in p.layers.iter_mut().zip(BlendMode::ALL) {
            l.blend = m;
        }
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(version_of(&bytes), VERSION);
        let q = decode(&bytes).unwrap();
        let modes: Vec<BlendMode> = q.layers.iter().map(|l| l.blend).collect();
        assert_eq!(modes, BlendMode::ALL);
        let mut p = q;
        for l in p.layers.iter_mut().filter(|l| !l.blend.in_first_five()) {
            l.blend = BlendMode::Overlay;
        }
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(version_of(&bytes), FIRST_FIVE_VERSION);
        let q = decode(&bytes).unwrap();
        assert!(q.layers.iter().zip(&p.layers).all(|(a, b)| a.blend == b.blend));
        for m in BlendMode::ALL {
            let mut one = Project::new(6, 4, 24.0);
            one.layers[0].blend = m;
            let want = match m {
                BlendMode::Normal => PLAIN_VERSION,
                _ if m.in_first_five() => FIRST_FIVE_VERSION,
                _ => VERSION,
            };
            assert_eq!(version_of(&encode(&one).unwrap().0), want, "{m:?}");
        }
        // Back to all Normal: back to v8.
        p.layers.iter_mut().for_each(|l| l.blend = BlendMode::Normal);
        assert_eq!(version_of(&encode(&p).unwrap().0), PLAIN_VERSION);
    }

    /// Two frames with a blank key inserted on frame 1 — a blank drawing made
    /// to draw on — over a drawing on frame 0.
    fn with_blank_key() -> Project {
        let mut p = Project::new(6, 4, 12.0);
        p.cell_mut(0).unwrap().pixels_mut()[3] = 255;
        p.add_frame();
        p.goto(1);
        p.insert_blank_key_here();
        p
    }

    /// The deflated body of a file: what follows the header, inflated.
    fn body_of(bytes: &[u8]) -> Vec<u8> {
        let mut body = Vec::new();
        ZlibDecoder::new(&bytes[8..]).read_to_end(&mut body).unwrap();
        body
    }

    /// A blank key inserted to draw on comes back from the file as one, not
    /// as a gap; one drawn on since needs no mark, and gets none.
    #[test]
    fn blank_keys_made_on_purpose_survive_a_reopen() {
        let mut p = with_blank_key();
        assert!(!p.is_gap_key(0, 1));
        let q = decode(&encode(&p).unwrap().0).unwrap();
        let id = q.layers[0].exposures[1].unwrap();
        assert!(q.blank_drawings.contains(&id) && !q.is_gap_key(0, 1));
        assert_eq!(q.blank_drawings.len(), 1);
        // Drawn on: an ordinary drawing, nothing extra to carry.
        let id = p.layers[0].exposures[1].unwrap();
        p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
        let q = decode(&encode(&p).unwrap().0).unwrap();
        assert!(q.blank_drawings.is_empty());
    }

    /// With nothing to carry, the file is byte for byte what it was before
    /// extras existed.
    #[test]
    fn a_file_with_no_extras_is_unchanged() {
        let mut p = with_blank_key();
        let id = p.layers[0].exposures[1].unwrap();
        p.blank_drawings.remove(&id);
        let plain = encode(&p).unwrap().0;
        let body = body_of(&plain);
        let (_, rest) = postcard::take_from_bytes::<crate::io::legacy::ProjectV8>(&body).unwrap();
        assert!(rest.is_empty(), "nothing after the project");
    }

    /// What older builds do with a file that has extras: read the project
    /// and stop, both ways they have read — streamed and from a slice — so
    /// they open it, the blank key reading as a gap there.
    #[test]
    fn an_older_build_opens_a_file_with_extras() {
        let mut p = with_blank_key();
        let bytes = encode(&p).unwrap().0;
        assert_eq!(version_of(&bytes), PLAIN_VERSION, "no version moved");
        let body = body_of(&bytes);
        let (old, rest) = postcard::take_from_bytes::<crate::io::legacy::ProjectV8>(&body).unwrap();
        assert_eq!(&rest[..4], BLANK_KEYS);
        let old: Project = old.into();
        assert!(old.blank_drawings.is_empty());
        assert_eq!(old.layers[0].exposures, p.layers[0].exposures);
        assert!(postcard::from_bytes::<crate::io::legacy::ProjectV8>(&body).is_ok());
        // A project with a blend mode has the current layout: the same.
        p.layers[0].blend = BlendMode::Screen;
        let body = body_of(&encode(&p).unwrap().0);
        let (_, rest) = postcard::take_from_bytes::<Project>(&body).unwrap();
        assert_eq!(&rest[..4], BLANK_KEYS);
        let q = decode(&encode(&p).unwrap().0).unwrap();
        assert!(!q.is_gap_key(0, 1));
    }

    /// A damaged tail costs the extras, never the drawings.
    #[test]
    fn a_damaged_tail_is_ignored() {
        let p = with_blank_key();
        let mut body = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&p)).unwrap();
        body.extend_from_slice(BLANK_KEYS);
        body.extend_from_slice(&u32::MAX.to_le_bytes());
        body.extend_from_slice(&[1, 2, 3]);
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&PLAIN_VERSION.to_le_bytes());
        let mut enc = ZlibEncoder::new(bytes, Compression::default());
        enc.write_all(&body).unwrap();
        let q = decode(&enc.finish().unwrap()).unwrap();
        assert!(q.blank_drawings.is_empty());
        assert_eq!(q.layers[0].exposures, p.layers[0].exposures);
    }

    /// The v8 written for a plain project and the v8 an older build wrote are
    /// one layout: what the owned mirror reads, the borrowed one writes.
    #[test]
    fn the_v8_writer_and_reader_agree() {
        let mut p = Project::new(5, 3, 12.0);
        p.layers.push(crate::doc::layer::Layer::group("G", p.frame_count));
        p.layers[0].opacity = 0.5;
        p.layers[1].set_transform_key(1, Default::default());
        let raw = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&p)).unwrap();
        let back: crate::io::legacy::ProjectV8 = postcard::from_bytes(&raw).unwrap();
        assert_eq!(postcard::to_stdvec(&back).unwrap(), raw);
        let q: Project = back.into();
        assert_eq!(q.layers.len(), p.layers.len());
        assert_eq!(q.layers[0].opacity, 0.5);
        assert_eq!(q.layers.iter().map(|l| l.kind).collect::<Vec<_>>(), p.layers.iter().map(|l| l.kind).collect::<Vec<_>>());
    }

    /// Current-version round trip through encode/decode.
    #[test]
    fn round_trips_current_project() {
        let mut p = Project::new(4, 3, 12.0);
        p.layers[0].track_points = vec![crate::doc::layer::TrackSample {
            a: Some([1.0, 2.0]),
            b: None,
        }];
        p.layers[0].cell_w = 8;
        p.layers[0].cell_h = 6;
        p.camera = crate::doc::camera::Camera {
            tx: 10.0,
            ty: -5.0,
            zoom: 1.5,
            rot: 0.25,
        };
        p.camera_keys = vec![crate::doc::camera::CameraKey {
            frame: 1,
            camera: p.camera,
            ease: crate::doc::camera::Ease::Both,
        }];
        p.layers[0].set_transform_key(2, Default::default());
        p.layers[0].set_transform_key_ease(2, crate::doc::transform::Ease::Out);
        p.layers[0].blend = BlendMode::SoftLight;
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(
            u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]),
            VERSION,
            "encode must stamp the current version"
        );
        let q = decode(&bytes).expect("current decode");
        assert_eq!(q.layers[0].track_points.len(), 1);
        assert_eq!(q.layers[0].track_points[0].a, Some([1.0, 2.0]));
        assert_eq!((q.layers[0].cell_w, q.layers[0].cell_h), (8, 6));
        assert_eq!(q.camera, p.camera);
        assert_eq!(q.camera_keys.len(), 1);
        assert_eq!(q.camera_keys[0].ease, crate::doc::camera::Ease::Both);
        assert_eq!(
            q.layers[0].transform_keys[0].ease,
            crate::doc::transform::Ease::Out
        );
        assert_eq!(q.layers[0].blend, BlendMode::SoftLight);
    }

    /// Fill a cell with a pattern no compressor can fake its way through, and
    /// demand every byte back. Compression is lossless, so a drawing that
    /// survives a save is bit-identical — this is the test that keeps it that
    /// way if the codec is ever swapped.
    #[test]
    fn pixels_survive_the_round_trip_exactly() {
        let mut p = Project::new(23, 17, 12.0);
        for (i, b) in p.cell_mut(0).unwrap().pixels_mut().iter_mut().enumerate() {
            // Deliberately not a flat fill: a stride-coprime pattern with no
            // long runs would expose any lossy or truncating step.
            *b = ((i * 37 + i / 23 * 11) % 251) as u8;
        }
        let expect = p.cells[0].pixels().into_owned();

        let (bytes, _) = encode(&p).unwrap();
        let q = decode(&bytes).expect("decode");
        assert_eq!(q.cells.len(), 1);
        assert_eq!(
            q.cells[0].pixels(), expect,
            "pixels came back changed — the round trip is not lossless"
        );
        assert_eq!((q.cells[0].width, q.cells[0].height), (23, 17));
    }

    /// An uncompressed v5 file — everything written before compression landed —
    /// must still open. Hand-built rather than produced by `encode`, because
    /// `encode` only writes the current version now.
    #[test]
    fn decodes_v5_project() {
        let mut p = Project::new(4, 3, 24.0);
        p.layers[0].name = "Old".into();
        p.layers[0].cell_w = 8;
        p.layers[0].cell_h = 6;
        p.camera_keys = vec![crate::doc::camera::CameraKey {
            frame: 0,
            camera: p.camera,
            ease: crate::doc::camera::Ease::In,
        }];
        // v5 layout is v6's; the difference is purely that it isn't deflated.
        let body = postcard::to_stdvec(&v6_mirror(&p)).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&5u32.to_le_bytes());
        bytes.extend_from_slice(&body);

        let q = decode(&bytes).expect("v5 decode");
        assert_eq!(q.layers[0].name, "Old");
        assert_eq!((q.layers[0].cell_w, q.layers[0].cell_h), (8, 6));
        assert_eq!(q.camera_keys.len(), 1);
        assert_eq!(q.fps, 24.0);
        assert!(!q.layers[0].clip && !q.layers[0].alpha_lock);
    }

    /// `p` in the v5/v6 layout, as a file of that era wrote it.
    fn v6_mirror(p: &Project) -> crate::io::legacy::ProjectV6 {
        use crate::io::legacy::{LayerV6, ProjectV6};
        ProjectV6 {
            width: p.width,
            height: p.height,
            fps: p.fps,
            cells: p.cells.iter().map(|c| (**c).clone()).collect(),
            layers: p
                .layers
                .iter()
                .map(|l| LayerV6 {
                    name: l.name.clone(),
                    opacity: l.opacity,
                    visible: l.visible,
                    locked: l.locked,
                    reference: l.reference,
                    exposures: l.exposures.clone(),
                    transform: l.transform,
                    transform_keys: l.transform_keys.clone(),
                    track_points: l.track_points.clone(),
                    cell_w: l.cell_w,
                    cell_h: l.cell_h,
                })
                .collect(),
            frame_count: p.frame_count,
            current_frame: p.current_frame,
            current_layer: p.current_layer,
            loop_start: p.loop_start,
            loop_end: p.loop_end,
            camera: p.camera,
            camera_keys: p.camera_keys.clone(),
        }
    }

    /// A v6 file — deflated, no clipping yet — opens with nothing clipped.
    #[test]
    fn decodes_v6_project() {
        use std::io::Write;
        let mut p = Project::new(4, 3, 24.0);
        p.add_layer();
        p.layers[1].name = "Shade".into();
        let raw = postcard::to_stdvec(&v6_mirror(&p)).unwrap();
        let mut enc = ZlibEncoder::new(Vec::new(), level());
        enc.write_all(&raw).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&6u32.to_le_bytes());
        bytes.extend_from_slice(&enc.finish().unwrap());

        let q = decode(&bytes).expect("v6 decode");
        assert_eq!(q.layers.len(), 2);
        assert_eq!(q.layers[1].name, "Shade");
        assert!(q.layers.iter().all(|l| !l.clip && !l.alpha_lock));
    }

    #[test]
    fn clipping_and_alpha_lock_survive_a_save() {
        let mut p = Project::new(4, 3, 24.0);
        p.add_layer();
        p.add_layer();
        p.layers[1].clip = true;
        p.layers[2].alpha_lock = true;
        let (bytes, _) = encode(&p).unwrap();
        assert_eq!(u32::from_le_bytes(bytes[4..8].try_into().unwrap()), PLAIN_VERSION, "v7's fields, written as v8");
        let q = decode(&bytes).unwrap();
        let flags: Vec<(bool, bool)> = q.layers.iter().map(|l| (l.clip, l.alpha_lock)).collect();
        assert_eq!(flags, [(false, false), (true, false), (false, true)]);
    }

    #[test]
    fn groups_survive_a_save() {
        let mut p = Project::new(4, 3, 24.0);
        p.add_layer();
        p.add_layer();
        let g = p.group_layers(&[0, 1]).expect("grouped");
        p.layers[g].collapsed = true;
        p.layers[g].opacity = 0.5;
        let (bytes, _) = encode(&p).unwrap();
        let q = decode(&bytes).unwrap();
        let rows: Vec<(bool, bool, bool)> = q.layers.iter().map(|l| (l.is_group(), l.in_group, l.collapsed)).collect();
        assert_eq!(rows, [(false, true, false), (false, true, false), (true, false, true), (false, false, false)]);
        assert_eq!(q.layers[g].opacity, 0.5);
    }

    /// A v7 file — clipping, no groups — opens with every layer ungrouped.
    #[test]
    fn a_v7_file_opens_without_groups() {
        use std::io::Write;
        let mut p = Project::new(4, 3, 24.0);
        p.add_layer();
        p.layers[1].clip = true;
        let mirror = crate::io::legacy::ProjectV7 {
            width: p.width,
            height: p.height,
            fps: p.fps,
            cells: p.cells.iter().map(|c| (**c).clone()).collect(),
            layers: p
                .layers
                .iter()
                .map(|l| crate::io::legacy::LayerV7 {
                    name: l.name.clone(),
                    opacity: l.opacity,
                    visible: l.visible,
                    locked: l.locked,
                    reference: l.reference,
                    exposures: l.exposures.clone(),
                    transform: l.transform,
                    transform_keys: l.transform_keys.clone(),
                    track_points: l.track_points.clone(),
                    cell_w: l.cell_w,
                    cell_h: l.cell_h,
                    clip: l.clip,
                    alpha_lock: l.alpha_lock,
                })
                .collect(),
            frame_count: p.frame_count,
            current_frame: p.current_frame,
            current_layer: p.current_layer,
            loop_start: p.loop_start,
            loop_end: p.loop_end,
            camera: p.camera,
            camera_keys: p.camera_keys.clone(),
        };
        let raw = postcard::to_stdvec(&mirror).unwrap();
        let mut enc = ZlibEncoder::new(Vec::new(), level());
        enc.write_all(&raw).unwrap();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&enc.finish().unwrap());
        let q = decode(&bytes).expect("v7 decode");
        assert_eq!(q.layers.len(), 2);
        assert!(q.layers[1].clip, "clipping kept");
        assert!(q.layers.iter().all(|l| !l.is_group() && !l.in_group && !l.collapsed));
    }

    /// The point of the whole format bump. Blank cells are runs of zero bytes,
    /// so they must collapse to a tiny fraction of the raw postcard — if this
    /// ever fails, something has stopped compressing.
    #[test]
    fn compression_actually_shrinks_sparse_cells() {
        let mut p = Project::new(256, 256, 12.0);
        for _ in 0..4 {
            p.cells.push(crate::doc::canvas::Canvas::new(256, 256).into());
        }
        let raw = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&p)).unwrap().len();
        let (packed, reported_raw) = encode(&p).unwrap();

        assert_eq!(
            reported_raw as usize, raw,
            "the logged raw size must be the real body size"
        );
        assert!(
            packed.len() * 100 < raw,
            "5 blank 256x256 cells packed to {} from {raw} — under 100x is not compression",
            packed.len()
        );
        // And it still reads back.
        assert_eq!(decode(&packed).unwrap().cells.len(), 5);
    }

    /// A half-copied file must fail, not panic or hand back a half-built
    /// project. Truncation is the realistic corruption for a save interrupted
    /// partway through.
    #[test]
    fn rejects_a_truncated_body() {
        let p = Project::new(8, 8, 12.0);
        let (bytes, _) = encode(&p).unwrap();
        let cut = &bytes[..bytes.len() - bytes.len().clamp(1, 16)];
        assert!(decode(cut).is_err(), "a truncated body must be an error");
        // Header intact but nothing after it at all.
        assert!(decode(&bytes[..8]).is_err(), "an empty body must be an error");
    }

    #[test]
    #[ignore = "measurement harness, not an assertion"]
    fn measure_ratio_and_time() {
        use std::time::Instant;
        // 12 cells of 1080p line art: mostly transparent, with sparse dark
        // strokes laid down in bands, which is what a real drawing looks like
        // to a compressor.
        let mut p = Project::new(1920, 1080, 24.0);
        for c in 0..12 {
            let mut canvas = crate::doc::canvas::Canvas::new(1920, 1080);
            for y in 0..1080usize {
                for x in 0..1920usize {
                    let on = (y.wrapping_mul(7) + x.wrapping_mul(3) + c * 131) % 977 < 40;
                    if on {
                        let i = (y * 1920 + x) * 4;
                        let a = ((x * 31 + y * 17) % 256) as u8;
                        canvas.pixels_mut()[i..i + 4].copy_from_slice(&[20, 20, 25, a]);
                    }
                }
            }
            p.cells.push(canvas.into());
        }
        let t0 = Instant::now();
        let raw = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&p)).unwrap();
        let t_raw = t0.elapsed();

        let t1 = Instant::now();
        let (packed, reported) = encode(&p).unwrap();
        let t_pack = t1.elapsed();

        let t2 = Instant::now();
        let back = decode(&packed).unwrap();
        let t_load = t2.elapsed();
        assert_eq!(back.cells.len(), p.cells.len());

        let mib = |n: usize| n as f64 / (1024.0 * 1024.0);
        println!(
            "\n  raw      {:8.1} MiB   serialize {:?}\
             \n  packed   {:8.1} MiB   encode    {:?}   ({:.0}x smaller)\
             \n  decode                          {:?}\n",
            mib(raw.len()),
            t_raw,
            mib(packed.len()),
            t_pack,
            raw.len() as f64 / packed.len() as f64,
            t_load,
        );
        assert_eq!(reported as usize, raw.len());
    }

    /// The whole thing through a real file: write it, read it back, and demand
    /// the pixels byte for byte. `encode`/`decode` alone would not catch a
    /// framing or truncation bug that only shows up once bytes hit the disk.
    #[test]
    fn saves_and_loads_a_real_file_losslessly() {
        let mut p = Project::new(64, 48, 12.0);
        for (i, b) in p.cell_mut(0).unwrap().pixels_mut().iter_mut().enumerate() {
            *b = ((i * 29 + i / 64 * 7) % 251) as u8;
        }
        p.layers[0].name = "Round trip".into();
        let expect = p.cells[0].pixels().into_owned();

        let path = std::env::temp_dir().join(format!(
            "animator-round-trip-{}.anim",
            std::process::id()
        ));
        save_to(&p, &path).expect("save");

        let on_disk = std::fs::metadata(&path).expect("stat").len();
        let raw = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&p)).unwrap().len() as u64;

        let q = load_from(&path).expect("load");
        let _ = std::fs::remove_file(&path);

        assert_eq!(q.layers[0].name, "Round trip");
        assert_eq!(
            q.cells[0].pixels(), expect,
            "pixels changed on the way through a real file"
        );
        assert!(
            on_disk < raw,
            "{on_disk} bytes on disk is not smaller than the {raw}-byte body"
        );
    }

    /// A file from a future build is refused with the supported range, rather
    /// than being fed to a parser that would read it as garbage.
    #[test]
    fn rejects_unsupported_version() {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(MAGIC);
        bytes.extend_from_slice(&(VERSION + 1).to_le_bytes());
        bytes.extend_from_slice(&[0u8; 32]);
        // Not `expect_err`: `Project` has no `Debug`, and deriving one on a
        // struct that owns every pixel buffer is not worth it for a test.
        let err = match decode(&bytes) {
            Ok(_) => panic!("a future version must be refused"),
            Err(e) => e,
        };
        assert!(
            err.to_string().contains("unsupported project version"),
            "got {err:#}"
        );
        // And something that isn't ours at all.
        assert!(decode(b"NOPE\x06\x00\x00\x00junk").is_err());
    }
}

/// Write `project` to `path`, replacing whatever is there.
///
/// Deliberately separate from [`ask_save_path`]: the caller keeps the path so it
/// can save to the same file again without prompting.
///
/// The old file is replaced only once the new one is whole on disk (see
/// [`write_replacing`]), so a crash or a full disk mid-save leaves the last
/// good save where it was.
pub fn save_to(project: &Project, path: &Path) -> Result<()> {
    let (bytes, raw_len) = encode(project)?;
    let packed = bytes.len() as u64;
    write_replacing(path, &bytes)?;
    // Log the ratio: a format change that quietly stopped compressing would
    // otherwise only show up as a surprise in the file manager.
    let mib = |n: u64| n as f64 / (1024.0 * 1024.0);
    log::info!(
        "Saved project → {} ({:.1} MiB from {:.1} MiB, {:.0}x)",
        path.display(),
        mib(packed),
        mib(raw_len),
        raw_len as f64 / packed.max(1) as f64,
    );
    Ok(())
}

/// Write `bytes` to `path` without ever leaving a half-written file there.
///
/// They go to a sibling `<name>.saving` first, are flushed to the disk, and
/// only then renamed over `path` — on Windows a rename replaces the target in
/// one step. Writing straight into `path` would truncate the last good save
/// before the first new byte landed: a crash, a power cut or a full disk
/// part-way through would leave neither version. On failure the `.saving`
/// file is removed and `path` is untouched.
pub fn write_replacing(path: &Path, bytes: &[u8]) -> Result<()> {
    let tmp = sibling(path, ".saving");
    let written = (|| -> Result<()> {
        let mut file = std::fs::File::create(&tmp).with_context(|| format!("creating {tmp:?}"))?;
        file.write_all(bytes).with_context(|| format!("writing {tmp:?}"))?;
        // On the disk, not just in the OS cache, before it takes the real
        // name: otherwise a power cut could still leave `path` empty.
        file.sync_all().with_context(|| format!("flushing {tmp:?}"))?;
        drop(file);
        std::fs::rename(&tmp, path).with_context(|| format!("replacing {path:?}"))?;
        Ok(())
    })();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// `path` with `suffix` added to its file name: `a.anim` → `a.anim.saving`.
pub(crate) fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// A number that changes whenever what [`save_to`] would write changes, and
/// otherwise stays put: compare it with the one taken at the last save to
/// know whether there is unsaved work.
///
/// Cheap enough to take every few minutes on any project. It never reads a
/// pixel: a cell's `rev` names its pixels exactly (every write gives a new
/// one, and packing or cloning keeps it), so the revs of the cells on the
/// timeline stand in for them. Everything else the file holds is small and
/// is hashed as it would be written.
///
/// Left out on purpose, because they move without the work changing:
/// * where the playhead and the active layer are;
/// * a layer's `transform` when it has transform keys, and the `camera` when
///   there are camera keys — those are working buffers rewritten from the
///   keys on every frame change, and scrubbing is not an edit;
/// * cells nothing on the timeline shows (undo still holds them; the file
///   gets them back only by an undo, which changes the exposures anyway).
pub fn content_key(project: &Project) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    project.width.hash(&mut h);
    project.height.hash(&mut h);
    project.fps.to_bits().hash(&mut h);
    project.frame_count.hash(&mut h);
    project.loop_start.hash(&mut h);
    project.loop_end.hash(&mut h);
    let mut w = HashWriter(&mut h);
    if project.camera_keys.is_empty() {
        let _ = postcard::to_io(&project.camera, &mut w);
    }
    let _ = postcard::to_io(&project.camera_keys, &mut w);
    for layer in &project.layers {
        if layer.transform_keys.is_empty() {
            let _ = postcard::to_io(layer, &mut w);
        } else {
            let mut keyed = layer.clone();
            keyed.transform = Transform::default();
            let _ = postcard::to_io(&keyed, &mut w);
        }
    }
    for id in project.layers.iter().flat_map(|l| l.exposures.iter().flatten()) {
        project.cells.get(*id).map_or(u64::MAX, |c| c.rev()).hash(&mut h);
    }
    h.finish()
}

/// Feeds what postcard writes straight into a hasher, so hashing a layer
/// never builds its bytes in memory.
struct HashWriter<'a, H: Hasher>(&'a mut H);

impl<H: Hasher> std::io::Write for HashWriter<'_, H> {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.write(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Prompt for a destination. When `current` is set the dialog opens on that
/// file's folder and name, so "Save As" starts from where the project already
/// lives. `None` = the user cancelled.
pub fn ask_save_path(current: Option<&Path>) -> Option<PathBuf> {
    let mut dialog = rfd::FileDialog::new().add_filter("Animator Project", &[EXT]);
    match current {
        Some(p) => {
            if let Some(dir) = p.parent() {
                dialog = dialog.set_directory(dir);
            }
            if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
                dialog = dialog.set_file_name(name);
            }
        }
        None => dialog = dialog.set_file_name("project.anim"),
    }
    dialog.save_file()
}

/// Read a project from `path`.
///
/// Split out of [`load_dialog`] so the on-disk round trip can be exercised
/// without a file picker — the read half of [`save_to`], which has always taken
/// a path.
pub fn load_from(path: &Path) -> Result<Project> {
    let file = std::fs::File::open(path).with_context(|| format!("reading {path:?}"))?;
    let project = decode_from(BufReader::with_capacity(BUF, file))?;
    log::info!("Loaded project ← {}", path.display());
    Ok(project)
}

/// Prompt for a file and load it, returning the path it came from so the caller
/// can remember it. `Ok(None)` if the user cancels.
pub fn load_dialog() -> Result<Option<(Project, PathBuf)>> {
    let Some(path) = rfd::FileDialog::new()
        .add_filter("Animator Project", &[EXT])
        .pick_file()
    else {
        return Ok(None);
    };
    let project = load_from(&path)?;
    Ok(Some((project, path)))
}

/// The bytes a save writes, pinned before the camera got its session-only
/// options: none of them may reach the file. See [`crate::io::composite::pins`].
#[cfg(test)]
mod pins {
    use crate::io::composite::pins::{fnv, scene};

    #[test]
    fn a_saved_project_is_byte_for_byte_what_it_was() {
        // No blend mode: written as v8, exactly as before blend modes.
        let body = postcard::to_stdvec(&crate::io::legacy::ProjectV8Ref::of(&scene())).unwrap();
        assert_eq!((body.len(), fnv(&body)), (12802, 0x09599d3972776d94_u64), "{:#x}", fnv(&body));
    }

    #[test]
    fn the_format_version_has_not_moved() {
        assert_eq!(super::VERSION, 10);
        assert_eq!(super::FIRST_FIVE_VERSION, 9, "what builds with the first five blend modes read");
        assert_eq!(super::PLAIN_VERSION, 8, "what builds before blend modes read");
    }

    #[test]
    fn the_camera_s_session_options_stay_out_of_the_file() {
        let mut set = scene();
        set.camera_opts.size = Some((640, 360));
        assert_eq!(postcard::to_stdvec(&set).unwrap(), postcard::to_stdvec(&scene()).unwrap());
        let (bytes, _) = super::encode(&set).unwrap();
        let back = super::decode(&bytes).unwrap();
        assert_eq!(back.camera_opts, Default::default());
        assert_eq!(back.output_size(), (24, 16));
    }
}

#[cfg(test)]
mod replace_and_key_tests {
    use super::*;
    use crate::doc::camera::Camera;
    use std::sync::Arc;

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("animator-pf-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_save_replaces_the_old_file_and_leaves_no_temp_behind() {
        let dir = scratch("replace");
        let path = dir.join("a.anim");
        std::fs::write(&path, b"old").unwrap();
        let mut p = Project::new(16, 16, 12.0);
        p.layers[0].name = "New".into();
        save_to(&p, &path).unwrap();
        assert_eq!(load_from(&path).unwrap().layers[0].name, "New");
        assert!(!sibling(&path, ".saving").exists(), "the .saving file was left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_replace_leaves_what_was_there() {
        let dir = scratch("fail");
        // A folder where the file should go: the rename can't replace it.
        let path = dir.join("taken.anim");
        std::fs::create_dir(&path).unwrap();
        assert!(write_replacing(&path, b"new").is_err());
        assert!(path.is_dir(), "the folder in the way was touched");
        assert!(!sibling(&path, ".saving").exists(), "the .saving file was left behind");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_content_key_follows_the_work_and_nothing_else() {
        let mut p = Project::new(32, 32, 24.0);
        p.insert_frames_before(3);
        let base = content_key(&p);
        assert_eq!(content_key(&p.clone()), base, "a copy is the same work");

        p.current_frame = 2;
        p.current_layer = 0;
        assert_eq!(content_key(&p), base, "moving the playhead is not an edit");

        let id = p.layers[0].exposures.iter().flatten().next().copied().unwrap();
        Arc::make_mut(&mut p.cells[id]).pixels_mut()[3] = 255;
        let painted = content_key(&p);
        assert_ne!(painted, base, "a pixel write is an edit");
        Arc::make_mut(&mut p.cells[id]).pack();
        assert_eq!(content_key(&p), painted, "packing keeps the pixels");

        p.layers[0].name = "Renamed".into();
        let renamed = content_key(&p);
        assert_ne!(renamed, painted, "a rename is an edit");

        p.layers[0].transform.tx = 5.0;
        assert_ne!(content_key(&p), renamed, "an unkeyed transform is the layer's own");
    }

    #[test]
    fn keyed_working_buffers_are_not_edits() {
        let mut p = Project::new(32, 32, 24.0);
        p.layers[0].set_transform_key(0, Transform::default());
        p.set_camera_key(0, Camera::default());
        let base = content_key(&p);
        // What scrubbing does: the buffers follow the keys.
        p.layers[0].transform.tx = 40.0;
        p.camera.tx = 12.0;
        assert_eq!(content_key(&p), base);
        // A key moving is.
        p.layers[0].set_transform_key(0, Transform { tx: 9.0, ..Transform::default() });
        assert_ne!(content_key(&p), base);
    }
}
