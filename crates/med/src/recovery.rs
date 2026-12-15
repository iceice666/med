//! Unsaved changes kept on disk, so that med stopped by a crash, a kill or
//! the power going off loses a few seconds of them at most.
//!
//! Each file tab with unsaved changes has its whole text written to
//! `<state>/recovery/`, a second or so after it changes, in a file named
//! as `undo_file` names its histories. The file goes once the tab has no
//! unsaved changes: saved, undone back to the file, or closed with `!`.
//! So one that is still there when the file is opened is from a med that
//! never got to say: unless that med is still running, which the lock it
//! holds on `<pid>.lock` tells. Nothing about it is ever an error: what
//! cannot be written or read is none.

use crate::undo_file::fnv;
use serde::{Deserialize, Serialize};
use std::fs::{self, File, TryLockError};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

const FORMAT: u32 = 1;

/// The unsaved text of a file.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub(crate) struct Recovery {
    pub format: u32,
    /// The file the changes are to, its full path.
    pub path: PathBuf,
    /// The text on disk the changes were made to: its length in bytes
    /// and its hash, as the buffer has it (`\n` line endings).
    pub base_len: usize,
    pub base_hash: u64,
    /// The text of the buffer.
    pub text: String,
    /// Where the cursor was, in chars.
    pub cursor: usize,
    /// The process that wrote it, by the lock it holds.
    pub pid: u32,
    /// When it was written, in seconds since 1970.
    pub written: u64,
}

impl Recovery {
    pub(crate) fn new(path: PathBuf, base: (usize, u64), text: String, cursor: usize) -> Self {
        let written = now();
        Self {
            format: FORMAT,
            path,
            base_len: base.0,
            base_hash: base.1,
            text,
            cursor,
            pid: std::process::id(),
            written,
        }
    }

    /// Whether `text` is what the changes were made to.
    pub(crate) fn fits(&self, text: &str) -> bool {
        (self.base_len, self.base_hash) == id(text)
    }
}

/// A text told apart from others by its length and hash.
pub(crate) fn id(text: &str) -> (usize, u64) {
    (text.len(), fnv(text.as_bytes()))
}

/// Where the unsaved text of `file` is kept in `dir`.
pub(crate) fn path_for(dir: &Path, file: &Path) -> PathBuf {
    crate::undo_file::path_for(dir, file)
}

/// The unsaved text kept for `file`, if any of this format and file.
pub(crate) fn read(dir: &Path, file: &Path) -> Option<Recovery> {
    let json = fs::read(path_for(dir, file)).ok()?;
    let kept: Recovery = serde_json::from_slice(&json).ok()?;
    let file = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
    (kept.format == FORMAT && kept.path == file).then_some(kept)
}

/// Who wrote a kept text.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Owner {
    /// A process that is gone: the text was left behind.
    Gone,
    /// This one.
    This,
    /// Another med, still running.
    Other,
}

/// Who `pid` is, by the lock it holds in `dir`. The lock of one that is
/// gone is taken away.
pub(crate) fn owner(dir: &Path, pid: u32) -> Owner {
    if pid == std::process::id() {
        return Owner::This;
    }
    let lock = lock_path(dir, pid);
    let Ok(file) = File::open(&lock) else {
        return Owner::Gone;
    };
    match file.try_lock() {
        Ok(()) => {
            drop(file);
            fs::remove_file(&lock).ok();
            Owner::Gone
        }
        Err(TryLockError::WouldBlock) => Owner::Other,
        // Not known to be gone: left alone.
        Err(TryLockError::Error(_)) => Owner::Other,
    }
}

fn lock_path(dir: &Path, pid: u32) -> PathBuf {
    dir.join(format!("{pid}.lock"))
}

/// The lock this process holds for as long as it runs, however it ends.
static LOCK: OnceLock<File> = OnceLock::new();

/// Take this process's lock in `dir`, made if need be.
pub(crate) fn hold_lock(dir: &Path) -> std::io::Result<()> {
    if LOCK.get().is_some() {
        return Ok(());
    }
    fs::create_dir_all(dir)?;
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(lock_path(dir, std::process::id()))?;
    file.lock()?;
    let _ = LOCK.set(file);
    sweep_locks(dir);
    sweep_old(dir);
    Ok(())
}

/// How long changes left behind are kept: a med that has not opened the
/// file in this long is not going to.
const MAX_AGE: u64 = 30 * 24 * 60 * 60;

/// The kept texts in `dir`, of this format, with where each is.
fn all(dir: &Path) -> Vec<(PathBuf, Recovery)> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let json = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "json"));
    json.filter_map(|path| {
        let kept: Recovery = serde_json::from_slice(&fs::read(&path).ok()?).ok()?;
        (kept.format == FORMAT).then_some((path, kept))
    })
    .collect()
}

