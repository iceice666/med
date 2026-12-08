//! `:install_cli`: put `med` on the shell's `PATH`, as a symlink to the
//! program that is running, so `med dir` works from a terminal whether med
//! came as med.app, an AppImage or a build of its own.

use crate::cli::Asked;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};

/// The name the link is given.
pub const NAME: &str = "med";

/// What there is to link to: the AppImage itself rather than the copy of
/// med mounted out of it, which is gone once med quits; else the running
/// program, with its links followed.
pub fn program() -> Option<PathBuf> {
    if let Some(image) = std::env::var_os("APPIMAGE").filter(|image| !image.is_empty()) {
        let image = PathBuf::from(image);
        return Some(image.canonicalize().unwrap_or(image));
    }
    std::env::current_exe().ok()?.canonicalize().ok()
}

/// Where the link goes when no directory is given: `~/.local/bin`, which
/// needs no administrator and is on the `PATH` of most shells.
pub fn default_dir() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty())?;
    Some(PathBuf::from(home).join(".local").join("bin"))
}

/// The directory given after `:install_cli`, with `~` for the home
/// directory; a relative one is taken from the current directory.
pub fn expand_dir(arg: &str) -> PathBuf {
    let home = || std::env::var_os("HOME").filter(|home| !home.is_empty());
    match (arg, arg.strip_prefix("~/"), home()) {
        ("~", _, Some(home)) => PathBuf::from(home),
        (_, Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => std::path::absolute(arg).unwrap_or_else(|_| PathBuf::from(arg)),
    }
}

/// What was done.
#[derive(Debug, PartialEq)]
pub enum Installed {
    /// The link was made (or put in place of what was there).
    Linked(PathBuf),
    /// The link was there already, to this program.
    AlreadyLinked(PathBuf),
    /// `med` on the `PATH` is this program already: nothing to do. As with
    /// the .deb, which puts it in /usr/bin.
    OnPath(PathBuf),
}

#[derive(Debug)]
pub enum CliError {
    /// macOS runs a downloaded app that was not moved from where it was
    /// downloaded from a random, read-only copy: a link to that would
    /// not last.
    Translocated(PathBuf),
    /// Something that is not a link to this program is there.
    Exists(PathBuf),
    /// The directory is not ours to write to.
    PermissionDenied {
        program: PathBuf,
        link: PathBuf,
    },
    Io(PathBuf, io::Error),
}

/// Link `dir/med` to `program`. `program` must be a canonical path.
/// Something else by that name is only replaced if `overwrite`. With a
/// `path` (the `PATH` the shell has), nothing is done when `med` found on
/// it is `program` already.
pub fn install(
    program: &Path,
    dir: &Path,
    overwrite: bool,
    path: Option<&OsStr>,
) -> Result<Installed, CliError> {
    if program
        .components()
        .any(|part| part.as_os_str() == "AppTranslocation")
    {
        return Err(CliError::Translocated(program.to_path_buf()));
    }
    let link = dir.join(NAME);
    if link.canonicalize().ok().as_deref() == Some(program) {
        return Ok(Installed::AlreadyLinked(link));
    }
    if let Some(found) = path.and_then(|path| on_path(path, program)) {
        return Ok(Installed::OnPath(found));
    }
    let there = link.symlink_metadata().is_ok();
    if there && !overwrite {
        return Err(CliError::Exists(link));
    }
    let denied = |path: &Path, error: io::Error| match error.kind() {
        io::ErrorKind::PermissionDenied => CliError::PermissionDenied {
            program: program.to_path_buf(),
            link: link.clone(),
        },
        _ => CliError::Io(path.to_path_buf(), error),
    };
    std::fs::create_dir_all(dir).map_err(|error| denied(dir, error))?;
    // Made beside it and renamed over it: there is a `med` all along.
    let new = dir.join(format!(".{NAME}.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&new);
    std::os::unix::fs::symlink(program, &new).map_err(|error| denied(&new, error))?;
    if let Err(error) = std::fs::rename(&new, &link) {
        let _ = std::fs::remove_file(&new);
        return Err(denied(&link, error));
    }
    Ok(Installed::Linked(link))
}

/// The `med` on `path` that is `program`, if the first one there is.
fn on_path(path: &OsStr, program: &Path) -> Option<PathBuf> {
    let found = std::env::split_paths(path)
        .map(|dir| dir.join(NAME))
        .find(|candidate| candidate.is_file())?;
    (found.canonicalize().ok().as_deref() == Some(program)).then_some(found)
}

/// Whether `dir` is one of the directories of `path`.
fn dir_on_path(dir: &Path, path: &OsStr) -> bool {
    let canonical = |dir: &Path| dir.canonicalize().unwrap_or_else(|_| dir.to_path_buf());
    let dir = canonical(dir);
    std::env::split_paths(path).any(|entry| canonical(&entry) == dir)
}

/// What to say about it. `path` is the shell's `PATH`, to say when the
/// directory linked into is not on it.
pub fn message(
    result: &Result<Installed, CliError>,
    program: &Path,
    path: Option<&OsStr>,
    asked: Asked,
) -> String {
    let (again, replace) = match asked {
        Asked::Ex => (":install_cli", ":install_cli!"),
        Asked::Shell => ("med install-cli", "med install-cli --force"),
    };
    match result {
        Ok(Installed::Linked(link) | Installed::AlreadyLinked(link)) => {
            let verb = match result {
                Ok(Installed::Linked(_)) => "Linked",
                _ => "Already linked:",
            };
            let mut said = format!("{verb} {} to {}", link.display(), program.display());
            if let Some(dir) = link.parent()
                && path.is_some_and(|path| !dir_on_path(dir, path))
            {
                said.push_str(&format!(
                    "; {} is not on PATH: add it in your shell's configuration",
                    dir.display()
                ));
            }
            if is_build(program) {
                said.push_str(" (a build in target/: cargo clean removes it)");
            }
            said
        }
        Ok(Installed::OnPath(found)) => {
            format!("med is on PATH already: {}", found.display())
        }
        Err(CliError::Translocated(program)) => format!(
            "med runs from a temporary copy ({}): move med.app to Applications, open it from there and run {again} again",
            program.display()
        ),
        Err(CliError::Exists(link)) => format!(
            "{} is there already and is not this med: {replace} to replace it",
            link.display()
        ),
        Err(CliError::PermissionDenied { program, link }) => format!(
            "Not allowed to write {}: run sudo ln -sf {} {}",
            link.display(),
            shell_quote(program),
            shell_quote(link)
        ),
        Err(CliError::Io(path, error)) => format!("{}: {error}", path.display()),
    }
}

/// A build cargo made, which `cargo clean` takes away.
fn is_build(program: &Path) -> bool {
    let parts: Vec<&OsStr> = program.components().map(|part| part.as_os_str()).collect();
    parts
        .windows(2)
        .any(|pair| pair[0] == "target" && (pair[1] == "debug" || pair[1] == "release"))
}

/// `path` as one word for a shell, quoted only if it needs to be.
fn shell_quote(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || "/._-+".contains(c))
    {
        text.into_owned()
    } else {
        format!("'{}'", text.replace('\'', r"'\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;
    use std::fs;

    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("med-cli-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir.canonicalize().unwrap())
        }

        /// An executable file, as the running med would be.
        fn program(&self, name: &str) -> PathBuf {
            let path = self.0.join(name);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "#!/bin/sh\n").unwrap();
            path
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn path_of(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    #[test]
    fn links_the_program_into_a_new_directory() {
        let scratch = Scratch::new("new");
        let program = scratch.program("app/med");
        let dir = scratch.0.join("home/.local/bin");
        let result = install(&program, &dir, false, None);
        assert_eq!(
            result.as_ref().unwrap(),
            &Installed::Linked(dir.join("med"))
        );
        assert_eq!(fs::read_link(dir.join("med")).unwrap(), program);
        // No temporary link is left behind.
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);

        // On the PATH or not, it says so.
        let off = path_of(&[Path::new("/usr/bin")]);
        let said = message(&result, &program, Some(&off), Asked::Ex);
        assert!(said.contains("is not on PATH"), "{said}");
        let on = path_of(&[Path::new("/usr/bin"), &dir]);
        let said = message(&result, &program, Some(&on), Asked::Ex);
        assert!(said.starts_with("Linked "), "{said}");
        assert!(!said.contains("PATH"), "{said}");

        // A second time, nothing changes.
        assert_eq!(
            install(&program, &dir, false, None).unwrap(),
            Installed::AlreadyLinked(dir.join("med"))
        );
    }

    #[test]
    fn something_else_is_replaced_only_when_asked() {
        let scratch = Scratch::new("other");
        let program = scratch.program("app/med");
        let dir = scratch.0.join("bin");
        let mine = scratch.program("bin/med");
        let result = install(&program, &dir, false, None);
        assert!(matches!(&result, Err(CliError::Exists(link)) if *link == mine));
        assert!(message(&result, &program, None, Asked::Ex).contains(":install_cli!"));
        let said = message(&result, &program, None, Asked::Shell);
        assert!(said.contains("med install-cli --force"), "{said}");
        assert_eq!(fs::read_to_string(&mine).unwrap(), "#!/bin/sh\n");

        assert_eq!(
            install(&program, &dir, true, None).unwrap(),
            Installed::Linked(mine.clone())
        );
        assert_eq!(fs::read_link(&mine).unwrap(), program);

        // A link to a med that was moved away counts as something else.
        let moved = scratch.0.join("gone/med");
        fs::remove_file(&mine).unwrap();
        std::os::unix::fs::symlink(&moved, &mine).unwrap();
        assert!(matches!(
            install(&program, &dir, false, None),
            Err(CliError::Exists(_))
        ));
        install(&program, &dir, true, None).unwrap();
        assert_eq!(fs::read_link(&mine).unwrap(), program);
    }

    #[test]
    fn nothing_to_do_when_med_on_path_is_this_one() {
        let scratch = Scratch::new("onpath");
        let program = scratch.program("usr/bin/med");
        let dir = scratch.0.join("home/.local/bin");
        let path = path_of(&[&scratch.0.join("usr/bin")]);
        let result = install(&program, &dir, false, Some(&path));
        assert_eq!(
            result.as_ref().unwrap(),
            &Installed::OnPath(program.clone())
        );
        assert!(!dir.exists());
        assert!(message(&result, &program, None, Asked::Ex).contains("on PATH already"));

        // Another med first on the PATH does not count.
        let other = scratch.program("opt/bin/med");
        let path = path_of(&[other.parent().unwrap(), &scratch.0.join("usr/bin")]);
        assert_eq!(
            install(&program, &dir, false, Some(&path)).unwrap(),
            Installed::Linked(dir.join("med"))
        );
    }

    #[test]
    fn refuses_a_translocated_app() {
        let program =
            Path::new("/private/var/folders/x/AppTranslocation/ABC/d/med.app/Contents/MacOS/med");
        let scratch = Scratch::new("translocated");
        let result = install(program, &scratch.0, false, None);
        assert!(matches!(result, Err(CliError::Translocated(_))));
        assert!(message(&result, program, None, Asked::Ex).contains("Applications"));
        assert_eq!(fs::read_dir(&scratch.0).unwrap().count(), 0);
    }

    #[test]
    fn says_how_to_do_it_without_permission() {
        let result = Err(CliError::PermissionDenied {
            program: PathBuf::from("/Applications/med.app/Contents/MacOS/med"),
            link: PathBuf::from("/usr/local/bin/med"),
        });
        assert_eq!(
            message(&result, Path::new("/x"), None, Asked::Ex),
            "Not allowed to write /usr/local/bin/med: run sudo ln -sf /Applications/med.app/Contents/MacOS/med /usr/local/bin/med"
        );
        assert_eq!(
            shell_quote(Path::new("/Applications/My med's.app/med")),
            r"'/Applications/My med'\''s.app/med'"
        );
    }

    #[test]
    fn a_cargo_build_is_pointed_out() {
        assert!(is_build(Path::new("/src/med/target/debug/med")));
        assert!(is_build(Path::new("/src/med/target/release/med")));
        assert!(!is_build(Path::new(
            "/Applications/med.app/Contents/MacOS/med"
        )));
    }

    #[test]
    fn expands_the_home_directory() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(expand_dir("~/bin"), home.join("bin"));
        assert_eq!(expand_dir("~"), home);
        assert_eq!(
            expand_dir("/usr/local/bin"),
            PathBuf::from("/usr/local/bin")
        );
    }
}
