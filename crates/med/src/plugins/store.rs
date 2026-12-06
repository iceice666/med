//! Where plugins from repositories are kept: one clone of each repository,
//! with no working tree, and a checkout of each commit used beside it.
//!
//! ```text
//! <plugins dir>/github.com/<owner>/<repo>/git/            the clone
//! <plugins dir>/github.com/<owner>/<repo>/worktrees/<sha>/ a commit's files
//! ```
//!
//! Nothing here runs at startup: `use` only looks for a checkout. The git
//! work is done by `plugin.install`, off the main thread.

use super::spec::Kind;
use med_git::Repo;
use std::path::{Path, PathBuf};

/// Where `gh:` repositories are cloned from: `https://github.com`. Tests
/// point it at repositories on disk.
pub(crate) struct GitHub(pub(crate) String);

impl gpui::Global for GitHub {}

/// The URL `gh:` repositories are cloned from.
pub(crate) fn github_url(cx: &gpui::App) -> String {
    cx.try_global::<GitHub>()
        .map_or_else(|| "https://github.com".to_string(), |base| base.0.clone())
}

/// The directory a repository's plugins are kept in, if they come from
/// one.
pub(crate) fn repo_dir(store: &Path, kind: &Kind) -> Option<PathBuf> {
    let (owner, repo) = github_repo(kind)?;
    Some(store.join("github.com").join(owner).join(repo))
}

/// The GitHub repository a plugin comes from, as owner and name: med's
/// examples are all from med's.
fn github_repo(kind: &Kind) -> Option<(&str, &str)> {
    match kind {
        Kind::GitHub { owner, repo } => Some((owner, repo)),
        Kind::Med(_) => crate::defaults::REPOSITORY.split_once('/'),
        Kind::Local(_) => None,
    }
}

/// Where the repository's files are as they were at `sha`.
pub(crate) fn worktree(repo_dir: &Path, sha: &str) -> PathBuf {
    repo_dir.join("worktrees").join(sha)
}

/// Where to clone a repository from.
pub(crate) fn url(kind: &Kind, github: &str) -> Option<String> {
    let (owner, repo) = github_repo(kind)?;
    Some(format!("{github}/{owner}/{repo}.git"))
}

/// A plugin to fetch, as `use` gave it.
#[derive(Clone, Debug)]
pub(crate) struct Job {
    pub(crate) source: String,
    pub(crate) kind: Kind,
    pub(crate) url: String,
    pub(crate) repo_dir: PathBuf,
    pub(crate) git_ref: Option<String>,
    pub(crate) path: Option<String>,
    /// The entry file, from the plugin's directory.
    pub(crate) entry: String,
    /// The commit it is to be, if that is known already: from the
    /// lockfile, or from what was shown before installing.
    pub(crate) sha: Option<String>,
    /// The commit it is at now, to say what changed since.
    pub(crate) from: Option<String>,
    /// The plugin that `:requires` it, if that is why it is fetched.
    pub(crate) needed_by: Option<String>,
    /// Installed only because another plugin `:requires` it.
    pub(crate) implicit: bool,
}

/// The job of fetching what `needed` names, for `by` that `:requires` it,
/// if it comes from a repository.
pub(crate) fn required(needed: &str, by: &str, store: &Path, github: &str) -> Option<Job> {
    let kind = super::spec::kind(needed).ok()?;
    Some(Job {
        source: needed.to_string(),
        url: url(&kind, github)?,
        repo_dir: repo_dir(store, &kind)?,
        git_ref: super::spec::default_ref(&kind),
        path: None,
        entry: super::spec::entry_name(&kind, None),
        kind,
        sha: None,
        from: None,
        needed_by: Some(by.to_string()),
        implicit: true,
    })
}

/// What a plugin's entry file says it `:requires`.
pub(crate) fn requires(entry_text: &str) -> Vec<String> {
    match med_lisp::Header::read(entry_text) {
        Ok(Some(header)) => header.requires,
        _ => Vec::new(),
    }
}

/// A plugin fetched: the commit it is at, and its entry file's text.
#[derive(Clone, Debug)]
pub(crate) struct Fetched {
    pub(crate) job: Job,
    pub(crate) sha: String,
    pub(crate) entry_text: String,
    /// What changed in the plugin's directory since [`Job::from`], if it
    /// is another commit.
    pub(crate) changes: Option<Changes>,
}

/// The commits between two, and what they changed.
#[derive(Clone, Debug)]
pub(crate) struct Changes {
    /// `short subject`, the last first.
    pub(crate) log: Vec<String>,
    pub(crate) diff: String,
}

impl Job {
    /// The entry file, from the top of the repository.
    pub(crate) fn entry_path(&self) -> String {
        match super::spec::dir_in_repo(&self.kind, self.path.as_deref()) {
            Some(path) => format!("{}/{}", path.trim_end_matches('/'), self.entry),
            None => self.entry.clone(),
        }
    }

