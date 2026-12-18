//! The brushes the brush picker offers, in four groups: the app's own
//! presets, the Krita presets the app ships, the brushes the user made here
//! (a new brush, or an edit saved as new), and Krita presets the user has
//! imported. The last two each live in a folder of their own under
//! `<config>/brushes/`, and only they can be deleted. A Krita brush is kept
//! there as a `.kpp`, a Ribbon or Dabs one as its settings in a text file.
//!
//! Loading a Krita preset decodes its tip and texture, which is too slow to
//! do for a whole group in one frame, so a background thread loads every
//! Krita entry and decodes every thumbnail, and the picker shows them as
//! they arrive. A stroke that needs a preset before then loads it at once.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;

use crate::tools::krita::kpp::Preset;
use crate::tools::krita::{defaults, PixelBrush, Resources};
use crate::tools::BrushSettings;

pub mod import;
pub mod tips;

/// Thumbnails are this many pixels on their long side.
pub const THUMB: u32 = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    App,
    Krita,
    /// Made in this app: a new brush, or an edit saved as new.
    Mine,
    Imported,
}

impl Group {
    /// The order the picker shows them in: what comes with the app, then
    /// what the user made, then what they brought from Krita.
    pub const ALL: [Group; 4] = [Group::App, Group::Krita, Group::Mine, Group::Imported];

    /// Whether the user's own, so theirs to delete.
    pub fn deletable(self) -> bool {
        matches!(self, Group::Mine | Group::Imported)
    }

    pub fn label(self) -> &'static str {
        match self {
            Group::App => "App",
            Group::Krita => "Krita",
            Group::Mine => "My brushes",
            Group::Imported => "Imported",
        }
    }
}

/// Where an entry's brush comes from.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// `BrushSettings::PRESETS[i]`.
    App(usize),
    /// A shipped Krita preset, by its file name.
    Embedded(&'static str),
    /// An imported preset: its folder and the `.kpp` inside it.
    Folder(PathBuf, String),
    /// A Ribbon or Dabs brush the user saved: its folder, the settings file
    /// inside it, and what that says.
    Settings(PathBuf, String, Box<BrushSettings>),
}

impl Source {
    /// Whether the Krita engine paints it.
    fn krita(&self) -> bool {
        matches!(self, Source::Embedded(_) | Source::Folder(..))
    }
}

/// Whether a Krita entry paints.
#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    Loading,
    Ready,
    /// Why not, in the loader's words.
    Refused(String),
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub group: Group,
    pub source: Source,
    pub status: Status,
    pub tooltip: String,
}

/// What the loader thread sends back for one entry.
struct Loaded {
    id: String,
    brush: Result<Arc<PixelBrush>, String>,
    thumb: Option<egui::ColorImage>,
}

/// Brushes built from edited presets lately, newest last.
type Edited = Vec<(String, Vec<(String, String)>, Result<Arc<PixelBrush>, String>)>;
/// The last edited preset asked for.
type EditedPreset = Option<(String, Vec<(String, String)>, Arc<Preset>)>;

pub struct BrushLibrary {
    root: Option<PathBuf>,
    pub entries: Vec<Entry>,
    brushes: RefCell<HashMap<String, Arc<PixelBrush>>>,
    presets: RefCell<HashMap<String, Arc<Preset>>>,
    edited: RefCell<Edited>,
    edited_preset: RefCell<EditedPreset>,
    thumbs: HashMap<String, egui::ColorImage>,
    incoming: Option<Receiver<Loaded>>,
}

/// `c)_Pencil-5_Tilted.kpp` → `Pencil-5 Tilted`.
pub fn display_name(file: &str) -> String {
    let stem = file.strip_suffix(".kpp").unwrap_or(file);
    let stem = match stem.split_once(")_") {
        Some((prefix, rest)) if prefix.len() <= 2 => rest,
        _ => stem,
    };
    stem.replace('_', " ")
}

/// Tips for a preset imported into its own folder: the files beside it.
struct FolderTips<'a>(&'a Path);

impl Resources for FolderTips<'_> {
    fn tip(&self, filename: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        // A preset names its tip by file name only; never look outside.
        let name = Path::new(filename).file_name()?;
        std::fs::read(self.0.join(name)).ok().map(std::borrow::Cow::Owned)
    }
}

/// One source of tips, then another.
struct Chain<'a>(&'a dyn Resources, &'a dyn Resources);

impl Resources for Chain<'_> {
    fn tip(&self, filename: &str) -> Option<std::borrow::Cow<'_, [u8]>> {
        self.0.tip(filename).or_else(|| self.1.tip(filename))
    }
}

/// The tips an edit of `source` can use: those beside its preset, then the
/// user's own (`user`, see [`BrushLibrary::add_tip`]), then the shipped
/// ones.
fn edit_tips<T>(source: &Source, user: Option<&Path>, f: impl FnOnce(&dyn Resources) -> T) -> T {
    let shipped: &dyn Resources = &defaults::DefaultTips;
    let user_tips = user.map(FolderTips);
    let after: Chain = match &user_tips {
        Some(u) => Chain(u, shipped),
        None => Chain(shipped, shipped),
    };
    match source {
        Source::Folder(dir, _) => f(&Chain(&FolderTips(dir), &after)),
        _ => f(&after),
    }
}

/// Build `preset` with the tips an edit of `source` can reach.
fn build_edited(source: &Source, user: Option<&Path>, preset: &Preset) -> Result<PixelBrush, String> {
    edit_tips(source, user, |r| PixelBrush::from_preset(preset, r)).map_err(|e| format!("{e:#}"))
}

/// A tip an edit of `source` can reach.
fn source_tip(source: &Source, user: Option<&Path>, file: &str) -> Option<Vec<u8>> {
    edit_tips(source, user, |r| r.tip(file).map(|c| c.into_owned()))
}

