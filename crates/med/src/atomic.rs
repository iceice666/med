//! Writing a file so that it is either as it was or as it is to be: never
//! half written, whatever stops med or the computer on the way.
//!
//! The text goes to a file of its own in the same folder, and that file
//! takes the place of the old one with `rename`. Where a new file would
//! break something, the file is written in place, as before.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// Write `bytes` to `path`.
///
/// - A link stays a link: the file it names is written.
/// - A file with other names (hard links) is written in place, or they
///   would keep the old text.
/// - Where no file can be made beside it, the file is written in place.
/// - If the new file cannot be written (a full disk), the old one is left
///   as it was and the error returned.
/// - A file that cannot be written is not replaced either: the error, as
///   writing it in place gives.
pub(crate) fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    // A new file has nothing to follow.
    let path = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let old = fs::metadata(&path).ok();
    if let Some(old) = &old {
        // `rename` would take the place of a file that is read only.
        OpenOptions::new().write(true).open(&path)?;
        if shared(old) {
            return fs::write(&path, bytes);
        }
    }
    let Some(temp) = temp_path(&path) else {
        return fs::write(&path, bytes);
    };
    // One left by a process of the same number, long gone.
    let _ = fs::remove_file(&temp);
    let mut file = match OpenOptions::new().write(true).create_new(true).open(&temp) {
        Ok(file) => file,
        // The folder is not ours to write in; the file may be.
        Err(_) => return fs::write(&path, bytes),
    };
    let written = file
        .write_all(bytes)
        .and_then(|()| match &old {
            Some(old) => file.set_permissions(old.permissions()),
            None => Ok(()),
        })
        .and_then(|()| file.sync_all());
    drop(file);
    if let Err(error) = written.and_then(|()| fs::rename(&temp, &path)) {
        let _ = fs::remove_file(&temp);
        return Err(error);
    }
    // That the new name is kept too.
    #[cfg(unix)]
    if let Some(dir) = path.parent()
        && let Ok(dir) = fs::File::open(dir)
    {
        let _ = dir.sync_all();
    }
    Ok(())
}

/// `.<name>.med-<pid>.tmp`, beside `path`: in the same folder, so on the
/// same file system, which is what makes `rename` all or nothing.
fn temp_path(path: &Path) -> Option<PathBuf> {
    let name = path.file_name()?.to_string_lossy();
    let temp = format!(".{name}.med-{}.tmp", std::process::id());
    Some(path.with_file_name(temp))
}

/// Whether the file has more names than one.
fn shared(meta: &fs::Metadata) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.nlink() > 1
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        false
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// A folder of its own, removed on drop.
    struct Dir(PathBuf);

    impl Dir {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "med-atomic-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }

        fn names(&self) -> Vec<String> {
            let mut names: Vec<String> = fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            names.sort();
            names
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            // A folder a test made read only can still be emptied.
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn writes_and_leaves_nothing_beside() {
        let dir = Dir::new();
        let a = dir.path("a.txt");
        fs::write(&a, "old\n").unwrap();
        write(&a, b"new\n").unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new\n");
        assert_eq!(dir.names(), ["a.txt"]);

        // A new file.
        write(&dir.path("b.txt"), b"b\n").unwrap();
        assert_eq!(fs::read_to_string(dir.path("b.txt")).unwrap(), "b\n");
        assert_eq!(dir.names(), ["a.txt", "b.txt"]);
    }

    #[test]
    fn keeps_permissions() {
        let dir = Dir::new();
        let secret = dir.path("secret");
        fs::write(&secret, "old").unwrap();
        fs::set_permissions(&secret, fs::Permissions::from_mode(0o600)).unwrap();
        write(&secret, b"new").unwrap();
        assert_eq!(mode(&secret), 0o600);

        let script = dir.path("run.sh");
        fs::write(&script, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
        write(&script, b"#!/bin/sh\necho hi\n").unwrap();
        assert_eq!(mode(&script), 0o755);
        assert_eq!(fs::read_to_string(&script).unwrap(), "#!/bin/sh\necho hi\n");
    }

    #[test]
    fn a_link_stays_a_link() {
        let dir = Dir::new();
        let real = dir.path("real.txt");
        let link = dir.path("link.txt");
        fs::write(&real, "old").unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, b"new").unwrap();
        assert!(
            fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(fs::read_to_string(&real).unwrap(), "new");
        assert_eq!(dir.names(), ["link.txt", "real.txt"]);
    }

    #[test]
    fn every_name_of_a_file_has_the_new_text() {
        let dir = Dir::new();
        let one = dir.path("one.txt");
        let two = dir.path("two.txt");
        fs::write(&one, "old").unwrap();
        fs::hard_link(&one, &two).unwrap();
        write(&one, b"new").unwrap();
        assert_eq!(fs::read_to_string(&one).unwrap(), "new");
        assert_eq!(fs::read_to_string(&two).unwrap(), "new");
    }

    #[test]
    fn a_folder_not_to_be_written_in_still_has_its_file_written() {
        let dir = Dir::new();
        let a = dir.path("a.txt");
        fs::write(&a, "old").unwrap();
        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o555)).unwrap();
        // As root, the folder can be written in all the same.
        write(&a, b"new").unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "new");
        assert_eq!(dir.names(), ["a.txt"]);
    }

    #[test]
    fn a_file_that_is_read_only_is_not_replaced() {
        let dir = Dir::new();
        let a = dir.path("a.txt");
        fs::write(&a, "old").unwrap();
        fs::set_permissions(&a, fs::Permissions::from_mode(0o444)).unwrap();
        let root = fs::OpenOptions::new().write(true).open(&a).is_ok();
        if !root {
            let error = write(&a, b"new").unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
            assert_eq!(fs::read_to_string(&a).unwrap(), "old");
            assert_eq!(dir.names(), ["a.txt"]);
        }
    }
}
