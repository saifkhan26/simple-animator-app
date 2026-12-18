//! The HSL colour wheel: a disc (hue around, saturation out from the centre)
//! beside a lightness bar. Two uses: the Brush panel's wheel with its harmony
//! set, and the compact picker behind every other colour button in the app.

use egui::epaint::Mesh;
use egui::{pos2, vec2, Color32, Frame, Id, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, Vec2};

use crate::app::{AppState, PanelId};
use crate::color::{color_format, fmt_rgb, parse_color, wrap_hue, ColorFormat, Harmony, Hsl, BASE, POINTS};
use crate::ui::theme;

/// Mesh resolution of the disc. Vertex colours are interpolated across each
/// cell, so this is fine enough that the steps don't show.
pub(crate) const SEGMENTS: usize = 72;
pub(crate) const RINGS: usize = 8;
/// Width of the lightness bar.
pub const BAR_W: f32 = 16.0;
/// Room to the right of the lightness bar for its ticks' labels.
pub const LANE_W: f32 = 13.0;
/// How far apart, at the least, the labels' centres sit in that lane.
const LABEL_H: f32 = 12.0;
/// The + that adds the set to the pinned swatches, at the end of its row.
const SET_ADD_W: f32 = 22.0;
/// The reset beside the +.
const SET_RESET_W: f32 = 18.0;

/// The disc at its largest when nothing says how tall it may be: what the
/// Brush panel's 200-point opening width leaves for it.
const DISC_MAX: f32 = 159.0;
/// The disc at its smallest.
pub const DISC_MIN: f32 = 100.0;
/// How near a dot or tick a press has to land to grab it.
const GRAB_R: f32 = 10.0;
/// Disc size in the compact picker.
const POPUP_DISC: f32 = 168.0;

/// What each point of a harmony set is called on the disc and its swatch:
/// numbers, and a star for the base.
const POINT_LABELS: [&str; POINTS] = ["1", "2", egui_phosphor::regular::STAR, "4", "5"];

/// Point `i` in a tooltip.
fn point_name(i: usize) -> String {
    if i == BASE {
        "The base".to_owned()
    } else {
        format!("Colour {}", POINT_LABELS[i])
    }
}

/// A dot on the disc: one member of a harmony set.
#[derive(Clone, Copy)]
pub struct Marker {
    pub index: usize,
    pub hsl: Hsl,
    pub active: bool,
    /// Drawn on the dot, which is larger for it; empty for none.
    pub label: &'static str,
}

/// A press or drag on the disc: the dot it grabbed (`None` for bare disc)
/// and where that dot should now sit.
pub struct DiscDrag {
    pub index: Option<usize>,
    pub h: f32,
    pub s: f32,
    /// The pointer has moved since the press: a dot only pressed stays where
    /// it is.
    pub moved: bool,
}

/// What a press grabbed, held for the rest of the drag. The offset is from
/// the pointer to the grabbed dot's centre, so taking hold of a dot a few
/// pixels off-centre doesn't make it jump.
#[derive(Clone, Copy)]
struct Grab {
    index: Option<usize>,
    offset: Vec2,
}

/// Where `(h, s)` sits on a disc at `center` with radius `r`. Hue 0 (red) is
/// at the top and runs clockwise.
fn disc_pos(center: Pos2, r: f32, h: f32, s: f32) -> Pos2 {
    let a = h.to_radians();
    center + vec2(a.sin(), -a.cos()) * (r * s)
}

/// The `(h, s)` under `p`; past the rim reads as the rim.
fn disc_hs(center: Pos2, r: f32, p: Pos2) -> (f32, f32) {
    let d = p - center;
    let s = (d.length() / r).min(1.0);
    let h = wrap_hue(d.x.atan2(-d.y).to_degrees());
    (h, s)
}

/// Black or white, whichever reads against `c`.
fn contrast(c: Hsl) -> Color32 {
    if c.l > 0.55 {
        Color32::BLACK
    } else {
        Color32::WHITE
    }
}

/// Paint the hue/saturation disc at lightness `l` with `markers` on it, and
/// report a press or drag. A press within reach of a dot grabs that dot,
/// preferring the active one when they overlap; anywhere else is bare disc.
pub fn disc(ui: &mut Ui, diameter: f32, l: f32, markers: &[Marker]) -> Option<DiscDrag> {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(diameter), Sense::click_and_drag());
    let center = rect.center();
    let r = diameter / 2.0 - 1.0;

    if ui.is_rect_visible(rect) {
        let mut mesh = Mesh::default();
        mesh.colored_vertex(center, Hsl { h: 0.0, s: 0.0, l }.to_color32());
        for ring in 1..=RINGS {
            let s = ring as f32 / RINGS as f32;
            for seg in 0..SEGMENTS {
                let h = seg as f32 * 360.0 / SEGMENTS as f32;
                mesh.colored_vertex(disc_pos(center, r, h, s), Hsl { h, s, l }.to_color32());
            }
        }
        let at = |ring: usize, seg: usize| (1 + (ring - 1) * SEGMENTS + seg % SEGMENTS) as u32;
        for seg in 0..SEGMENTS {
            mesh.add_triangle(0, at(1, seg), at(1, seg + 1));
            for ring in 1..RINGS {
                let (a, b) = (at(ring, seg), at(ring, seg + 1));
                let (c, d) = (at(ring + 1, seg), at(ring + 1, seg + 1));
                mesh.add_triangle(a, b, c);
                mesh.add_triangle(b, d, c);
            }
        }
        let painter = ui.painter_at(rect.expand(GRAB_R));
        painter.add(Shape::mesh(mesh));
        painter.circle_stroke(center, r, Stroke::new(1.0, theme::stroke_thin()));

        // The dot being dragged shows the line it moves along, out to the
        // rim: a point at the centre has no spoke to show it.
        let held = ui.data(|d| d.get_temp::<Grab>(resp.id.with("grab"))).and_then(|g| g.index);
        if let Some(m) = markers.iter().find(|m| Some(m.index) == held).filter(|_| markers.len() > 1) {
            let rim = disc_pos(center, r, m.hsl.h, 1.0);
            painter.line_segment([center, rim], Stroke::new(1.0, theme::white_alpha(45)));
        }
        // Spokes first, so the dots sit on top of every line.
        if markers.len() > 1 {
            for m in markers {
                let p = disc_pos(center, r, m.hsl.h, m.hsl.s);
                painter.line_segment([center, p], Stroke::new(1.0, theme::white_alpha(90)));
            }
        }
        let order: Vec<&Marker> = markers.iter().filter(|m| !m.active).chain(markers.iter().filter(|m| m.active)).collect();
        let at: Vec<Pos2> = order.iter().map(|m| disc_pos(center, r, m.hsl.h, m.hsl.s)).collect();
        for (k, m) in order.iter().enumerate() {
            let p = at[k];
            // A dot under one drawn after it keeps its label to itself: the
            // two would print over each other.
            let covered = at[k + 1..].iter().any(|q| q.distance(p) < 8.0);
            let rad = match (m.label.is_empty(), m.active) {
                (true, true) => 7.0,
                (true, false) => 5.0,
                (false, true) => 9.0,
                (false, false) => 8.0,
            };
            painter.circle_filled(p, rad, m.hsl.to_color32());
            painter.circle_stroke(p, rad, Stroke::new(1.5, contrast(m.hsl)));
            if !m.label.is_empty() && !covered {
                let font = egui::FontId::proportional(9.5);
                painter.text(p, egui::Align2::CENTER_CENTER, m.label, font, contrast(m.hsl));
            }
            if m.active {
                painter.circle_stroke(p, rad + 2.0, Stroke::new(1.5, theme::accent()));
            }
        }
    }

    let grab_id = resp.id.with("grab");
    if !resp.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<Grab>(grab_id));
        return None;
    }
    let p = resp.interact_pointer_pos()?;
    let grab = ui.data(|d| d.get_temp::<Grab>(grab_id)).unwrap_or_else(|| {
        let hit = markers
            .iter()
            .map(|m| {
                let at = disc_pos(center, r, m.hsl.h, m.hsl.s);
                // A hair of bias, so stacked dots hand over the active one.
                let bias = if m.active { 0.5 } else { 0.0 };
                (m.index, at, p.distance(at) - bias)
            })
            .filter(|(_, _, d)| *d <= GRAB_R)
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let g = match hit {
            Some((i, at, _)) => Grab { index: Some(i), offset: at - p },
            None => Grab { index: None, offset: Vec2::ZERO },
        };
        ui.data_mut(|d| d.insert_temp(grab_id, g));
        g
    });
    let (h, s) = disc_hs(center, r, p + grab.offset);
    Some(DiscDrag { index: grab.index, h, s, moved: resp.dragged() })
}

