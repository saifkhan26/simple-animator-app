//! The brush picker in the Brush settings window: a searchable grid of
//! thumbnails in the library's three groups, and a summary of the Krita
//! preset in use.

use egui::{RichText, Vec2};

use crate::app::AppState;
use crate::brush_library::{Group, Source, Status};
use crate::tools::krita::sensors::SensorKind;
use crate::tools::krita::tip::auto::{Profile, Shape};
use crate::tools::krita::{PixelBrush, Tip};
use crate::tools::{ActiveTool, BrushMode, BrushSettings};
use crate::ui::theme;

/// Thumbnail size on screen.
const TILE: f32 = 48.0;
/// A tile's footprint: the thumbnail with a margin, and two lines of name.
const TILE_W: f32 = TILE + 16.0;
const TILE_H: f32 = TILE + 32.0;
/// What thumbnails sit on: a paper colour, so dark strokes read on the
/// dark theme.
pub(crate) const PAPER: egui::Color32 = egui::Color32::from_rgb(226, 226, 222);

/// The eraser as it comes, which no library brush is.
const PLAIN_ERASER: &str = "tool/eraser";

/// One brush in the grid: a fixed-size tile, so the grid lines up however
/// long the names are. A brush that cannot paint is drawn faded; one with
/// unsaved changes has a dot.
fn tile(
    ui: &mut egui::Ui,
    thumb: Option<&egui::TextureHandle>,
    name: &str,
    selected: bool,
    enabled: bool,
    edited: bool,
) -> egui::Response {
    let sense = if enabled { egui::Sense::click() } else { egui::Sense::hover() };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(TILE_W, TILE_H), sense);
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect);
    let bg = if selected {
        theme::accent_dim()
    } else if enabled && resp.hovered() {
        ui.visuals().widgets.hovered.weak_bg_fill
    } else {
        egui::Color32::TRANSPARENT
    };
    p.rect_filled(rect, 4.0, bg);
    if selected {
        p.rect_stroke(rect, 4.0, egui::Stroke::new(1.0, theme::accent()));
    }
    let fade = if enabled { egui::Color32::WHITE } else { theme::white_alpha(70) };
    let well = egui::Rect::from_center_size(egui::pos2(rect.center().x, rect.top() + 4.0 + TILE / 2.0), Vec2::splat(TILE));
    p.rect_filled(well, 3.0, PAPER.gamma_multiply(if enabled { 1.0 } else { 0.35 }));
    if let Some(t) = thumb {
        let [w, h] = t.size();
        let s = TILE / w.max(h).max(1) as f32;
        let img = egui::Rect::from_center_size(well.center(), Vec2::new(w as f32 * s, h as f32 * s));
        p.image(t.id(), img, egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), fade);
    }
    let color = if enabled { ui.visuals().text_color() } else { theme::text_muted() };
    let galley = ui.painter().layout(name.to_owned(), egui::FontId::proportional(10.0), color, TILE_W - 4.0);
    let at = egui::pos2(rect.center().x - galley.size().x / 2.0, well.bottom() + 3.0);
    p.galley(at, galley, color);
    if edited {
        p.circle(well.right_top() + Vec2::new(-5.0, 5.0), 3.0, theme::accent(), egui::Stroke::new(1.0, PAPER));
    }
    resp
}

/// Upload the thumbnails the library has decoded and the picker has not.
fn sync_thumbs(state: &mut AppState, ctx: &egui::Context) {
    let missing: Vec<String> = state
        .brush_library
        .entries
        .iter()
        .filter(|e| !state.brush_thumbs.contains_key(&e.id))
        .map(|e| e.id.clone())
        .collect();
    for id in missing {
        if let Some(img) = state.brush_library.thumbnail(&id) {
            let tex = ctx.load_texture(format!("brush-thumb-{id}"), img.clone(), egui::TextureOptions::LINEAR);
            state.brush_thumbs.insert(id, tex);
        }
    }
}

