//! A headless sweep over every window the UI shows, hunting layout faults:
//! a window that creeps or ratchets larger, text drawn over text, text cut
//! off at a window's edge, a drag on one edge that moves the other, and egui
//! ID clashes.
//!
//! Each window is drawn on its own, so every shape in a frame's output is
//! that window's. Each check collects its findings across all windows and
//! fails once with the whole list.

use super::*;
use crate::app::{ExportKind, ImportRangeState, ImportSource};
use crate::io::autosave::Orphan;
use crate::timeline::onion::{OnionPin, PIN_TINTS};
use egui::{pos2, Pos2};
use std::path::PathBuf;
use std::time::{Duration, SystemTime};

type Shapes = Vec<egui::epaint::ClippedShape>;

const SCREEN: Rect = Rect::from_min_max(Pos2::ZERO, pos2(1600.0, 1000.0));

const PANELS: [PanelId; 8] = [
    PanelId::Tools,
    PanelId::Brush,
    PanelId::Mix,
    PanelId::Layers,
    PanelId::Onion,
    PanelId::Camera,
    PanelId::Xsheet,
    PanelId::Timeline,
];

#[derive(Clone, Copy, PartialEq)]
enum Win {
    Panel(PanelId),
    /// The Tools panel with another tool up: its options are that tool's.
    ToolPanel(ActiveTool),
    Menu,
    MiniTimeline,
    /// Settings, on one of its tabs.
    Settings(SettingsTab),
    BrushSettings,
    GridSettings,
    KritaImport,
    NewProject,
    Export(ExportKind),
    /// The export dialog set to write the stack in passes, over a group,
    /// a long name and a blend mode it warns about.
    ExportPasses(ExportKind),
    ImportRange,
    /// File ▸ Blender ▸ Camera frames to background…
    BlenderGrab,
    SaveError,
    ExportError,
    Unsaved,
    Recovery,
    Recolor,
    Symmetrize,
    /// The canvas's guide overlay alone, over the whole screen: for
    /// `snapshots`, not the sweeps.
    Guides,
    /// The symmetry axis and its handles alone, likewise.
    SymmetryAxis,
    /// The open pie menu's ring alone, likewise.
    Pie,
    /// The strips for work under way, likewise: an export and Blender.
    Progress,
}

impl std::fmt::Debug for Win {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Win::Panel(p) => write!(f, "{p:?} panel"),
            Win::ToolPanel(t) => write!(f, "Tools panel ({t:?})"),
            Win::Export(kind) => write!(f, "{:?}", kind.title()),
            Win::ExportPasses(kind) => write!(f, "{:?} in passes", kind.title()),
            Win::Menu => write!(f, "Menu"),
            Win::MiniTimeline => write!(f, "MiniTimeline"),
            Win::Settings(tab) => write!(f, "Settings ({})", tab.label()),
            Win::BrushSettings => write!(f, "BrushSettings"),
            Win::GridSettings => write!(f, "GridSettings"),
            Win::KritaImport => write!(f, "KritaImport"),
            Win::NewProject => write!(f, "NewProject"),
            Win::ImportRange => write!(f, "ImportRange"),
            Win::BlenderGrab => write!(f, "BlenderGrab"),
            Win::SaveError => write!(f, "SaveError"),
            Win::ExportError => write!(f, "ExportError"),
            Win::Unsaved => write!(f, "Unsaved"),
            Win::Recovery => write!(f, "Recovery"),
            Win::Recolor => write!(f, "Recolor"),
            Win::Symmetrize => write!(f, "Symmetrize"),
            Win::Guides => write!(f, "Guides"),
            Win::SymmetryAxis => write!(f, "SymmetryAxis"),
            Win::Pie => write!(f, "Pie"),
            Win::Progress => write!(f, "Progress"),
        }
    }
}

fn all() -> Vec<Win> {
    let mut v: Vec<Win> = PANELS.iter().map(|&p| Win::Panel(p)).collect();
    v.extend([
        Win::ToolPanel(ActiveTool::Fill),
        Win::ToolPanel(ActiveTool::Lasso),
        Win::Menu,
        Win::MiniTimeline,
        Win::Settings(SettingsTab::General),
        Win::Settings(SettingsTab::Appearance),
        Win::Settings(SettingsTab::Input),
        Win::Settings(SettingsTab::Keys),
        Win::Settings(SettingsTab::Pies),
        Win::BrushSettings,
        Win::GridSettings,
        Win::KritaImport,
        Win::NewProject,
        Win::Export(ExportKind::PngSequence),
        Win::Export(ExportKind::Gif),
        Win::Export(ExportKind::Webp),
        Win::Export(ExportKind::Mp4),
        Win::Export(ExportKind::SpriteSheet),
        Win::ExportPasses(ExportKind::Mp4),
        Win::ExportPasses(ExportKind::PngSequence),
        Win::ImportRange,
        Win::BlenderGrab,
        Win::SaveError,
        Win::ExportError,
        Win::Unsaved,
        Win::Recovery,
        Win::Recolor,
        Win::Symmetrize,
    ]);
    v
}

/// The width `draw` gives each panel.
fn panel_width(id: PanelId) -> f32 {
    match id {
        PanelId::Brush | PanelId::Color => 200.0,
        PanelId::Tools => 232.0,
        PanelId::Timeline => 640.0,
        PanelId::Mix => crate::ui::color_mix::OPEN_W,
        _ => 252.0,
    }
}

impl Win {
    fn open(self, state: &mut AppState) {
        match self {
            // Color mix starts closed.
            Win::Panel(id) => state.set_panel_shown(id, true),
            Win::Menu => {}
            Win::ToolPanel(t) => {
                state.set_tool(t);
                // Grain on, so the sweeps see every row the Fill tool can show.
                if t == ActiveTool::Fill {
                    state.brush.fill_grain = 0.5;
                }
                // And the magic select, whose settings add rows to the Lasso's.
                if t == ActiveTool::Lasso {
                    state.sel_shape = crate::tools::select_mask::SelShape::Wand;
                }
            }
            Win::MiniTimeline => {
                state.show_panels = false;
                state.show_mini_timeline = true;
            }
            Win::Settings(tab) => {
                state.show_settings = true;
                state.settings_tab = tab;
                // Pies of the user's own, one with the longest name allowed,
                // and a built-in one removed, so Add back shows.
                if tab == SettingsTab::Pies && state.shortcuts.custom_pies().is_empty() {
                    let long = "W".repeat(crate::input::pie::PIE_NAME_MAX);
                    state.shortcuts.add_pie(crate::input::pie::PieId::Tools.defaults(), Some(&long));
                    state.shortcuts.add_pie([None; 8], None);
                    state.shortcuts.set_pie_name(crate::input::pie::PieId::Sizes, &long);
                    state.shortcuts.remove_pie(crate::input::pie::PieId::Picked);
                }
            }
            Win::BrushSettings => {
                state.show_brush_settings = true;
                // Noise on, so the sweeps see every row it brings.
                state.brush.noise = 0.5;
            }
            Win::GridSettings => {
                state.show_grid_settings = true;
                state.perspective.show = true;
                if state.perspective.grids.is_empty() {
                    state.perspective.grids.push(Default::default());
                }
                // Fill canvas on, so the sweeps see its Rays and Ceiling rows.
                if let Some(g) = state.perspective.active_grid_mut() {
                    g.fill_canvas = true;
                }
            }
            Win::KritaImport => {
                use crate::brush_library::import::{KritaImport, KritaPlaces};
                state.krita_import = Some(KritaImport::start(KritaPlaces::default(), None));
            }
            Win::NewProject => {
                state.show_new_project = true;
                // An image on the clipboard: the widest Clipboard label.
                state.new_project_cfg.clipboard.size = Some((16384, 16384));
            }
            Win::Export(kind) => {
                state.show_export = true;
                state.export_cfg.kind = kind;
            }
            Win::ExportPasses(kind) => {
                state.show_export = true;
                state.export_cfg.kind = kind;
                state.export_cfg.separate = true;
                state.export_cfg.with_flat = true;
                let p = &mut state.project;
                p.add_layer();
                p.add_layer();
                let g = p.group_layers(&[0]).unwrap();
                p.layers[g].name = "Background: sky, hills and the far trees (final)".into();
                let top = p.layers.len() - 1;
                p.layers[top].name = "Character A, left arm: cleanup pass 3 (final)".into();
                p.layers[top].blend = crate::doc::blend::BlendMode::Multiply;
            }
            Win::ImportRange => {
                let frames = vec![crate::doc::canvas::Canvas::new(64, 48); 5];
                state.import_range = Some(ImportRangeState {
                    source: ImportSource::Frames { frames, format: "GIF" },
                    total: 5,
                    start: 0,
                    end: 4,
                });
                state.show_import_range = true;
            }
            Win::BlenderGrab => state.open_blender_grab_dialog(),
            Win::SaveError => {
                state.save_error =
                    Some("Could not write D:\\Animation\\shot_04\\shot_04_cleanup.anim: access is denied".into())
            }
            Win::ExportError => {
                state.export_error =
                    Some("spawning ffmpeg (is it installed and on PATH?): program not found".into())
            }
            Win::Unsaved => {
                // The longest name and the longest question.
                state.project_path = Some(PathBuf::from("D:\\Animation\\shot_04\\shot_04_cleanup_final_v12.anim"));
                state.unsaved_prompt = Some(Pending::Recover(PathBuf::from("x")));
            }
            Win::Recovery => {
                let ago = |mins: u64| SystemTime::now() - Duration::from_secs(mins * 60);
                let long = Orphan {
                    dir: PathBuf::from("a"),
                    source: Some(PathBuf::from("D:\\Animation\\shot_04\\shot_04_cleanup_final_v12.anim")),
                    saved: ago(3),
                    bytes: 734_003_200,
                };
                let untitled = Orphan { dir: PathBuf::from("b"), source: None, saved: ago(3000), bytes: 2_400_000 };
                state.autosave.orphans = vec![long, untitled];
                state.autosave.show_recovery = true;
                // The wider of Discard's two labels.
                state.autosave.discard_armed = Some(PathBuf::from("a"));
                state.autosave.error =
                    Some("Couldn't read the autosave of shot_04_cleanup_final_v12.anim: unexpected end of file".into());
            }
            Win::Symmetrize => {
                // With a selection: the longer scope line.
                state.sel_mask = Some(crate::tools::select_mask::SelectionMask { x: 0, y: 0, w: 4, h: 4, cov: vec![255; 16], outside: 0 });
                state.show_symmetrize = true;
            }
            Win::Recolor => {
                // A selection and a range: the widest scope line.
                state.recolor.span = RecolorSpan::Range;
                state.sel_mask = Some(crate::tools::select_mask::SelectionMask { x: 0, y: 0, w: 4, h: 4, cov: vec![255; 16], outside: 0 });
                state.project.layers[0].name = "Shirt colour, cleanup pass two".into();
                state.open_recolor();
            }
            Win::Guides | Win::SymmetryAxis | Win::Pie | Win::Progress => {}
        }
    }