    /// What is the plugin's, to say what changed in: one of med's
    /// examples is one file, others their directory.
    fn own_path(&self) -> Option<String> {
        match self.kind {
            Kind::Med(_) => Some(self.entry_path()),
            _ => self.path.clone(),
        }
    }

    /// Clone the repository or bring it up to date, and find the commit
    /// the plugin is to be at. Its files are only checked out if
    /// `check_out`. This blocks, and may use the network.
    /// `up_to_date` has the repositories fetched from already, this time:
    /// they are not again.
    pub(crate) fn fetch(
        self,
        check_out: bool,
        up_to_date: &mut std::collections::HashSet<PathBuf>,
    ) -> Result<Fetched, String> {
        let git_dir = self.repo_dir.join("git");
        let fail = |error: anyhow::Error| format!("{}: {error}", self.source);
        let (repo, fresh) = if git_dir.join("HEAD").is_file() {
            (Repo::at(&git_dir), false)
        } else {
            // Something half made before is in the way.
            let _ = std::fs::remove_dir_all(&git_dir);
            (Repo::clone_bare(&self.url, &git_dir).map_err(fail)?, true)
        };
        if fresh {
            up_to_date.insert(self.repo_dir.clone());
        }
        let fresh = fresh || up_to_date.contains(&self.repo_dir);
        let mut fetch_all = || {
            repo.fetch_all().map_err(fail)?;
            up_to_date.insert(self.repo_dir.clone());
            Ok::<(), String>(())
        };
        let sha = match &self.sha {
            Some(sha) => {
                if !repo.has_commit(sha) {
                    if !fresh {
                        fetch_all()?;
                    }
                    if !repo.has_commit(sha) {
                        return Err(format!("{}: there is no commit {sha}", self.source));
                    }
                }
                sha.clone()
            }
            None => {
                if !fresh {
                    fetch_all()?;
                }
                repo.resolve(self.git_ref.as_deref()).map_err(fail)?
            }
        };
        let entry = self.entry_path();
        let entry_text = repo.file_at(&sha, &entry).map_err(|_| {
            format!(
                "{}: there is no {entry} in commit {}",
                self.source,
                short(&sha)
            )
        })?;
        let changes = match &self.from {
            Some(from) if *from != sha => {
                let path = self.own_path();
                let path = path.as_deref();
                Some(Changes {
                    log: repo.log_between(from, &sha, path).map_err(fail)?,
                    diff: repo.diff_between(from, &sha, path).map_err(fail)?,
                })
            }
            _ => None,
        };
        if check_out {
            let at = worktree(&self.repo_dir, &sha);
            if !at.join(&entry).is_file() {
                // A checkout that went wrong part way, or was deleted.
                if at.exists() {
                    let _ = std::fs::remove_dir_all(&at);
                    let _ = repo.prune_worktrees();
                }
                repo.add_worktree(&at, &sha).map_err(fail)?;
            }
        }
        Ok(Fetched {
            job: self,
            sha,
            entry_text,
            changes,
        })
    }
}

/// The directories repositories are kept in, in the plugins directory
/// `store`.
pub(crate) fn repo_dirs(store: &Path) -> Vec<PathBuf> {
    let children = |dir: &Path| -> Vec<PathBuf> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        let mut dirs: Vec<PathBuf> = entries
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.is_dir())
            .collect();
        dirs.sort();
        dirs
    };
    children(&store.join("github.com"))
        .iter()
        .flat_map(|owner| children(owner))
        .collect()
}

/// Delete the checkouts in `repo_dir` of commits not in `keep`; with none
/// to keep, the clone too. Gives how many checkouts were deleted.
pub(crate) fn remove_checkouts(repo_dir: &Path, keep: &[&str]) -> Result<usize, String> {
    let fail = |path: &Path, error: std::io::Error| format!("{}: {error}", path.display());
    let worktrees = repo_dir.join("worktrees");
    let mut removed = 0;
    if let Ok(entries) = std::fs::read_dir(&worktrees) {
        for entry in entries.flatten() {
            let path = entry.path();
            // Not a checkout: something else put it there.
            if !path.is_dir() {
                continue;
            }
            let sha = entry.file_name().to_string_lossy().into_owned();
            if !keep.contains(&sha.as_str()) {
                std::fs::remove_dir_all(&path).map_err(|error| fail(&path, error))?;
                removed += 1;
            }
        }
    }
    if keep.is_empty() {
        if repo_dir.exists() {
            std::fs::remove_dir_all(repo_dir).map_err(|error| fail(repo_dir, error))?;
        }
        // The owner's directory, if it has no other repository.
        if let Some(owner) = repo_dir.parent() {
            let _ = std::fs::remove_dir(owner);
        }
    } else if removed > 0 {
        let _ = Repo::at(&repo_dir.join("git")).prune_worktrees();
    }
    Ok(removed)
}