/// A tick on the lightness bar: one member's lightness.
#[derive(Clone, Copy)]
pub struct Tick {
    pub index: usize,
    pub l: f32,
    pub active: bool,
    /// Written in a lane beside the bar; empty for none, and with none the
    /// bar has no lane.
    pub label: &'static str,
}

/// Where labels wanting to sit at heights `want` go so that no two are
/// closer than `gap`, each as near its own height as the others let it,
/// between `lo` and `hi` while there is room. Ties go in the order given.
fn spread(want: &[f32], gap: f32, lo: f32, hi: f32) -> Vec<f32> {
    let n = want.len();
    let mut order: Vec<usize> = (0..n).collect();
    order.sort_by(|&a, &b| want[a].total_cmp(&want[b]).then(a.cmp(&b)));
    let mut y: Vec<f32> = order.iter().map(|&i| want[i].clamp(lo, hi)).collect();
    // Down from the top, then back up from the bottom, then down again
    // from the top so the first one stays on the bar even with no room.
    for k in 1..n {
        y[k] = y[k].max(y[k - 1] + gap);
    }
    for k in (0..n).rev() {
        let cap = if k + 1 < n { y[k + 1] - gap } else { hi };
        y[k] = y[k].min(cap);
    }
    for k in 0..n {
        let floor = if k > 0 { y[k - 1] + gap } else { lo };
        y[k] = y[k].max(floor);
    }
    let mut out = vec![0.0; n];
    for (k, &i) in order.iter().enumerate() {
        out[i] = y[k];
    }
    out
}

/// A vertical lightness bar for hue `h`, saturation `s` — white at the top,
/// black at the bottom — with `ticks` on it. A press takes the nearest
/// tick (the active one when stacked) and drags it; one beyond reach of
/// every tick jumps the active one (else the nearest) to the pointer.
/// Returns the tick's index and its new lightness.
///
/// Labelled ticks get a lane to the right with each label level with its
/// tick, or pushed clear of the others with a line back to it; a press on
/// a label takes its tick, however many share its height.
pub fn l_bar(ui: &mut Ui, height: f32, h: f32, s: f32, ticks: &[Tick]) -> Option<(usize, f32)> {
    let lane = if ticks.iter().any(|t| !t.label.is_empty()) { LANE_W } else { 0.0 };
    let (whole, resp) = ui.allocate_exact_size(vec2(BAR_W + lane, height), Sense::click_and_drag());
    let rect = Rect::from_min_size(whole.min, vec2(BAR_W, height));
    let y_of = |l: f32| rect.bottom() - l * rect.height();
    // Where each label goes: (tick, its label's centre).
    let labels: Vec<(&Tick, Pos2)> = if lane > 0.0 {
        let want: Vec<f32> = ticks.iter().map(|t| y_of(t.l)).collect();
        let half = LABEL_H / 2.0;
        let ys = spread(&want, LABEL_H, rect.top() + half, rect.bottom() - half);
        let x = rect.right() + lane / 2.0 + 1.0;
        ticks.iter().zip(ys).map(|(t, y)| (t, pos2(x, y))).collect()
    } else {
        Vec::new()
    };
    let label_at = |p: Pos2| {
        labels
            .iter()
            .filter(|(_, at)| p.x > rect.right() && (p.y - at.y).abs() <= LABEL_H / 2.0)
            .min_by(|a, b| (p.y - a.1.y).abs().total_cmp(&(p.y - b.1.y).abs()))
            .map(|(t, _)| *t)
    };

    if ui.is_rect_visible(rect) {
        const STEPS: usize = 24;
        let mut mesh = Mesh::default();
        for i in 0..=STEPS {
            let l = i as f32 / STEPS as f32;
            let c = Hsl { h, s, l }.to_color32();
            mesh.colored_vertex(pos2(rect.left(), y_of(l)), c);
            mesh.colored_vertex(pos2(rect.right(), y_of(l)), c);
            if i > 0 {
                let k = (2 * i) as u32;
                mesh.add_triangle(k - 2, k - 1, k);
                mesh.add_triangle(k - 1, k + 1, k);
            }
        }
        let painter = ui.painter_at(whole.expand(4.0));
        painter.add(Shape::mesh(mesh));
        painter.rect_stroke(rect, 0.0, Stroke::new(1.0, theme::stroke_thin()));
        for &(t, at) in &labels {
            let y = y_of(t.l);
            if (at.y - y).abs() > 0.5 {
                let line = [pos2(rect.right() + 1.0, y), pos2(at.x - 4.0, at.y)];
                painter.line_segment(line, Stroke::new(1.0, theme::text_muted().gamma_multiply(0.6)));
            }
            let color = if t.active { theme::accent() } else { theme::text_muted() };
            painter.text(at, egui::Align2::CENTER_CENTER, t.label, egui::FontId::proportional(9.5), color);
        }
        for t in ticks.iter().filter(|t| !t.active).chain(ticks.iter().filter(|t| t.active)) {
            let y = y_of(t.l);
            let line = [pos2(rect.left() - 3.0, y), pos2(rect.right() + 3.0, y)];
            let edge = contrast(Hsl { h, s, l: t.l });
            if t.active {
                painter.line_segment(line, Stroke::new(4.0, edge));
                painter.line_segment(line, Stroke::new(2.0, theme::accent()));
            } else {
                painter.line_segment(line, Stroke::new(1.5, edge));
            }
        }
    }

    let grab_id = resp.id.with("grab");
    if !resp.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<Grab>(grab_id));
        return None;
    }
    let p = resp.interact_pointer_pos()?;
    let grab = ui.data(|d| d.get_temp::<Grab>(grab_id)).unwrap_or_else(|| {
        if let Some(t) = label_at(p) {
            let g = Grab { index: Some(t.index), offset: vec2(0.0, y_of(t.l) - p.y) };
            ui.data_mut(|d| d.insert_temp(grab_id, g));
            return g;
        }
        let nearest = ticks
            .iter()
            .map(|t| {
                let bias = if t.active { 0.5 } else { 0.0 };
                (t.index, y_of(t.l), (p.y - y_of(t.l)).abs() - bias)
            })
            .min_by(|a, b| a.2.total_cmp(&b.2));
        let g = match nearest {
            Some((i, y, d)) if d <= GRAB_R => Grab { index: Some(i), offset: vec2(0.0, y - p.y) },
            Some((i, ..)) => {
                let i = ticks.iter().find(|t| t.active).map_or(i, |t| t.index);
                Grab { index: Some(i), offset: Vec2::ZERO }
            }
            None => Grab { index: None, offset: Vec2::ZERO },
        };
        ui.data_mut(|d| d.insert_temp(grab_id, g));
        g
    });
    let l = ((rect.bottom() - (p.y + grab.offset.y)) / rect.height()).clamp(0.0, 1.0);
    grab.index.map(|i| (i, l))
}

/// One of the three numbers a colour is edited as.
struct Channel {
    label: &'static str,
    max: f32,
    suffix: &'static str,
    tip: &'static str,
}

/// The colour as fields sharing the row's width, in the format picked in
/// Settings: H, S and L, or R, G and B, or one hex box. Returns the edited
/// colour when it changed.
pub fn color_fields(ui: &mut Ui, c: Hsl) -> Option<Hsl> {
    let keeping = |rgb| Hsl::from_rgb_keeping(rgb, c);
    match color_format() {
        ColorFormat::Hsl => {
            let mut v = [c.h.round(), (c.s * 100.0).round(), (c.l * 100.0).round()];
            let channels = [
                Channel { label: "H", max: 360.0, suffix: "°", tip: "Hue: where round the wheel" },
                Channel { label: "S", max: 100.0, suffix: "%", tip: "Saturation: grey at 0, full colour at 100" },
                Channel { label: "L", max: 100.0, suffix: "%", tip: "Lightness: black at 0, white at 100" },
            ];
            number_fields(ui, &mut v, channels, "360°").then(|| Hsl::new(v[0], v[1] / 100.0, v[2] / 100.0))
        }
        ColorFormat::Rgb => {
            let mut v = c.to_rgb().map(f32::from);
            let channel = |label, tip| Channel { label, max: 255.0, suffix: "", tip };
            let channels = [channel("R", "Red, 0 to 255"), channel("G", "Green, 0 to 255"), channel("B", "Blue, 0 to 255")];
            number_fields(ui, &mut v, channels, "255").then(|| keeping(v.map(|x| x.round().clamp(0.0, 255.0) as u8)))
        }
        ColorFormat::Hex => hex_field(ui, c.to_rgb()).map(keeping),
    }
}

