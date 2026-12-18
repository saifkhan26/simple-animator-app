//! Running an export: the file picked, the worker that writes it, how far it
//! has got, and Stop.
//!
//! The worker has the project as it was when Export was clicked, so drawing
//! goes on meanwhile, and so does opening another project. One runs at a
//! time. Nothing already on disk is touched until it is done (see
//! [`crate::io::export_run`]).
//!
//! What the export window sets is [`ExportConfig`](super::ExportConfig); what
//! each format writes is its own file under `src/io`.
//!
//! A child of `app` so it can reach `AppState`'s private state.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use anyhow::Result;

use super::{AppState, ExportKind, MP4_PRESETS};
use crate::doc::camera::Camera;
use crate::doc::project::Project;
use crate::io::export_run::{Progress, Staged};
use crate::io::mp4_export::Mp4Settings;
use crate::io::sprite_sheet::SheetOptions;
use crate::io::{gif_export, kra, mp4_export, passes, png_seq, sprite_sheet, webp_export};

/// How long closing the app waits for a stopped export to clear up after
/// itself.
const EXIT_WAIT: Duration = Duration::from_secs(5);

/// An export under way.
pub struct ExportJob {
    rx: Receiver<Result<Exported>>,
    progress: Arc<Progress>,
    /// What is being exported, as the strip says it: "GIF".
    what: &'static str,
    /// The window was closed once while this ran, and stayed to say so.
    pub(super) close_asked: bool,
}

/// What an export wrote.
struct Exported {
    /// The file's name, or the passes', for the message.
    name: String,
    /// Anything that went other than asked: a file that had to take a spare
    /// name.
    notes: Vec<String>,
}

/// Everything the worker needs, taken from the app once.
struct Plan {
    project: Project,
    path: PathBuf,
    kind: ExportKind,
    range: (usize, usize),
    order: Vec<usize>,
    cams: Option<Vec<Camera>>,
    /// Times a WebP plays, 0 = forever.
    plays: u16,
    sheet: SheetOptions,
    mp4: Mp4Settings,
    /// The flat export, with every layer together.
    flat: bool,
    passes: Vec<(usize, String)>,
}

impl Plan {
    /// Frames it writes in all, over every file.
    fn frames(&self) -> usize {
        let each = match self.kind {
            ExportKind::SpriteSheet => self.range.1.saturating_sub(self.range.0) + 1,
            _ => self.order.len(),
        };
        each * (usize::from(self.flat) + self.passes.len())
    }

    /// Write it all, then put it all in place. Returns the notes
    /// [`Staged::commit`] makes.
    fn run(&self, progress: &Progress) -> Result<Vec<String>> {
        progress.set_total(self.frames());
        let folder = self.kind == ExportKind::PngSequence;
        let mut staged = Staged::default();
        passes::write(&self.project, &self.path, folder, self.flat, &self.passes, |project, to| {
            let tmp = if folder { staged.folder(to)? } else { staged.file(to)? };
            self.one(project, &tmp, progress)
        })?;
        staged.commit()
    }

    /// Write `project` to `path` in the plan's format.
    fn one(&self, project: &Project, path: &Path, progress: &Progress) -> Result<()> {
        let (order, cams) = (&self.order, self.cams.as_deref());
        match self.kind {
            ExportKind::PngSequence => png_seq::export_to(project, path, order, cams, progress),
            ExportKind::Gif => gif_export::export_to(project, path, order, cams, progress),
            ExportKind::Webp => webp_export::export_to(project, path, order, cams, self.plays, progress),
            ExportKind::Mp4 => mp4_export::export_to(project, path, &self.mp4, order, cams, progress),
            ExportKind::SpriteSheet => sprite_sheet::export_to(project, path, self.range, &self.sheet, progress),
        }
    }
}

impl AppState {
    /// The export window's Export: ask where to, and start.
    pub fn start_export(&mut self) {
        if self.export_busy() {
            return;
        }
        let kind = self.export_cfg.kind;
        let dialog = rfd::FileDialog::new().set_title(kind.title());
        let target = match kind {
            ExportKind::PngSequence => dialog.pick_folder(),
            ExportKind::Gif => dialog.add_filter("GIF", &["gif"]).set_file_name("animation.gif").save_file(),
            ExportKind::Webp => dialog.add_filter("WebP", &["webp"]).set_file_name("animation.webp").save_file(),
            ExportKind::Mp4 => dialog.add_filter("MP4 video", &["mp4"]).set_file_name("animation.mp4").save_file(),
            ExportKind::SpriteSheet => {
                dialog.add_filter("PNG image", &["png"]).set_file_name("sheet.png").save_file()
            }
        };
        if let Some(path) = target {
            self.export_to(path);
        }
    }

