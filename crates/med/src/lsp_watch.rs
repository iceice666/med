//! Files that change on disk, for the language servers that asked to be
//! told of them (`workspace/didChangeWatchedFiles`): what a server asked
//! for, and the watch on the project that sees the changes.

use crate::lsp::uri_to_path;
use futures::channel::mpsc;
use globset::{GlobBuilder, GlobMatcher};
use lsp_types as lsp;
use notify::event::{EventKind, ModifyKind};
use notify::{RecursiveMode, Watcher as _};
use std::path::{Path, PathBuf};

/// What happened to a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    Created,
    Changed,
    Deleted,
}

impl Change {
    /// What a server is told happened.
    pub fn file_change_type(self) -> lsp::FileChangeType {
        match self {
            Change::Created => lsp::FileChangeType::CREATED,
            Change::Changed => lsp::FileChangeType::CHANGED,
            Change::Deleted => lsp::FileChangeType::DELETED,
        }
    }

    /// What a server names it by when it asks for only some changes.
    fn kind(self) -> lsp::WatchKind {
        match self {
            Change::Created => lsp::WatchKind::Create,
            Change::Changed => lsp::WatchKind::Change,
            Change::Deleted => lsp::WatchKind::Delete,
        }
    }

    /// `self`, and then `later`, as one change: a file made and then
    /// written is still a file that was made.
    pub fn then(self, later: Change) -> Change {
        match (self, later) {
            (Change::Created, Change::Changed) => Change::Created,
            _ => later,
        }
    }
}

/// Files a server is to be told of: the ones a pattern matches, under
/// `base` when it has one, when what happened to them is in `kinds`.
struct Pattern {
    base: Option<PathBuf>,
    glob: GlobMatcher,
    kinds: lsp::WatchKind,
}

impl Pattern {
    fn new(watcher: lsp::FileSystemWatcher) -> Option<Self> {
        let (base, pattern) = match watcher.glob_pattern {
            lsp::GlobPattern::String(pattern) => (None, pattern),
            lsp::GlobPattern::Relative(relative) => {
                let uri = match &relative.base_uri {
                    lsp::OneOf::Left(folder) => &folder.uri,
                    lsp::OneOf::Right(uri) => uri,
                };
                (Some(uri_to_path(uri)?), relative.pattern)
            }
        };
        // `*` stays within a directory, as the protocol has it; `**` does
        // not.
        let glob = GlobBuilder::new(&pattern)
            .literal_separator(true)
            .build()
            .ok()?
            .compile_matcher();
        Some(Self {
            base,
            glob,
            kinds: watcher.kind.unwrap_or(lsp::WatchKind::all()),
        })
    }

    /// A pattern with no base is one for the whole path, or for the path
    /// from the project's directory: servers write both.
    fn matches(&self, root: &Path, path: &Path) -> bool {
        let under = |base: &Path| {
            path.strip_prefix(base)
                .is_ok_and(|rest| self.glob.is_match(rest))
        };
        match &self.base {
            Some(base) => under(base),
            None => self.glob.is_match(path) || under(root),
        }
    }
}

/// What a server registered, known by the name it gave it.
pub struct Watched {
    pub id: String,
    patterns: Vec<Pattern>,
}

impl Watched {
    /// A pattern that cannot be read is left out.
    pub fn new(id: String, options: lsp::DidChangeWatchedFilesRegistrationOptions) -> Self {
        Self {
            id,
            patterns: options
                .watchers
                .into_iter()
                .filter_map(Pattern::new)
                .collect(),
        }
    }

    /// Whether the server is to be told that `change` happened to `path`.
    pub fn wants(&self, root: &Path, path: &Path, change: Change) -> bool {
        self.patterns
            .iter()
            .any(|p| p.kinds.contains(change.kind()) && p.matches(root, path))
    }
}

/// The watch on a project. It ends when this is dropped.
pub struct Watcher {
    _inner: notify::RecommendedWatcher,
}

/// What an event says happened to a file that is there now, or not. The
/// file is looked at, since an event may be late, or be several in one: a
/// file that is not there was deleted, whatever else happened to it.
fn change_of(kind: &EventKind, exists: bool) -> Option<Change> {
    match kind {
        EventKind::Access(_) => None,
        _ if !exists => Some(Change::Deleted),
        EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_)) => Some(Change::Created),
        _ => Some(Change::Changed),
    }
}

