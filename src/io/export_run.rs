//! What every export shares while it runs: a count of frames for the window
//! to show, a way to stop it, and files that take their real names only once
//! all of them are whole.
//!
//! An export used to write straight over the file picked. One that failed
//! part-way, or was cut off, had by then wiped the good one from last time.
//! Now each is written under a name of its own beside the real one
//! ([`Staged`]), and nothing already there is touched until the last frame of
//! the last file is done.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Context, Result};

use crate::io::project_file::sibling;

/// Why an export that was stopped has nothing to show for it.
#[derive(Debug)]
pub struct Stopped;

impl std::fmt::Display for Stopped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("the export was stopped")
    }
}

impl std::error::Error for Stopped {}

/// How far an export has got, shared between its worker and the window.
#[derive(Default)]
pub struct Progress {
    done: AtomicUsize,
    total: AtomicUsize,
    stop: AtomicBool,
}

impl Progress {
    /// How many frames there are to write in all.
    pub fn set_total(&self, frames: usize) {
        self.total.store(frames, Ordering::Relaxed);
    }

    /// One more frame is written. Fails once Stop has been pressed: every
    /// exporter calls this after each frame and hands the failure on.
    pub fn step(&self) -> Result<()> {
        self.done.fetch_add(1, Ordering::Relaxed);
        self.check()
    }

    /// Fails once Stop has been pressed.
    pub fn check(&self) -> Result<()> {
        if self.stopped() {
            return Err(Stopped.into());
        }
        Ok(())
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    /// Frames written, and how many there are.
    pub fn count(&self) -> (usize, usize) {
        (self.done.load(Ordering::Relaxed), self.total.load(Ordering::Relaxed))
    }
}

/// The folder a PNG sequence's frames wait in, inside the one picked.
const TEMP_DIR: &str = ".animator-exporting";

/// Where a sequence goes when frames already there can't be replaced.
const SPARE_DIR: &str = "New export";

/// How long a finished file waits for another app to let go of its place — a
/// virus scanner or a synced folder looks at a new file for a moment.
const PATIENCE: Duration = Duration::from_secs(2);

/// The files of one export, under names of their own until [`Staged::commit`].
/// Dropped without one — a failure, a Stop — they go, and what was there
/// before stays as it was.
#[derive(Default)]
pub struct Staged {
    items: Vec<Item>,
    /// Folders made for this export, taken away again if it comes to nothing.
    made: Vec<PathBuf>,
}

struct Item {
    tmp: PathBuf,
    to: PathBuf,
    folder: bool,
}

impl Staged {
    /// Where to write the file that will be `to`. Fails now, not after the
    /// last frame, when `to` can't be replaced.
    pub fn file(&mut self, to: &Path) -> Result<PathBuf> {
        if !replaceable(to) {
            return Err(anyhow!("{} can't be replaced: it is open in another app, or read-only", name(to)));
        }
        let tmp = sibling(to, ".exporting");
        self.items.push(Item { tmp: tmp.clone(), to: to.to_path_buf(), folder: false });
        Ok(tmp)
    }

    /// Where to write the files that will go in folder `to`.
    pub fn folder(&mut self, to: &Path) -> Result<PathBuf> {
        if !to.exists() {
            fs::create_dir_all(to).with_context(|| format!("creating {to:?}"))?;
            self.made.push(to.to_path_buf());
        }
        let tmp = to.join(TEMP_DIR);
        if tmp.exists() {
            // Left by an export that was cut off.
            fs::remove_dir_all(&tmp).with_context(|| format!("clearing {tmp:?}"))?;
        }
        fs::create_dir(&tmp).with_context(|| format!("creating {tmp:?}"))?;
        self.items.push(Item { tmp: tmp.clone(), to: to.to_path_buf(), folder: true });
        Ok(tmp)
    }