/// The brush `id` makes, in `color`: an app preset, or a Ribbon or Dabs brush
/// the user saved, as it is; a Krita preset on the Krita engine at the
/// preset's own size.
fn brush_for(state: &AppState, id: &str, color: [u8; 4]) -> Option<BrushSettings> {
    let entry = state.brush_library.entry(id)?;
    let mut brush = match &entry.source {
        Source::App(i) => (BrushSettings::PRESETS[*i].2)(),
        Source::Settings(_, _, b) => (**b).clone(),
        _ => {
            let b = state.brush_library.brush(id)?;
            BrushSettings {
                radius: (b.diameter() / 2.0) as f32,
                mode: BrushMode::Krita,
                krita_id: Some(id.to_owned()),
                ..BrushSettings::default()
            }
        }
    };
    brush.color = color;
    Some(brush)
}

/// The library brush `b`, in `tool`'s hand, was picked as. One from before
/// that was noted is the Krita preset it names, the plain eraser, or for a
/// pen the app preset it is nearest to. `None` for a tool with no brush of
/// its own to pick.
fn brush_id(b: &BrushSettings, tool: ActiveTool) -> Option<String> {
    if let Some(id) = &b.preset {
        return Some(id.clone());
    }
    if b.mode == BrushMode::Krita {
        return Some(b.krita_id.clone().unwrap_or_else(|| "app/Pencil-5".to_owned()));
    }
    match tool {
        ActiveTool::Eraser => Some(PLAIN_ERASER.to_owned()),
        ActiveTool::Pen(_) => Some(nearest_app_preset(b)),
        _ => None,
    }
}

/// The app preset of `b`'s kind that differs from it in the fewest settings.
fn nearest_app_preset(b: &BrushSettings) -> String {
    let fields = |b: &BrushSettings| serde_json::to_value(b).unwrap_or_default();
    let apart = |p: &BrushSettings| {
        let (x, y) = (fields(b), fields(&p.clone().with_tool_settings_of(b)));
        match (x.as_object(), y.as_object()) {
            (Some(x), Some(y)) => x.iter().filter(|(k, v)| y.get(*k) != Some(v)).count(),
            _ => usize::MAX,
        }
    };
    let (label, ..) = BrushSettings::PRESETS
        .iter()
        .min_by_key(|(_, _, make)| {
            let p = make();
            (p.mode != b.mode, apart(&p))
        })
        .expect("the app has presets");
    format!("app/{label}")
}

/// Library brush `id` as it comes, with the colour and the tool settings of
/// `like`.
fn fresh(state: &AppState, id: &str, like: &BrushSettings) -> Option<BrushSettings> {
    let b = match id {
        PLAIN_ERASER => BrushSettings::default_eraser(),
        _ => brush_for(state, id, like.color)?,
    };
    Some(BrushSettings { preset: Some(id.to_owned()), ..b.with_tool_settings_of(like) })
}

/// Whether `b`, in `tool`'s hand, is its library brush changed: its size and
/// opacity apart.
fn edited(state: &AppState, b: &BrushSettings, tool: ActiveTool) -> bool {
    brush_id(b, tool).and_then(|id| fresh(state, &id, b)).is_some_and(|f| !b.same_but_size(&f))
}

/// The brush to put in `tool`'s hand for picking `id` over `old`: as it was
/// left, if it was left changed, or else as it comes. What `old` had changed
/// is kept for when it is picked again. `None` when `old` is that brush
/// already: picking it again takes nothing away.
fn swap(state: &mut AppState, old: &BrushSettings, tool: ActiveTool, id: &str) -> Option<BrushSettings> {
    let was = brush_id(old, tool);
    if was.as_deref() == Some(id) {
        return None;
    }
    let kept = state.kept_brushes.iter().find(|b| b.preset.as_deref() == Some(id)).cloned();
    let new = match kept {
        Some(b) => b.with_tool_settings_of(old),
        None => fresh(state, id, old)?,
    };
    if let Some(was) = was {
        state.kept_brushes.retain(|b| b.preset.as_deref() != Some(was.as_str()));
        if fresh(state, &was, old).is_some_and(|f| !old.same_brush(&f)) {
            state.kept_brushes.push(BrushSettings { preset: Some(was), ..old.clone() });
        }
    }
    Some(new)
}

/// Pick `id`: an app preset replaces the brush, a Krita preset sets the
/// Krita engine on it at the preset's own size. The colour stays, and so do
/// the changes made to either: see [`swap`].
pub fn pick(state: &mut AppState, id: &str) {
    let old = state.brush.clone();
    if let Some(b) = swap(state, &old, state.tool, id) {
        state.brush = b;
    }
}

