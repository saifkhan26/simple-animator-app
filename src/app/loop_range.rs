//! The loop range: the frames playback goes round, set by keys at the
//! playhead, by the menu on the Timeline's ruler, or from the drawings
//! picked there. The export dialog offers it as a range too.
//!
//! It is saved with the project but is no undo step of its own: undo leaves
//! a range set since alone (see `undo::TimelineState`). Frame edits keep it
//! on its drawings ([`crate::doc::project::Project::set_loop`]).
//!
//! A child of `app` so it can reach `AppState`'s private state.

use std::time::Instant;

use super::AppState;

impl AppState {
    /// Start the loop on `frame`. A range that ended before it runs on to the
    /// last frame instead.
    pub fn loop_from(&mut self, frame: usize) {
        let end = if self.project.loop_end > frame { self.project.loop_end } else { self.project.frame_count };
        self.loop_frames(frame, end);
    }

    /// End the loop on `frame`, playing it. A range that started after it
    /// starts from the first frame instead.
    pub fn loop_to(&mut self, frame: usize) {
        let start = if self.project.loop_start <= frame { self.project.loop_start } else { 0 };
        self.loop_frames(start, frame + 1);
    }

    /// Loop the drawings picked in the Timeline, from the first one's key to
    /// the end of the last one's hold. The same range again, or nothing
    /// picked, goes back to the whole timeline.
    pub fn loop_picked(&mut self) {
        let Some((start, end)) = self.picked_frames() else {
            if self.project.whole_loop() {
                let hint = "Pick drawings in the Timeline to loop them".to_string();
                self.save_toast = Some((hint, Instant::now() + Self::TOAST_TTL));
            }
            self.loop_whole();
            return;
        };
        if !self.project.whole_loop() && (self.project.loop_start, self.project.loop_end) == (start, end) {
            self.loop_whole();
        } else {
            self.loop_frames(start, end);
        }
    }

    /// Back to looping the whole timeline.
    pub fn loop_whole(&mut self) {
        self.project.set_loop(0, self.project.frame_count);
    }

    /// The frames from the first picked drawing's key to the end of the last
    /// one's hold, the end not included. `None` with none picked.
    fn picked_frames(&self) -> Option<(usize, usize)> {
        let fc = self.project.frame_count;
        self.track_selection()
            .iter()
            .filter_map(|&(l, f)| self.project.block_at(l, f))
            .map(|b| b.span(fc))
            .fold(None, |r: Option<(usize, usize)>, s| {
                Some(r.map_or((s.start, s.end), |(a, b)| (a.min(s.start), b.max(s.end))))
            })
    }

    /// Set the range, with Loop switched on: a range nothing goes round
    /// would look like a button that did nothing.
    fn loop_frames(&mut self, start: usize, end: usize) {
        self.project.set_loop(start, end);
        self.loop_timeline = true;
    }

    /// Put the playhead on the loop's first frame when it is outside the
    /// range, for playback to start from.
    pub(super) fn enter_loop(&mut self) {
        let p = &mut self.project;
        if !(p.loop_start..p.loop_end).contains(&p.current_frame) {
            p.goto(p.loop_start);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::shortcuts::Action;

    /// Twelve frames, drawings on 0, 4 and 8.
    fn scene() -> AppState {
        let mut st = AppState::for_test();
        st.project.ensure_frame_count(12);
        for f in [0, 4, 8] {
            let id = st.project.alloc_cell_for(0);
            st.project.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            st.project.layers[0].set_key(f, id);
        }
        st
    }

    fn range(st: &AppState) -> (usize, usize) {
        (st.project.loop_start, st.project.loop_end)
    }

    #[test]
    fn the_keys_set_the_ends_at_the_playhead() {
        let mut st = scene();
        st.loop_timeline = false;
        st.project.goto(3);
        st.dispatch(Action::LoopStartHere);
        assert_eq!(range(&st), (3, 12));
        assert!(st.loop_timeline, "a range is there to go round");
        st.project.goto(6);
        st.dispatch(Action::LoopEndHere);
        assert_eq!(range(&st), (3, 7), "its last frame plays");

        // An end put before the start, or a start after the end, drops the
        // other rather than leave a range with nothing in it.
        st.project.goto(1);
        st.dispatch(Action::LoopEndHere);
        assert_eq!(range(&st), (0, 2));
        st.project.goto(9);
        st.dispatch(Action::LoopStartHere);
        assert_eq!(range(&st), (9, 12));
        st.dispatch(Action::LoopWhole);
        assert_eq!(range(&st), (0, 12));
        assert!(!st.history.can_undo(), "none of it is an undo step");
    }

    /// Pressed twice, Loop picked puts the whole timeline back.
    #[test]
    fn loop_picked_covers_the_picked_drawings_and_again_lets_go() {
        let mut st = scene();
        st.track_sel = [(0, 0), (0, 4)].into_iter().collect();
        st.dispatch(Action::LoopPicked);
        assert_eq!(range(&st), (0, 8), "to the end of the second one's hold");
        st.track_sel = [(0, 4)].into_iter().collect();
        st.dispatch(Action::LoopPicked);
        assert_eq!(range(&st), (4, 8));
        st.dispatch(Action::LoopPicked);
        assert_eq!(range(&st), (0, 12), "the same again: the whole timeline");

        st.track_sel = [(0, 8)].into_iter().collect();
        st.dispatch(Action::LoopPicked);
        assert_eq!(range(&st), (8, 12), "the last drawing holds to the end");
        st.track_sel.clear();
        st.dispatch(Action::LoopPicked);
        assert_eq!(range(&st), (0, 12), "nothing picked: the whole timeline");
        assert!(st.save_toast.is_none());
        st.dispatch(Action::LoopPicked);
        assert!(st.save_toast.is_some(), "already whole, so it says what to do");
    }

    /// Playback from outside the range starts on its first frame, and
    /// stopping still goes back to where Play was pressed.
    #[test]
    fn playing_from_outside_the_range_starts_at_its_first_frame() {
        for looping in [true, false] {
            let mut st = scene();
            st.project.set_loop(4, 7);
            st.loop_timeline = looping;
            st.project.goto(10);
            st.play_pause(Some(0.0));
            assert_eq!(st.project.current_frame, 4);
            assert!(st.playback.playing);
            st.play_pause(Some(0.0));
            assert_eq!(st.project.current_frame, 10);
        }
    }
}