/// A Krita brush's S-stroke on paper: a saved preset's picture.
fn krita_picture(brush: Arc<PixelBrush>, size: u32) -> image::RgbaImage {
    use crate::doc::canvas::Canvas;
    use crate::input::pointer::PointerSample;
    use crate::tools::ribbon::StrokeWorkspace;
    use crate::tools::stroke::StrokeBuilder;
    use crate::tools::{ActiveTool, BrushMode, SmoothingOptions};
    let mut c = Canvas::new(size, size);
    let b = BrushSettings {
        mode: BrushMode::Krita,
        radius: (brush.diameter() / 2.0).min(size as f64 / 8.0) as f32,
        color: [20, 20, 20, 255],
        ..BrushSettings::default()
    };
    let pre = c.pixels().into_owned();
    let mut ws = StrokeWorkspace::new();
    ws.begin(size, size, &b);
    let mut s = StrokeBuilder::new_with_krita(b, ActiveTool::PENCIL, 1.0, SmoothingOptions::default(), brush);
    let f = size as f32;
    for i in 0..=60 {
        let t = i as f32 / 60.0;
        let p = (t * std::f32::consts::PI).sin().powf(0.6).clamp(0.05, 1.0);
        let mut sample = PointerSample::at(f * 0.12 + t * f * 0.76, f / 2.0 + (t * 6.0).sin() * f * 0.22, p);
        sample.tilt_x = 35.0;
        sample.time_ms = i as f64 * 8.0;
        s.push(sample);
        s.flush(&mut c, &mut ws, &pre);
    }
    s.finish(&mut c, &mut ws, &pre);
    // Over paper, so it reads in Krita's chooser as in ours.
    let px = c.pixels();
    image::RgbaImage::from_fn(size, size, |x, y| {
        let i = ((y * size + x) * 4) as usize;
        let a = px[i + 3] as u32;
        let over = |ch: u32, paper: u32| ((ch * a + paper * (255 - a) + 127) / 255) as u8;
        image::Rgba([over(px[i] as u32, 226), over(px[i + 1] as u32, 226), over(px[i + 2] as u32, 222), 255])
    })
}

/// Tip files that sit beside an imported preset.
const TIP_EXTENSIONS: [&str; 3] = ["png", "gbr", "gih"];

/// The shipped preset a new brush starts from: build-up, a bitmap tip. Its
/// own settings are all set over (see [`BrushLibrary::new_brush`]); only
/// what a brush maker leaves alone, like precision, comes from it.
const NEW_BRUSH_BASE: &str = "krita/c)_Pencil-5_Tilted";

/// `source.toml`'s origin for a brush made here: an edit saved as new, or a
/// new brush on a tip.
const EDITED_FROM: &str = "edited from ";
const MADE_FROM: &str = "made from the tip ";

/// What a saved Ribbon or Dabs brush's file is called, after its name.
const SETTINGS_EXT: &str = ".brush.ron";

/// A new brush's size, in pixels.
const NEW_BRUSH_SIZE: f64 = 48.0;

/// Krita's straight-line sensor curve.
const IDENTITY_CURVE: &str = "0,0;1,1;";

fn load_source(source: &Source) -> Result<PixelBrush, String> {
    match source {
        Source::Embedded(name) => defaults::load(name).map_err(|e| format!("{e:#}")),
        Source::Folder(dir, kpp) => {
            let bytes = std::fs::read(dir.join(kpp)).map_err(|e| format!("{kpp}: {e}"))?;
            PixelBrush::load(&bytes, &FolderTips(dir)).map_err(|e| format!("{e:#}"))
        }
        Source::App(_) | Source::Settings(..) => Err("not a Krita preset".into()),
    }
}

/// A Ribbon or Dabs brush as its file keeps it: what makes it the brush it
/// is, and nothing of where it came from.
fn settings_text(b: &BrushSettings) -> anyhow::Result<String> {
    let b = BrushSettings {
        preset: None,
        krita_id: None,
        krita_overrides: Vec::new(),
        ..b.clone()
    };
    Ok(ron::ser::to_string_pretty(&b, ron::ser::PrettyConfig::default())?)
}

fn read_settings(path: &Path) -> Result<BrushSettings, String> {
    let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
    ron::from_str(&text).map_err(|e| e.to_string())
}

fn kpp_bytes(source: &Source) -> Option<Vec<u8>> {
    match source {
        Source::Embedded(name) => defaults::kpp(name),
        Source::Folder(dir, kpp) => std::fs::read(dir.join(kpp)).ok(),
        Source::App(_) | Source::Settings(..) => None,
    }
}

/// An RGBA image as egui wants it, premultiplied the way the app's theme
/// does it (in gamma space, so translucent edges don't come out bright).
fn color_image(size: [usize; 2], rgba: &[u8]) -> egui::ColorImage {
    egui::ColorImage {
        size,
        pixels: rgba.chunks_exact(4).map(|p| crate::ui::theme::premul(p[0], p[1], p[2], p[3])).collect(),
    }
}

/// A `.kpp` is a PNG: its own picture, scaled to a thumbnail.
fn kpp_thumbnail(kpp: &[u8]) -> Option<egui::ColorImage> {
    let img = image::load_from_memory_with_format(kpp, image::ImageFormat::Png).ok()?;
    let img = img.resize(THUMB, THUMB, image::imageops::FilterType::Triangle).to_rgba8();
    let size = [img.width() as usize, img.height() as usize];
    Some(color_image(size, img.as_raw()))
}

/// An app preset, or a saved Ribbon or Dabs brush, drawn as a short S-stroke,
/// dark on clear.
fn app_thumbnail(brush: BrushSettings) -> egui::ColorImage {
    use crate::doc::canvas::Canvas;
    use crate::input::pointer::PointerSample;
    use crate::tools::ribbon::StrokeWorkspace;
    use crate::tools::stroke::StrokeBuilder;
    use crate::tools::{ActiveTool, SmoothingOptions};
    let (w, h) = (THUMB, THUMB * 3 / 4);
    let mut c = Canvas::new(w, h);
    let mut b = brush;
    b.color = [20, 20, 20, 255];
    b.radius = b.radius.min(7.0);
    let pre = c.pixels().into_owned();
    let mut ws = StrokeWorkspace::new();
    ws.begin(w, h, &b);
    let mut s = StrokeBuilder::new(b, ActiveTool::PENCIL, 1.0, SmoothingOptions::default());
    for i in 0..=40 {
        let t = i as f32 / 40.0;
        let p = (t * std::f32::consts::PI).sin().powf(0.6).clamp(0.05, 1.0);
        let mut sample = PointerSample::at(6.0 + t * (w as f32 - 12.0), h as f32 / 2.0 + (t * 6.0).sin() * h as f32 * 0.25, p);
        sample.tilt_x = 35.0;
        s.push(sample);
        s.flush(&mut c, &mut ws, &pre);
    }
    s.finish(&mut c, &mut ws, &pre);
    color_image([w as usize, h as usize], &c.pixels())
}