/// Pick `id` into pen slot `slot`, as [`pick`] does into the brush in hand.
pub fn pick_for_pen(state: &mut AppState, slot: usize, id: &str) {
    let old = slot_brush(state, slot).clone();
    if let Some(b) = swap(state, &old, ActiveTool::Pen(slot as u8), id) {
        state.set_pen_brush(slot, b);
    }
}

/// Over a Ribbon or Dabs brush's settings: which brush it is, whether it was
/// changed, Reset, and Save: into the brush itself when it is the user's own,
/// or as a new one. A Krita brush's editor has its own. And for an eraser
/// given another brush, the way back to the plain one.
pub fn brush_head(state: &mut AppState, ui: &mut egui::Ui) {
    let Some(id) = brush_id(&state.brush, state.tool) else { return };
    if state.brush.mode != BrushMode::Krita {
        let name = match state.brush_library.entry(&id) {
            Some(e) => e.name.clone(),
            None if id == PLAIN_ERASER => "Plain eraser".to_owned(),
            None => "Brush".to_owned(),
        };
        let changed = edited(state, &state.brush, state.tool);
        // Its size and opacity are saved with it, so they alone are worth
        // saving, though turning them doesn't make it an edited brush.
        let differs = fresh(state, &id, &state.brush).is_some_and(|f| !state.brush.same_brush(&f));
        let own = matches!(state.brush_library.entry(&id), Some(e) if matches!(e.source, Source::Settings(..)));
        let asked = save_row(
            ui,
            "brush-save-as-name",
            |ui| {
                ui.label(RichText::new(&name).strong());
                if changed {
                    ui.label(RichText::new("edited").small().color(theme::accent()));
                }
            },
            &name,
            changed.then_some("Back to the brush as it came, at the size and opacity it has now"),
            own.then_some(differs),
        );
        let saved = match asked {
            Some(SaveAsk::Reset) => {
                if let Some(b) = fresh(state, &id, &state.brush) {
                    state.brush = BrushSettings { radius: state.brush.radius, opacity: state.brush.opacity, ..b };
                }
                None
            }
            Some(SaveAsk::Save) => Some(state.brush_library.save_settings_over(&id, &state.brush).map(|()| id.clone())),
            Some(SaveAsk::SaveAs(new)) => Some(state.brush_library.save_settings_as_new(&state.brush, &new, &name)),
            None => None,
        };
        let error_id = egui::Id::new("brush-save-error");
        match saved {
            Some(Ok(new_id)) => {
                state.brush = BrushSettings { preset: Some(new_id), krita_id: None, krita_overrides: Vec::new(), ..state.brush.clone() };
                state.forget_user_brush_thumbs();
                ui.data_mut(|d| d.remove::<String>(error_id));
            }
            Some(Err(e)) => ui.data_mut(|d| d.insert_temp(error_id, format!("Couldn't save: {e:#}"))),
            None => {}
        }
        if let Some(e) = ui.data(|d| d.get_temp::<String>(error_id)) {
            ui.label(RichText::new(e).small().color(theme::accent_hover()));
        }
    }
    if state.tool == ActiveTool::Eraser
        && id != PLAIN_ERASER
        && ui.small_button("Back to the plain eraser").clicked()
    {
        pick(state, PLAIN_ERASER);
    }
}

/// What the row under a brush's name was asked for.
pub(crate) enum SaveAsk {
    Reset,
    /// Into the brush itself.
    Save,
    /// As a new brush, of this name.
    SaveAs(String),
}