    /// Give everything its real name, over what was there. A place another
    /// app won't let go of costs nothing: the new file goes beside it under a
    /// spare name, and the notes returned say so.
    pub fn commit(mut self) -> Result<Vec<String>> {
        let until = Instant::now() + PATIENCE;
        let mut notes = Vec::new();
        for item in std::mem::take(&mut self.items) {
            let note = if item.folder { commit_folder(&item, until)? } else { commit_file(&item, until)? };
            notes.extend(note);
        }
        self.made.clear();
        Ok(notes)
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        for i in &self.items {
            let _ = if i.folder { fs::remove_dir_all(&i.tmp) } else { fs::remove_file(&i.tmp) };
        }
        // Only goes if it is empty, so never with anything of the user's.
        for dir in self.made.iter().rev() {
            let _ = fs::remove_dir(dir);
        }
    }
}

fn commit_file(item: &Item, until: Instant) -> Result<Option<String>> {
    // On the disk, not just in the OS cache, before it takes the real name.
    fs::OpenOptions::new()
        .write(true)
        .open(&item.tmp)
        .and_then(|f| f.sync_all())
        .with_context(|| format!("flushing {:?}", item.tmp))?;
    if rename_patiently(&item.tmp, &item.to, until).is_ok() {
        return Ok(None);
    }
    let spare = free_name(&item.to);
    fs::rename(&item.tmp, &spare).with_context(|| format!("renaming {:?}", item.tmp))?;
    Ok(Some(format!(
        "{} is open in another app, so it was left as it is: the new one is {}",
        name(&item.to),
        name(&spare)
    )))
}

fn commit_folder(item: &Item, until: Instant) -> Result<Option<String>> {
    let mut files: Vec<(PathBuf, PathBuf)> = fs::read_dir(&item.tmp)
        .with_context(|| format!("reading {:?}", item.tmp))?
        .map(|e| e.map(|e| (e.path(), item.to.join(e.file_name()))))
        .collect::<std::io::Result<_>>()?;
    files.sort();
    // All checked before any moves, so the old frames and the new ones don't
    // end up shuffled together.
    let mut held = files.iter().find(|(_, to)| !replaceable(to));
    if held.is_none() {
        held = files.iter().find(|(from, to)| rename_patiently(from, to, until).is_err());
    }
    let Some((_, at)) = held else {
        fs::remove_dir_all(&item.tmp).with_context(|| format!("clearing {:?}", item.tmp))?;
        return Ok(None);
    };
    let spare = free_name(&item.to.join(SPARE_DIR));
    fs::rename(&item.tmp, &spare).with_context(|| format!("renaming {:?}", item.tmp))?;
    Ok(Some(format!(
        "{} is open in another app, so the frames that couldn't be replaced are in the folder \u{201c}{}\u{201d}",
        name(at),
        name(&spare)
    )))
}

/// Whether a file could be written over the one at `path`, if there is one.
fn replaceable(path: &Path) -> bool {
    // Opened to write, and not written to: it keeps what it has.
    !path.exists() || fs::OpenOptions::new().write(true).open(path).is_ok()
}

/// Rename `from` over `to`, trying again until `until` while something has
/// either of them open.
fn rename_patiently(from: &Path, to: &Path, until: Instant) -> std::io::Result<()> {
    loop {
        match fs::rename(from, to) {
            Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(50)),
            r => return r,
        }
    }
}

/// `path` with a number added to its name, the first that isn't taken:
/// `walk.mp4` gives `walk 2.mp4`.
fn free_name(path: &Path) -> PathBuf {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| path.with_file_name(format!("{stem} {n}{ext}")))
        .find(|p| !p.exists())
        .expect("some number is free")
}

