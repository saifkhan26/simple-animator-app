//! Pick layer: a key arms it, and the next press on the canvas makes the
//! topmost showing layer with ink under the pointer the active one. Tapped or
//! held, the key only arms it; the press ends it, picking or missing, as do
//! Esc and the key again. While it is armed the canvas shows the name of the
//! layer a press would pick.
//!
//! A child of `app` so it can reach `select_layer`.

use super::AppState;

/// How near the pointer, in screen pixels, ink counts as under it: enough to
/// land on a thin line, or on a grainy pencil line between its grains.
const REACH: f32 = 3.0;

/// Alpha a pixel needs, after its layer's opacity, to count as ink: the faint
/// fringe of a soft edge doesn't.
const MIN_INK: f32 = 24.0;

/// Furthest the reach goes in document pixels, however far out the view is.
const MAX_REACH: f32 = 16.0;

impl AppState {
    /// Arm the layer pick, or put it away if it is armed.
    pub fn toggle_layer_pick(&mut self) {
        self.layer_pick = !self.layer_pick;
    }

    /// The press that ends an armed pick, at document point `doc`: the layer
    /// with ink there becomes the active one, its group unfolded so its row
    /// shows. A press on bare paper leaves the active layer as it was.
    /// Returns whether a layer was picked.
    pub fn layer_pick_at(&mut self, doc: (f32, f32)) -> bool {
        self.layer_pick = false;
        let Some(li) = self.layer_under(doc, self.layer_pick_reach()) else {
            return false;
        };
        if let Some(g) = self.project.group_of(li) {
            self.project.layers[g].collapsed = false;
        }
        self.select_layer(li);
        true
    }

    /// What a press at `doc` would pick, named for the tag beside the pointer:
    /// the layer's name, after its group's. `None` over bare paper.
    pub fn layer_pick_label(&self, doc: (f32, f32)) -> Option<String> {
        let li = self.layer_under(doc, self.layer_pick_reach())?;
        let p = &self.project;
        let name = &p.layers[li].name;
        Some(match p.group_of(li) {
            Some(g) => format!("{} / {name}", p.layers[g].name),
            None => name.clone(),
        })
    }

    /// [`REACH`] in document pixels at the current zoom.
    fn layer_pick_reach(&self) -> f32 {
        (REACH / self.view_scale.max(1e-3)).min(MAX_REACH)
    }

    /// The topmost layer on the canvas with ink within `reach` document
    /// pixels of `doc`, on the current frame. Hidden layers, and layers in a
    /// hidden group, are passed over, as are layers at no opacity; a clipped
    /// layer has ink only where its base does too.
    pub fn layer_under(&self, doc: (f32, f32), reach: f32) -> Option<usize> {
        let f = self.project.current_frame;
        let r = reach.max(0.0);
        let n = r.ceil() as i32;
        let mut probes = Vec::with_capacity(((2 * n + 1) * (2 * n + 1)) as usize);
        for dy in -n..=n {
            for dx in -n..=n {
                let (x, y) = (dx as f32, dy as f32);
                if x * x + y * y <= r * r {
                    probes.push((doc.0 + x, doc.1 + y));
                }
            }
        }
        (0..self.project.layers.len()).rev().find(|&li| {
            let opacity = self.shown_opacity(li);
            opacity > 0.0 && probes.iter().any(|&at| self.ink_at(li, f, at, opacity))
        })
    }

    /// Layer `li`'s opacity on the canvas, its group's included. Nothing for
    /// a hidden layer, or for a group's header, which has no ink of its own.
    fn shown_opacity(&self, li: usize) -> f32 {
        let p = &self.project;
        if p.is_group(li) || !p.shows(li) {
            return 0.0;
        }
        let group = p.group_of(li).map_or(1.0, |g| p.layers[g].opacity);
        p.layers[li].opacity * group
    }