/// The folders under `root` that hold a `.kpp` or a saved Ribbon or Dabs
/// brush, sorted by name.
fn scan_imported(root: &Path) -> Vec<Entry> {
    let Ok(dirs) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for d in dirs.flatten() {
        let dir = d.path();
        // `.import-*` is an import still being written.
        if !dir.is_dir() || d.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let Ok(files) = std::fs::read_dir(&dir) else { continue };
        let files: Vec<String> = files.flatten().map(|f| f.file_name().to_string_lossy().into_owned()).collect();
        let ending = |e: &str| files.iter().find(|n| !n.starts_with('.') && n.to_ascii_lowercase().ends_with(e)).cloned();
        let (name, source, status) = if let Some(kpp) = ending(".kpp") {
            (display_name(&kpp), Source::Folder(dir.clone(), kpp), Status::Loading)
        } else if let Some(file) = ending(SETTINGS_EXT) {
            let (b, status) = match read_settings(&dir.join(&file)) {
                Ok(b) => (b, Status::Ready),
                Err(why) => (BrushSettings::default(), Status::Refused(why)),
            };
            (file[..file.len() - SETTINGS_EXT.len()].to_owned(), Source::Settings(dir.clone(), file, Box::new(b)), status)
        } else {
            continue;
        };
        let folder = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
        // Where it came from, as `source.toml` beside it says. A folder put
        // there by hand has none, and counts as imported.
        let origin = std::fs::read_to_string(dir.join("source.toml"))
            .ok()
            .and_then(|t| toml::from_str::<import::SourceInfo>(&t).ok())
            .map(|i| i.origin)
            .unwrap_or_default();
        let (group, tooltip) = if let Some(from) = origin.strip_prefix(MADE_FROM) {
            (Group::Mine, format!("Made here from the tip {from}"))
        } else if let Some(from) = origin.strip_prefix(EDITED_FROM) {
            (Group::Mine, format!("Edited here from {from}"))
        } else if let Source::Folder(_, kpp) = &source {
            (Group::Imported, format!("Imported from Krita: {kpp}"))
        } else {
            (Group::Mine, "Made here".to_owned())
        };
        out.push(Entry {
            id: format!("user/{folder}"),
            name,
            group,
            tooltip,
            source,
            status,
        });
    }
    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    out
}

impl BrushLibrary {
    /// The library, with imported presets read from `root` (none if
    /// `None`), and a thread started to load the Krita entries.
    pub fn new(root: Option<PathBuf>) -> Self {
        let mut entries: Vec<Entry> = BrushSettings::PRESETS
            .iter()
            .enumerate()
            .map(|(i, (label, tip, _))| Entry {
                id: format!("app/{label}"),
                name: (*label).to_owned(),
                group: Group::App,
                source: Source::App(i),
                status: Status::Ready,
                tooltip: (*tip).to_owned(),
            })
            .collect();
        entries.extend(defaults::PRESETS.iter().map(|&file| Entry {
            id: format!("krita/{}", file.trim_end_matches(".kpp")),
            name: display_name(file),
            group: Group::Krita,
            source: Source::Embedded(file),
            status: Status::Loading,
            tooltip: format!("Krita's own {}, from its default brushes.", display_name(file)),
        }));
        if let Some(root) = &root {
            entries.extend(scan_imported(root));
        }
        let mut lib = Self {
            root,
            entries,
            brushes: RefCell::new(HashMap::new()),
            presets: RefCell::new(HashMap::new()),
            edited: RefCell::new(Vec::new()),
            edited_preset: RefCell::new(None),
            thumbs: HashMap::new(),
            incoming: None,
        };
        lib.start_loading();
        lib
    }

    /// Load, on a thread, every entry not yet loaded or thumbnailed.
    fn start_loading(&mut self) {
        let jobs: Vec<(String, Source)> = self
            .entries
            .iter()
            .filter(|e| e.status == Status::Loading || !self.thumbs.contains_key(&e.id))
            .map(|e| (e.id.clone(), e.source.clone()))
            .collect();
        let (tx, rx) = mpsc::channel();
        self.incoming = Some(rx);
        let spawned = std::thread::Builder::new()
            .name("brush-library".into())
            .spawn(move || {
                for (id, source) in jobs {
                    let (brush, thumb) = match &source {
                        Source::App(i) => (Err(String::new()), Some(app_thumbnail((BrushSettings::PRESETS[*i].2)()))),
                        Source::Settings(_, _, b) => (Err(String::new()), Some(app_thumbnail((**b).clone()))),
                        _ => (
                            load_source(&source).map(Arc::new),
                            kpp_bytes(&source).and_then(|b| kpp_thumbnail(&b)),
                        ),
                    };
                    if tx.send(Loaded { id, brush, thumb }).is_err() {
                        return;
                    }
                }
            });
        if spawned.is_err() {
            self.incoming = None;
        }
    }