    fn show(self, state: &mut AppState, ctx: &egui::Context) {
        match self {
            Win::Panel(id) => panel_window(state, ctx, id, [40.0, 40.0], panel_width(id), true, None, None),
            Win::ToolPanel(_) => {
                let id = PanelId::Tools;
                panel_window(state, ctx, id, [40.0, 40.0], panel_width(id), true, None, None)
            }
            Win::Menu => menu_window(state, ctx),
            Win::MiniTimeline => mini_timeline_window(state, ctx),
            Win::Settings(_) => settings_window(state, ctx),
            Win::BrushSettings => brush_settings_window(state, ctx),
            Win::GridSettings => grid_settings_window(state, ctx),
            Win::KritaImport => crate::ui::krita_import::krita_import_window(state, ctx),
            Win::NewProject => new_project_dialog(state, ctx),
            Win::Export(_) | Win::ExportPasses(_) => export_dialog(state, ctx),
            Win::ImportRange => import_range_dialog(state, ctx),
            Win::BlenderGrab => blender_grab_dialog(state, ctx),
            Win::SaveError => save_error_dialog(state, ctx),
            Win::ExportError => export_error_dialog(state, ctx),
            Win::Unsaved => unsaved_dialog(state, ctx),
            Win::Recovery => recovery_dialog(state, ctx),
            Win::Recolor => recolor_window(state, ctx),
            Win::Symmetrize => symmetrize_window(state, ctx),
            Win::Guides => {
                let painter = ctx.layer_painter(egui::LayerId::background());
                draw_perspective_grids(state, &painter, &Xform::new(state, SCREEN), SCREEN);
            }
            Win::SymmetryAxis => {
                let painter = ctx.layer_painter(egui::LayerId::background());
                paint_symmetry_axis(state, &painter, &Xform::new(state, SCREEN), SCREEN);
            }
            Win::Progress => {
                progress_strip(ctx, "a", 160.0, "Exporting GIF  12 / 48", Some(0.25), "");
                progress_strip(ctx, "b", 112.0, "Finishing the MP4…", None, "");
            }
            Win::Pie => {
                if let Some(p) = state.pie {
                    draw_pie(state, ctx, &p);
                }
            }
        }
    }

    /// Whether text running past a side edge is a list scrolled sideways
    /// rather than cut off.
    fn scrolls_sideways(self) -> bool {
        matches!(self, Win::Panel(PanelId::Timeline | PanelId::Xsheet))
    }

    fn resizable(self) -> bool {
        matches!(
            self,
            Win::Panel(_)
                | Win::ToolPanel(_)
                | Win::Settings(_)
                | Win::BrushSettings
                | Win::GridSettings
                | Win::KritaImport
        )
    }
}

/// One window, drawn on its own in a fresh UI.
struct Rig {
    win: Win,
    ctx: egui::Context,
    state: AppState,
}

impl Rig {
    fn new(win: Win) -> Self {
        let mut state = AppState::for_test();
        state.load_project(crate::doc::project::Project::new(1920, 1080, 24.0), None);
        state.show_panels = true;
        win.open(&mut state);
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut rig = Self { win, ctx, state };
        rig.settle();
        rig
    }

    fn frame(&mut self, events: Vec<egui::Event>) -> Shapes {
        let raw = egui::RawInput {
            screen_rect: Some(SCREEN),
            events,
            ..Default::default()
        };
        let (win, state) = (self.win, &mut self.state);
        self.ctx.run(raw, |ctx| win.show(state, ctx)).shapes
    }

    /// Enough frames for egui's open/close and scroll animations to finish.
    fn settle(&mut self) -> Shapes {
        let mut shapes = Shapes::new();
        for _ in 0..40 {
            shapes = self.frame(vec![]);
        }
        shapes
    }

    /// The window's outer rect. Exactly one is shown.
    fn rect(&self) -> Rect {
        let layers: Vec<egui::LayerId> = self.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Middle)
                .collect()
        });
        assert_eq!(layers.len(), 1, "{:?}: windows {layers:?}", self.win);
        egui::AreaState::load(&self.ctx, layers[0].id).expect("laid out").rect()
    }

    fn click(&mut self, at: Pos2) {
        self.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
        self.frame(vec![button(at, false)]);
        // Off the window, so a hover tooltip doesn't sit over the next look.
        self.frame(vec![egui::Event::PointerMoved(pos2(SCREEN.max.x - 2.0, SCREEN.max.y - 2.0))]);
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.frame(vec![egui::Event::PointerMoved(from)]);
        self.frame(vec![button(from, true)]);
        for i in 1..=12 {
            let t = i as f32 / 12.0;
            self.frame(vec![egui::Event::PointerMoved(from + (to - from) * t)]);
        }
        self.frame(vec![button(to, false)]);
        self.frame(vec![egui::Event::PointerMoved(pos2(SCREEN.max.x - 2.0, SCREEN.max.y - 2.0))]);
        self.settle();
    }

    fn drag_right_edge(&mut self, dx: f32) {
        let r = self.rect();
        let from = pos2(r.max.x - 1.0, r.center().y);
        self.drag(from, from + egui::vec2(dx, 0.0));
    }

    /// Pull the window's bottom-right corner down by `dy`: taller, for a
    /// window whose body scrolls.
    fn drag_corner_down(&mut self, dy: f32) {
        let r = self.rect();
        let from = r.max - egui::vec2(3.0, 3.0);
        self.drag(from, from + egui::vec2(0.0, dy));
    }

    fn drag_bottom_edge(&mut self, dy: f32) {
        let r = self.rect();
        let from = pos2(r.center().x, r.max.y - 1.0);
        self.drag(from, from + egui::vec2(0.0, dy));
    }

    /// Open every folded section, one click at a time, until none is left.
    fn open_sections(&mut self) {
        let mut tried: Vec<Pos2> = Vec::new();
        for _ in 0..24 {
            let shapes = self.settle();
            let r = self.rect();
            let next = closed_headers(&shapes)
                .into_iter()
                // Not the title bar's own collapse arrow.
                .filter(|p| p.y > r.min.y + 32.0 && r.contains(*p))
                .find(|p| !tried.iter().any(|t| t.distance(*p) < 3.0));
            let Some(at) = next else { break };
            tried.push(at);
            self.click(at);
        }
    }
}

fn button(pos: Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    }
}

/// A piece of text drawn: its string, its bounds and the clip it was drawn in.
struct Text {
    text: String,
    rect: Rect,
    clip: Rect,
}