/// Reset (with what it does, when there is something to undo), Save for one
/// of the user's own brushes (and whether there is anything to save), and
/// Save as new with its name field, kept under `key`. After whatever `head`
/// puts first, on one row as long as it all fits.
pub(crate) fn save_row(
    ui: &mut egui::Ui,
    key: &str,
    head: impl FnOnce(&mut egui::Ui),
    name: &str,
    reset: Option<&str>,
    save: Option<bool>,
) -> Option<SaveAsk> {
    let name_id = egui::Id::new(key);
    let mut pending: Option<String> = ui.data(|d| d.get_temp(name_id));
    let mut asked = None;
    ui.horizontal_wrapped(|ui| {
        head(ui);
        let button = ui.add_enabled(reset.is_some(), egui::Button::new("Reset").small());
        if button.on_hover_text(reset.unwrap_or_default()).clicked() {
            asked = Some(SaveAsk::Reset);
        }
        if let Some(changed) = save {
            if ui
                .add_enabled(changed, egui::Button::new("Save").small())
                .on_hover_text("Keep these settings as this brush's own")
                .clicked()
            {
                asked = Some(SaveAsk::Save);
            }
        }
        if pending.is_none()
            && ui
                .small_button("Save as new…")
                .on_hover_text("Keep these settings as a brush of their own, under My brushes")
                .clicked()
        {
            pending = Some(format!("{name} edited"));
        }
    });
    if let Some(text) = &mut pending {
        let mut close = false;
        ui.horizontal(|ui| {
            ui.add(egui::TextEdit::singleline(text).desired_width(150.0));
            if ui.add_enabled(!text.trim().is_empty(), egui::Button::new("Save").small()).clicked() {
                asked = Some(SaveAsk::SaveAs(text.trim().to_owned()));
                close = true;
            }
            if ui.small_button("Cancel").clicked() {
                close = true;
            }
        });
        if close {
            pending = None;
        }
    }
    ui.data_mut(|d| match pending {
        Some(p) => d.insert_temp(name_id, p),
        None => d.remove::<String>(name_id),
    });
    asked
}

/// Pen slot `slot`'s brush as it is now: the live one while it's in hand.
fn slot_brush(state: &AppState, slot: usize) -> &BrushSettings {
    let t = ActiveTool::Pen(slot as u8);
    if state.tool == t {
        &state.brush
    } else {
        state.brush_of(t)
    }
}

/// The library brushes with changes not saved: those kept, and `b` in
/// `tool`'s hand if it is one, for the grid to mark.
fn edited_ids(state: &AppState, b: &BrushSettings, tool: ActiveTool) -> Vec<String> {
    let current = brush_id(b, tool);
    let mut ids: Vec<String> = state
        .kept_brushes
        .iter()
        .filter(|k| k.preset != current && edited(state, k, tool))
        .filter_map(|k| k.preset.clone())
        .collect();
    ids.extend(current.filter(|_| edited(state, b, tool)));
    ids
}

/// What a right-click on one of the user's own brushes asked for.
#[derive(Clone)]
enum Ask {
    Delete(String),
    Rename(String),
}

pub fn brush_grid(state: &mut AppState, ui: &mut egui::Ui) {
    sync_thumbs(state, ui.ctx());
    search_box(ui, &mut state.brush_search);
    let needle = state.brush_search.trim().to_lowercase();
    let current = brush_id(&state.brush, state.tool);
    let changed = edited_ids(state, &state.brush, state.tool);
    let mut picked = None;
    let mut asked = None;
    // Its own scroll area, so the controls below stay in view.
    egui::ScrollArea::vertical()
        .id_salt("brush-grid")
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| groups(state, ui, &needle, current.as_deref(), &changed, &mut picked, Some(&mut asked)));
    if let Some(id) = picked {
        pick(state, &id);
    }
    let (delete, rename) = match asked {
        Some(Ask::Delete(id)) => (Some(id), None),
        Some(Ask::Rename(id)) => (None, Some(id)),
        None => (None, None),
    };
    delete_confirm(state, ui, delete);
    rename_row(state, ui, rename);
}

