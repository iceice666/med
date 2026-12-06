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
    match kind {
        Kind::GitHub { owner, repo } => Some(store.join("github.com").join(owner).join(repo)),
        Kind::Local(_) | Kind::Med(_) => None,
    }
}

/// Where the repository's files are as they were at `sha`.
pub(crate) fn worktree(repo_dir: &Path, sha: &str) -> PathBuf {
    repo_dir.join("worktrees").join(sha)
}

/// Where to clone a repository from.
pub(crate) fn url(kind: &Kind, github: &str) -> Option<String> {
    match kind {
        Kind::GitHub { owner, repo } => Some(format!("{github}/{owner}/{repo}.git")),
        Kind::Local(_) | Kind::Med(_) => None,
    }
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
}

/// A plugin fetched: the commit it is at, and its entry file's text.
#[derive(Clone, Debug)]
pub(crate) struct Fetched {
    pub(crate) job: Job,
    pub(crate) sha: String,
    pub(crate) entry_text: String,
}

impl Job {
    /// The entry file, from the top of the repository.
    pub(crate) fn entry_path(&self) -> String {
        match &self.path {
            Some(path) => format!("{}/{}", path.trim_end_matches('/'), self.entry),
            None => self.entry.clone(),
        }
    }

    /// Clone the repository or bring it up to date, and find the commit
    /// the plugin is to be at. Its files are only checked out if
    /// `check_out`. This blocks, and may use the network.
    pub(crate) fn fetch(self, check_out: bool) -> Result<Fetched, String> {
        let git_dir = self.repo_dir.join("git");
        let fail = |error: anyhow::Error| format!("{}: {error}", self.source);
        let (repo, fresh) = if git_dir.join("HEAD").is_file() {
            (Repo::at(&git_dir), false)
        } else {
            // Something half made before is in the way.
            let _ = std::fs::remove_dir_all(&git_dir);
            (Repo::clone_bare(&self.url, &git_dir).map_err(fail)?, true)
        };
        let sha = match &self.sha {
            Some(sha) => {
                if !repo.has_commit(sha) {
                    repo.fetch_all().map_err(fail)?;
                    if !repo.has_commit(sha) {
                        return Err(format!("{}: there is no commit {sha}", self.source));
                    }
                }
                sha.clone()
            }
            None => {
                if !fresh {
                    repo.fetch_all().map_err(fail)?;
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
        })
    }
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
    path: Option<&str>,
    entry: Option<&str>,
) -> bool {
    let mut dir = worktree(repo_dir, sha);
    if let Some(path) = path {
        dir = dir.join(path);
    }
    dir.join(entry.unwrap_or("init.mlisp")).is_file()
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
        };
        assert_eq!(job.entry_path(), "zen/init.mlisp");
        assert_eq!(short("0123456789abcdef"), "0123456789ab");
        assert_eq!(short("aé"), "aé");
    }
}