fn texts(shapes: &Shapes) -> Vec<Text> {
    fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Text>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            // Text drawn clear (a panel's egui title, under its own header)
            // can't be seen to overlap anything.
            egui::Shape::Text(t) if t.galley.job.sections.iter().all(|s| s.format.color.a() == 0) => {}
            egui::Shape::Text(t) if !t.galley.text().trim().is_empty() => out.push(Text {
                text: t.galley.text().to_string(),
                rect: t.visual_bounding_rect(),
                clip,
            }),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

/// Where a folded `CollapsingHeader` arrow is drawn: egui paints it as a
/// small filled triangle pointing right. (Open, it points down, as does a
/// combo box's.)
fn closed_headers(shapes: &Shapes) -> Vec<Pos2> {
    fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Pos2>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Path(p) if p.points.len() == 3 && p.closed && p.fill != Color32::TRANSPARENT => {
                let mut pts = p.points.clone();
                pts.sort_by(|a, b| a.x.total_cmp(&b.x));
                let size = Rect::from_points(&pts).size();
                let right = (pts[0].x - pts[1].x).abs() < 0.5 && pts[2].x > pts[1].x + 2.0;
                let centre = Rect::from_points(&pts).center();
                if right && size.x < 16.0 && size.y < 16.0 && clip.contains(centre) {
                    out.push(centre);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

/// Where a combo box's arrow is drawn: a small filled triangle pointing
/// down. (An open `CollapsingHeader`'s points down too; a click on it just
/// folds the section.)
fn down_arrows(shapes: &Shapes) -> Vec<Pos2> {
    fn walk(shape: &egui::Shape, clip: Rect, out: &mut Vec<Pos2>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, clip, out)),
            egui::Shape::Path(p) if p.points.len() == 3 && p.closed && p.fill != Color32::TRANSPARENT => {
                let mut pts = p.points.clone();
                pts.sort_by(|a, b| a.y.total_cmp(&b.y));
                let size = Rect::from_points(&pts).size();
                let down = (pts[0].y - pts[1].y).abs() < 0.5 && pts[2].y > pts[1].y + 2.0;
                let centre = Rect::from_points(&pts).center();
                if down && size.x < 16.0 && size.y < 16.0 && clip.contains(centre) {
                    out.push(centre);
                }
            }
            _ => {}
        }
    }
    let mut out = Vec::new();
    for s in shapes {
        walk(&s.shape, s.clip_rect, &mut out);
    }
    out
}

/// Everything wrong with one frame of one window.
fn faults(rig: &Rig, shapes: &Shapes, when: &str) -> Vec<String> {
    let win = rig.rect();
    let mut out = Vec::new();
    let say = |what: String| format!("{:?} {when}: {what}", rig.win);
    if !SCREEN.contains_rect(win) {
        out.push(say(format!("window {win:?} runs off the {SCREEN:?} screen")));
    }
    let drawn: Vec<(Text, Rect)> = texts(shapes)
        .into_iter()
        .filter_map(|t| {
            let seen = t.rect.intersect(t.clip);
            seen.is_positive().then_some((t, seen))
        })
        .collect();
    for (t, _) in &drawn {
        if t.text.contains("use of") && t.text.contains(" ID ") {
            out.push(say(format!("egui ID clash: {}", t.text)));
        }
        // Only the side edges: a list scrolled partway cuts its rows at the
        // top and bottom, which is no fault.
        let past = t.rect.min.x < win.min.x - 0.5 || t.rect.max.x > win.max.x + 0.5;
        if past && !rig.win.scrolls_sideways() {
            out.push(say(format!("{:?} at {:?} runs past the window edge {win:?}", t.text, t.rect)));
        }
    }
    for (i, (a, ra)) in drawn.iter().enumerate() {
        for (b, rb) in &drawn[i + 1..] {
            let o = ra.intersect(*rb);
            if o.width() > 2.0 && o.height() > 2.0 {
                out.push(say(format!("{:?} {:?} overlaps {:?} {:?}", a.text, a.rect, b.text, b.rect)));
            }
        }
    }
    out
}

fn report(findings: Vec<String>) {
    assert!(findings.is_empty(), "{} findings:\n{}", findings.len(), findings.join("\n"));
}

/// Shown, left alone: nothing overlaps, runs off or clashes, and the
/// window holds its size frame after frame.
#[test]
fn every_window_is_clean_and_steady_at_rest() {
    let mut findings = Vec::new();
    for win in all() {
        let mut rig = Rig::new(win);
        let shapes = rig.settle();
        findings.extend(faults(&rig, &shapes, "at rest"));
        let before = rig.rect();
        rig.settle();
        let after = rig.rect();
        if (after.size() - before.size()).length() > 0.25 {
            findings.push(format!("{win:?}: creeps at rest, {before:?} → {after:?}"));
        }
    }
    report(findings);
}

/// Dragging one edge leaves the other dimension alone and lands where
/// dragged; dragging back returns the window to its size. (Wider, a window
/// sized by wrapped text may get shorter: it wraps onto fewer lines.)
#[test]
fn every_window_resizes_on_one_axis_at_a_time() {
    let mut findings = Vec::new();
    for win in all().into_iter().filter(|w| w.resizable()) {
        let mut rig = Rig::new(win);
        let start = rig.rect();
        rig.drag_right_edge(80.0);
        let wide = rig.rect();
        if wide.height() > start.height() + 0.5 {
            findings.push(format!("{win:?}: a sideways drag made it taller, {start:?} → {wide:?}"));
        }
        if (wide.width() - start.width() - 80.0).abs() > 3.0 {
            findings.push(format!("{win:?}: dragged 80 wider, went {start:?} → {wide:?}"));
        }
        rig.drag_right_edge(-80.0);
        let back = rig.rect();
        if (back.width() - start.width()).abs() > 3.0 || back.height() > start.height() + 0.5 {
            findings.push(format!("{win:?}: dragged back, {start:?} → {back:?}"));
        }
        rig.drag_bottom_edge(80.0);
        let tall = rig.rect();
        if (tall.width() - back.width()).abs() > 0.5 {
            findings.push(format!("{win:?}: a downward drag changed the width, {back:?} → {tall:?}"));
        }
        let shapes = rig.settle();
        findings.extend(faults(&rig, &shapes, "made taller"));
    }
    report(findings);
}

/// Pulled as narrow as it goes: what is left still doesn't overlap or spill.
#[test]
fn every_window_stays_clean_at_its_narrowest() {
    let mut findings = Vec::new();
    for win in all().into_iter().filter(|w| w.resizable()) {
        let mut rig = Rig::new(win);
        rig.drag_right_edge(-400.0);
        let shapes = rig.settle();
        findings.extend(faults(&rig, &shapes, "at its narrowest"));
    }
    report(findings);
}

/// A window's eight resize handles, by the sides each one moves: left,
/// right, top, bottom.
const HANDLES: [[bool; 4]; 8] = [
    [true, false, false, false],
    [false, true, false, false],
    [false, false, true, false],
    [false, false, false, true],
    [true, false, true, false],
    [false, true, true, false],
    [true, false, false, true],
    [false, true, false, true],
];

fn handle_name([l, r, t, b]: [bool; 4]) -> String {
    let names = [(t, "top"), (b, "bottom"), (l, "left"), (r, "right")];
    names.iter().filter(|(on, _)| *on).map(|(_, n)| *n).collect::<Vec<_>>().join("-")
}

/// The way that makes a window bigger, for the handle moving `sides`.
fn outward([l, r, t, b]: [bool; 4]) -> egui::Vec2 {
    let way = |less: bool, more: bool| f32::from(u8::from(more)) - f32::from(u8::from(less));
    egui::vec2(way(l, r), way(t, b))
}

/// The handle across from the one moving `sides`.
fn mirrored([l, r, t, b]: [bool; 4]) -> [bool; 4] {
    [r, l, b, t]
}

/// The edge of `r` that should have stayed where `start` had it and didn't,
/// if one: on each axis the side across from a held one, or, on an axis
/// not held, the left or top one (a window sized by wrapped text may still
/// change height as it narrows).
fn moved_edge(start: Rect, r: Rect, [l, _, t, _]: [bool; 4]) -> Option<&'static str> {
    let off = |a: f32, b: f32| (a - b).abs() > 0.5;
    if l && off(r.max.x, start.max.x) {
        Some("right edge")
    } else if !l && off(r.min.x, start.min.x) {
        Some("left edge")
    } else if t && off(r.max.y, start.max.y) {
        Some("bottom edge")
    } else if !t && off(r.min.y, start.min.y) {
        Some("top edge")
    } else {
        None
    }
}

fn same(a: Rect, b: Rect) -> bool {
    (a.min - b.min).length() <= 0.5 && (a.max - b.max).length() <= 0.5
}

/// The window's frame as painted: the biggest rect in the panel colour.
fn painted(shapes: &Shapes) -> Option<Rect> {
    fn walk(shape: &egui::Shape, out: &mut Option<Rect>) {
        match shape {
            egui::Shape::Vec(v) => v.iter().for_each(|s| walk(s, out)),
            egui::Shape::Rect(r) if r.fill == theme::bg_panel() => {
                if out.map_or(true, |o| r.rect.area() > o.area()) {
                    *out = Some(r.rect);
                }
            }
            _ => {}
        }
    }
    let mut out = None;
    for s in shapes {
        walk(&s.shape, &mut out);
    }
    out
}