/// What the hex box holds while it is being typed in.
#[derive(Clone)]
struct HexEdit {
    text: String,
    /// The colour it opened on.
    from: [u8; 3],
    /// The click that opened it is still down: let go, it picks the whole
    /// text, so typing or pasting replaces it.
    opening: bool,
}

/// The colour as hex in a text box as wide as the row. Takes what was typed
/// on Enter or a click away, in any form [`parse_color`] reads; Esc, or text
/// that is no colour, leaves the colour as it was. So does a colour picked
/// elsewhere in the meantime: that one is the newer.
fn hex_field(ui: &mut Ui, rgb: [u8; 3]) -> Option<[u8; 3]> {
    let key = ui.id().with("hex_edit");
    let held = ui.data(|d| d.get_temp::<HexEdit>(key));
    let fresh = held.is_none();
    let mut edit = held.unwrap_or_else(|| HexEdit { text: fmt_rgb(rgb), from: rgb, opening: true });
    let size = vec2(ui.available_width(), ui.spacing().interact_size.y);
    let field = egui::TextEdit::singleline(&mut edit.text)
        .id(key.with("box"))
        .vertical_align(egui::Align::Center);
    let resp = ui
        .add_sized(size, field)
        .on_hover_text("The colour as hex. Enter sets it, Esc leaves it as it was.");
    if resp.has_focus() {
        if edit.opening && !fresh && !resp.is_pointer_button_down_on() {
            edit.opening = false;
            if let Some(mut s) = egui::TextEdit::load_state(ui.ctx(), resp.id) {
                let end = egui::text::CCursor::new(edit.text.chars().count());
                s.cursor.set_char_range(Some(egui::text::CCursorRange::two(egui::text::CCursor::new(0), end)));
                s.store(ui.ctx(), resp.id);
            }
        }
        ui.data_mut(|d| d.insert_temp(key, edit));
        return None;
    }
    ui.data_mut(|d| d.remove::<HexEdit>(key));
    if !resp.lost_focus() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        return None;
    }
    parse_color(&edit.text).filter(|&n| n != rgb && rgb == edit.from)
}

/// Three drag fields sharing the row's width; whether one moved. Their
/// letters go when the row is too narrow for them; the tooltips still say
/// which is which. A field must hold `widest`.
fn number_fields(ui: &mut Ui, v: &mut [f32; 3], channels: [Channel; 3], widest: &str) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        const GAP: f32 = 4.0;
        ui.spacing_mut().item_spacing.x = GAP;
        ui.spacing_mut().button_padding.x = 3.0;
        let text_w = |ui: &Ui, t: &str, style: egui::TextStyle| {
            let font = style.resolve(ui.style());
            ui.fonts(|f| f.layout_no_wrap(t.to_owned(), font, Color32::WHITE).size().x)
        };
        let need = (text_w(ui, widest, egui::TextStyle::Button) + 6.0).ceil();
        let letter = channels
            .iter()
            .map(|c| text_w(ui, c.label, egui::TextStyle::Body))
            .fold(0.0, f32::max)
            .ceil()
            + GAP;
        let room = ui.available_width() - 2.0 * GAP;
        let letters = (room - 3.0 * letter) / 3.0 >= need;
        let field_w = (((room - if letters { 3.0 * letter } else { 0.0 }) / 3.0).floor()).max(need);
        let height = ui.spacing().interact_size.y;
        for (v, c) in v.iter_mut().zip(channels) {
            if letters {
                ui.label(egui::RichText::new(c.label).color(theme::text_muted()));
            }
            changed |= ui
                .add_sized(
                    [field_w, height],
                    egui::DragValue::new(v)
                        .range(0.0..=c.max)
                        .speed(0.5)
                        .fixed_decimals(0)
                        .suffix(c.suffix),
                )
                .on_hover_text(c.tip)
                .changed();
        }
    });
    changed
}

/// An icon painted in `rect`, for a button in the set's swatch row: a real
/// one pads itself wider, and a row that comes out over widens the panel.
fn quiet_icon(ui: &Ui, rect: egui::Rect, resp: &Response, icon: &str, enabled: bool) {
    if enabled && resp.hovered() {
        let r = egui::Rect::from_center_size(rect.center(), vec2(20.0f32.min(rect.width()), rect.height().min(20.0)));
        ui.painter().rect_filled(r, 3.0, theme::bg_hover());
    }
    let color = if !enabled {
        theme::stroke_thin()
    } else if resp.hovered() {
        theme::text()
    } else {
        theme::text_muted()
    };
    ui.painter().text(rect.center(), egui::Align2::CENTER_CENTER, icon, egui::FontId::proportional(12.0), color);
}

/// A flat colour swatch that reads as a button.
fn swatch_button(ui: &mut Ui, rgb: [u8; 3], open: bool) -> Response {
    let size = ui.spacing().interact_size;
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        ui.painter().rect_filled(rect, 3.0, Color32::from_rgb(rgb[0], rgb[1], rgb[2]));
        let stroke = if open || resp.hovered() {
            Stroke::new(1.5, theme::accent())
        } else {
            Stroke::new(1.0, theme::stroke_thin())
        };
        ui.painter().rect_stroke(rect, 3.0, stroke);
    }
    resp
}

/// The compact picker: disc, lightness bar and fields, no harmonies.
fn compact_picker(ui: &mut Ui, c: &mut Hsl) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        let marker = [Marker { index: 0, hsl: *c, active: true, label: "" }];
        if let Some(d) = disc(ui, POPUP_DISC, c.l, &marker) {
            c.h = d.h;
            c.s = d.s;
            changed = true;
        }
        let tick = [Tick { index: 0, l: c.l, active: true, label: "" }];
        if let Some((_, l)) = l_bar(ui, POPUP_DISC, c.h, c.s, &tick) {
            c.l = l;
            changed = true;
        }
    });
    // As wide as the disc and bar: a popup's own width is open-ended, and
    // the fields fill whatever they're given.
    let w = POPUP_DISC + ui.spacing().item_spacing.x + BAR_W;
    let edited = ui
        .allocate_ui(vec2(w, ui.spacing().interact_size.y), |ui| color_fields(ui, *c))
        .inner;
    if let Some(n) = edited {
        *c = n;
        changed = true;
    }
    changed
}

/// A colour button that opens the HSL picker — the app's replacement for
/// egui's own `color_edit_button_*`. The picker keeps its HSL between
/// frames, so a grey keeps its hue and nothing drifts through the 8-bit
/// round trip; it only re-reads the bytes when they change from outside.
pub fn hsl_edit_button(ui: &mut Ui, rgb: &mut [u8; 3]) -> Response {
    let popup_id = ui.auto_id_with("hsl_popup");
    let open = ui.memory(|m| m.is_popup_open(popup_id));
    let mut resp = swatch_button(ui, *rgb, open).on_hover_text(fmt_rgb(*rgb));
    if resp.clicked() {
        ui.memory_mut(|m| m.toggle_popup(popup_id));
    }
    if !ui.memory(|m| m.is_popup_open(popup_id)) {
        return resp;
    }

    let cache: Id = popup_id.with("hsl");
    let mut c = match ui.data(|d| d.get_temp::<Hsl>(cache)) {
        Some(prev) => Hsl::from_rgb_keeping(*rgb, prev),
        None => Hsl::from_rgb(*rgb),
    };
    let shown = egui::Area::new(popup_id)
        .kind(egui::UiKind::Picker)
        .order(egui::Order::Foreground)
        .fixed_pos(resp.rect.left_bottom() + vec2(0.0, 4.0))
        .show(ui.ctx(), |ui| {
            Frame::popup(ui.style()).show(ui, |ui| compact_picker(ui, &mut c)).inner
        });
    if shown.inner {
        *rgb = c.to_rgb();
        resp.mark_changed();
    }
    ui.data_mut(|d| d.insert_temp(cache, c));
    if !resp.clicked()
        && (ui.input(|i| i.key_pressed(egui::Key::Escape)) || shown.response.clicked_elsewhere())
    {
        ui.memory_mut(|m| m.close_popup());
    }
    resp
}

