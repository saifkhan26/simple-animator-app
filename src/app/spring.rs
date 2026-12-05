//! Spring-loaded tools: hold a tool's key, use the tool, let go, and the tool
//! from before is back. A tap still just switches, and so does a hold that
//! never touches the canvas.
//!
//! Nothing waits to tell a tap from a hold. The tool changes on the key's
//! first key-down, as a tap's always has, and only letting go decides whether
//! it stays: a key let go of mid-stroke, or mid-polygon, waits for the pen to
//! lift or the polygon to close. Losing the window counts as letting go,
//! since the key-up can go to another window.
//!
//! A child of `app` for `prev_pen`, which a held pen slot must leave as it
//! found it.

use super::AppState;
use crate::input::shortcuts::{Action, KeyCombo};
use crate::tools::ActiveTool;

/// A tool key held down since it changed the tool.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Spring {
    /// The binding that changed it.
    combo: KeyCombo,
    /// The tool it changed to; changed again some other way, it is over.
    tool: ActiveTool,
    /// The tool to go back to, and the pen memory as it was then, so a pen
    /// slot held for a moment doesn't become the one the swap key goes to.
    back: ActiveTool,
    last_pen: ActiveTool,
    prev_pen: Option<ActiveTool>,
    /// The tool took a press on the canvas while the key was down.
    used: bool,
    /// The key came up while the tool was still busy.
    released: bool,
}

impl AppState {
    /// A tool key's press: the tool changes now, and if it did, the tool
    /// before it is remembered for when the key comes up. Held over another
    /// held tool key, it goes back to where that one would have.
    pub(crate) fn dispatch_tool_key(&mut self, action: Action) {
        let before = (self.tool, self.last_pen, self.prev_pen);
        self.dispatch(action);
        let Some(combo) = self.shortcuts.get(action) else {
            return;
        };
        if self.tool == before.0 {
            // Its own key again, let go of and pressed mid-stroke: held once
            // more. (Or Fill's key swapping bucket and lasso: no change.)
            if let Some(s) = self.spring.as_mut().filter(|s| s.combo == combo) {
                s.released = false;
            }
            return;
        }
        let (back, last_pen, prev_pen) = match self.spring {
            Some(s) if s.tool == before.0 => (s.back, s.last_pen, s.prev_pen),
            _ => before,
        };
        self.spring = Some(Spring {
            combo,
            tool: self.tool,
            back,
            last_pen,
            prev_pen,
            used: false,
            released: false,
        });
    }

    /// The tool in hand took a press on the canvas.
    pub fn spring_used(&mut self) {
        if let Some(s) = self.spring.as_mut() {
            s.used = true;
        }
    }

    /// Once a frame, after the keys: a tool key let go of after its tool was
    /// used brings back the tool before, once nothing is under way.
    pub(crate) fn spring_tick(&mut self, ctx: &egui::Context) {
        let Some(s) = self.spring else { return };
        let (held, down) = ctx.input(|i| (i.focused && s.combo.still_held(i), i.pointer.any_down()));
        self.spring_step(held, down);
    }

    /// [`AppState::spring_tick`] with the key's state read: `held` while the
    /// key is down, `down` while a pointer button is.
    fn spring_step(&mut self, held: bool, down: bool) {
        let Some(mut s) = self.spring else { return };
        // Changed some other way: the Tools panel, a pen slot's step key.
        if self.tool != s.tool {
            self.spring = None;
            return;
        }
        if held && !s.released {
            return;
        }
        if !s.used {
            // A tap, or a hold that never reached the canvas: it stays.
            self.spring = None;
            return;
        }
        s.released = true;
        let busy = down || self.stroke.is_some() || self.polygon_active() || self.fill_polygon_active();
        if busy {
            self.spring = Some(s);
            return;
        }
        self.spring = None;
        self.set_tool(s.back);
        self.last_pen = s.last_pen;
        self.prev_pen = s.prev_pen;
    }
}

#[cfg(test)]
mod tests {
    use crate::app::AppState;
    use crate::input::shortcuts::{Action, KeyCombo, ShortcutMap};
    use crate::tools::ActiveTool;

    fn state() -> AppState {
        let mut st = AppState::for_test();
        st.shortcuts = ShortcutMap::default();
        st.dispatch(Action::ToolPencil);
        st
    }

    #[test]
    fn a_tap_switches_for_good() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        assert_eq!(st.tool, ActiveTool::Eraser, "on the key-down, nothing waited for");
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::Eraser);
        assert!(st.spring.is_none());
    }

    #[test]
    fn held_and_used_it_goes_back_on_letting_go() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_step(true, false);
        st.spring_used();
        st.spring_step(true, true);
        assert_eq!(st.tool, ActiveTool::Eraser, "still held");
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
        assert!(st.spring.is_none());
    }

    #[test]
    fn held_but_never_used_it_stays() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolLasso);
        st.spring_step(true, false);
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::Lasso);
    }

    #[test]
    fn let_go_mid_stroke_it_waits_for_the_pen_to_lift() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_used();
        st.spring_step(false, true);
        assert_eq!(st.tool, ActiveTool::Eraser, "the pen is still down");
        st.spring_step(false, true);
        assert_eq!(st.tool, ActiveTool::Eraser);
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    #[test]
    fn pressed_again_before_the_pen_lifts_it_is_held_again() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_used();
        st.spring_step(false, true);
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_step(true, false);
        assert_eq!(st.tool, ActiveTool::Eraser);
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    #[test]
    fn another_way_of_changing_tool_ends_it() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_used();
        st.dispatch(Action::ToolFill);
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::Fill);
        assert!(st.spring.is_none());
    }

    #[test]
    fn fills_second_press_is_no_spring() {
        let mut st = state();
        st.dispatch(Action::ToolFill);
        let mode = st.fill_mode;
        st.dispatch_tool_key(Action::ToolFill);
        assert_ne!(st.fill_mode, mode, "swapped bucket and lasso, as before");
        assert!(st.spring.is_none());
    }

    #[test]
    fn a_held_pen_slot_leaves_the_swap_key_alone() {
        let mut st = state();
        assert_eq!(st.add_pen(), Some(2));
        st.shortcuts.set(Action::ToolPen3, KeyCombo::plain(egui::Key::Num5));
        st.dispatch(Action::ToolInk);
        st.dispatch(Action::ToolPencil);
        // Swap goes back to the ink.
        st.dispatch_tool_key(Action::ToolPen3);
        st.spring_used();
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
        st.dispatch(Action::PenSwap);
        assert_eq!(st.tool, ActiveTool::INK, "the held slot 3 didn't take the swap");
    }

    #[test]
    fn a_key_held_over_another_goes_back_to_the_first_tool() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolEraser);
        st.spring_used();
        st.dispatch_tool_key(Action::ToolLasso);
        st.spring_used();
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }

    #[test]
    fn a_polygon_under_way_is_finished_first() {
        let mut st = state();
        st.dispatch_tool_key(Action::ToolLasso);
        st.spring_used();
        // A tap on the lasso starts a polygon.
        st.sel_shape = crate::tools::select_mask::SelShape::Freehand;
        st.select_down((10.0, 10.0), None);
        st.select_up();
        assert!(st.polygon_active());
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::Lasso, "the polygon is still open");
        st.cancel_gesture();
        st.spring_step(false, false);
        assert_eq!(st.tool, ActiveTool::PENCIL);
    }
}
