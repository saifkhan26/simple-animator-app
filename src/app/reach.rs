//! Which drawings one edit lands on. A warp, a moved selection, a flip and
//! Symmetrize all work on the drawing on show on each layer picked in the
//! Layers panel; the reach widens that to the drawings picked in the
//! Timeline as well, or to every drawing on those layers.
//!
//! Session-only, and it starts at the drawing on show: it can't quietly
//! spread an edit next week.
//!
//! A child of `app` for the same reason as `select`: it works on
//! `AppState`'s private state directly.

use super::AppState;
use crate::doc::layer::CellId;
use crate::tools::lasso::Mask;
use crate::tools::selection::Placement;

/// How far an edit reaches past the drawing on show.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reach {
    /// The drawing on this frame, on each layer picked.
    #[default]
    This,
    /// And the drawings picked in the Timeline, whatever layer they are on.
    Picked,
    /// Every drawing on each layer picked.
    All,
}

/// A drawing an edit lands on, with its layer and a frame it shows on, which
/// say where it sits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub cell: CellId,
    pub li: usize,
    pub f: usize,
}

/// What an edit in hand will widen to when it lands. Read while it is under
/// way: what ends it is often a click on another layer, or another drawing in
/// the Timeline, and by then the picks are no longer the ones it was made for.
#[derive(Clone, Debug, Default)]
pub(super) struct Held {
    layers: Vec<usize>,
    picks: Vec<(usize, usize)>,
}

/// How much an edit would change now, for the line under the choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReachCount {
    pub drawings: usize,
    pub layers: usize,
    /// Drawings picked in the Timeline.
    pub picked: usize,
    /// Picked drawings also used on frames that weren't: those change too.
    pub reused: usize,
}

/// `targets` with each drawing once, where it first came up.
fn once(targets: impl IntoIterator<Item = Target>, seen: impl IntoIterator<Item = CellId>) -> Vec<Target> {
    let mut seen: std::collections::HashSet<CellId> = seen.into_iter().collect();
    targets.into_iter().filter(|t| seen.insert(t.cell)).collect()
}

impl AppState {
    fn reach_now(&self) -> Held {
        Held {
            layers: self.sel_layers(),
            picks: self.track_selection(),
        }
    }

    /// Note what the edit in hand reaches, while it still is in hand.
    pub(super) fn hold_reach(&mut self) {
        self.reach_held = self.reach_now();
    }

    /// The drawings `held` adds to the ones on show. Gaps are left out: there
    /// is nothing in them to change.
    fn reach_adds(&self, held: &Held) -> Vec<Target> {
        let p = &self.project;
        let mut out: Vec<Target> = match self.reach {
            Reach::This => Vec::new(),
            Reach::Picked => held
                .picks
                .iter()
                .filter(|&&(li, _)| p.paintable(li) && p.shows(li))
                .filter_map(|&(li, f)| {
                    let cell = p.layers[li].exposures.get(f).copied().flatten()?;
                    Some(Target { cell, li, f })
                })
                .collect(),
            Reach::All => held
                .layers
                .iter()
                .flat_map(|&li| self.layer_drawings(li).into_iter().map(move |(cell, f)| Target { cell, li, f }))
                .collect(),
        };
        out.retain(|t| !self.known_gap(t.cell));
        out
    }

    /// Every drawing an edit made now lands on, each once: the one on this
    /// frame on each layer it works on, then those the reach adds.
    pub fn reach_targets(&self) -> Vec<Target> {
        let f = self.project.current_frame;
        let here = self
            .lift_layers()
            .into_iter()
            .filter_map(|li| Some(Target { cell: self.project.layers[li].resolve(f)?, li, f }));
        once(here.chain(self.reach_adds(&self.reach_now())), [])
    }

    /// The drawings the edit in hand still has to land on, `live` being the
    /// ones it already shows on.
    pub(super) fn reach_rest(&self, live: &[CellId]) -> Vec<Target> {
        once(self.reach_adds(&self.reach_held), live.iter().copied())
    }

