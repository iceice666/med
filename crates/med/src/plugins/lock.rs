//! `plugins.lock`: the commit each plugin from a repository is installed
//! at, beside the init file, to go with it to another computer. It is
//! written by med, not by hand.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The file's name, in the directory the init file is in.
pub(crate) const FILE: &str = "plugins.lock";

/// What a lockfile says.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Lock {
    pub(crate) version: u32,
    /// Sorted by source, then path: what [`Lock::set`] keeps them in.
    pub(crate) plugins: Vec<Entry>,
}

/// One plugin as it is installed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Entry {
    /// The name of its module, or of its repository.
    pub(crate) name: String,
    /// As `use` was given it: `gh:owner/repo`.
    pub(crate) source: String,
    /// The `:path` in the repository it is in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) path: Option<String>,
    /// The `:ref` it was installed for; none for the default branch.
    #[serde(default, rename = "ref", skip_serializing_if = "Option::is_none")]
    pub(crate) git_ref: Option<String>,
    /// The commit that ref was, in full.
    pub(crate) sha: String,
    /// Installed only because another plugin `:requires` it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) implicit: bool,
}

impl Entry {
    /// Whether this is the plugin `use` names by `source` and `path`.
    pub(crate) fn is(&self, source: &str, path: Option<&str>) -> bool {
        self.source == source && self.path.as_deref() == path
    }
}

impl Lock {
    pub(crate) fn get(&self, source: &str, path: Option<&str>) -> Option<&Entry> {
        self.plugins.iter().find(|entry| entry.is(source, path))
    }

    /// Put `entry` in, over the one for the same plugin if there is one.
    pub(crate) fn set(&mut self, entry: Entry) {
        self.plugins
            .retain(|other| !other.is(&entry.source, entry.path.as_deref()));
        self.plugins.push(entry);
        self.plugins.sort_by(|a, b| {
            (a.source.as_str(), a.path.as_deref()).cmp(&(b.source.as_str(), b.path.as_deref()))
        });
    }

    /// Take out the plugin `use` names by `source` and `path`.
    pub(crate) fn remove(&mut self, source: &str, path: Option<&str>) -> Option<Entry> {
        let at = self
            .plugins
            .iter()
            .position(|entry| entry.is(source, path))?;
        Some(self.plugins.remove(at))
    }
}

/// The lockfile of the configuration whose init file is in `dir`.
pub(crate) fn path_in(dir: &Path) -> PathBuf {
    dir.join(FILE)
}

/// The version of the lockfile this med writes.
const VERSION: u32 = 1;

/// Read the lockfile at `path`: an empty one if there is none.
pub(crate) fn read(path: &Path) -> Result<Lock, String> {
    let fail = |error: String| format!("{}: {error}", path.display());
    let lock: Lock = match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).map_err(|error| fail(error.to_string()))?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Lock {
                version: VERSION,
                plugins: Vec::new(),
            });
        }
        Err(error) => return Err(fail(error.to_string())),
    };
    if lock.version > VERSION {
        return Err(fail(format!(
            "written by a newer med (version {})",
            lock.version
        )));
    }
    // A commit is a directory's name, and never a branch.
    if let Some(entry) = lock.plugins.iter().find(|entry| !is_sha(&entry.sha)) {
        return Err(fail(format!("{} is not a commit", entry.sha)));
    }
    Ok(lock)
}

/// Whether `sha` is a commit in full, as git writes it: 40 hex digits,
/// or 64, in lower case.
pub(crate) fn is_sha(sha: &str) -> bool {
    matches!(sha.len(), 40 | 64)
        && sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Write `lock` to `path`, all at once: a file beside it, then renamed
/// over it, so a lockfile is never half written. If `path` is a link (to
/// dotfiles kept elsewhere), the file it links to is written.
pub(crate) fn write(path: &Path, lock: &Lock) -> Result<(), String> {
    let mut text = serde_json::to_string_pretty(lock).map_err(|error| error.to_string())?;
    text.push('\n');
    write_text(path, &text)
}

/// Write `text` to `path` as [`write`] does.
pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let fail = |error: std::io::Error| format!("{}: {error}", path.display());
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(fail)?;
    }
    let mut temporary = path.clone().into_os_string();
    temporary.push(format!(".{}", std::process::id()));
    let temporary = PathBuf::from(temporary);
    let written = std::fs::File::create(&temporary).and_then(|mut file| {
        file.write_all(text.as_bytes())?;
        file.sync_all()
    });
    written
        .and_then(|()| std::fs::rename(&temporary, &path))
        .map_err(|error| {
            let _ = std::fs::remove_file(&temporary);
            fail(error)
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, source: &str, path: Option<&str>, sha: &str) -> Entry {
        Entry {
            name: name.into(),
            source: source.into(),
            path: path.map(str::to_string),
            git_ref: None,
            sha: sha.into(),
            implicit: false,
        }
    }

    #[test]
    fn a_lockfile_is_read_as_it_was_written() {
        let dir = std::env::temp_dir().join(format!("med-lock-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = path_in(&dir);
        // None yet: an empty one.
        assert_eq!(read(&path).unwrap().plugins, Vec::new());

        let mut lock = read(&path).unwrap();
        let sha = |digit: &str| digit.repeat(40);
        lock.set(entry("zen", "gh:b/plugins", Some("zen"), &sha("1")));
        lock.set(entry("harpoon", "gh:a/med-harpoon", None, &sha("2")));
        lock.set(entry("rss", "gh:b/plugins", None, &sha("3")));
        let mut tagged = entry("harpoon", "gh:a/med-harpoon", None, &sha("4"));
        tagged.git_ref = Some("v1.2".into());
        lock.set(tagged.clone());
        write(&path, &lock).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.ends_with("}\n"), "{text}");
        assert!(text.contains("\"ref\": \"v1.2\""), "{text}");
        let again = read(&path).unwrap();
        assert_eq!(again, lock);
        // In the order of their sources, each once.
        let names: Vec<&str> = again.plugins.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["harpoon", "rss", "zen"]);
        assert_eq!(again.get("gh:a/med-harpoon", None), Some(&tagged));
        assert_eq!(
            again.get("gh:b/plugins", Some("zen")).unwrap().sha,
            sha("1")
        );
        assert_eq!(again.get("gh:b/plugins", Some("rss")), None);

        let mut less = again.clone();
        assert_eq!(less.remove("gh:b/plugins", None).unwrap().name, "rss");
        assert_eq!(less.plugins.len(), 2);

        // A commit that is not one is refused: it would be a path.
        let mut bad = again.clone();
        bad.plugins[0].sha = "../../x".into();
        write(&path, &bad).unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .ends_with("../../x is not a commit")
        );
        bad.plugins[0].sha = sha("a");
        bad.version = 2;
        write(&path, &bad).unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .ends_with("written by a newer med (version 2)")
        );

        std::fs::write(&path, "{ not json").unwrap();
        assert!(
            read(&path)
                .unwrap_err()
                .starts_with(&path.display().to_string())
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