impl Rig {
    /// Press the handle moving `sides` — just outside the window, in egui's
    /// grab band and clear of the title bar — and drag it `by` over `steps`
    /// frames. The window as painted each frame of the drag, and its rect
    /// once let go.
    fn drag_handle(&mut self, sides: [bool; 4], by: egui::Vec2, steps: usize) -> (Vec<Rect>, Rect) {
        let r = self.rect();
        let [l, rt, t, b] = sides;
        let x = if l { r.min.x - 2.0 } else if rt { r.max.x + 2.0 } else { r.center().x };
        let y = if t { r.min.y - 2.0 } else if b { r.max.y + 2.0 } else { r.center().y };
        let from = pos2(x, y);
        self.frame(vec![egui::Event::PointerMoved(from)]);
        let seen = |shapes: Shapes| painted(&shapes).expect("window painted");
        let mut held = vec![seen(self.frame(vec![button(from, true)]))];
        for i in 1..=steps {
            let at = from + by * (i as f32 / steps as f32);
            held.push(seen(self.frame(vec![egui::Event::PointerMoved(at)])));
        }
        self.frame(vec![button(from + by, false)]);
        self.frame(vec![egui::Event::PointerMoved(pos2(SCREEN.max.x - 2.0, SCREEN.max.y - 2.0))]);
        self.settle();
        (held, self.rect())
    }
}

/// Dragging an edge or a corner only ever resizes a window. Dragged on
/// past its narrowest, its widest or the screen's edge, the held edge stops
/// there and the rest stay put, every frame of the drag and once let go.
/// (egui 0.29 put a window held by its left or top edge where the pointer
/// was and then held it to its limits, so past them the far edge followed
/// the pointer and the window moved; and an edge dragged off the screen
/// was pushed back, moving the window the other way.)
#[test]
fn every_window_resize_stops_at_its_limits() {
    let mut findings = Vec::new();
    for win in all().into_iter().filter(|w| w.resizable()) {
        for sides in HANDLES {
            let mut rig = Rig::new(win);
            let out = outward(sides);
            // Far enough either way to pass any window's limit and the
            // screen's edge.
            for (way, by) in [("in", -out * 1200.0), ("out", out * 2000.0)] {
                let start = rig.rect();
                let (held, after) = rig.drag_handle(sides, by, 24);
                let say = |what: String| format!("{win:?} {} dragged {way}: {what}", handle_name(sides));
                if let Some((i, edge, r)) =
                    held.iter().enumerate().find_map(|(i, r)| moved_edge(start, *r, sides).map(|e| (i, e, r)))
                {
                    findings.push(say(format!("frame {i}: its {edge} moved, {start:?} → {r:?}")));
                }
                // Long past its limit by the end: holding still.
                let last = *held.last().unwrap();
                let tail = &held[held.len() - 4..];
                if !tail.iter().all(|r| same(*r, last)) {
                    findings.push(say(format!("still changing at the end: {tail:?}")));
                }
                if !SCREEN.contains_rect(last) {
                    findings.push(say(format!("off the screen at {last:?}")));
                }
                // Let go, it stays where it was and as wide; only its height
                // may still follow its content.
                if (after.min - last.min).length() > 0.5 || (after.width() - last.width()).abs() > 0.5 {
                    findings.push(say(format!("let go, it went {last:?} → {after:?}")));
                }
            }
        }
    }
    report(findings);
}

/// Short of its limits, every handle resizes the window as far as it is
/// dragged, the left and top ones just as the right and bottom ones do.
#[test]
fn every_handle_resizes_as_far_as_dragged() {
    let mut findings = Vec::new();
    for win in all().into_iter().filter(|w| w.resizable()) {
        let grown: Vec<egui::Vec2> = HANDLES
            .iter()
            .map(|&sides| {
                let mut rig = Rig::new(win);
                let start = rig.rect();
                let (_, after) = rig.drag_handle(sides, outward(sides) * 30.0, 6);
                after.size() - start.size()
            })
            .collect();
        for (i, &sides) in HANDLES.iter().enumerate() {
            let name = handle_name(sides);
            // Grabbed 2 outside the edge: egui puts the edge on the pointer.
            if outward(sides).x != 0.0 && (grown[i].x - 32.0).abs() > 1.0 {
                findings.push(format!("{win:?} {name}: dragged 32 wider, grew {:?}", grown[i]));
            }
            let m = HANDLES.iter().position(|&h| h == mirrored(sides)).unwrap();
            if (grown[i] - grown[m]).length() > 1.0 {
                findings.push(format!(
                    "{win:?} {name}: grew {:?}, the {} handle {:?}",
                    grown[i],
                    handle_name(HANDLES[m]),
                    grown[m]
                ));
            }
        }
    }
    report(findings);
}

/// Every folded section opened: nothing overlaps or spills, the window holds
/// steady, and it gets no wider than it opened at — a section is laid out to
/// the window, not the other way round.
#[test]
fn every_window_is_clean_with_its_sections_open() {
    let mut findings = Vec::new();
    for win in all() {
        let mut rig = Rig::new(win);
        let start = rig.rect();
        rig.open_sections();
        let shapes = rig.settle();
        findings.extend(faults(&rig, &shapes, "sections open"));
        let open = rig.rect();
        if open.width() > start.width() + 0.5 {
            findings.push(format!("{win:?}: opening its sections widened it, {start:?} → {open:?}"));
        }
        rig.settle();
        let later = rig.rect();
        if (later.size() - open.size()).length() > 0.25 {
            findings.push(format!("{win:?}: creeps with sections open, {open:?} → {later:?}"));
        }
    }
    report(findings);
}

/// A busier project — more layers, long names, cleanup chains, a group,
/// faded layers, a long scene, camera keys, a brush with many sizes
/// remembered, brush values a drag left unrounded — leaves every window the
/// size it was, and still clean.
#[test]
fn a_busy_project_leaves_every_window_its_size() {
    type Step = (&'static str, fn(&mut AppState));
    let steps: [Step; 12] = [
        ("12 more layers", |s| {
            for k in 0..12 {
                s.project.add_layer();
                let i = s.project.current_layer;
                s.project.layers[i].name = format!("Layer {k}");
            }
        }),
        ("a long layer name", |s| {
            let i = s.project.current_layer;
            s.project.layers[i].name = "Character A, left arm: cleanup pass 3 (final)".into();
        }),
        ("a cleanup chain", |s| {
            for _ in 0..3 {
                s.add_cleanup_layer(s.project.current_layer);
            }
        }),
        ("fill lines and keys from a long name", |s| {
            let i = s.project.current_layer;
            s.project.layers[0].lines_from = Some(i);
            s.project.layers[0].keys_from = Some(s.project.layers[i].uid);
            s.project.current_layer = 0;
        }),
        ("a group", |s| {
            let other = s.project.layers[0].uid;
            s.selected_layers.insert(other);
            s.group_selected_layers();
        }),
        ("faded layers, the long name's too", |s| {
            for l in &mut s.project.layers {
                l.opacity = 0.35;
            }
        }),
        ("blend modes and alpha locks, the long name's too", |s| {
            let modes = crate::doc::blend::BlendMode::ALL;
            for (k, l) in s.project.layers.iter_mut().filter(|l| !l.is_group()).enumerate() {
                l.blend = modes[1 + k % (modes.len() - 1)];
                l.alpha_lock = true;
            }
        }),
        ("240 frames", |s| s.project.ensure_frame_count(240)),
        ("brush values a drag left unrounded", |s| {
            s.brush.radius = 16.892_37;
            s.brush.opacity = 0.922_54;
        }),
        ("the largest brush size, a decimal short", |s| s.brush.radius = 127.9),
        ("many brush sizes remembered", |s| {
            let m = crate::app::brush_sizes::SizeMemory {
                recent: vec![0.5, 3.3, 12.5, 64.0, 127.9],
                pinned: vec![1.0, 2.5, 7.5, 100.0, 128.0],
            };
            s.brush_sizes = vec![m.clone(); 16];
            for p in &mut s.pens {
                p.sizes = m.clone();
            }
        }),
        ("camera keys", |s| {
            for f in [0, 12, 48, 200] {
                s.project.current_frame = f;
                s.add_camera_key();
            }
            s.project.current_frame = 0;
        }),
    ];
    let mut findings = Vec::new();
    // Its list of the stack's rows is meant to grow with the stack.
    for win in all().into_iter().filter(|w| !matches!(w, Win::ExportPasses(_))) {
        let mut rig = Rig::new(win);
        let start = rig.rect();
        for (what, step) in &steps {
            step(&mut rig.state);
            let shapes = rig.settle();
            let now = rig.rect();
            if now.width() > start.width() + 0.5 || now.height() > start.height() + 0.5 {
                findings.push(format!("{win:?}: {what} grew it, {start:?} → {now:?}"));
            }
            findings.extend(faults(&rig, &shapes, &format!("after {what}")));
        }
    }
    report(findings);
}

/// Every combo box opened, one at a time, with every section open: its list
/// lands on the screen, and the window under it keeps its width.
#[test]
fn every_combo_box_opens_on_screen() {
    // Keys on the current frame, so the ease lists are live.
    let open = |win| {
        let mut rig = Rig::new(win);
        rig.state.add_camera_key();
        rig.state.add_transform_key();
        rig.open_sections();
        rig
    };
    let mut findings = Vec::new();
    let mut opened = 0;
    for win in all() {
        let mut rig = open(win);
        let shapes = rig.settle();
        let top = rig.rect().min.y + 32.0;
        let arrows: Vec<Pos2> = down_arrows(&shapes).into_iter().filter(|p| p.y > top).collect();
        for at in arrows {
            let mut rig = open(win);
            let before = rig.rect();
            rig.frame(vec![egui::Event::PointerMoved(at), button(at, true)]);
            rig.frame(vec![button(at, false)]);
            for _ in 0..10 {
                rig.frame(vec![]);
            }
            let layers: Vec<egui::LayerId> = rig.ctx.memory(|m| {
                m.areas()
                    .visible_layer_ids()
                    .into_iter()
                    .filter(|l| l.order == egui::Order::Foreground)
                    .collect()
            });
            let popups: Vec<Rect> = layers
                .iter()
                .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
                .collect();
            opened += popups.len();
            for p in popups {
                if !SCREEN.expand(0.5).contains_rect(p) {
                    findings.push(format!("{win:?}: the list from {at:?} at {p:?} runs off screen"));
                }
            }
            let after = rig.rect();
            if after.width() > before.width() + 0.5 {
                findings.push(format!("{win:?}: opening the list at {at:?} widened it, {before:?} → {after:?}"));
            }
        }
    }
    assert!(opened >= 7, "only {opened} lists opened: the arrow search went blind");
    report(findings);
}

/// The whole UI at common screen sizes: every window on screen, and no
/// ID clashes between windows.
#[test]
fn the_whole_ui_fits_common_screens() {
    let mut findings = Vec::new();
    for size in [pos2(1280.0, 720.0), pos2(1920.0, 1080.0), pos2(2560.0, 1440.0)] {
        let screen = Rect::from_min_max(Pos2::ZERO, size);
        let mut state = AppState::for_test();
        state.load_project(crate::doc::project::Project::new(1920, 1080, 24.0), None);
        state.show_panels = true;
        let ctx = egui::Context::default();
        crate::ui::theme::install(&ctx);
        let mut shapes = Shapes::new();
        for _ in 0..40 {
            let raw = egui::RawInput {
                screen_rect: Some(screen),
                ..Default::default()
            };
            shapes = ctx.run(raw, |ctx| draw(&mut state, ctx)).shapes;
        }
        for t in texts(&shapes) {
            if t.text.contains("use of") && t.text.contains(" ID ") {
                findings.push(format!("{size:?}: egui ID clash: {}", t.text));
            }
        }
        let windows: Vec<egui::LayerId> = ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Middle)
                .collect()
        });
        for l in windows {
            let r = egui::AreaState::load(&ctx, l.id).expect("laid out").rect();
            if !screen.expand(0.5).contains_rect(r) {
                findings.push(format!("{size:?}: window {:?} at {r:?} runs off screen", l.id));
            }
        }
    }
    report(findings);
}