/// Renaming a brush, once asked: a row under the grid with its name to type
/// over. Everything that paints with it goes on doing so.
fn rename_row(state: &mut AppState, ui: &mut egui::Ui, asked: Option<String>) {
    let key = egui::Id::new("brush-rename");
    let error_id = egui::Id::new("brush-rename-error");
    let opening = asked.is_some();
    if let Some(id) = asked {
        let name = state.brush_library.entry(&id).map(|e| e.name.clone()).unwrap_or_default();
        ui.data_mut(|d| {
            d.insert_temp(key, (id, name));
            d.remove::<String>(error_id);
        });
    }
    let Some((id, mut name)) = ui.data(|d| d.get_temp::<(String, String)>(key)) else { return };
    let (mut save, mut close) = (false, false);
    ui.horizontal(|ui| {
        let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(150.0));
        if opening {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let named = !name.trim().is_empty();
        save = ui.add_enabled(named, egui::Button::new("Rename").small()).clicked() || (named && enter);
        close = ui.small_button("Cancel").clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape));
    });
    if let Some(e) = ui.data(|d| d.get_temp::<String>(error_id)) {
        ui.label(RichText::new(e).small().color(theme::accent_hover()));
    }
    if save {
        match state.brush_library.rename(&id, &name) {
            Ok(()) => {
                state.forget_user_brush_thumbs();
                close = true;
            }
            Err(e) => ui.data_mut(|d| d.insert_temp(error_id, format!("Couldn't rename it: {e:#}"))),
        }
    }
    ui.data_mut(|d| {
        if close {
            d.remove::<(String, String)>(key);
            d.remove::<String>(error_id);
        } else {
            d.insert_temp(key, (id, name));
        }
    });
}

/// Deleting a brush, once asked: a row under the grid naming it, to say
/// yes or no. Deleted, its folder is gone for good, and anything that
/// painted with it falls back to the built-in Pencil-5 (see
/// [`forget_brush`]).
fn delete_confirm(state: &mut AppState, ui: &mut egui::Ui, asked: Option<String>) {
    let key = egui::Id::new("brush-delete-asked");
    let error_id = egui::Id::new("brush-delete-error");
    if let Some(id) = asked {
        ui.data_mut(|d| {
            d.insert_temp(key, id);
            d.remove::<String>(error_id);
        });
    }
    if let Some(e) = ui.data(|d| d.get_temp::<String>(error_id)) {
        ui.label(RichText::new(e).small().color(theme::accent_hover()));
    }
    let Some(id) = ui.data(|d| d.get_temp::<String>(key)) else { return };
    let Some(name) = state.brush_library.entry(&id).map(|e| e.name.clone()) else {
        ui.data_mut(|d| d.remove::<String>(key));
        return;
    };
    let mut answer = None;
    ui.horizontal_wrapped(|ui| {
        ui.label(format!("Delete \"{name}\" for good?"));
        if ui.small_button("Delete").clicked() {
            answer = Some(true);
        }
        if ui.small_button("Keep").clicked() {
            answer = Some(false);
        }
    });
    match answer {
        Some(true) => {
            ui.data_mut(|d| d.remove::<String>(key));
            match state.brush_library.delete(&id) {
                Ok(()) => {
                    forget_brush(state, &id);
                    state.forget_user_brush_thumbs();
                }
                Err(e) => ui.data_mut(|d| d.insert_temp(error_id, format!("Couldn't delete it: {e:#}"))),
            }
        }
        Some(false) => ui.data_mut(|d| d.remove::<String>(key)),
        None => {}
    }
}

/// Every brush that painted with library brush `id` (the one in hand, the
/// pen slots', the other tools') stops naming it. A Krita one then paints the
/// built-in Pencil-5, as one whose brush has gone missing would anyway; a
/// Ribbon or Dabs one has its settings with it, and paints on as it did.
pub fn forget_brush(state: &mut AppState, id: &str) {
    let named = |b: &BrushSettings| b.krita_id.as_deref() == Some(id) || b.preset.as_deref() == Some(id);
    let forget = |b: &mut BrushSettings| {
        b.krita_id = None;
        b.krita_overrides.clear();
        b.preset = None;
    };
    state.kept_brushes.retain(|b| !named(b));
    if named(&state.brush) {
        forget(&mut state.brush);
    }
    for p in state.pens.iter_mut().filter(|p| named(&p.brush)) {
        forget(&mut p.brush);
    }
    for b in state.tool_brushes.iter_mut().filter(|b| named(b)) {
        forget(b);
    }
}