/// [`hsl_edit_button`] for a colour held as `0..=1` floats.
pub fn hsl_edit_button_f32(ui: &mut Ui, rgb: &mut [f32; 3]) -> Response {
    let mut bytes = rgb.map(|c| (c * 255.0).round().clamp(0.0, 255.0) as u8);
    let resp = hsl_edit_button(ui, &mut bytes);
    if resp.changed() {
        *rgb = bytes.map(|c| c as f32 / 255.0);
    }
    resp
}

/// How tall the Brush panel lets its wheel be: the height of everything
/// under the wheel's row, measured the frame before, and the title-bar
/// shortfall its body leaves unused (see `shell::title_shortfall`).
#[derive(Clone, Copy)]
pub struct WheelFit {
    pub below: f32,
    pub shortfall: f32,
}

/// The Color panel: the harmony scheme, the wheel with every member on it,
/// the members as swatches, and exact numbers for the one being painted with.
/// Width alone sizes the wheel; the Brush panel uses [`color_panel_fit`].
#[cfg(test)]
pub fn color_panel(state: &mut AppState, ui: &mut Ui) {
    color_panel_fit(state, ui, None);
}

/// [`color_panel`], its wheel as big as `fit` leaves room for: as tall as
/// the panel's height allows and as wide as its width does, whichever is
/// less, so the wheel stays round. With no `fit`, width alone sizes it, up
/// to the Brush panel's opening size. Returns the bottom of the wheel's
/// row, for measuring what is under it.
pub fn color_panel_fit(state: &mut AppState, ui: &mut Ui, fit: Option<WheelFit>) -> f32 {
    // The brush colour can change from anywhere — eyedropper, a pinned
    // swatch, the swatch pie, Paste, a tool switch. Rather than hook every
    // one, notice the brush no longer matches: a colour that is one of the
    // set selects that point, and any other moves the base onto it, the
    // set going with it.
    //
    // Pinned, the set stays put instead: only the wheel's own controls move
    // it, and a colour from outside the set leaves no point lit (`lit`)
    // until one is picked again.
    let brush = {
        let c = state.brush.color;
        [c[0], c[1], c[2]]
    };
    let pinned = state.wheel_pinned();
    let lit = if state.harmony.active_rgb() == brush {
        true
    } else if let Some(i) = state.harmony.members().iter().position(|m| m.to_rgb() == brush) {
        state.harmony.pick(i);
        true
    } else if !pinned {
        state.harmony.rebase(brush);
        true
    } else {
        false
    };

    let mut changed = false;
    let mut pin = false;
    let mut toggle_pin = false;
    let mut toggle_mix = false;
    let mix_shown = state.panel_shown(PanelId::Mix);
    let set = &mut state.harmony;

    // The scheme, and at the end of its row the Color mix panel's button and
    // the pin.
    let mut scheme = set.scheme;
    ui.horizontal(|ui| {
        // Left to right, the combo as wide as the buttons leave it but never
        // less than it can draw: laid out from the right, a row too narrow
        // for all three would spill out of the panel's left side.
        const BUTTON: Vec2 = vec2(28.0, 22.0);
        const COMBO_MIN: f32 = 48.0;
        let buttons = 2.0 * (BUTTON.x + ui.spacing().item_spacing.x);
        let combo_w = (ui.available_width() - buttons).floor().max(COMBO_MIN);
        ui.scope(|ui| {
            ui.set_max_width(combo_w);
            egui::ComboBox::from_id_salt("harmony_scheme")
                .selected_text(scheme.label())
                .width(combo_w)
                .truncate()
                .show_ui(ui, |ui| {
                    for h in Harmony::ALL {
                        ui.selectable_value(&mut scheme, h, h.label());
                    }
                });
        });
        // Narrow enough a padding that they come out no wider than `BUTTON`.
        ui.spacing_mut().button_padding.x = 4.0;
        let toggle = |ui: &mut Ui, icon: &str, on: bool, tip: &str| {
            let icon = egui::RichText::new(icon).size(15.0);
            let icon = if on { icon.color(theme::accent()) } else { icon };
            ui.add(egui::Button::new(icon).selected(on).min_size(BUTTON)).on_hover_text(tip).clicked()
        };
        toggle_mix = toggle(
            ui,
            egui_phosphor::regular::GRID_NINE,
            mix_shown,
            "Color mix: a panel of the colours between four of yours",
        );
        toggle_pin = toggle(
            ui,
            egui_phosphor::regular::PUSH_PIN,
            pinned,
            if pinned {
                "Pinned: every tool paints in this colour, and the set leads the swatch pie. \
                 Click to let each tool keep its own colour again."
            } else {
                "Pin the wheel: every tool paints in this colour, and the set leads the \
                 swatch pie under the pen"
            },
        );
    });
    if scheme != set.scheme {
        set.set_scheme(scheme);
        changed = true;
    }

    let members = set.members();
    let active = set.active.min(members.len() - 1);
    let mono = set.mono();
    // Every point is a numbered dot on the disc and a tick on the bar. A
    // monochrome set's points share hue and saturation, so they are one dot,
    // the one being painted with; what tells them apart is the bar.
    let markers: Vec<Marker> = members
        .iter()
        .enumerate()
        .filter(|&(i, _)| !mono || i == active)
        .map(|(i, &hsl)| Marker { index: i, hsl, active: lit && i == active, label: POINT_LABELS[i] })
        .collect();
    let ticks: Vec<Tick> = members
        .iter()
        .enumerate()
        .map(|(i, m)| Tick { index: i, l: m.l, active: lit && i == active, label: POINT_LABELS[i] })
        .collect();

    ui.add_space(4.0);
    let gap = ui.spacing().item_spacing.x;
    // Square, so as big as the smaller of the room across and the room down
    // leaves: widening the panel never makes it taller. Centred when there
    // is room to spare across.
    let room = ui.available_width();
    let across = (room - BAR_W - LANE_W - gap).floor();
    let side = match fit {
        Some(f) => across.min((ui.available_height() - f.below - f.shortfall).floor()),
        None => across.min(DISC_MAX),
    }
    .max(DISC_MIN);
    let row = ui.horizontal(|ui| {
        ui.add_space(((room - side - gap - BAR_W - LANE_W) / 2.0).floor().max(0.0));
        let cur = members[active];
        if let Some(d) = disc(ui, side, cur.l, &markers) {
            // Bare disc moves the base, so what you press on is what you
            // paint with. A dot only pressed is picked, and stays put. The
            // base goes anywhere, turning the set; any other point slides
            // along its own line from the centre, the pointer read as how
            // far along that line it is, so a drag off to one side still
            // moves it smoothly.
            // A monochrome set's one dot takes them all anywhere.
            match d.index {
                Some(i) if !d.moved => set.pick(i),
                Some(i) if i != BASE && !mono => {
                    let h = set.member(i).h;
                    let s = d.s * (d.h - h).to_radians().cos();
                    set.move_member(i, h, s.max(0.0));
                }
                i => set.move_member(i.unwrap_or(if mono { active } else { BASE }), d.h, d.s),
            }
            changed = true;
        }
        if let Some((i, l)) = l_bar(ui, side, cur.h, cur.s, &ticks) {
            set.set_member_lightness(i, l);
            changed = true;
        }
    });
    let row_bottom = row.response.rect.bottom();

    // The set as swatches, numbered as on the disc: click to paint with one.
    // The set stays put. A right-click locks a point, a padlock taking its
    // number's place, or unlocks it. The + at the end adds the set to the
    // pinned swatches, and the reset beside that puts the points back.
    ui.add_space(4.0);
    let members = set.members();
    let n = members.len() as f32;
    // The + as wide as egui will draw it: its padding makes it more than
    // its minimum, and a row that comes out over widens the panel.
    let plus = ui.fonts(|f| {
        let font = egui::TextStyle::Button.resolve(ui.style());
        f.layout_no_wrap("+".to_owned(), font, Color32::WHITE).size().x
    });
    let add_w = (plus + 2.0 * ui.spacing().button_padding.x).max(SET_ADD_W).ceil();
    let w = ((ui.available_width() - add_w - SET_RESET_W - gap * (n + 1.0)) / n).floor();
    let mut reset = false;
    let mut lock = None;
    ui.horizontal(|ui| {
        for (i, m) in members.iter().enumerate() {
            let (rect, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
            ui.painter().rect_filled(rect, 3.0, m.to_color32());
            let stroke = if lit && i == set.active {
                Stroke::new(2.0, theme::accent())
            } else {
                Stroke::new(1.0, theme::stroke_thin())
            };
            ui.painter().rect_stroke(rect, 3.0, stroke);
            ui.painter().text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                if set.is_locked(i) { egui_phosphor::regular::LOCK_SIMPLE } else { POINT_LABELS[i] },
                egui::FontId::proportional(if set.is_locked(i) { 13.0 } else { 11.0 }),
                contrast(*m),
            );
            // The base is what the rest turn with, and a monochrome ladder's
            // step places every point: neither has anything to lock.
            let about = if i == BASE || mono {
                ""
            } else if set.is_locked(i) {
                "\nLocked: the base turning and other schemes leave it. Right-click to unlock it."
            } else {
                "\nRight-click to lock it: it stays put when the base turns or the scheme changes."
            };
            let resp = resp.on_hover_text(format!("{}: {}{about}", point_name(i), m.shown()));
            if resp.clicked() {
                set.pick(i);
                changed = true;
            }
            if resp.secondary_clicked() {
                lock = Some(i);
            }
        }
        pin = ui
            .add(egui::Button::new("+").min_size(vec2(add_w, 22.0)))
            .on_hover_text("Add the set to the pinned swatches (the oldest drop past 32)")
            .clicked();
        let moved = set.moved();
        let sense = if moved { Sense::click() } else { Sense::hover() };
        let (rect, resp) = ui.allocate_exact_size(vec2(SET_RESET_W, 22.0), sense);
        quiet_icon(ui, rect, &resp, egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE, moved);
        let tip = match (moved, mono) {
            (true, true) => "Reset: the lightnesses back to their first spacing",
            (true, false) => "Reset: every point that isn't locked goes back where the scheme starts it",
            (false, _) => "Reset: the points are where the scheme starts them",
        };
        reset = resp.on_hover_text(tip).clicked();
    });

    if let Some(i) = lock {
        set.toggle_lock(i);
    }
    if reset {
        set.reset();
        changed = true;
    }

    // The colour exactly, and Copy and Paste at the end of the row. Hovering
    // a set swatch shows the colour as text.
    ui.add_space(4.0);
    let cur = set.member(set.active);
    let mut pasted = None;
    let mut edited = None;
    let mut copied = false;
    ui.horizontal(|ui| {
        // Left to right, so fields that can't get any narrower push the
        // panel's least width out rather than slide under Paste.
        use egui_phosphor::regular as ic;
        // The two close together and no wider than their icons need, which
        // leaves the fields room for their letters at the width the panel
        // opens at.
        const PAD: f32 = 3.0;
        const BETWEEN: f32 = 2.0;
        let glyph = |icon: &str| {
            ui.fonts(|f| f.layout_no_wrap(icon.to_owned(), egui::FontId::proportional(15.0), Color32::WHITE).size().x)
        };
        let button_w = (glyph(ic::COPY).max(glyph(ic::CLIPBOARD_TEXT)) + 2.0 * PAD).ceil();
        let both_w = 2.0 * button_w + BETWEEN;
        let gap = ui.spacing().item_spacing.x;
        let fields_w = (ui.available_width() - both_w - gap).floor();
        edited = ui
            .allocate_ui(vec2(fields_w, ui.spacing().interact_size.y), |ui| color_fields(ui, cur))
            .inner;
        // Against the right edge under the pin when there is room; straight
        // after the fields when they ran past theirs. Laid out right to left
        // instead, it would sit on top of them.
        ui.add_space((ui.available_width() - both_w).floor().max(0.0));
        ui.spacing_mut().item_spacing.x = BETWEEN;
        ui.spacing_mut().button_padding.x = PAD;
        let button = |ui: &mut Ui, icon: &str, tip: String| {
            ui.add(egui::Button::new(egui::RichText::new(icon).size(15.0)).min_size(vec2(button_w, 22.0)))
                .on_hover_text(tip)
                .clicked()
        };
        copied = button(ui, ic::COPY, format!("Copy this colour as {}", cur.shown()));
        if button(ui, ic::CLIPBOARD_TEXT, "Paste a colour copied as hsl(…), rgb(…) or #hex".into()) {
            pasted = crate::ui::shell::clipboard_color();
        }
    });
    if let Some(n) = edited {
        // Exactly the colour asked for: the point takes all three numbers.
        let i = set.active;
        set.move_member(i, n.h, n.s);
        set.set_member_lightness(i, n.l);
        changed = true;
    }
    if copied {
        ui.ctx().copy_text(cur.shown());
        state.toast(format!("Copied {}", cur.shown()));
    }
    if toggle_mix {
        state.set_panel_shown(PanelId::Mix, !mix_shown);
    }

    if let Some(rgb) = pasted {
        // The brush takes it; next frame the set rebases around it.
        state.set_brush_color(rgb);
        return row_bottom;
    }
    if pin {
        let colors: Vec<[u8; 3]> = state.harmony.members().iter().map(|m| m.to_rgb()).collect();
        state.pin_set(&colors);
    }
    if toggle_pin {
        state.set_wheel_pinned(!pinned);
    }
    if changed {
        state.set_brush_color(state.harmony.active_rgb());
    }
    row_bottom
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::{set_color_format, HarmonySet};
    use egui::Rect;

    /// Run one frame of `ui_fn` across a narrow panel-sized screen.
    fn run(ctx: &egui::Context, events: Vec<egui::Event>, ui_fn: impl FnMut(&mut Ui)) -> egui::FullOutput {
        let mut ui_fn = ui_fn;
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(232.0, 600.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(Frame::none()).show(ctx, |ui| ui_fn(ui));
        })
    }

    /// Centre and radius of the disc painted in `out`, found by its mesh.
    fn disc_geom(out: &egui::FullOutput) -> (Pos2, f32) {
        out.shapes
            .iter()
            .find_map(|c| match &c.shape {
                Shape::Mesh(m) if m.vertices.len() == 1 + RINGS * SEGMENTS => {
                    let center = m.vertices[0].pos;
                    let r = m.vertices.iter().map(|v| v.pos.distance(center)).fold(0.0, f32::max);
                    Some((center, r))
                }
                _ => None,
            })
            .expect("a disc was painted")
    }

    /// Where the text `label` was painted in `out`.
    fn text_pos(out: &egui::FullOutput, label: &str) -> Pos2 {
        out.shapes
            .iter()
            .find_map(|c| match &c.shape {
                Shape::Text(t) if t.galley.text() == label => Some(t.pos + t.galley.size() / 2.0),
                _ => None,
            })
            .unwrap_or_else(|| panic!("{label} was painted"))
    }

    fn press(p: Pos2) -> Vec<egui::Event> {
        vec![
            egui::Event::PointerMoved(p),
            egui::Event::PointerButton {
                pos: p,
                button: egui::PointerButton::Primary,
                pressed: true,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    }

    fn release(p: Pos2) -> Vec<egui::Event> {
        vec![egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed: false,
            modifiers: egui::Modifiers::NONE,
        }]
    }

    fn brush_rgb(state: &AppState) -> [u8; 3] {
        let c = state.brush.color;
        [c[0], c[1], c[2]]
    }

    /// A state whose brush and harmony set start on `rgb` under `scheme`.
    fn state_on(scheme: Harmony, rgb: [u8; 3]) -> AppState {
        let mut state = AppState::for_test();
        state.set_brush_color(rgb);
        state.harmony = HarmonySet::new(scheme, rgb);
        state
    }

    /// Press at `from`, drag through to `to`, let go; returns the disc.
    fn drag_panel(state: &mut AppState, from: impl Fn(Pos2, f32) -> Pos2, to: impl Fn(Pos2, f32) -> Pos2) {
        let ctx = egui::Context::default();
        let out = run(&ctx, vec![], |ui| color_panel(state, ui));
        let (c, r) = disc_geom(&out);
        let (a, b) = (from(c, r), to(c, r));
        run(&ctx, press(a), |ui| color_panel(state, ui));
        for i in 1..=4 {
            let p = a + (b - a) * (i as f32 / 4.0);
            run(&ctx, vec![egui::Event::PointerMoved(p)], |ui| color_panel(state, ui));
        }
        run(&ctx, release(b), |ui| color_panel(state, ui));
        run(&ctx, vec![], |ui| color_panel(state, ui));
    }

    #[test]
    fn a_press_on_bare_disc_paints_with_what_is_under_it() {
        let mut state = state_on(Harmony::Triad, [200, 40, 40]);
        state.harmony.pick(4);
        state.set_brush_color(state.harmony.active_rgb());
        let at = |c, r| disc_pos(c, r, 200.0, 0.5);
        drag_panel(&mut state, at, at);
        let got = Hsl::from_rgb(brush_rgb(&state));
        assert!((got.h - 200.0).abs() < 2.0 && (got.s - 0.5).abs() < 0.03, "{got:?}");
        assert_eq!(state.harmony.active, BASE, "bare disc moves the base and paints with it");
    }

    #[test]
    fn a_press_on_a_dot_paints_with_it_and_leaves_the_set() {
        let mut state = state_on(Harmony::Triad, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        let set = state.harmony.members();
        let m1 = set[1];
        // A few pixels off the dot's centre: still that dot, and no jump.
        let at = |c, r| disc_pos(c, r, m1.h, m1.s) + vec2(3.0, -2.0);
        drag_panel(&mut state, at, at);
        assert_eq!(state.harmony.active, 1);
        assert_eq!(state.harmony.members(), set, "nothing moved");
        assert_eq!(brush_rgb(&state), m1.to_rgb());
    }

    /// A point other than the base slides along its own line: dragged out
    /// it keeps its hue, and a drag off to one side moves it as far as the
    /// pointer is along that line. Nothing else moves.
    #[test]
    fn dragging_a_dot_slides_it_along_its_line() {
        let mut state = state_on(Harmony::Analogous, Hsl::new(100.0, 0.8, 0.5).to_rgb());
        let set = state.harmony.members();
        let m3 = set[3];
        drag_panel(&mut state, |c, r| disc_pos(c, r, m3.h, m3.s), |c, r| disc_pos(c, r, m3.h, 0.3));
        let now = state.harmony.members();
        assert!((now[3].h - m3.h).abs() < 0.01 && (now[3].s - 0.3).abs() < 0.03, "{:?}", now[3]);
        for i in [0, 1, 2, 4] {
            assert_eq!(now[i], set[i], "{i} stays");
        }
        assert_eq!(state.harmony.active, 3);
        assert_eq!(brush_rgb(&state), now[3].to_rgb());

        // Off to the side, 60° round: half as far out as the pointer.
        drag_panel(&mut state, |c, r| disc_pos(c, r, m3.h, 0.3), |c, r| disc_pos(c, r, m3.h + 60.0, 0.6));
        let now = state.harmony.member(3);
        assert!((now.h - m3.h).abs() < 0.01 && (now.s - 0.3).abs() < 0.03, "{now:?}");
    }

    /// Monochromatic: one dot on the disc, a tick per lightness on the bar
    /// and no locks; dragging the top tick spreads the whole ladder.
    #[test]
    fn a_monochrome_set_is_one_dot_and_its_ticks_set_the_spacing() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Monochromatic, Hsl::new(200.0, 0.6, 0.5).to_rgb());
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        let count = |out: &egui::FullOutput, s: &str| {
            out.shapes.iter().filter(|c| matches!(&c.shape, Shape::Text(t) if t.galley.text() == s)).count()
        };
        assert_eq!(count(&out, "4"), 2, "on its swatch and by its tick: one dot, the base's");
        assert_eq!(count(&out, egui_phosphor::regular::STAR), 3, "the base's dot, swatch and tick");

        let (c, r) = disc_geom(&out);
        let side = 2.0 * (r + 1.0);
        let bar_x = c.x + side / 2.0 + ctx.style().spacing.item_spacing.x + BAR_W / 2.0;
        let y = |l: f32| c.y + side / 2.0 - l * side;
        let (from, to) = (pos2(bar_x, y(0.8)), pos2(bar_x, y(0.9)));
        themed(&ctx, &mut state, vec![egui::Event::PointerMoved(from)]);
        themed(&ctx, &mut state, press(from));
        for i in 1..=4 {
            themed(&ctx, &mut state, vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
        }
        themed(&ctx, &mut state, release(to));
        let ls: Vec<f32> = state.harmony.members().iter().map(|m| (m.l * 100.0).round()).collect();
        assert_eq!(ls, [10.0, 30.0, 50.0, 70.0, 90.0], "a step of 20");
        assert_eq!(state.harmony.active, 4);
    }

    /// Labels keep to their ticks where there is room, and push apart where
    /// there isn't, staying on the bar.
    #[test]
    fn labels_spread_apart_only_as_far_as_they_must() {
        assert_eq!(spread(&[10.0, 50.0, 90.0], 12.0, 0.0, 100.0), [10.0, 50.0, 90.0]);
        assert_eq!(spread(&[50.0, 50.0, 50.0], 12.0, 0.0, 100.0), [50.0, 62.0, 74.0], "a stack goes down");
        assert_eq!(spread(&[98.0, 98.0, 98.0], 12.0, 6.0, 94.0), [70.0, 82.0, 94.0], "and up off the end");
        assert_eq!(spread(&[60.0, 20.0, 55.0], 12.0, 0.0, 100.0), [67.0, 20.0, 55.0], "whatever the order");
    }

    /// Ticks stacked together (a near-black brush puts every point at the
    /// bottom) are told apart by their labels, which don't overlap; pressing
    /// one drags its own tick.
    #[test]
    fn a_tick_s_label_picks_it_out_of_a_stack() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Analogous, [20, 20, 20]);
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        let (c, r) = disc_geom(&out);
        let bar_right = c.x + r + 1.0 + ctx.style().spacing.item_spacing.x + BAR_W;
        let lane: Vec<(String, Pos2)> = out
            .shapes
            .iter()
            .filter_map(|cs| match &cs.shape {
                Shape::Text(t) if t.pos.x > bar_right && POINT_LABELS.contains(&t.galley.text()) => {
                    Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0))
                }
                _ => None,
            })
            .collect();
        assert_eq!(lane.len(), POINTS, "a label for each tick: {lane:?}");
        for (i, a) in lane.iter().enumerate() {
            for b in &lane[i + 1..] {
                assert!((a.1.y - b.1.y).abs() >= LABEL_H - 0.5, "{a:?} on {b:?}");
            }
        }
        let four = lane.iter().find(|(t, _)| t == "4").expect("4's label").1;
        let to = four - vec2(0.0, 60.0);
        themed(&ctx, &mut state, vec![egui::Event::PointerMoved(four)]);
        themed(&ctx, &mut state, press(four));
        for i in 1..=4 {
            themed(&ctx, &mut state, vec![egui::Event::PointerMoved(four + (to - four) * (i as f32 / 4.0))]);
        }
        themed(&ctx, &mut state, release(to));
        // Point 4 is the fourth of five: index 3.
        assert_eq!(state.harmony.active, 3, "the label's own tick");
        assert!(state.harmony.member(3).l > 0.3, "{:?}", state.harmony.member(3));
        assert!(state.harmony.member(4).l < 0.1, "the rest stay");
    }

    #[test]
    fn dragging_the_base_dot_turns_every_point() {
        let mut state = state_on(Harmony::Complementary, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        let b = state.harmony.base;
        drag_panel(&mut state, |c, r| disc_pos(c, r, b.h, b.s), |c, r| disc_pos(c, r, 90.0, b.s));
        let m = state.harmony.members();
        assert!((m[BASE].h - 90.0).abs() < 1.0 && (m[0].h - 270.0).abs() < 1.0 && (m[4].h - 90.0).abs() < 1.0, "{m:?}");
    }

    /// Every point is numbered on the disc and on its swatch, the base with
    /// a star.
    #[test]
    fn the_points_are_numbered() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Triad, [200, 60, 30]);
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        for label in POINT_LABELS {
            let n = out.shapes.iter().filter(|c| matches!(&c.shape, Shape::Text(t) if t.galley.text() == label)).count();
            assert_eq!(n, 3, "{label:?} on its dot, its swatch and its tick");
        }
    }

    /// A right-click on a swatch locks its point, which shows a padlock for
    /// its number and holds when the base turns; Reset beside the + puts the
    /// others back and leaves it. Another right-click unlocks it. The base
    /// has no lock, and a right-click never paints.
    #[test]
    fn a_right_click_on_a_swatch_locks_it_and_reset_sits_beside_the_plus() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Complementary, Hsl::new(0.0, 0.8, 0.5).to_rgb());
        let click_with = |state: &mut AppState, at: Pos2, button: egui::PointerButton| {
            // Two moves: a pointer that has never moved counts as long at
            // rest, and the tooltip comes up at once and takes the press.
            for d in [1.0, 0.0] {
                themed(&ctx, state, vec![egui::Event::PointerMoved(at + vec2(d, 0.0))]);
            }
            for pressed in [true, false] {
                let modifiers = egui::Modifiers::NONE;
                themed(&ctx, state, vec![egui::Event::PointerButton { pos: at, button, pressed, modifiers }]);
            }
        };
        let click = |state: &mut AppState, at: Pos2| click_with(state, at, egui::PointerButton::Primary);
        let right_click = |state: &mut AppState, at: Pos2| click_with(state, at, egui::PointerButton::Secondary);
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        let reset = text_pos(&out, egui_phosphor::regular::ARROW_COUNTER_CLOCKWISE);
        let plus = text_pos(&out, "+");
        assert!((reset.y - plus.y).abs() < 2.0 && reset.x > plus.x, "{reset:?} beside {plus:?}");
        // What is drawn in the swatches' row, left to right.
        let labels = |out: &egui::FullOutput| -> Vec<(String, Pos2)> {
            let mut v: Vec<(String, Pos2)> = out
                .shapes
                .iter()
                .filter_map(|c| match &c.shape {
                    Shape::Text(t) => Some((t.galley.text().to_owned(), t.pos + t.galley.size() / 2.0)),
                    _ => None,
                })
                .filter(|(_, p)| (p.y - plus.y).abs() < 4.0 && p.x < plus.x - 8.0)
                .collect();
            v.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
            v
        };
        let before = labels(&out);
        assert_eq!(before.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), POINT_LABELS);

        let painting = state.brush.color;
        right_click(&mut state, before[0].1);
        assert!(state.harmony.is_locked(0));
        assert_eq!((state.harmony.active, state.brush.color), (BASE, painting), "only locked, not picked");
        let out = themed(&ctx, &mut state, vec![]);
        let names: Vec<String> = labels(&out).into_iter().map(|l| l.0).collect();
        assert_eq!(names[0], egui_phosphor::regular::LOCK_SIMPLE, "for its number");
        assert_eq!(names[1..], POINT_LABELS[1..]);
        right_click(&mut state, before[BASE].1);
        assert!(!state.harmony.is_locked(BASE));
        let held = state.harmony.member(0);

        state.harmony.move_member(BASE, 120.0, 0.8);
        state.harmony.move_member(1, 40.0, 0.2);
        state.set_brush_color(state.harmony.active_rgb());
        assert_eq!(state.harmony.member(0), held, "locked, it stayed");
        click(&mut state, reset);
        let fresh = HarmonySet::new(Harmony::Complementary, state.harmony.base.to_rgb());
        assert!((state.harmony.member(1).h - fresh.member(1).h).abs() < 0.5, "point 1 is back");
        assert_eq!(state.harmony.member(0), held, "the locked one stays");
        right_click(&mut state, before[0].1);
        assert!(!state.harmony.is_locked(0));
    }

    #[test]
    fn the_base_follows_the_brush_when_it_changes_elsewhere() {
        let mut state = state_on(Harmony::Triad, [255, 0, 0]);
        state.harmony.pick(1);
        // Not one of the set: pure blue would be its point 3.
        state.set_brush_color([0, 128, 255]);
        let ctx = egui::Context::default();
        run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        let h = Hsl::from_rgb([0, 128, 255]).h;
        assert!((state.harmony.base.h - h).abs() < 0.01);
        assert_eq!(state.harmony.active, BASE);
        assert!((state.harmony.member(3).h - wrap_hue(h + 240.0)).abs() < 0.01, "the others turned with it");
        assert_eq!(brush_rgb(&state), [0, 128, 255], "a rebase never repaints the brush");
    }

    /// A brush colour that is one of the set picks that point, pinned or
    /// not, rather than moving the base onto it.
    #[test]
    fn a_colour_from_the_set_picks_its_point() {
        let mut state = state_on(Harmony::Triad, [200, 60, 30]);
        let set = state.harmony.members();
        state.set_brush_color(set[3].to_rgb());
        let ctx = egui::Context::default();
        run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        assert_eq!(state.harmony.active, 3);
        assert_eq!(state.harmony.members(), set, "the set stays put");
    }

    #[test]
    fn pin_set_pins_every_member_once() {
        let mut state = state_on(Harmony::Square, [200, 60, 30]);
        state.palette = vec![state.harmony.member(0).to_rgb()];
        let ctx = egui::Context::default();
        let out = run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        let p = text_pos(&out, "+");
        run(&ctx, press(p), |ui| color_panel(&mut state, ui));
        run(&ctx, release(p), |ui| color_panel(&mut state, ui));
        let want: Vec<[u8; 3]> = state.harmony.members().iter().map(|m| m.to_rgb()).collect();
        assert_eq!(state.palette, want, "the held one is not pinned twice");
        assert!(!state.wheel_pinned(), "adding the set doesn't pin the wheel");
    }

    /// Pinned, colours picked elsewhere (the swatch pie, a swatch) never move
    /// the set: one of its own selects that member, any other leaves it be.
    /// Unpinned, it follows the brush again.
    #[test]
    fn a_pinned_wheel_keeps_its_set_whatever_picks_a_colour() {
        let mut state = state_on(Harmony::Complementary, [200, 60, 30]);
        state.set_wheel_pinned(true);
        let ctx = egui::Context::default();
        let set = state.harmony.members();
        let base = state.harmony.base;

        // The complement, as the pie's inner ring would hand it over.
        state.set_brush_color(set[0].to_rgb());
        run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        assert_eq!(state.harmony.base, base, "the set stays put");
        assert_eq!(state.harmony.active, 0, "the complement is the one lit");

        // A pinned swatch that isn't in the set.
        state.set_brush_color([10, 200, 90]);
        run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        assert_eq!(state.harmony.base, base);
        assert_eq!(state.brush.color, [10, 200, 90, 255], "the brush keeps the swatch");

        state.set_wheel_pinned(false);
        run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        assert_eq!(state.harmony.active_rgb(), [10, 200, 90], "unpinned, it follows again");
    }

    #[test]
    fn the_pin_pins_the_wheel_and_lets_it_go() {
        let mut state = state_on(Harmony::Complementary, [200, 60, 30]);
        let ctx = egui::Context::default();
        let out = run(&ctx, vec![], |ui| color_panel(&mut state, ui));
        let p = text_pos(&out, egui_phosphor::regular::PUSH_PIN);
        for want in [true, false] {
            run(&ctx, press(p), |ui| color_panel(&mut state, ui));
            run(&ctx, release(p), |ui| color_panel(&mut state, ui));
            assert_eq!(state.wheel_pinned(), want);
        }
        assert!(state.palette.is_empty(), "pinning adds no swatches");
    }

    #[test]
    fn the_colour_button_opens_an_hsl_picker() {
        let ctx = egui::Context::default();
        let mut rgb = [255u8, 0, 0];
        let button = |ui: &mut Ui, rgb: &mut [u8; 3]| {
            hsl_edit_button(ui, rgb);
        };
        run(&ctx, vec![], |ui| button(ui, &mut rgb));
        let at = pos2(10.0, 9.0);
        run(&ctx, press(at), |ui| button(ui, &mut rgb));
        run(&ctx, release(at), |ui| button(ui, &mut rgb));
        // A new area sits out its first frame while it is sized.
        let out = run(&ctx, vec![], |ui| button(ui, &mut rgb));
        let (c, r) = disc_geom(&out);
        let p = c + (disc_pos(c, r, 240.0, 1.0) - c) * 0.98;
        run(&ctx, press(p), |ui| button(ui, &mut rgb));
        run(&ctx, release(p), |ui| button(ui, &mut rgb));
        let got = Hsl::from_rgb(rgb);
        assert!((got.h - 240.0).abs() < 2.0 && got.s > 0.95 && (got.l - 0.5).abs() < 0.01, "{got:?}");
        let esc = egui::Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        run(&ctx, vec![esc], |ui| button(ui, &mut rgb));
        let out = run(&ctx, vec![], |ui| button(ui, &mut rgb));
        assert!(
            !out.shapes.iter().any(|c| matches!(&c.shape, Shape::Mesh(m) if m.vertices.len() == 1 + RINGS * SEGMENTS)),
            "Esc closes the picker"
        );
    }

    /// The panel in the real theme, as wide inside as it opens.
    fn themed(ctx: &egui::Context, state: &mut AppState, events: Vec<egui::Event>) -> egui::FullOutput {
        let raw = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(200.0, 600.0))),
            events,
            ..Default::default()
        };
        ctx.run(raw, |ctx| {
            egui::CentralPanel::default().frame(Frame::none()).show(ctx, |ui| color_panel(state, ui));
        })
    }

    fn themed_ctx() -> egui::Context {
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        ctx
    }

    fn has_text(out: &egui::FullOutput, label: &str) -> bool {
        out.shapes.iter().any(|c| matches!(&c.shape, Shape::Text(t) if t.galley.text() == label))
    }

    fn key(key: egui::Key) -> egui::Event {
        egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }
    }

    /// Click the hex box and type over what it holds.
    fn type_hex(ctx: &egui::Context, state: &mut AppState, text: &str) {
        let out = themed(ctx, state, vec![]);
        let shown = state.harmony.member(state.harmony.active).shown();
        let at = text_pos(&out, &shown);
        themed(ctx, state, vec![egui::Event::PointerMoved(at)]);
        themed(ctx, state, press(at));
        themed(ctx, state, release(at));
        themed(ctx, state, vec![egui::Event::Text(text.into())]);
    }

    /// Each format has its own fields, letters and all at the width the
    /// Brush panel opens at, beside Copy and Paste.
    #[test]
    fn the_fields_are_in_the_format_picked() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
        for (f, want) in [
            (ColorFormat::Hsl, &["H", "S", "L", "210°", "50%", "40%"][..]),
            (ColorFormat::Rgb, &["R", "G", "B", "51", "102", "153"]),
            (ColorFormat::Hex, &["#336699"]),
        ] {
            set_color_format(f);
            themed(&ctx, &mut state, vec![]);
            let out = themed(&ctx, &mut state, vec![]);
            for s in want.iter().chain(&[egui_phosphor::regular::COPY, egui_phosphor::regular::CLIPBOARD_TEXT]) {
                assert!(has_text(&out, s), "{f:?}: no {s}");
            }
            let end = text_pos(&out, egui_phosphor::regular::CLIPBOARD_TEXT);
            assert!(end.x < 200.0, "{f:?}: Paste runs off the panel, {end:?}");
        }
    }

    /// Typing in the hex box replaces what it held, and nothing changes
    /// until Enter. The brush then has exactly that colour.
    #[test]
    fn a_typed_hex_is_the_brush_colour_exactly() {
        set_color_format(ColorFormat::Hex);
        for pinned in [false, true] {
            let ctx = themed_ctx();
            let mut state = state_on(Harmony::Analogous, [51, 102, 153]);
            state.set_wheel_pinned(pinned);
            state.harmony.pick(BASE);
            state.set_brush_color(state.harmony.active_rgb());
            let was = brush_rgb(&state);
            type_hex(&ctx, &mut state, "c81e7b");
            assert_eq!(brush_rgb(&state), was, "not before Enter");
            themed(&ctx, &mut state, vec![key(egui::Key::Enter)]);
            assert_eq!(brush_rgb(&state), [0xc8, 0x1e, 0x7b], "pinned {pinned}");
            assert_eq!(state.harmony.active, BASE);
            let out = themed(&ctx, &mut state, vec![]);
            assert!(has_text(&out, "#C81E7B"));
        }
    }

    #[test]
    fn esc_or_no_colour_leaves_the_hex_box_as_it_was() {
        set_color_format(ColorFormat::Hex);
        for (text, end) in [("ff0000", egui::Key::Escape), ("nonsense", egui::Key::Enter)] {
            let ctx = themed_ctx();
            let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
            type_hex(&ctx, &mut state, text);
            themed(&ctx, &mut state, vec![key(end)]);
            assert_eq!(brush_rgb(&state), [51, 102, 153], "{text}");
            let out = themed(&ctx, &mut state, vec![]);
            assert!(has_text(&out, "#336699"), "{text}: the box shows the colour again");
        }
    }

    /// A click away takes what was typed, as Enter does, in the panel and in
    /// a colour button's picker, which the same click closes.
    #[test]
    fn a_click_away_takes_the_typed_hex() {
        set_color_format(ColorFormat::Hex);
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
        type_hex(&ctx, &mut state, "c81e7b");
        let away = pos2(100.0, 500.0);
        themed(&ctx, &mut state, press(away));
        themed(&ctx, &mut state, release(away));
        themed(&ctx, &mut state, vec![]);
        assert_eq!(brush_rgb(&state), [0xc8, 0x1e, 0x7b]);

        let ctx = themed_ctx();
        let mut rgb = [51, 102, 153];
        let mut show = |events| {
            run(&ctx, events, |ui| {
                hsl_edit_button(ui, &mut rgb);
            })
        };
        show(vec![]);
        let at = pos2(10.0, 9.0);
        show(press(at));
        show(release(at));
        show(vec![]);
        let at = text_pos(&show(vec![]), "#336699");
        show(vec![egui::Event::PointerMoved(at)]);
        show(press(at));
        show(release(at));
        show(vec![egui::Event::Text("c81e7b".into())]);
        show(press(away));
        show(release(away));
        show(vec![]);
        assert_eq!(rgb, [0xc8, 0x1e, 0x7b]);
    }

    /// A colour picked elsewhere while the hex box is open stands: the box
    /// closing doesn't bring the one it held back.
    #[test]
    fn an_open_hex_box_gives_way_to_a_colour_picked_elsewhere() {
        set_color_format(ColorFormat::Hex);
        for typed in ["", "c81e7b"] {
            let ctx = themed_ctx();
            let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
            type_hex(&ctx, &mut state, typed);
            state.set_brush_color([10, 200, 90]);
            let away = pos2(100.0, 500.0);
            themed(&ctx, &mut state, press(away));
            themed(&ctx, &mut state, release(away));
            themed(&ctx, &mut state, vec![]);
            assert_eq!(brush_rgb(&state), [10, 200, 90], "typed {typed:?}");
        }
    }

    /// Dragging one RGB field changes that channel and no other.
    #[test]
    fn an_rgb_field_moves_its_own_channel() {
        set_color_format(ColorFormat::Rgb);
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        let at = text_pos(&out, "102");
        themed(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
        themed(&ctx, &mut state, press(at));
        for i in 1..=10 {
            themed(&ctx, &mut state, vec![egui::Event::PointerMoved(at + vec2(8.0 * i as f32, 0.0))]);
        }
        themed(&ctx, &mut state, release(at + vec2(80.0, 0.0)));
        let [r, g, b] = brush_rgb(&state);
        assert!((r, b) == (51, 153) && g > 120, "{:?}", [r, g, b]);
    }

    /// Copy puts the colour on the clipboard as the fields show it.
    #[test]
    fn copy_writes_the_colour_in_the_format_picked() {
        for (f, want) in [(ColorFormat::Hsl, "hsl(210, 50%, 40%)"), (ColorFormat::Hex, "#336699")] {
            set_color_format(f);
            let ctx = themed_ctx();
            let mut state = state_on(Harmony::Complementary, [51, 102, 153]);
            themed(&ctx, &mut state, vec![]);
            let out = themed(&ctx, &mut state, vec![]);
            let at = text_pos(&out, egui_phosphor::regular::COPY);
            themed(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
            themed(&ctx, &mut state, press(at));
            let out = themed(&ctx, &mut state, release(at));
            assert_eq!(out.platform_output.copied_text, want);
        }
    }

    /// The button in the scheme's row opens the Color mix panel and closes
    /// it again.
    #[test]
    fn the_grid_button_shows_and_hides_the_mix() {
        let ctx = themed_ctx();
        let mut state = state_on(Harmony::Monochromatic, [51, 102, 153]);
        themed(&ctx, &mut state, vec![]);
        let out = themed(&ctx, &mut state, vec![]);
        assert!(has_text(&out, Harmony::Monochromatic.label()), "the longest scheme still fits whole");
        let at = text_pos(&out, egui_phosphor::regular::GRID_NINE);
        for want in [true, false] {
            themed(&ctx, &mut state, vec![egui::Event::PointerMoved(at)]);
            themed(&ctx, &mut state, press(at));
            themed(&ctx, &mut state, release(at));
            assert_eq!(state.panel_shown(PanelId::Mix), want);
        }
    }

    #[test]
    fn disc_positions_round_trip() {
        let c = pos2(100.0, 100.0);
        for (h, s) in [(0.0, 1.0), (90.0, 0.5), (210.0, 0.25), (359.0, 0.9)] {
            let (h2, s2) = disc_hs(c, 80.0, disc_pos(c, 80.0, h, s));
            assert!((h2 - h).abs() < 0.01 && (s2 - s).abs() < 0.001, "{h} {s} → {h2} {s2}");
        }
        assert!(disc_pos(c, 80.0, 0.0, 1.0).y < c.y, "red at the top");
        assert!(disc_pos(c, 80.0, 90.0, 1.0).x > c.x, "clockwise");
    }
}