    pub fn reach_count(&self) -> ReachCount {
        let targets = self.reach_targets();
        let layers: std::collections::HashSet<usize> = targets.iter().map(|t| t.li).collect();
        let mut n = ReachCount {
            drawings: targets.len(),
            layers: layers.len(),
            ..ReachCount::default()
        };
        if self.reach != Reach::Picked {
            return n;
        }
        let picks: std::collections::HashSet<(usize, usize)> = self.track_selection().into_iter().collect();
        n.picked = picks.len();
        n.reused = targets
            .iter()
            .filter(|t| picks.contains(&(t.li, t.f)))
            .filter(|t| {
                let keys = self.project.layers[t.li].exposures.iter().enumerate();
                keys.filter(|(_, e)| **e == Some(t.cell)).any(|(f, _)| !picks.contains(&(t.li, f)))
            })
            .count();
        n
    }

    /// Where target `t`'s drawing sits in the document.
    pub(super) fn target_placement(&self, t: &Target) -> Option<Placement> {
        let c = self.project.cell(t.cell)?;
        Some(Placement {
            xf: self.display_transform(t.li, t.f),
            cw: c.width,
            ch: c.height,
            pw: self.project.width as f32,
            ph: self.project.height as f32,
        })
    }

    /// The selection as a drawing placed `at` sees it; `None` with nothing,
    /// or everything, selected.
    pub(super) fn clip_at(&self, at: &Placement) -> Option<Mask> {
        let m = self.sel_mask.as_ref().filter(|m| !m.is_all())?;
        Some(m.to_cell(&at.xf, at.cw, at.ch, at.pw, at.ph))
    }

    // --- The Timeline's picks ---

    /// A press on the canvas hands the keyboard back to it: Delete stops
    /// meaning "delete the drawings picked in the Timeline". The picks go
    /// with it, unless edits are set to reach them: then they stay, lit, and
    /// only Delete is let go of.
    pub fn canvas_pressed(&mut self) {
        if self.reach == Reach::Picked && !self.track_sel.is_empty() {
            self.canvas_has_keys = true;
        } else {
            self.track_sel.clear();
        }
    }

    /// Whether Delete is the Timeline's: something is picked there, and the
    /// canvas hasn't been touched since.
    pub(super) fn tracks_have_keys(&self) -> bool {
        !self.canvas_has_keys && !self.track_selection().is_empty()
    }

    /// The picks, with the drawing each is, to put back after an edit that
    /// clears them. Only while edits reach them; nothing otherwise.
    pub(super) fn picks_aside(&self) -> Vec<(usize, usize, CellId)> {
        if self.reach != Reach::Picked {
            return Vec::new();
        }
        let cell = |l: usize, f: usize| self.project.layers.get(l)?.exposures.get(f).copied().flatten();
        self.track_sel.iter().filter_map(|&(l, f)| Some((l, f, cell(l, f)?))).collect()
    }