/// However narrow the Brush panel goes, the H/S/L fields stay clear of the
/// Paste button after them, and the backdrop row keeps its colour and
/// opacity. (Their frames, not their text, would collide, which the overlap
/// sweep doesn't see.)
#[test]
fn the_brush_panel_keeps_its_rows_apart_at_its_narrowest() {
    let mut rig = Rig::new(Win::Panel(PanelId::Brush));
    rig.drag_right_edge(-400.0);
    let shapes = rig.settle();
    let t = texts(&shapes);
    let paste = t
        .iter()
        .find(|t| t.text == egui_phosphor::regular::CLIPBOARD_TEXT)
        .expect("Paste is drawn")
        .rect;
    let fields: Vec<&Text> = t
        .iter()
        .filter(|f| (f.rect.center().y - paste.center().y).abs() < 8.0 && (f.text.ends_with('%') || f.text.ends_with('\u{b0}')))
        .collect();
    assert_eq!(fields.len(), 3, "H, S and L on Paste's row");
    for f in fields {
        // The field's padding and the button's together, at the least.
        assert!(f.rect.max.x + 12.0 <= paste.min.x, "{:?} at {:?} runs into Paste at {paste:?}", f.text, f.rect);
    }
    assert!(t.iter().any(|f| f.text == "100%"), "the backdrop's opacity is still there");
}

/// What `rig` draws, painted on the CPU into an image cropped to its window:
/// egui's meshes over the theme background, at `ppp` pixels a point. For
/// looking at a layout without starting the app, which would share the
/// real config folder.
fn snapshot(rig: &mut Rig, ppp: f32) -> image::RgbaImage {
    let crop = rig.rect().expand(4.0);
    snapshot_of(rig, ppp, crop)
}

/// [`snapshot`], cropped to `crop` rather than to the window: for a window
/// with a menu open beside it.
fn snapshot_of(rig: &mut Rig, ppp: f32, crop: Rect) -> image::RgbaImage {
    rig.ctx.set_pixels_per_point(ppp);
    rig.settle();
    let raw = egui::RawInput {
        screen_rect: Some(SCREEN),
        ..Default::default()
    };
    let (win, state) = (rig.win, &mut rig.state);
    let out = rig.ctx.run(raw, |ctx| win.show(state, ctx));
    let prims = rig.ctx.tessellate(out.shapes, out.pixels_per_point);
    let font = rig.ctx.fonts(|f| f.image());
    let (fw, fh) = (font.width(), font.height());
    let tex: Vec<Color32> = font.srgba_pixels(None).collect();
    let win_r = crop;
    let (x0, y0) = ((win_r.min.x * ppp).floor() as i32, (win_r.min.y * ppp).floor() as i32);
    let (w, h) = ((win_r.width() * ppp).ceil() as i32, (win_r.height() * ppp).ceil() as i32);
    let bg = theme::palette().bg_base;
    let mut px: Vec<[f32; 4]> = vec![
        [bg.r() as f32 / 255.0, bg.g() as f32 / 255.0, bg.b() as f32 / 255.0, 1.0];
        (w * h) as usize
    ];
    for p in prims {
        let egui::epaint::Primitive::Mesh(m) = p.primitive else { continue };
        let textured = m.texture_id == egui::TextureId::default();
        let clip = p.clip_rect;
        for t in m.indices.chunks(3) {
            let v = [&m.vertices[t[0] as usize], &m.vertices[t[1] as usize], &m.vertices[t[2] as usize]];
            let q = v.map(|v| (v.pos.x * ppp - x0 as f32, v.pos.y * ppp - y0 as f32));
            let area = (q[1].0 - q[0].0) * (q[2].1 - q[0].1) - (q[2].0 - q[0].0) * (q[1].1 - q[0].1);
            if area.abs() < 1e-6 {
                continue;
            }
            let lo_x = q.iter().map(|p| p.0).fold(f32::MAX, f32::min).max(clip.min.x * ppp - x0 as f32).max(0.0) as i32;
            let hi_x = q.iter().map(|p| p.0).fold(f32::MIN, f32::max).min(clip.max.x * ppp - x0 as f32).min(w as f32 - 1.0) as i32;
            let lo_y = q.iter().map(|p| p.1).fold(f32::MAX, f32::min).max(clip.min.y * ppp - y0 as f32).max(0.0) as i32;
            let hi_y = q.iter().map(|p| p.1).fold(f32::MIN, f32::max).min(clip.max.y * ppp - y0 as f32).min(h as f32 - 1.0) as i32;
            for y in lo_y..=hi_y {
                for x in lo_x..=hi_x {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    let edge = |a: (f32, f32), b: (f32, f32)| ((b.0 - a.0) * (cy - a.1) - (b.1 - a.1) * (cx - a.0)) / area;
                    let b = [edge(q[1], q[2]), edge(q[2], q[0]), edge(q[0], q[1])];
                    if b.iter().any(|&k| k < -1e-4) {
                        continue;
                    }
                    let mut c = [0f32; 4];
                    for (k, vert) in v.iter().enumerate() {
                        let a = vert.color.to_array();
                        for i in 0..4 {
                            c[i] += b[k] * a[i] as f32 / 255.0;
                        }
                    }
                    if textured {
                        let u = (b[0] * v[0].uv.x + b[1] * v[1].uv.x + b[2] * v[2].uv.x) * fw as f32;
                        let vv = (b[0] * v[0].uv.y + b[1] * v[1].uv.y + b[2] * v[2].uv.y) * fh as f32;
                        let s = tex[(vv as usize).min(fh - 1) * fw + (u as usize).min(fw - 1)].to_array();
                        for i in 0..4 {
                            c[i] *= s[i] as f32 / 255.0;
                        }
                    }
                    // Premultiplied, over what is there.
                    let d = &mut px[(y * w + x) as usize];
                    for i in 0..4 {
                        d[i] = c[i] + d[i] * (1.0 - c[3]);
                    }
                }
            }
        }
    }
    let bytes: Vec<u8> = px.iter().flat_map(|p| p.map(|c| (c.clamp(0.0, 1.0) * 255.0).round() as u8)).collect();
    image::RgbaImage::from_raw(w as u32, h as u32, bytes).expect("sized to fit")
}