/// A menu button making a brush whose tip is a picture or the selection: a
/// new Krita preset under Imported that turns its tip to the stroke's
/// direction (see `BrushLibrary::new_brush`), picked at once so the editor
/// shows it. One button, so it shares a row with Import.
pub fn new_brush_menu(state: &mut AppState, ui: &mut egui::Ui) {
    let error_id = egui::Id::new("new-brush-error");
    let mut made: Option<anyhow::Result<String>> = None;
    // A small button, like Import's beside it, so the row keeps its height.
    let button = egui::Button::new(theme::icon_text(egui_phosphor::regular::PLUS, "New brush")).small();
    egui::menu::menu_custom_button(ui, button, |ui| {
        if ui
            .button("From picture…")
            .on_hover_text("A brush whose tip is a picture: its dark marks, or on a clear picture whatever is there")
            .clicked()
        {
            ui.close_menu();
            let file = rfd::FileDialog::new()
                .set_title("Brush tip picture")
                .add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "bmp"])
                .pick_file();
            if let Some(path) = file {
                made = Some(brush_from_picture(state, &path));
            }
        }
        if ui
            .add_enabled(state.has_selection(), egui::Button::new("From selection"))
            .on_hover_text("A brush whose tip is what is selected on this layer")
            .on_disabled_hover_text("Select something on this layer first")
            .clicked()
        {
            ui.close_menu();
            made = Some(brush_from_selection(state));
        }
    });
    match made {
        Some(Ok(id)) => {
            state.forget_user_brush_thumbs();
            pick(state, &id);
            ui.data_mut(|d| d.remove::<String>(error_id));
        }
        Some(Err(e)) => ui.data_mut(|d| d.insert_temp(error_id, format!("Couldn't make the brush: {e:#}"))),
        None => {}
    }
    if let Some(e) = ui.data(|d| d.get_temp::<String>(error_id)) {
        ui.label(RichText::new(e).small().color(theme::accent_hover()));
    }
}

fn brush_from_picture(state: &mut AppState, path: &std::path::Path) -> anyhow::Result<String> {
    let img = image::open(path)?;
    let coverage = crate::brush_library::tips::coverage_of_picture(&img);
    let name = path.file_stem().map_or_else(|| "Picture".to_owned(), |s| s.to_string_lossy().into_owned());
    let tip = state.brush_library.add_tip(&name, &coverage)?;
    state.brush_library.new_brush(&name, &tip)
}

fn brush_from_selection(state: &mut AppState) -> anyhow::Result<String> {
    let coverage = state
        .selection_coverage()
        .ok_or_else(|| anyhow::anyhow!("nothing is selected on this layer"))?;
    let tip = state.brush_library.add_tip("Selection", &coverage)?;
    state.brush_library.new_brush("From selection", &tip)
}

/// The grid in a pen slot's right-click menu: the same brushes, picked into
/// that slot whether it is in hand or not, with a search box of its own.
pub fn pen_brush_grid(state: &mut AppState, ui: &mut egui::Ui, slot: usize) {
    sync_thumbs(state, ui.ctx());
    search_box(ui, &mut state.pen_menu_search);
    let needle = state.pen_menu_search.trim().to_lowercase();
    let tool = ActiveTool::Pen(slot as u8);
    let current = brush_id(slot_brush(state, slot), tool);
    let changed = edited_ids(state, slot_brush(state, slot), tool);
    let mut picked = None;
    egui::ScrollArea::vertical()
        .id_salt("pen-brush-grid")
        .max_height(260.0)
        .auto_shrink([false, true])
        .show(ui, |ui| groups(state, ui, &needle, current.as_deref(), &changed, &mut picked, None));
    if let Some(id) = picked {
        pick_for_pen(state, slot, &id);
    }
}

fn search_box(ui: &mut egui::Ui, text: &mut String) {
    ui.horizontal(|ui| {
        ui.label(theme::icon_text(egui_phosphor::regular::MAGNIFYING_GLASS, ""));
        ui.add(egui::TextEdit::singleline(text).hint_text("Search brushes").desired_width(f32::INFINITY));
    });
}