    /// Export to `path` as the export window is set.
    fn export_to(&mut self, path: PathBuf) {
        let cfg = &self.export_cfg;
        let kind = cfg.kind;
        let last = self.project.frame_count.saturating_sub(1);
        let range = (cfg.start.min(last), cfg.end.min(last));
        let separate = cfg.separate;
        let flat = !separate || cfg.with_flat;
        let passes = if separate { self.export_passes() } else { Vec::new() };
        let (order, cams) = self.export_order(kind, range);
        let plan = Plan {
            project: self.project.clone(),
            kind,
            range,
            order,
            cams,
            plays: if cfg.webp_stop { cfg.webp_plays.max(1) } else { 0 },
            sheet: SheetOptions { columns: cfg.sheet_columns, padding: cfg.sheet_padding },
            mp4: Mp4Settings { crf: cfg.mp4.crf, preset: MP4_PRESETS[cfg.mp4.preset_idx.min(MP4_PRESETS.len() - 1)] },
            flat,
            passes,
            path,
        };
        let file = file_name(&plan.path);
        let name = if separate {
            let list: Vec<&str> = plan.passes.iter().map(|(_, n)| n.as_str()).collect();
            let n = plan.passes.len();
            let what = format!("{n} {} ({})", if n == 1 { "pass" } else { "passes" }, list.join(", "));
            if flat {
                format!("{file} + {what}")
            } else {
                what
            }
        } else {
            file
        };
        self.run_export(kind.noun(), move |progress| {
            let notes = plan.run(progress)?;
            log::info!("Exported {} frames → {}", progress.count().0, plan.path.display());
            Ok(Exported { name, notes })
        });
    }

    /// File ▸ Export ▸ Krita document: the whole project as an animated
    /// `.kra`. One-way — this starts no link.
    pub fn export_kra(&mut self) {
        if self.export_busy() {
            return;
        }
        let stem = self
            .project_path
            .as_ref()
            .and_then(|p| p.file_stem())
            .map_or_else(|| "animation".to_string(), |s| s.to_string_lossy().into_owned());
        let Some(path) = rfd::FileDialog::new()
            .set_title("Export Krita document")
            .add_filter("Krita document", &["kra"])
            .set_file_name(format!("{stem}.kra"))
            .save_file()
        else {
            return;
        };
        self.export_kra_to(path);
    }

    fn export_kra_to(&mut self, path: PathBuf) {
        let uuids: Vec<String> = self.project.layers.iter().map(|_| crate::krita_link::new_uuid()).collect();
        let selected = self.project.current_layer;
        let mut project = self.project.clone();
        self.run_export("Krita document", move |progress| {
            // Krita has no clipping to match ours: clipped layers go cut.
            crate::doc::clip::bake_clipping(&mut project);
            let mut staged = Staged::default();
            let tmp = staged.file(&path)?;
            let opts = kra::WriteOpts { layer_uuids: &uuids, selected_layer: selected, carried: &[] };
            progress.set_total(kra::drawings(&project));
            let bytes = kra::write_counted(&project, &opts, &mut || progress.step())?;
            std::fs::write(tmp, bytes)?;
            let notes = staged.commit()?;
            Ok(Exported { name: file_name(&path), notes })
        });
    }

    /// Run `work` as the export, on a worker.
    fn run_export(&mut self, what: &'static str, work: impl FnOnce(&Progress) -> Result<Exported> + Send + 'static) {
        let progress = Arc::new(Progress::default());
        let (tx, rx) = mpsc::channel();
        let shared = progress.clone();
        thread::spawn(move || {
            let _ = tx.send(work(&shared));
        });
        self.export_job = Some(ExportJob { rx, progress, what, close_asked: false });
    }

    /// Whether an export is running, saying so if one is.
    fn export_busy(&mut self) -> bool {
        let busy = self.export_job.is_some();
        if busy {
            self.krita_notice("An export is still running. Stop it, or let it finish first.", true);
        }
        busy
    }