/// Copy the directory `from` to `to`, which must not be there yet, but
/// for git's own files. Links are made again as links, not followed: what
/// they point to may be anywhere. If the copy fails, nothing of it is
/// left.
pub(crate) fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    fn copy(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir(to)?;
        for entry in std::fs::read_dir(from)? {
            let entry = entry?;
            if entry.file_name() == ".git" {
                continue;
            }
            let (source, target) = (entry.path(), to.join(entry.file_name()));
            let kind = entry.file_type()?;
            if kind.is_symlink() {
                let points_to = std::fs::read_link(&source)?;
                #[cfg(unix)]
                std::os::unix::fs::symlink(points_to, &target)?;
                #[cfg(not(unix))]
                return Err(std::io::Error::other(format!(
                    "{} is a link to {}",
                    source.display(),
                    points_to.display()
                )));
            } else if kind.is_dir() {
                copy(&source, &target)?;
            } else {
                std::fs::copy(&source, &target)?;
            }
        }
        Ok(())
    }
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent)?;
    }
    copy(from, to).inspect_err(|error| {
        // Not one that was there before.
        if error.kind() != std::io::ErrorKind::AlreadyExists || !to.exists() {
            let _ = std::fs::remove_dir_all(to);
        }
    })
}

/// A commit as people read it: its first twelve characters.
pub(crate) fn short(sha: &str) -> &str {
    sha.char_indices().nth(12).map_or(sha, |(at, _)| &sha[..at])
}

/// Whether a plugin's files are checked out at `sha`: its entry file is
/// there, which a checkout cut short may not have.
pub(crate) fn checked_out(
    repo_dir: &Path,
    sha: &str,
    kind: &Kind,
    path: Option<&str>,
    entry: Option<&str>,
) -> bool {
    plugin_dir(repo_dir, sha, kind, path)
        .join(super::spec::entry_name(kind, entry))
        .is_file()
}

/// The directory a plugin is in, checked out at `sha`.
pub(crate) fn plugin_dir(repo_dir: &Path, sha: &str, kind: &Kind, path: Option<&str>) -> PathBuf {
    let at = worktree(repo_dir, sha);
    match super::spec::dir_in_repo(kind, path) {
        Some(path) => at.join(path),
        None => at,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn where_a_plugin_is_kept() {
        let kind = Kind::GitHub {
            owner: "someone".into(),
            repo: "med-zen".into(),
        };
        let store = Path::new("/state/plugins");
        let dir = repo_dir(store, &kind).unwrap();
        assert_eq!(dir, Path::new("/state/plugins/github.com/someone/med-zen"));
        assert_eq!(
            worktree(&dir, "abc"),
            Path::new("/state/plugins/github.com/someone/med-zen/worktrees/abc")
        );
        assert_eq!(
            url(&kind, "https://github.com").as_deref(),
            Some("https://github.com/someone/med-zen.git")
        );
        assert_eq!(repo_dir(store, &Kind::Local("x".into())), None);
        let job = Job {
            source: "gh:someone/med-zen".into(),
            kind,
            url: String::new(),
            repo_dir: dir,
            git_ref: None,
            path: Some("zen/".into()),
            entry: "init.mlisp".into(),
            sha: None,
            from: None,
            needed_by: None,
            implicit: false,
        };
        assert_eq!(job.entry_path(), "zen/init.mlisp");
        assert_eq!(short("0123456789abcdef"), "0123456789ab");
        assert_eq!(short("aé"), "aé");
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_keeps_links_as_links() {
        let dir = std::env::temp_dir().join(format!("med-copy-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let from = dir.join("from");
        std::fs::create_dir_all(from.join("sub")).unwrap();
        std::fs::write(from.join("sub/a.mlisp"), "1").unwrap();
        std::fs::write(from.join(".git"), "gitdir: elsewhere").unwrap();
        std::fs::write(dir.join("secret"), "x").unwrap();
        std::os::unix::fs::symlink("../secret", from.join("link")).unwrap();
        let to = dir.join("to/plugin");
        copy_dir(&from, &to).unwrap();
        assert_eq!(
            std::fs::read_to_string(to.join("sub/a.mlisp")).unwrap(),
            "1"
        );
        assert!(!to.join(".git").exists());
        let link = std::fs::symlink_metadata(to.join("link")).unwrap();
        assert!(link.file_type().is_symlink());
        // Not over one that is there: that is left as it is.
        assert!(copy_dir(&from, &to).is_err());
        assert!(to.join("sub/a.mlisp").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
