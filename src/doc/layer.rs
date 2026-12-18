//! Layer = stack of cell exposures across the timeline.
//!
//! `exposures[frame]` decides what shows on that frame for this layer:
//!   * `Some(cell_id)` = a key — the cell with that id appears.
//!   * `None`          = hold — the previous non-None entry continues to show.
//!
//! Drawing on a frame that resolves to a held cell modifies the shared cell
//! (animator convention). To break a hold, the user inserts a new key via the
//! X-sheet panel.

pub type CellId = usize;

/// A fresh [`Layer::uid`].
pub fn next_uid() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

use crate::doc::blend::BlendMode;
use crate::doc::transform::{Ease, Transform, TransformKey};
use crate::timeline::onion::{OnionPin, PIN_TINTS};

/// One frame's stabilization tracking points, in document space.
/// `a` is the primary point (translation); `b` is optional and enables
/// rotation/scale correction when present on both the reference frame and the
/// tracked frame.
#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TrackSample {
    pub a: Option<[f32; 2]>,
    pub b: Option<[f32; 2]>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Layer {
    pub name: String,
    pub opacity: f32,
    pub visible: bool,
    pub locked: bool,
    /// If true, this layer renders at a fixed dim opacity and is excluded
    /// from final export — used as a light-table / reference layer.
    pub reference: bool,
    pub exposures: Vec<Option<CellId>>,
    /// Live / static layer transform. Used directly when `transform_keys` is
    /// empty; otherwise it is the working buffer for the current frame
    /// (synced from the keys when scrubbing, edited live when dragging).
    #[serde(default)]
    pub transform: Transform,
    /// Sorted keyframes for the layer transform. Empty = static `transform`.
    #[serde(default)]
    pub transform_keys: Vec<TransformKey>,
    /// Index of the layer whose strokes bound this layer's flood fills — the
    /// line-art layer for a paint layer. `None` = fill reads this layer's own
    /// pixels (plain bucket behaviour). Session-only: not written to `.anim`,
    /// so it resets on load.
    #[serde(skip)]
    pub lines_from: Option<usize>,
    /// Frames of this layer pinned as onion ghosts in the Onion panel.
    /// Session-only like `lines_from`. Frame edits shift them the way they
    /// shift `track_points`, so a pin stays on its drawing.
    #[serde(skip)]
    pub onion_pins: Vec<OnionPin>,
    /// Onion skin kept on for this layer while another one is active. The
    /// active layer ghosts either way. Session-only like `onion_pins`.
    #[serde(skip)]
    pub onion: bool,
    /// [`Layer::uid`] of the layer whose drawings this one's key jumps also
    /// stop at — the rough under a cleanup layer. By uid, not index, so it
    /// rides through reorders, undo and the Krita reload untouched; a deleted
    /// target simply stops resolving. Session-only like `lines_from`. See
    /// [`crate::doc::project::Project::jumps_at`].
    #[serde(skip)]
    pub keys_from: Option<u64>,
    /// Session-unique identity. Undo snapshots clone it, so a layer keeps it
    /// through undo/redo; a load hands out fresh ones. What the Krita link
    /// (`crate::krita_link`) keys its layers by — an index shifts with every
    /// insert, and a field set at send time would vanish on undoing past it.
    #[serde(skip, default = "next_uid")]
    pub uid: u64,
    /// Per-frame stabilization tracking samples, parallel to `exposures`.
    /// Empty vec = tracker unused on this layer. Project frame edits keep the
    /// indices aligned with `exposures`.
    #[serde(default)]
    pub track_points: Vec<TrackSample>,
    /// Cell buffer size for this layer's drawings. `0` = use the project frame
    /// size. Larger than the frame lets a single layer's artwork extend past
    /// what the camera sees.
    #[serde(default)]
    pub cell_w: u32,
    #[serde(default)]
    pub cell_h: u32,
    /// Clipped to the layer below: it only shows where the first layer under
    /// it that isn't clipped itself — its base — has pixels. See
    /// [`crate::doc::clip`].
    #[serde(default)]
    pub clip: bool,
    /// Painting only changes pixels that already have paint: strokes and
    /// fills recolour, never add coverage, and the eraser does nothing.
    #[serde(default)]
    pub alpha_lock: bool,
    /// A drawing layer, or a group's header row. See [`crate::doc::groups`].
    ///
    /// These three must stay the LAST fields: the `.anim` format (postcard)
    /// is positional, and v8 appended them.
    #[serde(default)]
    pub kind: LayerKind,
    /// One of the layers of the group whose header sits directly above this
    /// one's run. Groups hold layers, never groups.
    #[serde(default)]
    pub in_group: bool,
    /// A group header shown folded, its layers out of sight in the panel and
    /// the tracks.
    #[serde(default)]
    pub collapsed: bool,
    /// How this layer's colours mix with what is under it. Always Normal on
    /// a group. v9 appended it, and must stay the LAST field; a file whose
    /// layers are all Normal is still written as v8 (see `io::project_file`).
    #[serde(default)]
    pub blend: BlendMode,
}