    /// Whether layer `li` shows ink at `doc` on frame `f`, drawn at
    /// `opacity`: its own pixel there, and a clipped layer's base's too.
    fn ink_at(&self, li: usize, f: usize, doc: (f32, f32), opacity: f32) -> bool {
        if (self.alpha_at(li, f, doc) as f32) * opacity < MIN_INK {
            return false;
        }
        let p = &self.project;
        let Some(b) = p.clip_base(li) else {
            return true;
        };
        // As `clip::shown` has it: a hidden or reference base shows nothing
        // of what is clipped to it.
        if !p.shows(b) || p.layers[b].reference {
            return false;
        }
        if p.is_group(b) {
            return p
                .children(b)
                .any(|c| p.shows(c) && !p.layers[c].reference && self.alpha_at(c, f, doc) > 0);
        }
        self.alpha_at(b, f, doc) > 0
    }

    /// The alpha of layer `li`'s drawing on frame `f` at document point
    /// `doc`, through the layer's transform. Nothing off its canvas, or on a
    /// frame without a drawing.
    fn alpha_at(&self, li: usize, f: usize, doc: (f32, f32)) -> u8 {
        let p = &self.project;
        let Some(c) = p.layers[li].resolve(f).and_then(|id| p.cell(id)) else {
            return 0;
        };
        let (cw, ch) = (c.width as f32, c.height as f32);
        let t = self.display_transform(li, f);
        let (u, v) = t.doc_to_cell(doc.0, doc.1, cw, ch, p.width as f32, p.height as f32);
        if !(u >= 0.0 && v >= 0.0 && u < cw && v < ch) {
            return 0;
        }
        c.px(u as u32, v as u32)[3]
    }
}

#[cfg(test)]
mod tests {
    use crate::app::AppState;
    use crate::doc::canvas::Canvas;
    use crate::doc::layer::Layer;
    use crate::input::shortcuts::Action;

    /// Layer `li`'s drawing on frame 0 replaced by one inked opaque black
    /// over the square `x0..x1` × `y0..y1`.
    fn ink(st: &mut AppState, li: usize, (x0, y0, x1, y1): (u32, u32, u32, u32)) {
        let (w, h) = (st.project.width, st.project.height);
        let mut c = Canvas::new(w, h);
        for y in y0..y1 {
            for x in x0..x1 {
                let i = ((y * w + x) * 4) as usize;
                c.pixels_mut()[i..i + 4].copy_from_slice(&[0, 0, 0, 255]);
            }
        }
        let id = st.project.cells.len();
        st.project.cells.push(c.into());
        st.project.layers[li].set_key(0, id);
    }

    /// Three layers, bottom up: "paper fill" inked all over the left half,
    /// "lines" over a square in the middle, and an empty "top".
    fn three() -> AppState {
        let mut st = AppState::for_test();
        let frames = st.project.frame_count;
        st.project.layers.truncate(1);
        st.project.layers[0].name = "paper fill".into();
        st.project.layers.push(Layer::new("lines", frames));
        st.project.layers.push(Layer::new("top", frames));
        st.project.current_frame = 0;
        st.project.current_layer = 2;
        st.view_scale = 1.0;
        let (w, h) = (st.project.width, st.project.height);
        ink(&mut st, 0, (0, 0, w / 2, h));
        ink(&mut st, 1, (w / 2 - 10, h / 2 - 10, w / 2 + 10, h / 2 + 10));
        st
    }

    fn mid(st: &AppState) -> (f32, f32) {
        (st.project.width as f32 / 2.0, st.project.height as f32 / 2.0)
    }

    #[test]
    fn the_topmost_layer_with_ink_is_picked() {
        let mut st = three();
        st.dispatch(Action::PickLayer);
        assert!(st.layer_pick);
        assert!(st.layer_pick_at(mid(&st)));
        assert_eq!(st.project.current_layer, 1, "lines sit over the fill");
        assert!(!st.layer_pick, "one press ends it");
        st.layer_pick = true;
        assert!(st.layer_pick_at((5.0, 5.0)));
        assert_eq!(st.project.current_layer, 0, "only the fill has ink there");
    }