/// Take away the changes left behind longer ago than [`MAX_AGE`].
fn sweep_old(dir: &Path) {
    let now = now();
    for (path, kept) in all(dir) {
        if kept.written + MAX_AGE < now && owner(dir, kept.pid) == Owner::Gone {
            fs::remove_file(path).ok();
        }
    }
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// Changes a med that is gone left of a file.
#[derive(Debug, PartialEq)]
pub(crate) struct Left {
    /// The file, its full path.
    pub path: PathBuf,
    /// When they were kept, in seconds since 1970.
    pub written: u64,
    /// The line the cursor was on, from 0.
    pub line: usize,
    /// The file is not the one they were made to any more: changed or
    /// gone since. `:recover` takes them all the same.
    pub stale: bool,
}

/// The changes meds that are gone left of the files under `root`, by
/// path.
pub(crate) fn left(dir: &Path, root: &Path) -> Vec<Left> {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut left: Vec<Left> = all(dir)
        .into_iter()
        .filter(|(_, kept)| kept.path.starts_with(&root))
        .filter(|(_, kept)| owner(dir, kept.pid) == Owner::Gone)
        .map(|(_, kept)| {
            // As the buffer reads it.
            let disk = fs::read_to_string(&kept.path).map(|text| text.replace("\r\n", "\n"));
            let line = kept.text.chars().take(kept.cursor).filter(|&c| c == '\n');
            Left {
                stale: !disk.is_ok_and(|text| kept.fits(&text)),
                line: line.count(),
                written: kept.written,
                path: kept.path,
            }
        })
        .collect();
    left.sort_by(|a, b| a.path.cmp(&b.path));
    left
}

/// Take away the locks of the meds that are gone, which they leave
/// however they end.
fn sweep_locks(dir: &Path) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let pid = name.to_str().and_then(|name| name.strip_suffix(".lock"));
        if let Some(pid) = pid.and_then(|pid| pid.parse().ok()) {
            owner(dir, pid);
        }
    }
}

/// The writing and taking away of one tab's kept text, in that order
/// whatever thread writes: a text written after it was taken away is not
/// put in its place.
#[derive(Clone, Default)]
pub(crate) struct Keeper(Arc<Mutex<u64>>);