    /// What the export under way has got to, and how far along that is
    /// (`None` while there is nothing to count).
    pub fn export_progress(&self) -> Option<(String, Option<f32>)> {
        let j = self.export_job.as_ref()?;
        let (done, total) = j.progress.count();
        Some(if j.progress.stopped() {
            ("Stopping the export…".to_string(), None)
        } else if total == 0 {
            (format!("Exporting {}…", j.what), None)
        } else if done >= total {
            // Every frame is in, and the file isn't closed yet: ffmpeg is
            // still encoding what it was fed.
            (format!("Finishing the {}…", j.what), None)
        } else {
            (format!("Exporting {}  {done} / {total}", j.what), Some(done as f32 / total as f32))
        })
    }

    /// Stop the export under way. Nothing of it is kept.
    pub fn stop_export(&mut self) {
        if let Some(j) = &self.export_job {
            j.progress.stop();
        }
    }

    /// Per frame: land an export that is over.
    pub(super) fn poll_export(&mut self) {
        let Some(job) = self.export_job.take() else {
            return;
        };
        match job.rx.try_recv() {
            Err(TryRecvError::Empty) => self.export_job = Some(job),
            Ok(Ok(Exported { name, notes })) => {
                self.save_toast = Some((format!("Exported {name}"), Instant::now() + Self::TOAST_TTL));
                self.export_error = None;
                if !notes.is_empty() {
                    self.krita_notice(format!("{}.", notes.join(". ")), true);
                }
            }
            // Asked for, so no failure: whatever it says went wrong.
            Ok(Err(_)) if job.progress.stopped() => {
                self.toast("Export stopped: nothing was changed".to_string());
            }
            Ok(Err(e)) => {
                log::error!("Export failed: {e:#}");
                self.export_error = Some(format!("{e:#}"));
            }
            Err(TryRecvError::Disconnected) => {
                log::error!("Export worker died");
                self.export_error = Some("Export worker died".to_string());
            }
        }
    }

    /// Closing the window with an export running: the first time it stays
    /// open and says so. Whether it stays.
    pub(super) fn export_holds_close(&mut self) -> bool {
        let Some(job) = self.export_job.as_mut().filter(|j| !j.close_asked) else {
            return false;
        };
        job.close_asked = true;
        self.krita_notice("An export is still running. Close again to stop it and quit.", true);
        true
    }