/// What a row of the layer stack is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum LayerKind {
    /// Drawings on the timeline.
    #[default]
    Paint,
    /// A group's header: no drawings of its own. Its layers are the run of
    /// `in_group` layers directly below it.
    Group,
}

impl Layer {
    pub fn new(name: impl Into<String>, frames: usize) -> Self {
        Self {
            name: name.into(),
            opacity: 1.0,
            visible: true,
            locked: false,
            reference: false,
            exposures: vec![None; frames.max(1)],
            transform: Transform::default(),
            transform_keys: Vec::new(),
            lines_from: None,
            onion_pins: Vec::new(),
            onion: false,
            keys_from: None,
            uid: next_uid(),
            track_points: Vec::new(),
            cell_w: 0,
            cell_h: 0,
            clip: false,
            alpha_lock: false,
            kind: LayerKind::Paint,
            in_group: false,
            collapsed: false,
            blend: BlendMode::Normal,
        }
    }

    /// A group header named `name`, as long as the timeline.
    pub fn group(name: impl Into<String>, frames: usize) -> Self {
        Self {
            kind: LayerKind::Group,
            ..Self::new(name, frames)
        }
    }

    pub fn is_group(&self) -> bool {
        self.kind == LayerKind::Group
    }

    /// This layer is one end of an undo step and `left` is the other. Take
    /// from `now`, the layer as it is, every setting the step left alone: it
    /// may have been changed since, and that is not the step's to undo. The
    /// drawings, the pose and where the layer sits are the step's. `frames`
    /// is how long the timeline is at this end.
    pub fn keep_since(&mut self, left: &Layer, now: &Layer, frames: usize) {
        macro_rules! keep {
            ($($field:ident),*) => {
                $(if self.$field == left.$field {
                    self.$field = now.$field.clone();
                })*
            };
        }
        keep!(name, opacity, visible, locked, reference, clip, alpha_lock, blend, collapsed);
        keep!(onion, onion_pins, keys_from, track_points);
        self.onion_pins.retain(|p| p.frame < frames);
        // Parallel to the exposures, or empty while unused.
        if !self.track_points.is_empty() {
            self.track_points.resize(self.exposures.len(), TrackSample::default());
        }
    }

    /// Size of the cells this layer draws into: its own override, or the
    /// project frame size when unset.
    pub fn cell_size(&self, pw: u32, ph: u32) -> (u32, u32) {
        (
            if self.cell_w == 0 { pw } else { self.cell_w },
            if self.cell_h == 0 { ph } else { self.cell_h },
        )
    }

    /// Keep `track_points` index-aligned with `exposures` after a frame is
    /// inserted at `at`. No-op while the tracker is unused (empty vec).
    pub fn track_insert_frame(&mut self, at: usize) {
        if self.track_points.is_empty() {
            return;
        }
        if at >= self.track_points.len() {
            self.track_points.push(TrackSample::default());
        } else {
            self.track_points.insert(at, TrackSample::default());
        }
    }

    /// Keep `track_points` index-aligned with `exposures` after frame `at` is
    /// removed. No-op while the tracker is unused (empty vec).
    pub fn track_remove_frame(&mut self, at: usize) {
        if at < self.track_points.len() {
            self.track_points.remove(at);
        }
    }