    /// Pick again what [`AppState::picks_aside`] kept, where the same drawing
    /// is still keyed. Delete stays the canvas's.
    pub(super) fn pick_again(&mut self, was: Vec<(usize, usize, CellId)>) {
        let p = &self.project;
        let same = |&(l, f, id): &(usize, usize, CellId)| {
            p.layers.get(l).and_then(|y| y.exposures.get(f).copied().flatten()) == Some(id)
        };
        let keep: Vec<(usize, usize)> = was.iter().filter(|w| same(w)).map(|&(l, f, _)| (l, f)).collect();
        if !keep.is_empty() {
            self.track_sel.extend(keep);
            self.canvas_has_keys = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RED: [u8; 4] = [200, 0, 0, 255];

    /// Four drawings on frames 0-3 of one layer, a dot in each; the playhead
    /// on frame 0.
    fn four() -> AppState {
        let mut st = AppState::for_test();
        st.project.ensure_active_cell();
        for _ in 0..3 {
            st.structural_edit(false, |p| {
                p.add_frame();
                p.insert_blank_key_here();
            });
        }
        for f in 0..4 {
            let id = st.project.layers[0].resolve(f).unwrap();
            st.project.cell_mut(id).unwrap().pixels_mut()[..4].copy_from_slice(&RED);
        }
        st.project.goto(0);
        st
    }

    fn frames(st: &AppState) -> Vec<usize> {
        st.reach_targets().iter().map(|t| t.f).collect()
    }

    #[test]
    fn the_reach_says_which_drawings_and_how_many() {
        let mut st = four();
        assert_eq!(frames(&st), [0]);
        st.reach = Reach::All;
        assert_eq!(frames(&st), [0, 1, 2, 3]);
        st.reach = Reach::Picked;
        assert_eq!(frames(&st), [0], "nothing picked yet");
        assert_eq!(st.reach_count().picked, 0);
        st.track_sel = [(0, 0), (0, 2)].into_iter().collect();
        assert_eq!(frames(&st), [0, 2]);
        let n = st.reach_count();
        assert_eq!((n.drawings, n.layers, n.picked, n.reused), (2, 1, 2, 0));
    }

    #[test]
    fn a_picked_drawing_used_elsewhere_is_told_of_once() {
        let mut st = four();
        let second = st.project.layers[0].exposures[1];
        st.project.layers[0].exposures[3] = second;
        st.reach = Reach::Picked;
        st.track_sel = [(0, 1)].into_iter().collect();
        let n = st.reach_count();
        assert_eq!((n.drawings, n.reused), (2, 1), "frame 3 shows it too");
        st.track_sel = [(0, 1), (0, 3)].into_iter().collect();
        let n = st.reach_count();
        assert_eq!((n.drawings, n.reused), (2, 0), "both its frames picked, and one drawing");
    }

    #[test]
    fn locked_and_hidden_layers_are_not_reached() {
        let mut st = four();
        st.project.add_layer();
        st.project.ensure_active_cell();
        st.reach = Reach::Picked;
        st.track_sel = [(0, 1), (0, 2)].into_iter().collect();
        assert_eq!(st.reach_targets().len(), 3, "any layer's picks, and this drawing");
        st.project.layers[0].locked = true;
        assert_eq!(st.reach_targets().len(), 1);
        st.project.layers[0].locked = false;
        st.project.layers[0].visible = false;
        assert_eq!(st.reach_targets().len(), 1);
    }

    #[test]
    fn a_canvas_press_keeps_the_picks_only_when_edits_reach_them() {
        let mut st = four();
        let picks = [(0, 1), (0, 2)].into_iter().collect();
        st.track_sel = picks;
        assert!(st.tracks_have_keys());
        st.canvas_pressed();
        assert!(st.track_sel.is_empty());

        st.reach = Reach::Picked;
        st.track_sel = [(0, 1), (0, 2)].into_iter().collect();
        st.canvas_pressed();
        assert_eq!(st.track_sel.len(), 2, "still picked");
        assert!(!st.tracks_have_keys(), "but Delete is the canvas's");
    }

    #[test]
    fn undo_keeps_the_picks_an_edit_reaches() {
        let mut st = four();
        st.reach = Reach::Picked;
        st.track_sel = [(0, 1), (0, 2)].into_iter().collect();
        st.orient_art(crate::doc::orient::Orient::FLIP_H);
        assert_eq!(st.track_sel.len(), 2, "kept over the flip");
        st.undo();
        assert_eq!(st.track_sel.len(), 2, "and over its undo");
        assert!(!st.tracks_have_keys());
        // An undo that takes a picked drawing away takes the pick with it.
        st.undo();
        assert!(st.track_sel.iter().all(|&(_, f)| st.project.layers[0].is_key(f)));
    }
}