    #[test]
    fn a_press_on_bare_paper_keeps_the_layer_and_ends_the_pick() {
        let mut st = three();
        st.layer_pick = true;
        let far = (st.project.width as f32 - 5.0, 5.0);
        assert!(!st.layer_pick_at(far));
        assert_eq!(st.project.current_layer, 2);
        assert!(!st.layer_pick);
    }

    #[test]
    fn the_key_again_puts_it_away() {
        let mut st = three();
        st.dispatch(Action::PickLayer);
        st.dispatch(Action::PickLayer);
        assert!(!st.layer_pick);
    }

    #[test]
    fn hidden_and_clear_layers_are_passed_over() {
        let mut st = three();
        // On the square, over the fill.
        let at = (mid(&st).0 - 5.0, mid(&st).1);
        st.project.layers[1].visible = false;
        assert_eq!(st.layer_under(at, 0.0), Some(0));
        st.project.layers[1].visible = true;
        st.project.layers[1].opacity = 0.0;
        assert_eq!(st.layer_under(at, 0.0), Some(0));
    }

    #[test]
    fn a_soft_fringe_is_not_ink() {
        let mut st = three();
        let (w, h) = (st.project.width, st.project.height);
        let mut c = Canvas::new(w, h);
        let i = (((h / 2) * w + w - 20) * 4) as usize;
        c.pixels_mut()[i..i + 4].copy_from_slice(&[0, 0, 0, 10]);
        let id = st.project.cells.len();
        st.project.cells.push(c.into());
        st.project.layers[2].set_key(0, id);
        assert_eq!(st.layer_under((w as f32 - 19.5, h as f32 / 2.0 + 0.5), 0.0), None);
    }

    #[test]
    fn the_reach_finds_a_line_just_beside_the_pointer() {
        let st = three();
        let (x, y) = mid(&st);
        let beside = (x + 12.0, y);
        assert_eq!(st.layer_under(beside, 0.0), None, "right of the fill, off the square");
        assert_eq!(st.layer_under(beside, 3.0), Some(1));
    }

    #[test]
    fn a_moved_layer_is_hit_where_it_shows() {
        let mut st = three();
        st.project.layers[1].transform.tx = 100.0;
        st.project.current_layer = 0;
        let (x, y) = mid(&st);
        assert_eq!(st.layer_under((x + 100.0, y), 0.0), Some(1));
        assert_eq!(st.layer_under((x + 1.0, y), 0.0), None, "it left the middle");
    }

    #[test]
    fn a_clipped_layer_has_ink_only_over_its_base() {
        let mut st = three();
        let (w, h) = (st.project.width, st.project.height);
        // "top" painted all over, clipped to "lines".
        ink(&mut st, 2, (0, 0, w, h));
        st.project.layers[2].clip = true;
        assert_eq!(st.layer_under(mid(&st), 0.0), Some(2), "over the square");
        assert_eq!(st.layer_under((5.0, 5.0), 0.0), Some(0), "cut away off it");
    }

    #[test]
    fn a_layer_in_a_folded_group_is_picked_and_shown() {
        let mut st = three();
        st.project.current_layer = 1;
        st.selected_layers.insert(st.project.layers[1].uid);
        st.group_selected_layers();
        let g = (0..st.project.layers.len()).find(|&i| st.project.is_group(i)).unwrap();
        let lines = st.project.layers.iter().position(|l| l.name == "lines").unwrap();
        st.project.layers[g].collapsed = true;
        st.project.current_layer = 0;
        assert_eq!(st.layer_pick_label(mid(&st)).as_deref(), Some(&*format!("{} / lines", st.project.layers[g].name)));
        st.layer_pick = true;
        assert!(st.layer_pick_at(mid(&st)));
        assert_eq!(st.project.current_layer, lines);
        assert!(!st.project.layers[g].collapsed, "unfolded so the row shows");
        // A hidden group hides it.
        st.project.layers[g].visible = false;
        assert_eq!(st.layer_under((mid(&st).0 - 5.0, mid(&st).1), 0.0), Some(0));
    }
}