impl Keeper {
    /// What [`Keeper::write`] is to be given now.
    pub(crate) fn now(&self) -> u64 {
        *self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Keep `kept` in `dir`, unless taken away since `at`. Whole or not at
    /// all. For a thread of its own: it can be large.
    pub(crate) fn write(&self, at: u64, dir: &Path, kept: &Recovery) {
        let Ok(json) = serde_json::to_vec(kept) else {
            return;
        };
        let path = path_for(dir, &kept.path);
        let partial = path.with_extension(format!("json.{}.partial", std::process::id()));
        // On the disk before it takes the place of the last: the power
        // going off is among what it is for.
        let written = fs::create_dir_all(dir)
            .and_then(|()| File::create(&partial))
            .and_then(|mut file| {
                file.write_all(&json)?;
                file.sync_all()
            });
        if written.is_err() {
            fs::remove_file(&partial).ok();
            return;
        }
        let current = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if *current != at || fs::rename(&partial, &path).is_err() {
            fs::remove_file(&partial).ok();
            return;
        }
        drop(current);
        #[cfg(unix)]
        if let Ok(dir) = File::open(dir) {
            let _ = dir.sync_all();
        }
    }

    /// Take away the text kept for `file` in `dir`, and any being written.
    pub(crate) fn remove(&self, dir: &Path, file: &Path) {
        let mut current = self.0.lock().unwrap_or_else(|e| e.into_inner());
        *current += 1;
        fs::remove_file(path_for(dir, file)).ok();
    }
}

/// When `secs` was, here, as `12-08 01:20`.
pub(crate) fn when(secs: u64) -> String {
    #[cfg(unix)]
    {
        let time = secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to locals that live through the call.
        if !unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
            return format!(
                "{:02}-{:02} {:02}:{:02}",
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min
            );
        }
    }
    let minutes = secs / 60;
    format!("{:02}:{:02} UTC", minutes / 60 % 24, minutes % 60)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "med-recovery-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn kept(dir: &Dir) -> Recovery {
        let file = dir.0.join("a.txt");
        Recovery::new(file, id("old\n"), "new\n".into(), 2)
    }

    #[test]
    fn what_is_written_is_read() {
        let dir = Dir::new();
        let state = dir.0.join("recovery");
        let kept = kept(&dir);
        let keeper = Keeper::default();
        keeper.write(keeper.now(), &state, &kept);
        assert_eq!(read(&state, &kept.path), Some(kept.clone()));
        assert!(kept.fits("old\n") && !kept.fits("new\n"));
        // Nothing is left beside it.
        assert_eq!(fs::read_dir(&state).unwrap().count(), 1);

        keeper.remove(&state, &kept.path);
        assert_eq!(read(&state, &kept.path), None);
    }

    #[test]
    fn what_is_taken_away_is_not_written_after() {
        let dir = Dir::new();
        let kept = kept(&dir);
        let keeper = Keeper::default();
        let at = keeper.now();
        keeper.remove(&dir.0, &kept.path);
        keeper.write(at, &dir.0, &kept);
        assert_eq!(read(&dir.0, &kept.path), None);
        assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
    }

    #[test]
    fn a_file_of_another_format_or_broken_is_none() {
        let dir = Dir::new();
        let mut kept = kept(&dir);
        let path = path_for(&dir.0, &kept.path);
        kept.format = FORMAT + 1;
        fs::write(&path, serde_json::to_vec(&kept).unwrap()).unwrap();
        assert_eq!(read(&dir.0, &kept.path), None);
        fs::write(&path, "{\"format\": 1, \"path\":").unwrap();
        assert_eq!(read(&dir.0, &kept.path), None);
    }

    #[test]
    fn a_lock_held_is_a_med_running() {
        let dir = Dir::new();
        // A process that is no more, or not med.
        let pid = u32::MAX - 7;
        assert_eq!(owner(&dir.0, pid), Owner::Gone);
        assert_eq!(owner(&dir.0, std::process::id()), Owner::This);

        let lock = lock_path(&dir.0, pid);
        let held = File::create(&lock).unwrap();
        held.lock().unwrap();
        assert_eq!(owner(&dir.0, pid), Owner::Other);
        assert!(lock.exists());
        drop(held);
        // A process another test starts may share the lock for a moment,
        // between its fork and its exec.
        let gone = (0..200).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(10));
            owner(&dir.0, pid) == Owner::Gone
        });
        assert!(gone);
        assert!(!lock.exists());

        // Those of the meds that are gone go when one takes its own.
        let other = lock_path(&dir.0, pid);
        File::create(&other).unwrap();
        sweep_locks(&dir.0);
        assert!(!other.exists());
    }

    /// `text` kept for `file` by a med that is gone, `age` seconds ago.
    fn left_by_one_gone(state: &Path, file: &Path, base: &str, text: &str, age: u64) {
        let mut kept = Recovery::new(file.to_path_buf(), id(base), text.into(), text.len());
        kept.pid = u32::MAX - 9;
        kept.written -= age;
        fs::create_dir_all(state).unwrap();
        fs::write(path_for(state, file), serde_json::to_vec(&kept).unwrap()).unwrap();
    }

    #[test]
    fn what_was_left_is_listed_by_project() {
        let dir = Dir::new();
        let state = dir.0.join("recovery");
        let project = dir.0.join("project");
        fs::create_dir_all(project.join("src")).unwrap();
        let (a, b) = (project.join("src/a.txt"), project.join("b.txt"));
        fs::write(&a, "old\r\n").unwrap();
        fs::write(&b, "changed since\n").unwrap();
        left_by_one_gone(&state, &a, "old\n", "old\nnew\n", 60);
        left_by_one_gone(&state, &b, "old\n", "new\n", 60);
        // Of another project, and of this med, still running.
        left_by_one_gone(&state, &dir.0.join("c.txt"), "", "new\n", 60);
        let ours = Recovery::new(project.join("d.txt"), id(""), "new\n".into(), 0);
        Keeper::default().write(0, &state, &ours);

        let left = left(&state, &project);
        let paths: Vec<_> = left.iter().map(|left| left.path.clone()).collect();
        assert_eq!(paths, [b.clone(), a.clone()]);
        assert!(left[0].stale && !left[1].stale);
        assert_eq!(left[1].line, 2);

        // Gone, the file is not what they were made to either.
        fs::remove_file(&a).unwrap();
        assert!(self::left(&state, &project).iter().all(|left| left.stale));
    }

    #[test]
    fn what_was_left_long_ago_goes() {
        let dir = Dir::new();
        let (old, new) = (dir.0.join("old.txt"), dir.0.join("new.txt"));
        left_by_one_gone(&dir.0, &old, "", "x", MAX_AGE + 60);
        left_by_one_gone(&dir.0, &new, "", "x", MAX_AGE - 60);
        sweep_old(&dir.0);
        assert_eq!(read(&dir.0, &old), None);
        assert!(read(&dir.0, &new).is_some());
    }

    #[test]
    fn a_time_is_month_day_hour_minute() {
        let shown = when(1_765_300_000);
        assert_eq!(shown.len(), 11, "{shown}");
        assert_eq!(&shown[2..3], "-");
    }
}