/// The library's groups of tiles, `current` marked: the one the brush being
/// picked for is. Those in `changed` have changes not saved.
///
/// With `ask`, a brush of the user's own offers Rename and Delete on a
/// right-click, which ask there (see [`rename_row`] and [`delete_confirm`]).
fn groups(
    state: &AppState,
    ui: &mut egui::Ui,
    needle: &str,
    current: Option<&str>,
    changed: &[String],
    picked: &mut Option<String>,
    mut ask: Option<&mut Option<Ask>>,
) {
    for group in Group::ALL {
        let entries: Vec<_> = state
            .brush_library
            .entries
            .iter()
            .filter(|e| e.group == group && (needle.is_empty() || e.name.to_lowercase().contains(needle)))
            .cloned()
            .collect();
        if entries.is_empty() {
            continue;
        }
        egui::CollapsingHeader::new(RichText::new(group.label()).strong())
            .id_salt(("brush-group", group.label()))
            .default_open(true)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);
                    for e in &entries {
                        let selected = current == Some(e.id.as_str());
                        let ready = e.status == Status::Ready;
                        let edited = changed.contains(&e.id);
                        let r = tile(ui, state.brush_thumbs.get(&e.id), &e.name, selected, ready, edited);
                        let r = match &e.status {
                            Status::Refused(why) => r.on_hover_text(format!("{}

Not available: {why}", e.tooltip)),
                            Status::Loading => r.on_hover_text("Loading…"),
                            Status::Ready if edited => r.on_hover_text(format!(
                                "{}\n\nChanged, and kept so. Reset, under Dynamics, puts it back.",
                                e.tooltip
                            )),
                            Status::Ready => r.on_hover_text(&e.tooltip),
                        };
                        if ready && r.clicked() {
                            *picked = Some(e.id.clone());
                        }
                        if let Some(asked) = ask.as_deref_mut().filter(|_| group.deletable()) {
                            r.context_menu(|ui| {
                                if ui.button(theme::icon_text(egui_phosphor::regular::PENCIL_SIMPLE, "Rename brush…")).clicked() {
                                    *asked = Some(Ask::Rename(e.id.clone()));
                                    ui.close_menu();
                                }
                                if ui.button(theme::icon_text(egui_phosphor::regular::TRASH, "Delete brush…")).clicked() {
                                    *asked = Some(Ask::Delete(e.id.clone()));
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                });
            });
    }
}

fn sensor_name(k: SensorKind) -> &'static str {
    match k {
        SensorKind::Pressure => "pressure",
        SensorKind::TangentialPressure => "tangential pressure",
        SensorKind::DrawingAngle { .. } => "drawing direction",
        SensorKind::XTilt => "tilt across",
        SensorKind::YTilt => "tilt along",
        SensorKind::TiltDirection => "the way the pen leans",
        SensorKind::TiltElevation => "how far the pen leans",
        SensorKind::Rotation => "barrel rotation",
        SensorKind::FuzzyPerDab => "randomness",
        SensorKind::Speed => "speed",
        SensorKind::Fade { .. } => "fade along the stroke",
    }
}

/// What a library preset does, in a few lines.
pub fn describe(b: &PixelBrush) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(match &b.tip {
        Tip::Png(_) => "Tip: a picture".to_owned(),
        Tip::Pipe { cells, .. } => format!("Tip: {} pictures, one per dab", cells.len()),
        Tip::Auto(d) => {
            let shape = if d.shape == Shape::Circle { "round" } else { "square" };
            let edge = match d.profile {
                Profile::Default => "hard-edged",
                Profile::Gauss => "gaussian",
                Profile::Soft(_) => "soft",
            };
            format!("Tip: {edge} {shape}")
        }
    });
    for (name, o) in [("Size", &b.size), ("Opacity", &b.opacity), ("Rotation", &b.rotation), ("Flow", &b.flow)] {
        if !o.checked || o.sensors.is_empty() {
            continue;
        }
        let what: Vec<&str> = o.sensors.iter().map(|s| sensor_name(s.kind)).collect();
        lines.push(format!("{name} {} {}", egui_phosphor::regular::ARROW_LEFT, what.join(" + ")));
    }
    if b.texture.is_some() {
        lines.push("Paper texture".to_owned());
    }
    if b.mirror.checked && (b.mirror_axes.0 || b.mirror_axes.1) {
        lines.push("Flips its tip".to_owned());
    }
    if b.hue.checked || b.saturation.checked || b.value.checked {
        lines.push("Colour varies dab by dab".to_owned());
    }
    lines.push(if b.wash {
        "Wash: the stroke builds up once, not dab by dab".to_owned()
    } else {
        "Build-up: dabs pile up dab by dab".to_owned()
    });
    if b.erase {
        lines.push("Erases".to_owned());
    }
    lines
}