/// A floor and one guide of every other kind, spread out so each shows —
/// the curved ones last, each a box round the middle, so they are drawn on
/// their own.
fn guide_set() -> Vec<crate::tools::perspective::PerspectiveGrid> {
    use crate::tools::perspective::{GridKind, PerspectiveGrid};
    let at = |kind, d: [f32; 2]| {
        let mut g = PerspectiveGrid::fresh(kind);
        g.translate(d);
        g
    };
    let mut ruler = at(GridKind::Ruler, [0.45, 0.32]);
    ruler.infinite_ruler = true;
    let mut ring = at(GridKind::Ellipse, [0.55, -0.15]);
    ring.rings = true;
    ring.centre_lines = true;
    // Squashed into a floor-like quad: a circle in perspective.
    ring.corners[0][0] += 0.06;
    ring.corners[1][0] -= 0.06;
    let mut tilt = PerspectiveGrid::fresh(GridKind::PanVertical);
    tilt.bend = 0.6;
    let mut round = PerspectiveGrid::fresh(GridKind::PanLoop);
    round.bend = -0.4;
    vec![
        PerspectiveGrid::preset(crate::tools::perspective::Preset::TwoPoint),
        ruler,
        at(GridKind::Parallel, [-0.55, -0.3]),
        at(GridKind::Point, [0.0, -0.05]),
        ring,
        PerspectiveGrid::fresh(GridKind::PanHorizontal),
        tilt,
        round,
        PerspectiveGrid::fresh(GridKind::Fisheye),
    ]
}