    /// Pin frame `frame` as an onion ghost at `opacity`, in the next pin
    /// colour, shown. Nothing when that frame is pinned already.
    pub fn pin_onion(&mut self, frame: usize, opacity: f32) {
        if self.onion_pins.iter().any(|p| p.frame == frame) {
            return;
        }
        let tint = PIN_TINTS[self.onion_pins.len() % PIN_TINTS.len()];
        self.onion_pins.push(OnionPin { frame, tint, visible: true, opacity });
    }

    /// Keep onion pins on their drawings after `n` frames are inserted at
    /// `at`. Only for a real insert — padding the end moves nothing.
    pub fn pins_insert_frames(&mut self, at: usize, n: usize) {
        for p in &mut self.onion_pins {
            if p.frame >= at {
                p.frame += n;
            }
        }
    }

    /// Keep onion pins on their drawings after `[at, at + n)` is removed. A
    /// pin on a removed frame goes with it.
    pub fn pins_remove_frames(&mut self, at: usize, n: usize) {
        self.onion_pins.retain(|p| !(at..at + n).contains(&p.frame));
        for p in &mut self.onion_pins {
            if p.frame >= at + n {
                p.frame -= n;
            }
        }
    }

    /// Keep transform keys on their frames after `n` frames are inserted at
    /// `at`.
    pub fn transform_keys_insert_frames(&mut self, at: usize, n: usize) {
        for k in &mut self.transform_keys {
            if k.frame >= at {
                k.frame += n;
            }
        }
    }

    /// Keep transform keys on their frames after `[at, at + n)` is removed.
    /// A key on a removed frame goes with it.
    pub fn transform_keys_remove_frames(&mut self, at: usize, n: usize) {
        self.transform_keys.retain(|k| !(at..at + n).contains(&k.frame));
        for k in &mut self.transform_keys {
            if k.frame >= at + n {
                k.frame -= n;
            }
        }
    }

    /// The transform shown on `frame`: the static `transform` when there are no
    /// keys, otherwise the eased interpolation of the keys (held flat before the
    /// first and after the last key). Mirrors `Camera::resolve`.
    pub fn resolve_transform(&self, frame: usize) -> Transform {
        let keys = &self.transform_keys;
        if keys.is_empty() {
            return self.transform;
        }
        if frame <= keys[0].frame {
            return keys[0].transform;
        }
        let last = keys.len() - 1;
        if frame >= keys[last].frame {
            return keys[last].transform;
        }
        // Find the bracketing pair.
        for w in keys.windows(2) {
            let (a, b) = (w[0], w[1]);
            if frame >= a.frame && frame <= b.frame {
                let span = (b.frame - a.frame).max(1) as f32;
                let t = a.ease.apply((frame - a.frame) as f32 / span);
                return Transform::lerp(a.transform, b.transform, t);
            }
        }
        keys[last].transform
    }

    pub fn has_transform_key(&self, frame: usize) -> bool {
        self.transform_keys.iter().any(|k| k.frame == frame)
    }

    /// Insert (or replace) a transform key at `frame`, keeping keys sorted. A
    /// replaced key keeps its existing ease.
    pub fn set_transform_key(&mut self, frame: usize, transform: Transform) {
        match self.transform_keys.iter_mut().find(|k| k.frame == frame) {
            Some(k) => k.transform = transform,
            None => {
                self.transform_keys.push(TransformKey {
                    frame,
                    transform,
                    ease: Ease::default(),
                });
                self.transform_keys.sort_by_key(|k| k.frame);
            }
        }
    }

    /// Set the ease on the key at `frame`, if there is one. No-op otherwise —
    /// ease belongs to a key, not to a bare frame.
    pub fn set_transform_key_ease(&mut self, frame: usize, ease: Ease) {
        if let Some(k) = self.transform_keys.iter_mut().find(|k| k.frame == frame) {
            k.ease = ease;
        }
    }

    pub fn delete_transform_key(&mut self, frame: usize) {
        self.transform_keys.retain(|k| k.frame != frame);
    }