/// Watch everything under `root`, but for what git keeps of its own.
/// The changes come on the returned receiver, each with its path under
/// `root` as `root` was given, whatever links are on the way to it.
pub fn watch(root: &Path) -> Result<(Watcher, mpsc::UnboundedReceiver<(PathBuf, Change)>), String> {
    let (changes, received) = mpsc::unbounded();
    let named = root.to_path_buf();
    let real = root.canonicalize().unwrap_or_else(|_| named.clone());
    let watched = real.clone();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let Ok(event) = event else {
            return;
        };
        for path in &event.paths {
            if path.components().any(|part| part.as_os_str() == ".git") {
                continue;
            }
            let exists = path.symlink_metadata().is_ok();
            let Some(change) = change_of(&event.kind, exists) else {
                continue;
            };
            let path = match path.strip_prefix(&real) {
                Ok(rest) if rest.as_os_str().is_empty() => named.clone(),
                Ok(rest) => named.join(rest),
                Err(_) => path.clone(),
            };
            let _ = changes.unbounded_send((path, change));
        }
    })
    .map_err(|error| error.to_string())?;
    watcher
        .watch(&watched, RecursiveMode::Recursive)
        .map_err(|error| error.to_string())?;
    Ok((Watcher { _inner: watcher }, received))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn watched(watchers: serde_json::Value) -> Watched {
        let options = serde_json::from_value(json!({ "watchers": watchers })).unwrap();
        Watched::new("w".into(), options)
    }

    #[test]
    fn patterns_match_as_the_protocol_says() {
        let root = Path::new("/p");
        let any = watched(json!([{ "globPattern": "**/*.{rs,toml}" }]));
        // From the project's directory, at any depth, the top too.
        assert!(any.wants(root, Path::new("/p/Cargo.toml"), Change::Changed));
        assert!(any.wants(root, Path::new("/p/a/b/c.rs"), Change::Created));
        assert!(!any.wants(root, Path::new("/p/a/b/c.go"), Change::Created));

        // `*` does not go into directories.
        let top = watched(json!([{ "globPattern": "*.rs" }]));
        assert!(top.wants(root, Path::new("/p/a.rs"), Change::Changed));
        assert!(!top.wants(root, Path::new("/p/src/a.rs"), Change::Changed));

        // A whole path.
        let whole = watched(json!([{ "globPattern": "/p/src/**/*.rs" }]));
        assert!(whole.wants(root, Path::new("/p/src/x/a.rs"), Change::Deleted));
        assert!(!whole.wants(root, Path::new("/p/tests/a.rs"), Change::Deleted));

        // Under a base of its own, as a uri or a folder.
        for base in [
            json!("file:///q/lib"),
            json!({ "uri": "file:///q/lib", "name": "lib" }),
        ] {
            let relative = watched(json!([
                { "globPattern": { "baseUri": base, "pattern": "**/*.go" } },
            ]));
            assert!(relative.wants(root, Path::new("/q/lib/a/b.go"), Change::Changed));
            assert!(!relative.wants(root, Path::new("/p/a/b.go"), Change::Changed));
        }
    }

    #[test]
    fn only_the_kinds_asked_for() {
        let root = Path::new("/p");
        // 1 is made, 2 changed, 4 deleted.
        let made_or_deleted = watched(json!([{ "globPattern": "**/*", "kind": 5 }]));
        let path = Path::new("/p/a");
        assert!(made_or_deleted.wants(root, path, Change::Created));
        assert!(!made_or_deleted.wants(root, path, Change::Changed));
        assert!(made_or_deleted.wants(root, path, Change::Deleted));
    }

    #[test]
    fn what_an_event_says_happened() {
        use notify::event::{AccessKind, CreateKind, DataChange, RemoveKind, RenameMode};
        let made = EventKind::Create(CreateKind::File);
        let written = EventKind::Modify(ModifyKind::Data(DataChange::Any));
        let moved = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
        let removed = EventKind::Remove(RemoveKind::File);
        assert_eq!(change_of(&made, true), Some(Change::Created));
        assert_eq!(change_of(&written, true), Some(Change::Changed));
        // Moved here, or moved away.
        assert_eq!(change_of(&moved, true), Some(Change::Created));
        assert_eq!(change_of(&moved, false), Some(Change::Deleted));
        assert_eq!(change_of(&removed, false), Some(Change::Deleted));
        // Written again by taking it out and putting another in its place.
        assert_eq!(change_of(&removed, true), Some(Change::Changed));
        assert_eq!(change_of(&made, false), Some(Change::Deleted));
        assert_eq!(change_of(&EventKind::Access(AccessKind::Any), true), None);

        assert_eq!(Change::Created.then(Change::Changed), Change::Created);
        assert_eq!(Change::Created.then(Change::Deleted), Change::Deleted);
        assert_eq!(Change::Changed.then(Change::Deleted), Change::Deleted);
    }
}