    /// The app is going: stop the export, and wait for it to take its
    /// half-written files away.
    pub(super) fn end_export(&mut self) {
        if let Some(job) = self.export_job.take() {
            job.progress.stop();
            let _ = job.rx.recv_timeout(EXIT_WAIT);
        }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::io::export_run::tests::Scratch;

    /// Three layers' worth of small drawings over `frames` frames.
    fn scene(frames: usize) -> AppState {
        let mut st = AppState::for_test();
        st.load_project(Project::new(16, 12, 12.0), None);
        st.project.ensure_frame_count(frames);
        for f in 0..frames {
            let id = st.project.alloc_cell_for(0);
            let at = (f % 16) * 4;
            st.project.cell_mut(id).unwrap().pixels_mut()[at..at + 4].copy_from_slice(&[200, 30, 40, 255]);
            st.project.layers[0].set_key(f, id);
        }
        st.export_cfg.offer_range(frames - 1);
        st
    }

    /// Poll until the export is over.
    fn finish(st: &mut AppState) {
        let until = Instant::now() + Duration::from_secs(60);
        while st.export_job.is_some() {
            assert!(Instant::now() < until, "the export never ended");
            st.poll_export();
            thread::sleep(Duration::from_millis(2));
        }
    }

    /// Every format but MP4, which needs ffmpeg: counted to the last frame,
    /// put in place whole, and nothing left beside it.
    #[test]
    fn every_format_counts_its_frames_and_tidies_up() {
        for (kind, file) in [
            (ExportKind::Gif, "a.gif"),
            (ExportKind::Webp, "a.webp"),
            (ExportKind::SpriteSheet, "a.png"),
            (ExportKind::PngSequence, ""),
        ] {
            let dir = Scratch::new("formats");
            let mut st = scene(4);
            st.export_cfg.kind = kind;
            st.export_to(dir.0.join(file));
            let progress = st.export_job.as_ref().unwrap().progress.clone();
            finish(&mut st);
            assert_eq!(st.export_error, None, "{file}");
            assert_eq!(progress.count(), (4, 4), "{file}");
            let want: Vec<String> = match kind {
                ExportKind::PngSequence => (0..4).map(|f| format!("frame_{f:04}.png")).collect(),
                _ => vec![file.to_string()],
            };
            assert_eq!(dir.list(), want);
            assert!(st.save_toast.as_ref().is_some_and(|t| t.0.starts_with("Exported")));
        }
    }

    #[test]
    fn a_krita_document_counts_its_drawings() {
        let dir = Scratch::new("kra");
        let mut st = scene(5);
        st.export_kra_to(dir.0.join("a.kra"));
        let progress = st.export_job.as_ref().unwrap().progress.clone();
        finish(&mut st);
        assert_eq!((st.export_error.clone(), progress.count()), (None, (5, 5)));
        assert_eq!(dir.list(), ["a.kra"]);
    }

    /// Stopped or failed, an export leaves the file from last time as it was
    /// and nothing of its own, whichever pass it had got to.
    #[test]
    fn a_stopped_export_leaves_the_old_files_alone() {
        let dir = Scratch::new("stopped");
        let mut st = scene(6);
        st.project.add_layer();
        for (file, text) in [("a.gif", "old"), ("a_Layer 1.gif", "old too")] {
            std::fs::write(dir.0.join(file), text).unwrap();
        }
        st.export_cfg.kind = ExportKind::Gif;
        (st.export_cfg.separate, st.export_cfg.with_flat) = (true, true);
        let before = dir.list();
        st.export_to(dir.0.join("a.gif"));
        st.stop_export();
        assert!(st.export_progress().is_some_and(|(text, _)| text.contains("Stopping")));
        finish(&mut st);
        assert_eq!(st.export_error, None, "stopping is no failure");
        assert!(st.save_toast.as_ref().is_some_and(|t| t.0.contains("stopped")));
        assert_eq!(dir.list(), before);
        assert_eq!((dir.read("a.gif"), dir.read("a_Layer 1.gif")), ("old".into(), "old too".into()));

        // A format that refuses the size: a failure, and just as harmless.
        std::fs::write(dir.0.join("a.webp"), "old").unwrap();
        st.export_cfg.kind = ExportKind::Webp;
        st.export_cfg.separate = false;
        st.project.camera_opts.size = Some((20_000, 8));
        st.export_to(dir.0.join("a.webp"));
        finish(&mut st);
        assert!(st.export_error.as_ref().is_some_and(|e| e.contains("at most")), "{:?}", st.export_error);
        // Its own message, never the save's: that one offers to save the
        // project. And an export that works says nothing of a save that
        // didn't.
        assert_eq!(st.save_error, None);
        st.save_error = Some("disk full".into());
        st.project.camera_opts.size = None;
        st.export_to(dir.0.join("b.webp"));
        finish(&mut st);
        assert_eq!((st.export_error.clone(), st.save_error.as_deref()), (None, Some("disk full")));
        assert_eq!(dir.read("a.webp"), "old");
        assert!(!dir.list().iter().any(|f| f.contains("exporting")), "{:?}", dir.list());
    }

    /// A second export waits its turn, and another project can be opened
    /// meanwhile without losing the first.
    #[test]
    fn one_export_runs_at_a_time_and_outlives_its_project() {
        let dir = Scratch::new("one");
        let mut st = scene(4);
        st.export_cfg.kind = ExportKind::Gif;
        st.export_to(dir.0.join("a.gif"));
        assert!(st.export_busy());
        assert!(st.krita_toast.as_ref().is_some_and(|t| t.0.contains("still running")));
        st.reset_with(8, 8, 12.0);
        finish(&mut st);
        assert_eq!(dir.list(), ["a.gif"]);
    }

    /// Closing asks once, and quitting leaves no half-written file.
    #[test]
    fn closing_during_an_export_asks_once_then_stops_it() {
        let dir = Scratch::new("close");
        let mut st = scene(30);
        st.export_cfg.kind = ExportKind::PngSequence;
        assert!(!st.export_holds_close(), "nothing running");
        st.export_to(dir.0.clone());
        assert!(st.export_holds_close());
        assert!(!st.export_holds_close(), "the second time it goes");
        st.end_export();
        let left = dir.list();
        assert!(left.is_empty() || left.len() == 30, "all or nothing: {left:?}");
    }
}