/// Writes the Brush panel and Settings as PNGs into `SNAPSHOT_DIR`, for a
/// look at the layout. `SNAPSHOT_DIR=... cargo test -- --ignored snapshots`
#[test]
#[ignore]
fn snapshots() {
    let Some(dir) = std::env::var_os("SNAPSHOT_DIR").map(std::path::PathBuf::from) else {
        return;
    };
    // In the scheme a fresh install starts in, or the one SNAPSHOT_SCHEME
    // names (graphite, midnight, paper).
    let scheme = std::env::var("SNAPSHOT_SCHEME").unwrap_or_default();
    let scheme = theme::Scheme::from_prefs(&scheme, theme::Scheme::Studio);
    theme::apply(&egui::Context::default(), scheme.palette(theme::BaseColors::default()));
    // Blender: the grab dialog, File ▸ Blender open, linked, and Settings.
    let mut rig = Rig::new(Win::BlenderGrab);
    rig.state.blender.fake_peer("5.3.0", "shot_010_layout.blend");
    snapshot(&mut rig, 2.0).save(dir.join("blender_grab.png")).unwrap();
    // Set to grab past the timeline's end: the note says it grows.
    let mut rig = Rig::new(Win::BlenderGrab);
    rig.state.blender.fake_peer("5.3.0", "shot_010_layout.blend");
    if let Some(d) = &mut rig.state.blender.dialog {
        (d.to_end, d.to, d.every, d.half) = (false, 96, 2, true);
    }
    snapshot(&mut rig, 2.0).save(dir.join("blender_grab_past_end.png")).unwrap();
    let mut rig = Rig::new(Win::Menu);
    rig.state.blender.fake_peer("5.3.0", "shot_010_layout.blend");
    // At the picture's scale from the start: changing it later lays the
    // menu out again away from where the pointer hovers.
    rig.ctx.set_pixels_per_point(2.0);
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let shapes = rig.settle();
    let file = texts(&shapes).into_iter().find(|t| t.text.ends_with("File")).expect("the File menu").rect.center();
    rig.frame(vec![egui::Event::PointerMoved(file), press(file, true)]);
    rig.frame(vec![press(file, false)]);
    let shapes = rig.settle();
    let item = texts(&shapes).into_iter().find(|t| t.text.ends_with("Blender")).expect("the Blender item").rect.center();
    rig.frame(vec![egui::Event::PointerMoved(item)]);
    rig.settle();
    let menus = rig.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
            .fold(Rect::NOTHING, |a, b| a.union(b))
    });
    // Wide enough for the submenu, which opens beside the menu.
    let wide = Rect::from_min_max(menus.min, egui::pos2(menus.max.x + 300.0, menus.max.y));
    snapshot_of(&mut rig, 2.0, wide.expand(4.0)).save(dir.join("blender_menu.png")).unwrap();
    let mut rig = Rig::new(Win::Settings(SettingsTab::General));
    rig.state.blender.fake_peer("5.3.0", "shot_010_layout.blend");
    snapshot(&mut rig, 1.0).save(dir.join("blender_settings.png")).unwrap();

    // Symmetry: the Symmetrize window, Edit ▸ Symmetry open, and the axis.
    let mut rig = Rig::new(Win::Symmetrize);
    snapshot(&mut rig, 2.0).save(dir.join("symmetrize.png")).unwrap();
    let mut rig = Rig::new(Win::Menu);
    rig.state.symmetry.left_right = true;
    rig.state.symmetry.radial = 8;
    let press = |pos, pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let shapes = rig.settle();
    let edit = texts(&shapes).into_iter().find(|t| t.text.ends_with("Edit")).expect("the Edit menu").rect.center();
    rig.frame(vec![egui::Event::PointerMoved(edit), press(edit, true)]);
    rig.frame(vec![press(edit, false)]);
    let shapes = rig.settle();
    let item = texts(&shapes).into_iter().find(|t| t.text.ends_with("Symmetry")).expect("the Symmetry item").rect.center();
    rig.frame(vec![egui::Event::PointerMoved(item)]);
    rig.settle();
    let menus = rig.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
            .fold(Rect::NOTHING, |a, b| a.union(b))
    });
    snapshot_of(&mut rig, 2.0, menus.expand(4.0)).save(dir.join("symmetry_menu.png")).unwrap();
    let mut rig = Rig::new(Win::Progress);
    let strips = Rect::from_center_size(egui::pos2(SCREEN.center().x, SCREEN.max.y - 150.0), egui::vec2(420.0, 130.0));
    snapshot_of(&mut rig, 2.0, strips).save(dir.join("progress.png")).unwrap();
    let mut rig = Rig::new(Win::SymmetryAxis);
    rig.state.symmetry.left_right = true;
    rig.state.symmetry.radial_on = true;
    rig.state.symmetry.radial = 6;
    rig.state.symmetry.angle = 0.2;
    rig.state.symmetry.centre = Some([800.0, 500.0]);
    snapshot_of(&mut rig, 1.0, SCREEN).save(dir.join("symmetry_axis.png")).unwrap();
    rig.state.symmetry = Default::default();
    rig.state.show_symmetrize = true;
    snapshot_of(&mut rig, 1.0, SCREEN).save(dir.join("symmetrize_axis.png")).unwrap();
    // A harmony set with two points locked, and recent colours.
    let mut rig = Rig::new(Win::Panel(PanelId::Brush));
    rig.state.harmony.set_scheme(crate::color::Harmony::Analogous);
    rig.state.harmony.toggle_lock(0);
    rig.state.harmony.toggle_lock(3);
    rig.state.recent_colors = vec![[200, 60, 40], [40, 60, 200], [240, 220, 60]];
    snapshot(&mut rig, 2.0).save(dir.join("brush_locks.png")).unwrap();
    let mut rig = Rig::new(Win::Panel(PanelId::Brush));
    rig.state.palette = vec![[250, 200, 40], [10, 10, 10], [24, 32, 30], [30, 52, 40], [230, 215, 190], [90, 90, 90], [245, 240, 230]];
    rig.state.set_brush_color([83, 63, 4]);
    snapshot(&mut rig, 2.0).save(dir.join("brush.png")).unwrap();
    // The pencil's own near-black: every point stacks, the labels don't.
    let mut dark = Rig::new(Win::Panel(PanelId::Brush));
    dark.state.set_brush_color([20, 20, 20]);
    snapshot(&mut dark, 2.0).save(dir.join("brush_dark.png")).unwrap();
    rig.state.set_wheel_pinned(true);
    snapshot(&mut rig, 2.0).save(dir.join("brush_pinned.png")).unwrap();
    // A swatch from outside the set: the set stays, nothing lit.
    rig.state.set_brush_color([230, 215, 190]);
    snapshot(&mut rig, 2.0).save(dir.join("brush_pinned_off_set.png")).unwrap();
    rig.state.set_wheel_pinned(false);
    rig.drag_right_edge(-400.0);
    snapshot(&mut rig, 2.0).save(dir.join("brush_narrowest.png")).unwrap();
    // The Color mix panel with a cell picked, and the Brush panel with it
    // open, in the other colour formats.
    use crate::color::{set_color_format, ColorFormat};
    for f in ColorFormat::ALL {
        set_color_format(f);
        let mut rig = Rig::new(Win::Panel(PanelId::Mix));
        let rgb = rig.state.color_mix.pick(4, 3);
        rig.state.set_brush_color(rgb);
        snapshot(&mut rig, 2.0).save(dir.join(format!("mix_{}.png", f.key()))).unwrap();
        let mut rig = Rig::new(Win::Panel(PanelId::Brush));
        rig.state.set_panel_shown(PanelId::Mix, true);
        rig.state.set_brush_color(rgb);
        snapshot(&mut rig, 2.0).save(dir.join(format!("brush_{}.png", f.key()))).unwrap();
    }
    set_color_format(ColorFormat::default());
    for tab in SettingsTab::ALL {
        let mut rig = Rig::new(Win::Settings(tab));
        snapshot(&mut rig, 1.5).save(dir.join(format!("settings_{}.png", tab.key()))).unwrap();
    }
    // The unsaved-work prompts.
    // Pie menus: Tools with the pen over Fill, then Tool options on the
    // Lasso and the brush sizes.
    {
        use crate::app::PieVia;
        use crate::input::pie::PieId;
        let c = SCREEN.center();
        let around = Rect::from_center_size(c, egui::vec2(350.0, 350.0));
        let mut rig = Rig::new(Win::Pie);
        rig.state.shortcuts.set(Action::PieTools, crate::input::shortcuts::KeyCombo::shift(egui::Key::E));
        rig.state.open_pie(PieId::Tools, c, PieVia::Sticky);
        rig.state.pie_hover(c + egui::vec2(90.0, 0.0));
        snapshot_of(&mut rig, 2.0, around).save(dir.join("pie_tools.png")).unwrap();
        rig.state.dispatch(Action::ToolLasso);
        rig.state.open_pie(PieId::ToolOptions, c, PieVia::Sticky);
        rig.state.pie_hover(c + egui::vec2(-64.0, 64.0));
        snapshot_of(&mut rig, 2.0, around).save(dir.join("pie_tool_options_lasso.png")).unwrap();
        rig.state.dispatch(Action::ToolPencil);
        for r in [2.0, 4.0, 8.0, 16.0, 40.0] {
            rig.state.toggle_pinned_size(r);
        }
        rig.state.brush.radius = 8.0;
        rig.state.open_pie(PieId::Sizes, c, PieVia::Sticky);
        snapshot_of(&mut rig, 2.0, around).save(dir.join("pie_sizes.png")).unwrap();
    }
    // The Edit menu, and the File menu with each of its submenus open.
    for (menu, item) in
        [("Edit", ""), ("File", "Open recent"), ("File", "Import"), ("File", "Export"), ("File", "Krita"), ("File", "Blender")]
    {
        let mut rig = Rig::new(Win::Menu);
        rig.state.blender.fake_peer("5.3.0", "shot_010_layout.blend");
        rig.state.recent_projects =
            ["ep1/shot_010_rough", "ep1/shot_020", "ep2/walk_cycle"].map(|n| format!("X:/{n}.anim").into()).to_vec();
        rig.ctx.set_pixels_per_point(2.0);
        for name in [menu, item].into_iter().filter(|n| !n.is_empty()) {
            let shapes = rig.settle();
            let at = texts(&shapes).into_iter().find(|t| t.text.ends_with(name)).expect(name).rect.center();
            rig.click(at);
        }
        let menus = rig.ctx.memory(|m| {
            m.areas()
                .visible_layer_ids()
                .into_iter()
                .filter(|l| l.order == egui::Order::Foreground)
                .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
                .fold(Rect::NOTHING, |a, b| a.union(b))
        });
        let wide = Rect::from_min_max(menus.min, egui::pos2(menus.max.x + 300.0, menus.max.y));
        let name = format!("menu_{menu}_{}.png", item.replace(' ', "_")).to_lowercase();
        snapshot_of(&mut rig, 2.0, wide.expand(4.0)).save(dir.join(name)).unwrap();
    }
    for tool in [ActiveTool::Liquify, ActiveTool::Lasso, ActiveTool::Perspective, ActiveTool::Fill] {
        let mut rig = Rig::new(Win::ToolPanel(tool));
        snapshot(&mut rig, 2.0).save(dir.join(format!("tools_{tool:?}.png").to_lowercase())).unwrap();
    }
    // Edits reaching picked drawings, one of them used again further on.
    for (win, name) in [
        (Win::ToolPanel(ActiveTool::Liquify), "reach_liquify.png"),
        (Win::ToolPanel(ActiveTool::Lasso), "reach_lasso.png"),
        (Win::Symmetrize, "reach_symmetrize.png"),
    ] {
        let mut rig = Rig::new(win);
        {
            let p = &mut rig.state.project;
            p.ensure_active_cell();
            for _ in 0..5 {
                p.add_frame();
                p.insert_blank_key_here();
            }
            p.layers[0].exposures[5] = p.layers[0].exposures[1];
            p.goto(0);
        }
        rig.state.reach = crate::app::Reach::Picked;
        rig.state.track_sel = [(0, 1), (0, 2), (0, 3)].into_iter().collect();
        snapshot(&mut rig, 2.0).save(dir.join(name)).unwrap();
    }
    // A Ribbon brush changed, its name being typed for Save as new.
    let mut rig = Rig::new(Win::BrushSettings);
    crate::ui::brush_picker::pick(&mut rig.state, "app/G-Pen");
    rig.state.brush.noise = 0.4;
    rig.state.brush_search = "nothing".into();
    let shapes = rig.settle();
    let at = texts(&shapes).into_iter().find(|t| t.text == "Save as new…").expect("Save as new").rect.center();
    rig.click(at);
    snapshot(&mut rig, 2.0).save(dir.join("brush_settings_save.png")).unwrap();
    let mut rig = Rig::new(Win::Panel(PanelId::Camera));
    snapshot(&mut rig, 2.0).save(dir.join("camera.png")).unwrap();
    // A loop over part of the timeline, with transform keys on it.
    let mut rig = Rig::new(Win::Panel(PanelId::Timeline));
    {
        let p = &mut rig.state.project;
        p.ensure_frame_count(24);
        p.set_loop(4, 13);
        for f in [2, 8, 14] {
            p.layers[0].set_transform_key(f, Default::default());
        }
    }
    snapshot(&mut rig, 2.0).save(dir.join("timeline_loop.png")).unwrap();
    // A box being drawn over drawings on two layers, one picked before it.
    let mut rig = Rig::new(Win::Panel(PanelId::Timeline));
    {
        let p = &mut rig.state.project;
        p.add_layer();
        p.ensure_frame_count(24);
        for li in 0..2 {
            p.current_layer = li;
            for f in [4 + li, 8, 12 + li, 18] {
                p.goto(f);
                p.insert_blank_key_here();
            }
        }
        for c in &mut p.cells {
            std::sync::Arc::make_mut(c).pixels_mut()[..4].fill(255);
        }
        p.goto(2);
    }
    rig.state.track_sel = [(0, 18)].into_iter().collect();
    rig.settle();
    let r = rig.rect();
    let (from, to) = (egui::pos2(r.min.x + 190.0, r.min.y + 185.0), egui::pos2(r.min.x + 390.0, r.min.y + 120.0));
    rig.ctx.set_pixels_per_point(2.0);
    rig.settle();
    let press = egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: egui::Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(from), press]);
    for i in 1..=4 {
        rig.frame(vec![egui::Event::PointerMoved(from + (to - from) * (i as f32 / 4.0))]);
    }
    snapshot(&mut rig, 2.0).save(dir.join("timeline_box.png")).unwrap();
    let mut rig = Rig::new(Win::Unsaved);
    snapshot(&mut rig, 2.0).save(dir.join("unsaved.png")).unwrap();
    let mut rig = Rig::new(Win::Recovery);
    snapshot(&mut rig, 2.0).save(dir.join("recovery.png")).unwrap();
    // The export dialog writing passes, with its warnings.
    let mut rig = Rig::new(Win::ExportPasses(ExportKind::Mp4));
    snapshot(&mut rig, 2.0).save(dir.join("export_passes.png")).unwrap();
    // Replace color, with a range and a selection.
    let mut rig = Rig::new(Win::Recolor);
    (rig.state.recolor.from, rig.state.recolor.to) = ([200, 40, 40], [40, 80, 220]);
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("recolor.png")).unwrap();
    // Blend modes: their marks on the rows, then the menu open.
    let mut rig = Rig::new(Win::Panel(PanelId::Layers));
    {
        use crate::doc::blend::BlendMode;
        let p = &mut rig.state.project;
        p.add_layer();
        p.add_layer();
        p.add_layer();
        p.layers[1].name = "Shadows".into();
        p.layers[1].blend = BlendMode::Multiply;
        p.layers[2].name = "Rim light".into();
        p.layers[2].blend = BlendMode::Screen;
        p.layers[2].opacity = 0.6;
        p.layers[3].name = "Glow, cleanup pass two".into();
        p.layers[3].blend = BlendMode::Add;
        p.layers[3].alpha_lock = true;
        p.layers[3].opacity = 0.8;
        // Linked both ways, and one link on another row.
        p.layers[1].lines_from = Some(3);
        p.layers[1].keys_from = Some(p.layers[2].uid);
        p.layers[2].lines_from = Some(3);
        p.current_layer = 1;
    }
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("layers_blend.png")).unwrap();
    let shapes = rig.settle();
    let combo = texts(&shapes)
        .into_iter()
        .filter(|t| t.text.contains("Multiply"))
        .min_by(|a, b| a.rect.min.y.total_cmp(&b.rect.min.y))
        .expect("the blend menu")
        .rect
        .center();
    rig.click(combo);
    rig.settle();
    let menu = rig.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
            .fold(rig.rect(), |a, b| a.union(b))
    });
    snapshot_of(&mut rig, 2.0, menu.expand(4.0)).save(dir.join("layers_blend_menu.png")).unwrap();

    // A layer reusing drawings: numbered bars, then the Drawing picker open
    // on one. Thumbnails come out as blank cards here: this draws text and
    // shapes, not images.
    let mut rig = Rig::new(Win::Panel(PanelId::Timeline));
    {
        let p = &mut rig.state.project;
        p.ensure_frame_count(24);
        p.layers[0].exposures.iter_mut().for_each(|e| *e = None);
        let mut ids = Vec::new();
        for f in [0, 4, 8] {
            let id = p.alloc_cell_for(0);
            p.cell_mut(id).unwrap().pixels_mut()[3] = 255;
            p.layers[0].set_key(f, id);
            ids.push(id);
        }
        p.layers[0].set_key(12, ids[0]);
        p.layers[0].set_key(16, ids[1]);
        p.layers[0].set_key(20, ids[0]);
    }
    rig.state.track_frame_w = 14.0;
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("timeline_reuse.png")).unwrap();
    let shapes = rig.settle();
    let bar = texts(&shapes).into_iter().find(|t| t.text == "3").expect("drawing 3's bar").rect.center();
    let right = |pressed| egui::Event::PointerButton {
        pos: bar,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(bar), right(true)]);
    rig.frame(vec![right(false)]);
    let shapes = rig.settle();
    let item = texts(&shapes).into_iter().find(|t| t.text == "Drawing").expect("the Drawing item").rect.center();
    rig.frame(vec![egui::Event::PointerMoved(item)]);
    rig.settle();
    let menu = rig.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
            .fold(rig.rect(), |a, b| a.union(b))
    });
    snapshot_of(&mut rig, 2.0, menu.expand(4.0)).save(dir.join("drawing_picker.png")).unwrap();

    // A grid's settings, with Fill canvas's rows showing, pulled tall
    // enough to show the whole of it.
    let mut rig = Rig::new(Win::GridSettings);
    rig.drag_corner_down(600.0);
    snapshot(&mut rig, 2.0).save(dir.join("grid_settings.png")).unwrap();
    // …and scrolled to its end, its folded sections open.
    let at = rig.rect().center();
    let wheel = egui::Event::MouseWheel {
        unit: egui::MouseWheelUnit::Point,
        delta: egui::vec2(0.0, -4000.0),
        modifiers: egui::Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(at), wheel.clone()]);
    rig.open_sections();
    rig.frame(vec![egui::Event::PointerMoved(at), wheel]);
    snapshot(&mut rig, 2.0).save(dir.join("grid_settings_end.png")).unwrap();
    // Each other guide kind's settings, the Grid tool's list of them all,
    // and how they paint on the canvas.
    let guides = guide_set();
    for (i, g) in guides.iter().enumerate().skip(1) {
        let mut rig = Rig::new(Win::GridSettings);
        rig.state.perspective.grids = guides.clone();
        rig.state.perspective.ensure_ids();
        rig.state.perspective.active = i;
        rig.settle();
        rig.drag_corner_down(600.0);
        let name = g.kind.row_name().to_lowercase();
        snapshot(&mut rig, 2.0).save(dir.join(format!("guide_settings_{name}_{i}.png"))).unwrap();
    }
    let mut rig = Rig::new(Win::ToolPanel(ActiveTool::Perspective));
    rig.state.perspective.grids = guides.clone();
    rig.state.perspective.ensure_ids();
    rig.state.perspective.grids[2].magnet = false;
    rig.settle();
    rig.drag_corner_down(600.0);
    snapshot(&mut rig, 2.0).save(dir.join("guide_list.png")).unwrap();
    let (straight, curved): (Vec<_>, Vec<_>) = guides.iter().cloned().partition(|g| !g.kind.is_curved());
    for tool in [ActiveTool::Perspective, ActiveTool::Pen(0)] {
        let name = if tool == ActiveTool::Perspective { "edit" } else { "draw" };
        let mut rig = Rig::new(Win::Guides);
        rig.state.perspective.grids = straight.clone();
        rig.state.perspective.ensure_ids();
        rig.state.perspective.show = true;
        rig.state.perspective.active = 1;
        rig.state.set_tool(tool);
        snapshot_of(&mut rig, 1.0, SCREEN).save(dir.join(format!("guides_{name}.png"))).unwrap();
        // Each curved guide alone: it covers the canvas.
        for g in &curved {
            let mut rig = Rig::new(Win::Guides);
            rig.state.perspective.grids = vec![g.clone()];
            rig.state.perspective.ensure_ids();
            rig.state.perspective.show = true;
            rig.state.set_tool(tool);
            let kind = format!("{:?}", g.kind).to_lowercase();
            snapshot_of(&mut rig, 1.0, SCREEN).save(dir.join(format!("guides_{kind}_{name}.png"))).unwrap();
        }
    }

    // Brush settings with noise on, tall enough to see it.
    let mut rig = Rig::new(Win::BrushSettings);
    rig.state.brush = crate::tools::BrushSettings::grainy_airbrush();
    rig.drag_bottom_edge(500.0);
    snapshot(&mut rig, 1.5).save(dir.join("brush_settings_noise.png")).unwrap();

    // The Fill tool's options with grain on, bucket then lasso.
    let mut rig = Rig::new(Win::ToolPanel(ActiveTool::Fill));
    snapshot(&mut rig, 2.0).save(dir.join("fill_grain.png")).unwrap();
    rig.state.set_fill_mode(crate::app::FillMode::Lasso);
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("fill_grain_lasso.png")).unwrap();

    // The Tools panel: the pen slots and the eraser on the first row, the
    // other tools on the second; then a slot's right-click menu.
    let mut rig = Rig::new(Win::Panel(PanelId::Tools));
    rig.state.add_pen();
    rig.state.select_pen(0);
    snapshot(&mut rig, 2.0).save(dir.join("tools.png")).unwrap();
    let shapes = rig.settle();
    let at = texts(&shapes).into_iter().find(|t| t.text == egui_phosphor::regular::PAINT_BRUSH).expect("the new slot").rect.center();
    let right = |pressed| egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Secondary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    rig.frame(vec![egui::Event::PointerMoved(at), right(true)]);
    rig.frame(vec![right(false)]);
    rig.settle();
    let menu = rig.ctx.memory(|m| {
        m.areas()
            .visible_layer_ids()
            .into_iter()
            .filter(|l| l.order == egui::Order::Foreground)
            .filter_map(|l| egui::AreaState::load(&rig.ctx, l.id).map(|s| s.rect()))
            .fold(rig.rect(), |a, b| a.union(b))
    });
    snapshot_of(&mut rig, 2.0, menu.expand(4.0)).save(dir.join("tools_slot_menu.png")).unwrap();

    // The Lasso with the magic select picked.
    let mut rig = Rig::new(Win::ToolPanel(ActiveTool::Lasso));
    snapshot(&mut rig, 2.0).save(dir.join("lasso_wand.png")).unwrap();

    // The onion strip: off, then on with a bar dragged and an offset soloed.
    let mut rig = Rig::new(Win::Panel(PanelId::Onion));
    snapshot(&mut rig, 2.0).save(dir.join("onion.png")).unwrap();
    rig.state.onion.enabled = true;
    rig.state.onion.toggle_shown(5, OnionDirection::Prev);
    rig.state.onion.set_opacity(2, OnionDirection::Next, 0.3);
    snapshot(&mut rig, 2.0).save(dir.join("onion_on.png")).unwrap();
    rig.state.onion.solo(2, OnionDirection::Next);
    snapshot(&mut rig, 2.0).save(dir.join("onion_solo.png")).unwrap();
    rig.state.onion.solo(2, OnionDirection::Next);
    // Two pins at their own opacities, and the panel dragged taller.
    let li = rig.state.project.current_layer;
    rig.state.project.layers[li].onion_pins = vec![
        OnionPin { frame: 0, tint: PIN_TINTS[0], visible: true, opacity: 0.6 },
        OnionPin { frame: 0, tint: PIN_TINTS[1], visible: true, opacity: 0.25 },
    ];
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("onion_pins.png")).unwrap();
    rig.drag_bottom_edge(120.0);
    snapshot(&mut rig, 2.0).save(dir.join("onion_tall.png")).unwrap();
    rig.drag_right_edge(-400.0);
    snapshot(&mut rig, 2.0).save(dir.join("onion_narrowest.png")).unwrap();

    // The per-layer onion toggles: layer 2 kept on, layer 3 active.
    for win in [Win::Panel(PanelId::Layers), Win::Panel(PanelId::Timeline)] {
        let mut rig = Rig::new(win);
        while rig.state.project.layers.len() < 3 {
            rig.state.project.add_layer();
        }
        rig.state.project.layers[1].onion = true;
        rig.state.project.current_layer = 2;
        rig.settle();
        let name = if matches!(win, Win::Panel(PanelId::Layers)) { "layers.png" } else { "timeline.png" };
        snapshot(&mut rig, 2.0).save(dir.join(name)).unwrap();
    }

    // New project with a Full HD image on the clipboard, then with none.
    let mut rig = Rig::new(Win::NewProject);
    rig.state.new_project_cfg.clipboard.size = Some((1920, 1080));
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("new_project_clipboard.png")).unwrap();
    rig.state.new_project_cfg.clipboard.size = None;
    rig.settle();
    snapshot(&mut rig, 2.0).save(dir.join("new_project_no_clipboard.png")).unwrap();
}