    /// Take in whatever the loader has finished. Returns whether anything
    /// changed, so the caller can repaint.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.incoming else { return false };
        let mut changed = false;
        let done = loop {
            let l = match rx.try_recv() {
                Ok(l) => l,
                Err(e) => break e == mpsc::TryRecvError::Disconnected,
            };
            changed = true;
            if let Some(t) = l.thumb {
                self.thumbs.insert(l.id.clone(), t);
            }
            let Some(e) = self.entries.iter_mut().find(|e| e.id == l.id) else { continue };
            if !e.source.krita() {
                continue;
            }
            match l.brush {
                Ok(b) => {
                    e.status = Status::Ready;
                    self.brushes.borrow_mut().entry(l.id).or_insert(b);
                }
                Err(why) => e.status = Status::Refused(why),
            }
        };
        if done {
            self.incoming = None;
        }
        changed
    }

    /// Whether the loader is still working: on brushes, or on the pictures
    /// of those that need no loading.
    pub fn loading(&self) -> bool {
        self.incoming.is_some()
    }

    pub fn entry(&self, id: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.id == id)
    }

    /// A Krita entry's brush, loading it now if the thread has not yet.
    pub fn brush(&self, id: &str) -> Option<Arc<PixelBrush>> {
        if let Some(b) = self.brushes.borrow().get(id) {
            return Some(b.clone());
        }
        let e = self.entry(id)?;
        let b = Arc::new(load_source(&e.source).ok()?);
        self.brushes.borrow_mut().insert(id.to_owned(), b.clone());
        Some(b)
    }

    /// A Krita entry's preset, as its file says it.
    pub fn preset(&self, id: &str) -> Option<Arc<Preset>> {
        if let Some(p) = self.presets.borrow().get(id) {
            return Some(p.clone());
        }
        let bytes = kpp_bytes(&self.entry(id)?.source)?;
        let p = Arc::new(Preset::read(&bytes).ok()?);
        self.presets.borrow_mut().insert(id.to_owned(), p.clone());
        Some(p)
    }

    /// A Krita entry's brush with the editor's `overrides` set over its
    /// preset, or why that does not build.
    pub fn brush_with(&self, id: &str, overrides: &[(String, String)]) -> Result<Arc<PixelBrush>, String> {
        if overrides.is_empty() {
            return self.brush(id).ok_or_else(|| format!("no brush `{id}`"));
        }
        if let Some((_, _, b)) = self.edited.borrow().iter().find(|(i, o, _)| i == id && o == overrides) {
            return b.clone();
        }
        let built = match (self.entry(id), self.preset(id)) {
            (Some(e), Some(p)) => build_edited(&e.source, self.user_tips().as_deref(), &p.with_overrides(overrides)).map(Arc::new),
            _ => Err(format!("no brush `{id}`")),
        };
        let mut edited = self.edited.borrow_mut();
        edited.push((id.to_owned(), overrides.to_vec(), built.clone()));
        // A slider drag builds one per frame; only the last few matter.
        if edited.len() > 4 {
            edited.drain(..1);
        }
        built
    }

    /// Entry `id`'s preset with `overrides` set over it: what the editor
    /// shows. Rebuilt only when the overrides change.
    pub fn edited_preset(&self, id: &str, overrides: &[(String, String)]) -> Option<Arc<Preset>> {
        if let Some((i, o, p)) = &*self.edited_preset.borrow() {
            if i == id && o == overrides {
                return Some(p.clone());
            }
        }
        let p = Arc::new(self.preset(id)?.with_overrides(overrides));
        *self.edited_preset.borrow_mut() = Some((id.to_owned(), overrides.to_vec(), p.clone()));
        Some(p)
    }

    /// Save entry `id` with `overrides` as a new imported preset called
    /// `name`, carrying its tip, and return the new entry's id.
    pub fn save_as_new(&mut self, id: &str, overrides: &[(String, String)], name: &str) -> anyhow::Result<String> {
        self.save_new(id, overrides, name, format!("{EDITED_FROM}{id}"))
    }

    /// Write entry `id`, a brush of the user's own, over with `overrides`
    /// set: the same brush, for every pen that has it.
    pub fn save_over(&mut self, id: &str, overrides: &[(String, String)]) -> anyhow::Result<()> {
        let (dir, file) = self.own_folder(id)?;
        let (_, kpp) = self.packed(id, overrides, None)?;
        let part = dir.join(format!(".{file}.part"));
        std::fs::write(&part, kpp)?;
        std::fs::rename(&part, dir.join(&file))?;
        self.rescan();
        Ok(())
    }

    /// Save `b`, a Ribbon or Dabs brush, as a new one of the user's own
    /// called `name`, noting the brush it was made `from`. Its size and
    /// opacity are kept with it. Returns its id.
    pub fn save_settings_as_new(&mut self, b: &BrushSettings, name: &str, from: &str) -> anyhow::Result<String> {
        let root = self.root.clone().ok_or_else(|| anyhow::anyhow!("there is no brushes folder to save into"))?;
        let name = name.trim();
        let text = settings_text(b)?.into_bytes();
        let file = format!("{}{SETTINGS_EXT}", import::folder_name(name));
        let info = import::SourceInfo {
            origin: format!("{EDITED_FROM}{from}"),
            file: file.clone(),
            hash: format!("{:016x}", import::hash(&text)),
        };
        let reads = |dir: &Path| read_settings(&dir.join(&file)).map(|_| ()).map_err(|e| anyhow::anyhow!(e));
        let id = import::place(&root, name, &[(file.clone(), text)], &info, reads)?;
        self.rescan();
        Ok(id)
    }

    /// Write entry `id`, a Ribbon or Dabs brush of the user's own, over with
    /// `b`: the same brush, for every pen that has it.
    pub fn save_settings_over(&mut self, id: &str, b: &BrushSettings) -> anyhow::Result<()> {
        let (dir, file) = self.own_folder(id)?;
        if !file.ends_with(SETTINGS_EXT) {
            anyhow::bail!("`{file}` is a Krita brush");
        }
        let part = dir.join(format!(".{file}.part"));
        std::fs::write(&part, settings_text(b)?)?;
        std::fs::rename(&part, dir.join(&file))?;
        self.rescan();
        Ok(())
    }

    /// Call entry `id`, a brush of the user's own, `name`. It is named by
    /// its preset's file; its folder, and so its id, stays, and whatever
    /// paints with it goes on doing so.
    pub fn rename(&mut self, id: &str, name: &str) -> anyhow::Result<()> {
        let (dir, file) = self.own_folder(id)?;
        let ext = if file.ends_with(SETTINGS_EXT) { SETTINGS_EXT } else { ".kpp" };
        let to = format!("{}{ext}", import::folder_name(name.trim()));
        if to != file {
            // A change of case alone names the file there already.
            if !to.eq_ignore_ascii_case(&file) && dir.join(&to).exists() {
                anyhow::bail!("there is a file called `{to}` beside it already");
            }
            std::fs::rename(dir.join(&file), dir.join(&to))?;
            self.rescan();
        }
        Ok(())
    }

    /// The folder of entry `id`, a brush the user made or imported, and the
    /// preset file in it. Never anything but a folder straight inside the
    /// brushes folder, and nothing for what comes with the app.
    fn own_folder(&self, id: &str) -> anyhow::Result<(PathBuf, String)> {
        let e = self.entry(id).ok_or_else(|| anyhow::anyhow!("no brush `{id}`"))?;
        if !e.group.deletable() {
            anyhow::bail!("`{}` comes with the app and can't be changed", e.name);
        }
        let (Source::Folder(dir, file) | Source::Settings(dir, file, _)) = &e.source else {
            anyhow::bail!("`{}` has no folder of its own", e.name);
        };
        let root = self.root.as_deref().ok_or_else(|| anyhow::anyhow!("there is no brushes folder"))?;
        if dir.parent() != Some(root) || dir.file_name().map_or(true, |n| n.to_string_lossy().starts_with('.')) {
            anyhow::bail!("`{}` is not a brush folder", dir.display());
        }
        Ok((dir.clone(), file.clone()))
    }

    /// Entry `id`'s preset with `overrides` set, called `name` if one is
    /// given, as a `.kpp` that carries its tip; and its name.
    fn packed(&self, id: &str, overrides: &[(String, String)], name: Option<&str>) -> anyhow::Result<(String, Vec<u8>)> {
        use crate::tools::krita::{edit, kpp_write};
        let source = self.entry(id).ok_or_else(|| anyhow::anyhow!("no brush `{id}`"))?.source.clone();
        let mut p = self.preset(id).ok_or_else(|| anyhow::anyhow!("no preset for `{id}`"))?.with_overrides(overrides);
        if let Some(name) = name {
            p.name = name.trim().to_owned();
        }
        let def = p.string("brush_definition").unwrap_or_default();
        if let Some(file) = edit::attr(&def, "Brush", "filename").filter(|f| !f.is_empty()) {
            if !p.resources.iter().any(|r| r.kind == "brushes" && r.filename == file) {
                let data = source_tip(&source, self.user_tips().as_deref(), &file)
                    .ok_or_else(|| anyhow::anyhow!("the tip `{file}` is missing"))?;
                kpp_write::embed_tip(&mut p, &file, data);
            }
        }
        let brush = build_edited(&source, self.user_tips().as_deref(), &p).map_err(|e| anyhow::anyhow!(e))?;
        let kpp = kpp_write::write(&p, &krita_picture(Arc::new(brush), 128))?;
        Ok((p.name.clone(), kpp))
    }

    /// [`save_as_new`](Self::save_as_new), noting `origin` beside it.
    fn save_new(&mut self, id: &str, overrides: &[(String, String)], name: &str, origin: String) -> anyhow::Result<String> {
        let root = self.root.clone().ok_or_else(|| anyhow::anyhow!("there is no brushes folder to save into"))?;
        let (name, kpp) = self.packed(id, overrides, Some(name))?;
        let file = format!("{}.kpp", import::folder_name(&name));
        let info = import::SourceInfo {
            origin,
            file: file.clone(),
            hash: format!("{:016x}", import::hash(&kpp)),
        };
        let new_id = import::install(&root, &name, vec![(file, kpp)], info)?;
        self.rescan();
        Ok(new_id)
    }

    /// The tip files an edit of entry `id` can switch to: the shipped
    /// ones, and any beside an imported preset.
    pub fn tips_for(&self, id: &str) -> Vec<String> {
        let mut tips: Vec<String> = defaults::TIPS.iter().map(|s| s.to_string()).collect();
        let beside = match self.entry(id) {
            Some(Entry { source: Source::Folder(dir, _), .. }) => Some(dir.clone()),
            _ => None,
        };
        for dir in beside.into_iter().chain(self.user_tips()) {
            for f in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let name = f.file_name().to_string_lossy().into_owned();
                let ext = name.rsplit('.').next().unwrap_or_default().to_ascii_lowercase();
                if TIP_EXTENSIONS.contains(&ext.as_str()) && !tips.contains(&name) {
                    tips.push(name);
                }
            }
        }
        tips
    }

    /// Where the tips the user makes are kept: `<brushes>/.tips/`, which
    /// the scan for imported presets skips.
    fn user_tips(&self) -> Option<PathBuf> {
        self.root.as_ref().map(|r| r.join(".tips"))
    }

    /// Keep `coverage` (255 paints) as a tip any brush can be edited to
    /// use, named after `hint`. Returns its file name.
    pub fn add_tip(&mut self, hint: &str, coverage: &image::GrayImage) -> anyhow::Result<String> {
        let dir = self.user_tips().ok_or_else(|| anyhow::anyhow!("there is no brushes folder to keep tips in"))?;
        let tip = tips::tip_from_coverage(coverage).ok_or_else(|| anyhow::anyhow!("there is nothing in it to make a tip of"))?;
        let png = tips::tip_png(&tip)?;
        std::fs::create_dir_all(&dir)?;
        // Not over a tip that is there, nor one a shipped preset names.
        let name = tips::tip_file_name(hint, |n| dir.join(n).exists() || defaults::TIPS.contains(&n));
        let part = dir.join(format!(".{name}.part"));
        std::fs::write(&part, png)?;
        std::fs::rename(&part, dir.join(&name))?;
        Ok(name)
    }

    /// The tips the user made, by file name, sorted.
    pub fn user_tip_files(&self) -> Vec<String> {
        let Some(dir) = self.user_tips() else { return Vec::new() };
        let mut out: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .map(|f| f.file_name().to_string_lossy().into_owned())
            .filter(|n| !n.starts_with('.') && n.to_ascii_lowercase().ends_with(".png"))
            .collect();
        out.sort_by_key(|n| n.to_lowercase());
        out
    }

    /// A tip of the user's by file name, as a path, refusing anything that
    /// would reach outside their tips folder.
    fn user_tip_path(&self, file: &str) -> anyhow::Result<PathBuf> {
        let dir = self.user_tips().ok_or_else(|| anyhow::anyhow!("there is no brushes folder"))?;
        let name = Path::new(file).file_name().filter(|n| n.to_string_lossy() == file && !file.starts_with('.'));
        name.map(|n| dir.join(n)).ok_or_else(|| anyhow::anyhow!("`{file}` is not one of your tips"))
    }

    /// Give tip `file` the name `name` (tidied, `.png` added). Brushes
    /// already saved keep their own copy of it, under the old name. Returns
    /// the new file name.
    pub fn rename_tip(&mut self, file: &str, name: &str) -> anyhow::Result<String> {
        let from = self.user_tip_path(file)?;
        if !from.is_file() {
            anyhow::bail!("there is no tip `{file}`");
        }
        let dir = from.parent().map(Path::to_path_buf).unwrap_or_default();
        let wanted = tips::tip_file_name(name.trim().trim_end_matches(".png"), |_| false);
        if wanted == file {
            return Ok(wanted);
        }
        if dir.join(&wanted).exists() || defaults::TIPS.contains(&wanted.as_str()) {
            anyhow::bail!("a tip called `{wanted}` is there already");
        }
        std::fs::rename(&from, dir.join(&wanted))?;
        Ok(wanted)
    }

    /// Delete the user's tip `file`, for good. Brushes already saved keep
    /// their own copy.
    pub fn delete_tip(&mut self, file: &str) -> anyhow::Result<()> {
        std::fs::remove_file(self.user_tip_path(file)?)?;
        Ok(())
    }

    /// A new brush called `name` painting with tip file `tip`: build-up,
    /// size and opacity from pressure, the tip turned to the stroke's
    /// direction, close spacing. Saved like any edited brush, so it is a
    /// Krita preset of its own under Imported. Returns its id.
    pub fn new_brush(&mut self, name: &str, tip: &str) -> anyhow::Result<String> {
        use crate::tools::krita::{edit, options};
        let base_id = NEW_BRUSH_BASE;
        let base = self.preset(base_id).ok_or_else(|| anyhow::anyhow!("no preset `{base_id}`"))?;
        let mut o = Vec::new();
        // NEW_BRUSH_SIZE thick to start with, whatever the picture's size:
        // the size slider takes it from there. The tip lies along the
        // stroke, so its height is what lies across it.
        let dir = self.user_tips().ok_or_else(|| anyhow::anyhow!("there is no brushes folder"))?;
        let (_, h) = image::image_dimensions(dir.join(tip))?;
        let scale = NEW_BRUSH_SIZE / h.max(1) as f64;
        let def = edit::bitmap_tip_definition(tip, "0.08", "0", "1");
        let def = edit::set_attr(&def, "Brush", "scale", &edit::num(scale));
        edit::set(&base, &mut o, "brush_definition", def);
        edit::set(&base, &mut o, "requiredBrushFile", tip.to_owned());
        edit::set(&base, &mut o, "requiredBrushFilesList", tip.to_owned());
        edit::set(&base, &mut o, "PaintOpAction", "1".into());
        edit::set(&base, &mut o, "Texture/Pattern/Enabled", "false".into());
        // (option, sensor it follows, or off)
        let plan = [
            (options::SIZE, Some("pressure")),
            (options::OPACITY, Some("pressure")),
            (options::ROTATION, Some("drawingangle")),
            (options::RATIO, None),
            (options::SCATTER, None),
            (options::MIRROR, None),
            (options::HUE, None),
            (options::SATURATION, None),
            (options::VALUE, None),
        ];
        for (spec, follows) in plan {
            let mut d = base.option_data(&spec)?;
            d.checked = follows.is_some();
            d.use_curve = true;
            d.use_same_curve = false;
            d.curve_mode = 0;
            d.strength = spec.max;
            for s in &mut d.slots {
                s.active = Some(s.id) == follows || (follows.is_none() && s.id == "pressure");
                s.curve = IDENTITY_CURVE.to_owned();
                s.angle_offset = 0;
                s.fan_corners_enabled = false;
                s.locked_angle_mode = false;
            }
            edit::set_all(&base, &mut o, d.write(&spec));
        }
        self.save_new(base_id, &o, name, format!("{MADE_FROM}{tip}"))
    }

    pub fn thumbnail(&self, id: &str) -> Option<&egui::ColorImage> {
        self.thumbs.get(id)
    }

    /// Re-read the imported folder, after an import.
    pub fn rescan(&mut self) {
        self.entries.retain(|e| !e.group.deletable());
        self.brushes.borrow_mut().retain(|id, _| !id.starts_with("user/"));
        self.presets.borrow_mut().retain(|id, _| !id.starts_with("user/"));
        self.edited.borrow_mut().retain(|(id, _, _)| !id.starts_with("user/"));
        *self.edited_preset.borrow_mut() = None;
        self.thumbs.retain(|id, _| !id.starts_with("user/"));
        if let Some(root) = &self.root {
            self.entries.extend(scan_imported(root));
        }
        self.start_loading();
    }

    /// Delete a brush the user made or imported: its folder goes, preset
    /// and all, for good. What comes with the app can't be deleted.
    pub fn delete(&mut self, id: &str) -> anyhow::Result<()> {
        let (dir, _) = self.own_folder(id)?;
        std::fs::remove_dir_all(dir)?;
        self.rescan();
        Ok(())
    }

    /// Where imported presets live.
    pub fn root(&self) -> Option<&Path> {
        self.root.as_deref()
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn settle(lib: &mut BrushLibrary) {
        let t0 = std::time::Instant::now();
        while lib.loading() && t0.elapsed().as_secs() < 30 {
            lib.poll();
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        lib.poll();
    }

    #[test]
    fn names_read_like_krita_s_picker() {
        assert_eq!(display_name("c)_Pencil-5_Tilted.kpp"), "Pencil-5 Tilted");
        assert_eq!(display_name("b)_Basic-5_Size_default.kpp"), "Basic-5 Size default");
        assert_eq!(display_name("My_Brush.kpp"), "My Brush");
    }

    #[test]
    fn the_library_lists_three_groups_and_loads_the_krita_ones() {
        let mut lib = BrushLibrary::new(None);
        assert_eq!(lib.entries.iter().filter(|e| e.group == Group::App).count(), BrushSettings::PRESETS.len());
        assert_eq!(lib.entries.iter().filter(|e| e.group == Group::Krita).count(), 24);
        settle(&mut lib);
        let pencil = lib.entry("krita/c)_Pencil-5_Tilted").unwrap();
        assert_eq!(pencil.status, Status::Ready);
        assert!(lib.thumbnail("krita/c)_Pencil-5_Tilted").is_some());
        assert!(lib.thumbnail("app/Pencil").is_some());
        assert!(lib.entries.iter().filter(|e| e.group == Group::Krita).all(|e| e.status == Status::Ready));
    }

    /// An imported preset this engine cannot paint: a Krita hairy brush.
    pub(crate) fn write_hairy(root: &Path) {
        let dir = root.join("Hairy");
        std::fs::create_dir_all(&dir).unwrap();
        let xml = r#"<Preset paintopid="hairybrush" name="Hairy"><param name="x" type="string">1</param></Preset>"#;
        std::fs::write(dir.join("Hairy.kpp"), crate::tools::krita::kpp::with_xml(xml)).unwrap();
    }

    /// The shipped Pencil-5 is the same preset as the app's built-in one,
    /// so its strokes hash the same.
    #[test]
    fn the_library_s_pencil5_is_the_built_in_one() {
        let lib = BrushLibrary::new(None);
        let a = lib.brush("krita/c)_Pencil-5_Tilted").unwrap();
        let b = crate::tools::krita::KritaPreset::Pencil5Tilted.brush();
        assert_eq!(a.diameter(), b.diameter());
        assert_eq!(a.wash, b.wash);
        assert!(lib.brush("krita/nope").is_none());
    }

    /// An edit paints differently, and Save as new keeps it: the saved
    /// preset carries its tip and loads as the edited brush.
    #[test]
    fn edits_build_and_save_as_new_presets() {
        let root = crate::brush_library::import::tests::tmp("save-as");
        let mut lib = BrushLibrary::new(Some(root.clone()));
        let id = "krita/c)_Pencil-5_Tilted";
        let edit = vec![("FlowValue".to_owned(), "0.3".to_owned()), ("PaintOpAction".to_owned(), "2".to_owned())];
        let b = lib.brush_with(id, &edit).unwrap();
        assert!(b.wash, "the edit applies");
        assert!(!lib.brush(id).unwrap().wash, "the preset itself is untouched");
        assert!(Arc::ptr_eq(&b, &lib.brush_with(id, &edit).unwrap()), "built once");
        assert_eq!(lib.edited_preset(id, &edit).unwrap().string("FlowValue").as_deref(), Some("0.3"));
        let bad = vec![("brush_definition".to_owned(), "<Brush type=\"nope\"/>".to_owned())];
        assert!(lib.brush_with(id, &bad).is_err());

        let new_id = lib.save_as_new(id, &edit, "Soft wash").unwrap();
        assert_eq!(new_id, "user/Soft wash");
        let dir = root.join("Soft wash");
        assert!(dir.join("Soft wash.kpp").is_file());
        assert!(!dir.join("gradient.png").exists(), "the tip travels inside the preset");
        settle(&mut lib);
        assert_eq!(lib.entry(&new_id).unwrap().status, Status::Ready);
        assert_eq!(lib.entry(&new_id).unwrap().group, Group::Mine, "an edit saved here is the user's own");
        let saved = lib.brush(&new_id).unwrap();
        assert!(saved.wash);
        assert_eq!(saved.diameter(), b.diameter());
        assert!(lib.thumbnail(&new_id).is_some(), "its picture is the engine's stroke");
        std::fs::remove_dir_all(&root).ok();
    }

    /// A picture becomes a tip any edit can pick, and a new brush on it
    /// paints: build-up, turned to the stroke's direction, at the new-brush
    /// size, with the tip inside its own preset.
    #[test]
    fn a_new_brush_is_made_from_a_tip() {
        use crate::tools::krita::sensors::SensorKind;
        let root = crate::brush_library::import::tests::tmp("new-brush");
        let mut lib = BrushLibrary::new(Some(root.clone()));
        let mut cov = image::GrayImage::new(300, 120);
        for y in 20..100 {
            for x in 10..290 {
                cov.put_pixel(x, y, image::Luma([(x * 255 / 300) as u8 + 1]));
            }
        }
        let tip = lib.add_tip("char coal", &cov).unwrap();
        assert_eq!(tip, "char_coal.png");
        assert_eq!(lib.add_tip("char coal", &cov).unwrap(), "char_coal-2.png", "never over a tip that is there");
        assert!(lib.tips_for("krita/c)_Pencil-5_Tilted").contains(&tip), "any brush can switch to it");
        assert!(lib.add_tip("empty", &image::GrayImage::new(4, 4)).is_err());

        let id = lib.new_brush("Charcoal", &tip).unwrap();
        assert_eq!(id, "user/Charcoal");
        let b = lib.brush(&id).unwrap();
        assert!(!b.wash && !b.erase);
        assert!((b.diameter() - NEW_BRUSH_SIZE).abs() < 0.5, "{}", b.diameter());
        assert!(b.rotation.checked);
        let follows: Vec<SensorKind> = b.rotation.sensors.iter().map(|s| s.kind).collect();
        assert_eq!(follows, vec![SensorKind::DrawingAngle { offset: 0 }]);
        assert!(b.size.checked && b.size.sensors.iter().all(|s| s.kind == SensorKind::Pressure));
        assert!(b.texture.is_none() && !b.scatter.checked && !b.mirror.checked && !b.hue.checked);

        // The tip travels inside the preset: it loads without the tips.
        std::fs::remove_dir_all(root.join(".tips")).unwrap();
        lib.rescan();
        settle(&mut lib);
        assert_eq!(lib.entry(&id).unwrap().status, Status::Ready);
        assert!(lib.entries.iter().all(|e| !e.id.contains(".tips")), "the tips folder is not a brush");
        std::fs::remove_dir_all(&root).ok();
    }

    /// How thick a full-pressure stroke of `brush` at `diameter` is, from
    /// `a` to `b` on a 300 px canvas: the painted run across its middle,
    /// measured square to the stroke.
    fn stroke_thickness(brush: Arc<PixelBrush>, diameter: f64, a: (f32, f32), b: (f32, f32)) -> f32 {
        use crate::doc::canvas::Canvas;
        use crate::input::pointer::PointerSample;
        use crate::tools::ribbon::StrokeWorkspace;
        use crate::tools::stroke::StrokeBuilder;
        use crate::tools::{ActiveTool, BrushMode, SmoothingOptions};
        let size = 300;
        let mut c = Canvas::new(size, size);
        let settings = BrushSettings {
            mode: BrushMode::Krita,
            radius: (diameter / 2.0) as f32,
            color: [20, 20, 20, 255],
            ..BrushSettings::default()
        };
        let pre = c.pixels().into_owned();
        let mut ws = StrokeWorkspace::new();
        ws.begin(size, size, &settings);
        let mut s = StrokeBuilder::new_with_krita(settings, ActiveTool::PENCIL, 1.0, SmoothingOptions::default(), brush);
        for i in 0..=80 {
            let t = i as f32 / 80.0;
            let mut sample = PointerSample::at(a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, 1.0);
            sample.time_ms = i as f64 * 8.0;
            s.push(sample);
            s.flush(&mut c, &mut ws, &pre);
        }
        s.finish(&mut c, &mut ws, &pre);
        // Along the line through the middle, square to the stroke.
        let (dx, dy) = (b.0 - a.0, b.1 - a.1);
        let len = (dx * dx + dy * dy).sqrt();
        let (nx, ny) = (-dy / len, dx / len);
        let (mx, my) = ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        let px = c.pixels();
        let painted = (-140..=140)
            .map(|k| k as f32 * 0.5)
            .filter(|&d| {
                let (x, y) = ((mx + nx * d) as u32, (my + ny * d) as u32);
                x < size && y < size && px[((y * size + x) * 4 + 3) as usize] >= 128
            })
            .count();
        painted as f32 * 0.5
    }

    /// A new brush's size is how thick it paints: a tip that turns with
    /// the stroke lies along it, so its side across the stroke is the one
    /// the size sets, whichever way the stroke goes.
    #[test]
    fn a_turning_tip_s_size_is_the_stroke_s_thickness() {
        let root = crate::brush_library::import::tests::tmp("turn-size");
        let mut lib = BrushLibrary::new(Some(root.clone()));
        // A flat smudge, four times wider than high, as a stroke sample is.
        let tip = lib.add_tip("smudge", &image::GrayImage::from_pixel(160, 40, image::Luma([255]))).unwrap();
        let id = lib.new_brush("Smudge", &tip).unwrap();
        let b = lib.brush(&id).unwrap();
        for (a, z) in [((150.0, 40.0), (150.0, 260.0)), ((40.0, 150.0), (260.0, 150.0)), ((60.0, 240.0), (240.0, 60.0))] {
            let t = stroke_thickness(b.clone(), 24.0, a, z);
            assert!((t - 24.0).abs() <= 3.0, "{a:?} to {z:?}: {t} px thick at size 24");
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// What the user made sits in My brushes, what they brought from Krita
    /// in Imported; either can be deleted, folder and all, and nothing that
    /// comes with the app can.
    #[test]
    fn made_and_imported_brushes_group_apart_and_delete() {
        let root = crate::brush_library::import::tests::tmp("delete");
        // An import, as the Krita importer leaves one.
        let dir = root.join("Basic");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b)_Basic-2_Opacity.kpp"), defaults::kpp("b)_Basic-2_Opacity.kpp").unwrap()).unwrap();
        let info = import::SourceInfo {
            origin: "C:/Users/x/AppData/Roaming/krita/paintoppresets".into(),
            file: "b)_Basic-2_Opacity.kpp".into(),
            hash: "0".into(),
        };
        std::fs::write(dir.join("source.toml"), toml::to_string(&info).unwrap()).unwrap();
        let mut lib = BrushLibrary::new(Some(root.clone()));
        let tip = lib.add_tip("dot", &image::GrayImage::from_pixel(20, 20, image::Luma([255]))).unwrap();
        let made = lib.new_brush("Dot", &tip).unwrap();
        let edited = lib.save_as_new("krita/c)_Pencil-5_Tilted", &[], "Pencil copy").unwrap();
        settle(&mut lib);
        assert_eq!(lib.entry("user/Basic").unwrap().group, Group::Imported);
        assert_eq!(lib.entry(&made).unwrap().group, Group::Mine);
        assert_eq!(lib.entry(&edited).unwrap().group, Group::Mine);
        assert!(lib.entry(&made).unwrap().tooltip.contains("dot.png"), "{}", lib.entry(&made).unwrap().tooltip);
        assert_eq!(Group::ALL, [Group::App, Group::Krita, Group::Mine, Group::Imported], "the user's own after the app's, before Krita's");

        // The app's own stay.
        assert!(lib.delete("app/Pencil").is_err());
        assert!(lib.delete("krita/c)_Pencil-5_Tilted").is_err());
        assert!(lib.entry("krita/c)_Pencil-5_Tilted").is_some());

        lib.delete(&made).unwrap();
        lib.delete("user/Basic").unwrap();
        assert!(lib.entry(&made).is_none() && lib.entry("user/Basic").is_none());
        assert!(!dir.exists() && !root.join("Dot").exists());
        assert!(lib.brush(&made).is_none(), "nothing cached paints it");
        assert!(lib.entry(&edited).is_some(), "only what was asked goes");
        assert!(root.join(".tips").join(&tip).is_file(), "its tip stays for other brushes");
        std::fs::remove_dir_all(&root).ok();
    }

    /// The user's tips list by name; one renames (never over another, never
    /// out of the folder), one deletes, and nothing outside the tips folder
    /// can be reached that way.
    #[test]
    fn user_tips_rename_and_delete() {
        let root = crate::brush_library::import::tests::tmp("tips");
        let mut lib = BrushLibrary::new(Some(root.clone()));
        let ink = image::GrayImage::from_pixel(10, 10, image::Luma([255]));
        let a = lib.add_tip("Selection", &ink).unwrap();
        let b = lib.add_tip("Selection", &ink).unwrap();
        std::fs::write(root.join(".tips").join(".half.png.part"), b"x").unwrap();
        assert_eq!(lib.user_tip_files(), vec![b.clone(), a.clone()], "by name; the unfinished file is not a tip");

        let c = lib.rename_tip(&b, "  Owl grain ").unwrap();
        assert_eq!(c, "Owl_grain.png");
        assert!(root.join(".tips").join(&c).is_file() && !root.join(".tips").join(&b).exists());
        assert!(lib.rename_tip(&a, "Owl grain").is_err(), "not over another");
        assert!(lib.rename_tip(&a, "gradient").is_err(), "not over a shipped tip's name");
        assert_eq!(lib.rename_tip(&a, "../../x").unwrap(), "x.png", "a name, not a path");

        // A brush made on a tip keeps it after the tip is gone.
        let id = lib.new_brush("Owl", &c).unwrap();
        lib.delete_tip(&c).unwrap();
        assert!(lib.delete_tip("../Owl/Owl.kpp").is_err());
        assert!(lib.delete_tip(".tips").is_err());
        assert_eq!(lib.user_tip_files(), vec!["x.png".to_owned()]);
        lib.rescan();
        settle(&mut lib);
        assert_eq!(lib.entry(&id).unwrap().status, Status::Ready, "its own copy paints");
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn imported_presets_are_read_from_their_folders() {
        let root = std::env::temp_dir().join(format!("animator-brushes-{}", std::process::id()));
        let dir = root.join("Basic");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("b)_Basic-2_Opacity.kpp"), defaults::kpp("b)_Basic-2_Opacity.kpp").unwrap()).unwrap();
        let mut lib = BrushLibrary::new(Some(root.clone()));
        settle(&mut lib);
        let e = lib.entry("user/Basic").expect("imported entry");
        assert_eq!(e.group, Group::Imported);
        assert_eq!(e.status, Status::Ready);
        assert!(lib.brush("user/Basic").unwrap().wash);
        // Refusals say why, and have no brush.
        write_hairy(&root);
        lib.rescan();
        settle(&mut lib);
        let hairy = lib.entry("user/Hairy").expect("listed even though refused");
        assert!(matches!(&hairy.status, Status::Refused(why) if why.contains("hairybrush")), "{:?}", hairy.status);
        std::fs::remove_dir_all(&root).ok();
    }
}