    /// Move the transform key on `from` to `to`, or copy it there, as
    /// [`crate::doc::project::Project::move_camera_key`] does the camera's:
    /// its ease comes along, and it takes the place of any key already
    /// there. `false`, with nothing changed, when there is no key on `from`
    /// or it isn't going anywhere.
    pub fn move_transform_key(&mut self, from: usize, to: usize, copy: bool) -> bool {
        if from == to {
            return false;
        }
        let Some(key) = self.transform_keys.iter().find(|k| k.frame == from).copied() else {
            return false;
        };
        self.transform_keys.retain(|k| k.frame != to && (copy || k.frame != from));
        self.transform_keys.push(TransformKey { frame: to, ..key });
        self.transform_keys.sort_by_key(|k| k.frame);
        true
    }

    /// Returns the resolved CellId showing on `frame`, walking back through
    /// holds.
    pub fn resolve(&self, frame: usize) -> Option<CellId> {
        if self.exposures.is_empty() {
            return None;
        }
        let f = frame.min(self.exposures.len() - 1);
        for i in (0..=f).rev() {
            if let Some(id) = self.exposures[i] {
                return Some(id);
            }
        }
        None
    }

    /// True when `frame` carries its own key rather than holding an earlier
    /// one. `resolve` can't answer this — it walks back through holds — so the
    /// auto-key-on-draw path asks here before breaking a hold.
    pub fn is_key(&self, frame: usize) -> bool {
        self.exposures.get(frame).is_some_and(Option::is_some)
    }

    pub fn set_key(&mut self, frame: usize, cell: CellId) {
        if frame < self.exposures.len() {
            self.exposures[frame] = Some(cell);
        }
    }

    pub fn hold(&mut self, frame: usize) {
        if frame < self.exposures.len() {
            self.exposures[frame] = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keyed(a: Transform, b: Transform, ease: Ease) -> Layer {
        let mut l = Layer::new("L", 11);
        l.set_transform_key(0, a);
        l.set_transform_key(10, b);
        l.set_transform_key_ease(0, ease);
        l
    }

    /// The scroll case: two keys, linear ease, even movement in between.
    #[test]
    fn resolve_transform_interpolates_linearly_by_default() {
        let b = Transform {
            tx: 100.0,
            ..Default::default()
        };
        let l = keyed(Transform::default(), b, Ease::Linear);
        assert!((l.resolve_transform(5).tx - 50.0).abs() < 1e-4);
        // Held flat outside the key range.
        assert!((l.resolve_transform(0).tx).abs() < 1e-6);
        assert!((l.resolve_transform(99).tx - 100.0).abs() < 1e-6);
    }

    /// Ease shapes the segment running *out of* the key it sits on.
    #[test]
    fn resolve_transform_applies_ease_of_the_left_key() {
        let b = Transform {
            tx: 100.0,
            ..Default::default()
        };
        let slow_start = keyed(Transform::default(), b, Ease::In).resolve_transform(5);
        let linear = keyed(Transform::default(), b, Ease::Linear).resolve_transform(5);
        let fast_start = keyed(Transform::default(), b, Ease::Out).resolve_transform(5);
        assert!(slow_start.tx < linear.tx, "ease-in should lag at midpoint");
        assert!(fast_start.tx > linear.tx, "ease-out should lead at midpoint");
        // Endpoints are unaffected by easing.
        assert!((keyed(Transform::default(), b, Ease::Both).resolve_transform(10).tx - 100.0).abs() < 1e-4);
    }

    /// Replacing a key keeps the ease already set on it — re-posing a keyframe
    /// shouldn't silently reset its timing.
    #[test]
    fn set_transform_key_preserves_ease() {
        let mut l = Layer::new("L", 4);
        l.set_transform_key(1, Transform::default());
        l.set_transform_key_ease(1, Ease::Both);
        l.set_transform_key(
            1,
            Transform {
                tx: 9.0,
                ..Default::default()
            },
        );
        assert_eq!(l.transform_keys[0].ease, Ease::Both);
        assert_eq!(l.transform_keys[0].transform.tx, 9.0);
    }

    #[test]
    fn is_key_distinguishes_keys_from_holds() {
        let mut l = Layer::new("L", 4);
        l.set_key(0, 7);
        l.set_key(2, 8);
        assert!(l.is_key(0));
        assert!(!l.is_key(1));
        assert!(l.is_key(2));
        // Frame 1 holds cell 7 even though it is not a key.
        assert_eq!(l.resolve(1), Some(7));
        // Out of range is not a key.
        assert!(!l.is_key(99));
    }
}