/// The file's name, as a message says it.
fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A folder of its own under the system's temp one, gone after the test.
    pub(crate) struct Scratch(pub PathBuf);

    impl Scratch {
        pub(crate) fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("animator-export-{tag}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        /// Everything in it, by name.
        pub(crate) fn list(&self) -> Vec<String> {
            let mut v: Vec<String> =
                fs::read_dir(&self.0).unwrap().map(|e| name(&e.unwrap().path())).collect();
            v.sort();
            v
        }

        pub(crate) fn read(&self, file: &str) -> String {
            fs::read_to_string(self.0.join(file)).unwrap()
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_file_replaces_the_old_one_only_once_committed() {
        let dir = Scratch::new("file");
        let to = dir.0.join("walk.gif");
        fs::write(&to, "old").unwrap();

        let mut s = Staged::default();
        let tmp = s.file(&to).unwrap();
        fs::write(&tmp, "half").unwrap();
        assert_eq!(dir.read("walk.gif"), "old", "untouched while it is written");
        drop(s);
        assert_eq!((dir.list(), dir.read("walk.gif")), (vec!["walk.gif".into()], "old".into()), "and after it fails");

        let mut s = Staged::default();
        fs::write(s.file(&to).unwrap(), "new").unwrap();
        assert!(s.commit().unwrap().is_empty());
        assert_eq!((dir.list(), dir.read("walk.gif")), (vec!["walk.gif".into()], "new".into()));
    }

    /// A sequence's frames go in together, over the old ones of the same
    /// names; what else is in the folder stays.
    #[test]
    fn a_sequence_s_frames_go_in_together() {
        let dir = Scratch::new("folder");
        for f in ["frame_0000.png", "notes.txt"] {
            fs::write(dir.0.join(f), "old").unwrap();
        }
        let write = |s: &mut Staged| {
            let tmp = s.folder(&dir.0).unwrap();
            for f in ["frame_0000.png", "frame_0001.png"] {
                fs::write(tmp.join(f), "new").unwrap();
            }
        };
        let mut s = Staged::default();
        write(&mut s);
        drop(s);
        assert_eq!(dir.list(), ["frame_0000.png", "notes.txt"]);
        assert_eq!(dir.read("frame_0000.png"), "old");

        let mut s = Staged::default();
        write(&mut s);
        assert!(s.commit().unwrap().is_empty());
        assert_eq!(dir.list(), ["frame_0000.png", "frame_0001.png", "notes.txt"]);
        assert_eq!((dir.read("frame_0000.png"), dir.read("notes.txt")), ("new".into(), "old".into()));
    }

    /// Folders made for an export that comes to nothing go again; ones that
    /// were there don't, empty or not.
    #[test]
    fn a_folder_made_for_nothing_goes_again() {
        let dir = Scratch::new("made");
        let there = dir.0.join("there");
        fs::create_dir(&there).unwrap();
        let mut s = Staged::default();
        s.folder(&dir.0.join("BG")).unwrap();
        s.folder(&there).unwrap();
        assert_eq!(dir.list(), ["BG", "there"]);
        drop(s);
        assert_eq!(dir.list(), ["there"]);
        // One cut off before it could tidy up is cleared by the next.
        fs::create_dir(there.join(TEMP_DIR)).unwrap();
        fs::write(there.join(TEMP_DIR).join("frame_0009.png"), "stale").unwrap();
        let mut s = Staged::default();
        s.folder(&there).unwrap();
        s.commit().unwrap();
        assert_eq!(fs::read_dir(&there).unwrap().count(), 0);
    }

    /// A file another app holds is refused before anything is drawn; one
    /// taken hold of meanwhile costs the new file only its name.
    #[cfg(windows)]
    #[test]
    fn a_file_open_elsewhere_is_never_worth_losing_the_export_over() {
        use std::os::windows::fs::OpenOptionsExt;
        let hold = |p: &Path| fs::OpenOptions::new().read(true).share_mode(0).open(p).unwrap();
        let dir = Scratch::new("held");
        let to = dir.0.join("walk.mp4");
        fs::write(&to, "old").unwrap();

        let held = hold(&to);
        let why = Staged::default().file(&to).unwrap_err().to_string();
        assert!(why.contains("walk.mp4") && why.contains("open in another app"), "{why}");
        drop(held);

        let mut s = Staged::default();
        fs::write(s.file(&to).unwrap(), "new").unwrap();
        let held = hold(&to);
        let notes = s.commit().unwrap();
        drop(held);
        assert!(notes[0].contains("walk 2.mp4"), "{notes:?}");
        assert_eq!((dir.read("walk.mp4"), dir.read("walk 2.mp4")), ("old".into(), "new".into()));
        assert_eq!(dir.list(), ["walk 2.mp4", "walk.mp4"]);

        // A sequence: the old frames all stay, the new ones all go aside.
        let seq = dir.0.join("seq");
        fs::create_dir(&seq).unwrap();
        for f in ["frame_0000.png", "frame_0001.png"] {
            fs::write(seq.join(f), "old").unwrap();
        }
        let mut s = Staged::default();
        let tmp = s.folder(&seq).unwrap();
        for f in ["frame_0000.png", "frame_0001.png"] {
            fs::write(tmp.join(f), "new").unwrap();
        }
        let held = hold(&seq.join("frame_0001.png"));
        let notes = s.commit().unwrap();
        drop(held);
        assert!(notes[0].contains("frame_0001.png") && notes[0].contains("New export 2"), "{notes:?}");
        assert_eq!(fs::read_to_string(seq.join("frame_0000.png")).unwrap(), "old");
        assert_eq!(fs::read_to_string(seq.join("New export 2").join("frame_0000.png")).unwrap(), "new");
    }

    #[test]
    fn stop_ends_it_at_the_next_frame() {
        let p = Progress::default();
        p.set_total(3);
        p.step().unwrap();
        assert_eq!(p.count(), (1, 3));
        p.stop();
        let e = p.step().context("exporting the pass BG").unwrap_err();
        assert!(e.downcast_ref::<Stopped>().is_some(), "still told apart under a context");
        assert!(p.check().is_err());
    }
}
