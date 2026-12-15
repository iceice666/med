//! What med says of a panic, kept on disk to be read later: by the one
//! who started med from Finder, which shows no stderr, and for an issue.
//!
//! A panic writes `<state>/crash/<time>.log` with what it said, where,
//! the backtrace, the version of med and the system, then goes on as it
//! would. The next med to start says that there is one. Only the last
//! [`KEEP`] are kept.
//!
//! Unsaved changes are not saved here: what the panic stopped may have
//! been half done. They are kept as they go, by `recovery.rs`.

use std::backtrace::Backtrace;
use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

/// How many logs are kept, the last.
pub const KEEP: usize = 10;

/// The file the name of the last log said is kept in.
const SAID: &str = "said";

/// Have every panic from now on write its log to `dir`, then do what it
/// did before, then say where the log is. Nothing that goes wrong
/// writing it is said: the panic is.
pub fn install(dir: PathBuf) {
    let before = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let thread = std::thread::current();
        let what = info.payload_as_str().unwrap_or("(not text)");
        let at = info.location().map(|at| at.to_string());
        let log = log_text(
            thread.name(),
            what,
            at.as_deref(),
            &Backtrace::force_capture(),
        );
        let written = write(&dir, &log);
        before(info);
        if let Ok(path) = written {
            eprintln!("med: what went wrong is kept in {}", path.display());
        }
    }));
}

/// The log of a panic of `thread`, which said `what`, at `at`.
fn log_text(thread: Option<&str>, what: &str, at: Option<&str>, backtrace: &Backtrace) -> String {
    format!(
        "med {} ({} {})\nthread '{}' panicked at {}:\n{what}\n\n{backtrace}\n",
        env!("CARGO_PKG_VERSION"),
        std::env::consts::OS,
        std::env::consts::ARCH,
        thread.unwrap_or("<unnamed>"),
        at.unwrap_or("an unknown place"),
    )
}

/// Write `log` in `dir`, named by the time, as a new file: two panics in
/// one second have one each. The oldest go past [`KEEP`].
fn write(dir: &Path, log: &str) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let time = file_time(now());
    let mut path = dir.join(format!("{time}.log"));
    let mut n = 1;
    let mut file = loop {
        match fs::File::create_new(&path) {
            Ok(file) => break file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists && n < 100 => {
                // After `<time>.log` by name, `~` being after `.`.
                path = dir.join(format!("{time}~{n:02}.log"));
                n += 1;
            }
            Err(error) => return Err(error),
        }
    };
    file.write_all(log.as_bytes())?;
    file.sync_all()?;
    prune(dir);
    Ok(path)
}

/// The logs in `dir`, the oldest first.
fn logs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut logs: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "log"))
        .collect();
    // Named by the time, as numbers of the same width: in order by name.
    logs.sort();
    logs
}

/// Take away all but the last [`KEEP`] logs.
fn prune(dir: &Path) {
    let logs = logs(dir);
    for old in &logs[..logs.len().saturating_sub(KEEP)] {
        fs::remove_file(old).ok();
    }
}

/// The last log in `dir`, if no med has said it yet; said from now on.
pub fn unsaid(dir: &Path) -> Option<PathBuf> {
    prune(dir);
    let last = logs(dir).pop()?;
    let name = last.file_name()?.to_str()?.to_string();
    let said = fs::read_to_string(dir.join(SAID)).unwrap_or_default();
    if said.trim() >= name.as_str() {
        return None;
    }
    fs::write(dir.join(SAID), &name).ok()?;
    Some(last)
}

/// What a med says on starting of the log of the last panic.
pub(crate) fn message(log: &Path) -> String {
    let path = crate::workspace::tilde(&log.display().to_string());
    format!("med ran into a bug last time; what it said is in {path}")
}

/// The log of the last panic, for the first window to say: taken by it.
#[derive(Default)]
pub(crate) struct Unsaid(pub Option<PathBuf>);

impl gpui::Global for Unsaid {}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_secs())
}

/// The time `secs` was here, as (year, month, day, hour, minute, second).
pub(crate) fn local(secs: u64) -> Option<(i32, i32, i32, i32, i32, i32)> {
    #[cfg(unix)]
    {
        let time = secs as libc::time_t;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: both pointers are to locals that live through the call.
        if !unsafe { libc::localtime_r(&time, &mut tm) }.is_null() {
            return Some((
                tm.tm_year + 1900,
                tm.tm_mon + 1,
                tm.tm_mday,
                tm.tm_hour,
                tm.tm_min,
                tm.tm_sec,
            ));
        }
    }
    let _ = secs;
    None
}

/// `secs` as a file's name: `2026-12-08T01-20-33`, here, or in UTC
/// seconds where the time here is not known.
fn file_time(secs: u64) -> String {
    match local(secs) {
        Some((year, month, day, hour, minute, second)) => {
            format!("{year:04}-{month:02}-{day:02}T{hour:02}-{minute:02}-{second:02}")
        }
        None => format!("{secs:012}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir() -> PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "med-crash-test-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_log_says_what_where_and_which_med() {
        let log = log_text(
            Some("main"),
            "index out of bounds",
            Some("src/editor.rs:12:5"),
            &Backtrace::disabled(),
        );
        assert!(log.starts_with(&format!("med {} (", env!("CARGO_PKG_VERSION"))));
        assert!(
            log.contains("thread 'main' panicked at src/editor.rs:12:5:\nindex out of bounds\n")
        );
    }

    #[test]
    fn the_last_logs_are_kept_and_said_once() {
        let dir = dir();
        assert_eq!(unsaid(&dir), None);
        for n in 0..KEEP + 3 {
            fs::create_dir_all(&dir).unwrap();
            fs::write(dir.join(format!("2026-12-08T01-20-{n:02}.log")), "x").unwrap();
        }
        let last = dir.join(format!("2026-12-08T01-20-{:02}.log", KEEP + 2));
        assert_eq!(unsaid(&dir), Some(last.clone()));
        assert_eq!(logs(&dir).len(), KEEP);
        assert!(!dir.join("2026-12-08T01-20-02.log").exists());
        // Said, it is not said again; a newer one is.
        assert_eq!(unsaid(&dir), None);
        let path = write(&dir, "y").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "y");
        assert_eq!(unsaid(&dir), Some(path.clone()));
        assert_eq!(logs(&dir).len(), KEEP);
        // Two in one second have one each.
        let other = write(&dir, "z").unwrap();
        assert_ne!(other, path);
        assert_eq!(logs(&dir).last(), Some(&other));
        fs::remove_dir_all(&dir).ok();
    }
}
