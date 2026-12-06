//! A thin, synchronous wrapper around the `git` CLI. Every call blocks, so
//! the UI runs these on a background executor.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod hunks;

pub use hunks::{Hunk, HunkKind, committed_text, line_hunks};

const SEP: char = '\x1f';

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Repo {
    pub root: PathBuf,
}

/// One entry of `git status`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileStatus {
    pub path: String,
    /// Set for renames and copies.
    pub orig_path: Option<String>,
    /// Status in the index (`X` of porcelain's `XY`).
    pub index: char,
    /// Status in the working tree (`Y`).
    pub worktree: char,
}

impl FileStatus {
    pub fn is_untracked(&self) -> bool {
        self.index == '?'
    }

    pub fn is_conflicted(&self) -> bool {
        self.index == 'U'
            || self.worktree == 'U'
            || (self.index == 'A' && self.worktree == 'A')
            || (self.index == 'D' && self.worktree == 'D')
    }

    pub fn has_staged(&self) -> bool {
        !matches!(self.index, ' ' | '?') && !self.is_conflicted()
    }

    pub fn has_unstaged(&self) -> bool {
        self.worktree != ' '
    }

    /// The two-letter code lazygit shows, e.g. `M ` or `??`.
    pub fn code(&self) -> String {
        format!("{}{}", self.index, self.worktree)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
    /// Branch name, or a short hash when detached.
    pub name: String,
    pub detached: bool,
    pub upstream: Option<String>,
    pub ahead: usize,
    pub behind: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Branch {
    pub name: String,
    pub current: bool,
    pub upstream: Option<String>,
    /// e.g. `[ahead 1, behind 2]`, empty when in sync.
    pub track: String,
    pub date: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Commit {
    pub hash: String,
    pub short: String,
    pub author: String,
    pub date: String,
    pub refs: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stash {
    pub index: usize,
    pub date: String,
    pub message: String,
}

impl Repo {
    /// The repository containing `path`, if any.
    pub fn discover(path: &Path) -> Option<Repo> {
        let dir = if path.is_dir() { path } else { path.parent()? };
        let out = Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["rev-parse", "--show-toplevel"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .ok()?;
        if !out.status.success() {
            return None;
        }
        let root = String::from_utf8(out.stdout).ok()?;
        Some(Repo {
            root: PathBuf::from(root.trim_end_matches(['\n', '\r'])),
        })
    }

    fn command(&self) -> Command {
        let mut cmd = Command::new("git");
        cmd.arg("-C")
            .arg(&self.root)
            .args([
                "--no-pager",
                "-c",
                "color.ui=never",
                "-c",
                "core.quotepath=false",
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null());
        cmd
    }

    /// Run git and return stdout. Exit codes listed in `ok_codes` count as
    /// success (`git diff --no-index` exits 1 when files differ).
    fn run(&self, args: &[&str], ok_codes: &[i32]) -> Result<String> {
        let out = self
            .command()
            .args(args)
            .output()
            .context("failed to run git")?;
        let code = out.status.code().unwrap_or(-1);
        if !ok_codes.contains(&code) {
            let stderr = String::from_utf8_lossy(&out.stderr);
            let stdout = String::from_utf8_lossy(&out.stdout);
            let detail = if stderr.trim().is_empty() {
                stdout.trim()
            } else {
                stderr.trim()
            };
            bail!("git {}: {}", args.first().unwrap_or(&""), detail);
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    fn git(&self, args: &[&str]) -> Result<String> {
        self.run(args, &[0])
    }

    /// Like [`git`], but also returns what git printed to stderr, which is
    /// where push/pull/fetch report progress.
    fn git_verbose(&self, args: &[&str]) -> Result<String> {
        let out = self
            .command()
            .args(args)
            .output()
            .context("failed to run git")?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let text = text.trim().to_string();
        if !out.status.success() {
            bail!("git {}: {}", args.first().unwrap_or(&""), text);
        }
        Ok(text)
    }

    fn has_head(&self) -> bool {
        self.git(&["rev-parse", "--verify", "-q", "HEAD"]).is_ok()
    }

    // ---- reading -------------------------------------------------------

    pub fn status(&self) -> Result<Vec<FileStatus>> {
        let out = self.git(&["status", "--porcelain=v1", "-z", "--untracked-files=all"])?;
        let mut fields = out.split('\0').filter(|f| !f.is_empty());
        let mut files = Vec::new();
        while let Some(entry) = fields.next() {
            let mut chars = entry.chars();
            let (Some(index), Some(worktree)) = (chars.next(), chars.next()) else {
                continue;
            };
            let path = entry.get(3..).unwrap_or_default().to_string();
            let orig_path = if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
                fields.next().map(str::to_string)
            } else {
                None
            };
            files.push(FileStatus {
                path,
                orig_path,
                index,
                worktree,
            });
        }
        Ok(files)
    }

    pub fn head(&self) -> Result<Head> {
        let mut head = Head::default();
        match self.git(&["symbolic-ref", "--short", "-q", "HEAD"]) {
            Ok(name) => head.name = name.trim().to_string(),
            Err(_) => {
                head.detached = true;
                head.name = self
                    .git(&["rev-parse", "--short", "HEAD"])
                    .map(|s| s.trim().to_string())
                    .unwrap_or_else(|_| "(no commits)".into());
            }
        }
        if let Ok(upstream) = self.git(&[
            "rev-parse",
            "--abbrev-ref",
            "--symbolic-full-name",
            "@{upstream}",
        ]) {
            head.upstream = Some(upstream.trim().to_string());
            if let Ok(counts) =
                self.git(&["rev-list", "--left-right", "--count", "HEAD...@{upstream}"])
            {
                let mut parts = counts.split_whitespace();
                head.ahead = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
                head.behind = parts.next().and_then(|n| n.parse().ok()).unwrap_or(0);
            }
        }
        Ok(head)
    }

    pub fn branches(&self) -> Result<Vec<Branch>> {
        let format = "%(HEAD)%1f%(refname:short)%1f%(upstream:short)%1f%(upstream:track)%1f%(committerdate:relative)%1f%(subject)";
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            &format!("--format={format}"),
            "refs/heads",
        ])?;
        let mut branches: Vec<Branch> = out
            .lines()
            .filter_map(|line| {
                let mut f = line.split(SEP);
                Some(Branch {
                    current: f.next()? == "*",
                    name: f.next()?.to_string(),
                    upstream: f.next().filter(|s| !s.is_empty()).map(str::to_string),
                    track: f.next().unwrap_or_default().to_string(),
                    date: f.next().unwrap_or_default().to_string(),
                    subject: f.next().unwrap_or_default().to_string(),
                })
            })
            .collect();
        // Current branch first, like lazygit.
        branches.sort_by_key(|b| !b.current);
        Ok(branches)
    }

    /// Up to `limit` commits reachable from `rev` (HEAD if `None`).
    pub fn log(&self, rev: Option<&str>, limit: usize) -> Result<Vec<Commit>> {
        if !self.has_head() {
            return Ok(Vec::new());
        }
        let n = limit.to_string();
        let mut args = vec![
            "log",
            "-n",
            &n,
            "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%s",
        ];
        if let Some(rev) = rev {
            args.push(rev);
        }
        args.push("--");
        let out = self.git(&args)?;
        Ok(out
            .lines()
            .filter_map(|line| {
                let mut f = line.split(SEP);
                Some(Commit {
                    hash: f.next()?.to_string(),
                    short: f.next()?.to_string(),
                    author: f.next()?.to_string(),
                    date: f.next()?.to_string(),
                    refs: f.next()?.to_string(),
                    subject: f.next().unwrap_or_default().to_string(),
                })
            })
            .collect())
    }

    pub fn stashes(&self) -> Result<Vec<Stash>> {
        let out = self.git(&["stash", "list", "--format=%gd%x1f%ar%x1f%gs"])?;
        Ok(out
            .lines()
            .enumerate()
            .filter_map(|(index, line)| {
                let mut f = line.split(SEP);
                f.next()?;
                Some(Stash {
                    index,
                    date: f.next()?.to_string(),
                    message: f.next().unwrap_or_default().to_string(),
                })
            })
            .collect())
    }

    /// Diff of one status entry: its staged or its unstaged half.
    pub fn diff_file(&self, file: &FileStatus, staged: bool) -> Result<String> {
        if file.is_untracked() {
            return self.run(
                &["diff", "--no-index", "--", "/dev/null", &file.path],
                &[0, 1],
            );
        }
        let mut args = vec!["diff"];
        if staged {
            args.push("--cached");
        }
        args.push("--");
        args.push(&file.path);
        if let Some(orig) = &file.orig_path {
            args.push(orig);
        }
        self.git(&args)
    }

    /// Everything not yet committed, staged and unstaged.
    pub fn diff_all(&self) -> Result<String> {
        if self.has_head() {
            self.git(&["diff", "HEAD"])
        } else {
            self.git(&["diff", "--cached"])
        }
    }

    /// A commit's message and patch.
    pub fn show(&self, rev: &str) -> Result<String> {
        self.git(&["show", "--stat", "--patch", "--format=fuller", rev, "--"])
    }

    pub fn stash_show(&self, index: usize) -> Result<String> {
        self.git(&[
            "stash",
            "show",
            "--stat",
            "--patch",
            &format!("stash@{{{index}}}"),
        ])
    }

    /// The text of `path` as of HEAD, for gutter diffs.
    pub fn head_text(&self, path: &str) -> Result<String> {
        self.git(&["show", &format!("HEAD:{path}")])
    }

    // ---- writing -------------------------------------------------------

    pub fn stage(&self, path: &str) -> Result<()> {
        self.git(&["add", "-A", "--", path]).map(drop)
    }

    pub fn unstage(&self, path: &str) -> Result<()> {
        if self.has_head() {
            self.git(&["restore", "--staged", "--", path]).map(drop)
        } else {
            self.git(&["rm", "-q", "--cached", "--", path]).map(drop)
        }
    }

    pub fn stage_all(&self) -> Result<()> {
        self.git(&["add", "-A"]).map(drop)
    }

    pub fn unstage_all(&self) -> Result<()> {
        if self.has_head() {
            self.git(&["reset", "-q", "HEAD", "--"]).map(drop)
        } else {
            self.git(&["rm", "-r", "-q", "--cached", "."]).map(drop)
        }
    }

    /// Throw away every change to a file. Not undoable.
    pub fn discard(&self, file: &FileStatus) -> Result<()> {
        if file.is_untracked() {
            std::fs::remove_file(self.root.join(&file.path))
                .with_context(|| format!("failed to delete {}", file.path))?;
        } else if file.index == 'A' {
            self.git(&["rm", "-f", "-q", "--", &file.path])?;
        } else {
            self.git(&["checkout", "HEAD", "--", &file.path])?;
        }
        Ok(())
    }

    pub fn commit(&self, message: &str, amend: bool) -> Result<String> {
        let mut args = vec!["commit", "-m", message];
        if amend {
            args.push("--amend");
        }
        self.git_verbose(&args)
    }

    pub fn checkout(&self, branch: &str) -> Result<String> {
        self.git_verbose(&["checkout", branch, "--"])
    }

    pub fn create_branch(&self, name: &str) -> Result<String> {
        self.git_verbose(&["checkout", "-b", name])
    }

    pub fn delete_branch(&self, name: &str, force: bool) -> Result<String> {
        self.git_verbose(&["branch", if force { "-D" } else { "-d" }, name, "--"])
    }

    pub fn fetch(&self) -> Result<String> {
        self.git_verbose(&["fetch", "--all", "--prune"])
    }

    pub fn pull(&self) -> Result<String> {
        self.git_verbose(&["pull", "--no-edit"])
    }

    pub fn push(&self) -> Result<String> {
        let head = self.head()?;
        if head.upstream.is_none() && !head.detached {
            return self.git_verbose(&["push", "-u", "origin", &head.name]);
        }
        self.git_verbose(&["push"])
    }

    pub fn stash_push(&self, message: Option<&str>) -> Result<String> {
        let mut args = vec!["stash", "push", "--include-untracked"];
        if let Some(message) = message {
            args.extend(["-m", message]);
        }
        self.git_verbose(&args)
    }

    pub fn stash_apply(&self, index: usize) -> Result<String> {
        self.git_verbose(&["stash", "apply", &format!("stash@{{{index}}}")])
    }

    pub fn stash_pop(&self, index: usize) -> Result<String> {
        self.git_verbose(&["stash", "pop", &format!("stash@{{{index}}}")])
    }

    pub fn stash_drop(&self, index: usize) -> Result<String> {
        self.git_verbose(&["stash", "drop", &format!("stash@{{{index}}}")])
    }

    // ---- a store of repositories, with no working tree ----------------

    /// Clone `url` into `dir` with no working tree and no file contents
    /// until a commit is checked out: a store for [`Repo::add_worktree`].
    /// Its branches are kept as the remote has them.
    pub fn clone_bare(url: &str, dir: &Path) -> Result<Repo> {
        if let Some(parent) = dir.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("cannot make {}", parent.display()))?;
        }
        let mut cmd = Command::new("git");
        unattended(&mut cmd);
        let out = cmd
            .args(["clone", "--bare", "--quiet", "--filter=blob:none", url])
            .arg(dir)
            .output()
            .context("failed to run git")?;
        if !out.status.success() {
            bail!("git clone: {}", String::from_utf8_lossy(&out.stderr).trim());
        }
        Ok(Repo::at(dir))
    }

    /// The repository whose git directory is `dir`, as it is: nothing is
    /// asked of git.
    pub fn at(dir: &Path) -> Repo {
        Repo {
            root: dir.to_path_buf(),
        }
    }

    /// Bring a store made by [`Repo::clone_bare`] up to date with its
    /// remote: every branch as it is there, and its tags.
    pub fn fetch_all(&self) -> Result<()> {
        self.unattended(&[
            "fetch",
            "--quiet",
            "--prune",
            "--tags",
            "--force",
            "origin",
            "+refs/heads/*:refs/heads/*",
        ])?;
        // The remote's default branch may be another now: HEAD follows it.
        let head = self.unattended(&["ls-remote", "--symref", "origin", "HEAD"])?;
        let branch = head.lines().find_map(|line| {
            let (target, name) = line.strip_prefix("ref: ")?.split_once('\t')?;
            (name == "HEAD" && target.starts_with("refs/heads/")).then_some(target)
        });
        if let Some(branch) = branch {
            self.git(&["symbolic-ref", "HEAD", branch])?;
        }
        Ok(())
    }

    /// Run git for the store, where it may use the network and no one is
    /// there to answer: it must neither ask nor wait for ever.
    fn unattended(&self, args: &[&str]) -> Result<String> {
        let mut cmd = self.command();
        unattended(&mut cmd);
        let out = cmd.args(args).output().context("failed to run git")?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The commit `rev` names (a branch, tag or commit), or `HEAD`'s if
    /// none is given, in full.
    pub fn resolve(&self, rev: Option<&str>) -> Result<String> {
        let rev = rev.unwrap_or("HEAD");
        let out = self
            .run(
                &[
                    "rev-parse",
                    "--verify",
                    "--quiet",
                    &format!("{rev}^{{commit}}"),
                ],
                &[0, 1],
            )?
            .trim()
            .to_string();
        if out.is_empty() {
            bail!("there is no {rev}");
        }
        Ok(out)
    }

    /// Whether the commit `sha` is here, without asking the remote for
    /// it (a partial clone would).
    pub fn has_commit(&self, sha: &str) -> bool {
        let mut cmd = self.command();
        // Older git has no GIT_NO_LAZY_FETCH, and may ask the remote.
        unattended(&mut cmd);
        cmd.env("GIT_NO_LAZY_FETCH", "1")
            .args(["cat-file", "-e", &format!("{sha}^{{commit}}")])
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|status| status.success())
    }

    /// The text of `path` as it is in commit `sha`.
    pub fn file_at(&self, sha: &str, path: &str) -> Result<String> {
        self.unattended(&["show", &format!("{sha}:{path}")])
    }

    /// Check commit `sha` out at `path`, detached, as a worktree of this
    /// repository.
    pub fn add_worktree(&self, path: &Path, sha: &str) -> Result<()> {
        let path = path.to_string_lossy();
        self.unattended(&["worktree", "add", "--quiet", "--detach", &path, sha])
            .map(|_| ())
    }

    /// The commits after `from` up to `to` that changed something in
    /// `path` (everything if none), the last first, as `short subject`.
    pub fn log_between(&self, from: &str, to: &str, path: Option<&str>) -> Result<Vec<String>> {
        let range = format!("{from}..{to}");
        let mut args = vec!["log", "--format=%h %s", &range, "--"];
        args.extend(path);
        Ok(self
            .unattended(&args)?
            .lines()
            .map(str::to_string)
            .collect())
    }

    /// What changed in `path` (everything if none) from commit `from` to
    /// commit `to`, as a diff.
    pub fn diff_between(&self, from: &str, to: &str, path: Option<&str>) -> Result<String> {
        let mut args = vec!["diff", from, to, "--"];
        args.extend(path);
        self.unattended(&args)
    }

    /// Forget the worktrees whose directories are gone.
    pub fn prune_worktrees(&self) -> Result<()> {
        self.git(&["worktree", "prune"]).map(|_| ())
    }
}

/// Make `cmd` ask no one anything: no password or passphrase prompt (ssh
/// asks on the terminal, not stdin), and give up on a connection that has
/// stalled.
fn unattended(cmd: &mut Command) {
    cmd.args([
        "-c",
        "http.lowSpeedLimit=1000",
        "-c",
        "http.lowSpeedTime=60",
    ])
    .env("GIT_TERMINAL_PROMPT", "0")
    .env("GCM_INTERACTIVE", "never")
    .env("SSH_ASKPASS_REQUIRE", "never")
    .stdin(Stdio::null());
    // Not over an ssh the user set up themselves.
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if !set("GIT_SSH_COMMAND") && !set("GIT_SSH") && !ssh_configured() {
        cmd.env(
            "GIT_SSH_COMMAND",
            "ssh -o BatchMode=yes -o ConnectTimeout=30",
        );
    }
}

/// Whether git's configuration names an ssh command of the user's.
fn ssh_configured() -> bool {
    static CONFIGURED: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *CONFIGURED.get_or_init(|| {
        Command::new("git")
            .args(["config", "--get", "core.sshCommand"])
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .is_ok_and(|out| out.status.success() && !out.stdout.trim_ascii().is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct TempRepo {
        repo: Repo,
        /// The directory as it was made, which `repo.root` may name by
        /// another path (`/var` and `/private/var` on macOS).
        dir: PathBuf,
    }

    impl TempRepo {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let dir = std::env::temp_dir().join(format!(
                "med-git-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            let run = |args: &[&str]| {
                let ok = Command::new("git")
                    .arg("-C")
                    .arg(&dir)
                    .args(args)
                    .output()
                    .unwrap()
                    .status
                    .success();
                assert!(ok, "git {args:?}");
            };
            run(&["init", "-q", "-b", "main"]);
            run(&["config", "user.name", "Test"]);
            run(&["config", "user.email", "test@example.invalid"]);
            run(&["config", "commit.gpgsign", "false"]);
            let repo = Repo::discover(&dir).unwrap();
            Self { repo, dir }
        }

        fn write(&self, name: &str, text: &str) {
            fs::write(self.repo.root.join(name), text).unwrap();
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.repo.root);
        }
    }

    #[test]
    fn committed_text_is_the_file_at_head() {
        let t = TempRepo::new();
        let file = t.dir.join("sub").join("a b.txt");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "one\n").unwrap();
        // No commit yet, then not committed.
        assert_eq!(committed_text(&file), None);
        t.repo.stage_all().unwrap();
        t.repo.commit("first", false).unwrap();
        fs::write(&file, "two\n").unwrap();
        assert_eq!(committed_text(&file).as_deref(), Some("one\n"));
        t.write("new.txt", "x\n");
        assert_eq!(committed_text(&t.dir.join("new.txt")), None);
        t.write("bin", "a\0b");
        t.repo.stage_all().unwrap();
        t.repo.commit("binary", false).unwrap();
        assert_eq!(committed_text(&t.dir.join("bin")), None);
        // Not in a repository at all.
        assert_eq!(
            committed_text(&std::env::temp_dir().join("med-no-repo.txt")),
            None
        );
    }

    #[test]
    fn status_stage_commit_cycle() {
        let t = TempRepo::new();
        let repo = &t.repo;
        assert!(repo.log(None, 10).unwrap().is_empty());
        assert_eq!(repo.head().unwrap().name, "main");

        t.write("a.txt", "one\n");
        t.write("sp ace.txt", "x\n");
        let status = repo.status().unwrap();
        assert_eq!(status.len(), 2);
        assert!(status.iter().all(FileStatus::is_untracked));
        assert!(repo.diff_file(&status[0], false).unwrap().contains("+one"));

        repo.stage("a.txt").unwrap();
        let status = repo.status().unwrap();
        let a = status.iter().find(|f| f.path == "a.txt").unwrap();
        assert_eq!(a.code(), "A ");
        assert!(a.has_staged() && !a.has_unstaged());
        repo.unstage("a.txt").unwrap();
        assert!(repo.status().unwrap().iter().all(FileStatus::is_untracked));

        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        assert!(repo.status().unwrap().is_empty());
        let log = repo.log(None, 10).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(log[0].subject, "first");
        assert!(repo.show(&log[0].hash).unwrap().contains("+one"));
        assert_eq!(repo.head_text("a.txt").unwrap(), "one\n");

        t.write("a.txt", "two\n");
        let status = repo.status().unwrap();
        assert_eq!(status[0].code(), " M");
        let diff = repo.diff_file(&status[0], false).unwrap();
        assert!(diff.contains("-one") && diff.contains("+two"));
        repo.discard(&status[0]).unwrap();
        assert!(repo.status().unwrap().is_empty());
    }

    #[test]
    fn branches_and_stash() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write("a.txt", "one\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();

        repo.create_branch("feature").unwrap();
        let branches = repo.branches().unwrap();
        assert_eq!(branches.len(), 2);
        assert!(branches[0].current && branches[0].name == "feature");
        repo.checkout("main").unwrap();
        assert_eq!(repo.head().unwrap().name, "main");
        repo.delete_branch("feature", false).unwrap();
        assert_eq!(repo.branches().unwrap().len(), 1);

        t.write("a.txt", "changed\n");
        repo.stash_push(Some("wip")).unwrap();
        assert!(repo.status().unwrap().is_empty());
        let stashes = repo.stashes().unwrap();
        assert_eq!(stashes.len(), 1);
        assert!(stashes[0].message.contains("wip"));
        assert!(repo.stash_show(0).unwrap().contains("+changed"));
        repo.stash_pop(0).unwrap();
        assert_eq!(repo.status().unwrap().len(), 1);
        assert!(repo.stashes().unwrap().is_empty());
    }

    #[test]
    fn a_store_clones_fetches_and_checks_out_commits() {
        let remote = TempRepo::new();
        remote.write("init.mlisp", "(module zen)\n");
        remote.repo.stage_all().unwrap();
        remote.repo.commit("first", false).unwrap();
        let first = remote.repo.resolve(None).unwrap();
        remote
            .repo
            .git(&["tag", "v1"])
            .and_then(|_| remote.repo.create_branch("next"))
            .unwrap();
        remote.write("init.mlisp", "(module zen :export (x))\n");
        remote.repo.stage_all().unwrap();
        remote.repo.commit("second", false).unwrap();
        let second = remote.repo.resolve(None).unwrap();
        remote.repo.checkout("main").unwrap();

        let store =
            std::env::temp_dir().join(format!("med-git-store-{}-{}", std::process::id(), line!()));
        let _ = fs::remove_dir_all(&store);
        let url = format!("file://{}", remote.dir.display());
        let repo = Repo::clone_bare(&url, &store.join("me/zen/git")).unwrap();
        assert_eq!(repo.resolve(None).unwrap(), first);
        assert_eq!(repo.resolve(Some("v1")).unwrap(), first);
        assert_eq!(repo.resolve(Some("next")).unwrap(), second);
        assert_eq!(repo.resolve(Some(&second[..10])).unwrap(), second);
        assert_eq!(
            repo.resolve(Some("nope")).unwrap_err().to_string(),
            "there is no nope"
        );
        assert!(repo.has_commit(&second));
        assert!(!repo.has_commit(&"0".repeat(40)));
        assert_eq!(
            repo.file_at(&second, "init.mlisp").unwrap(),
            "(module zen :export (x))\n"
        );

        // Checkouts sit beside the git directory, one to a commit.
        let at = store.join("me/zen/worktrees").join(&first);
        repo.add_worktree(&at, &first).unwrap();
        assert_eq!(
            fs::read_to_string(at.join("init.mlisp")).unwrap(),
            "(module zen)\n"
        );
        let other = store.join("me/zen/worktrees").join(&second);
        repo.add_worktree(&other, &second).unwrap();
        assert!(other.join("init.mlisp").is_file());

        // What the remote does since is there once fetched.
        remote.write("more.mlisp", "1\n");
        remote.repo.stage_all().unwrap();
        remote.repo.commit("third", false).unwrap();
        let third = remote.repo.resolve(None).unwrap();
        assert!(!repo.has_commit(&third));
        repo.fetch_all().unwrap();
        assert_eq!(repo.resolve(Some("main")).unwrap(), third);
        assert_eq!(repo.resolve(None).unwrap(), third);
        let log = repo.log_between(&first, &third, None).unwrap();
        assert_eq!(log.len(), 1);
        assert!(log[0].ends_with(" third"), "{log:?}");
        assert!(
            repo.log_between(&first, &third, Some("init.mlisp"))
                .unwrap()
                .is_empty()
        );
        let diff = repo
            .diff_between(&first, &second, Some("init.mlisp"))
            .unwrap();
        assert!(diff.contains("+(module zen :export (x))"), "{diff}");
        let diff = repo
            .diff_between(&first, &third, Some("init.mlisp"))
            .unwrap();
        assert!(diff.is_empty(), "{diff}");
        // The remote's default branch changes: so does what none names.
        remote.repo.checkout("next").unwrap();
        repo.fetch_all().unwrap();
        assert_eq!(repo.resolve(None).unwrap(), second);

        assert!(
            Repo::clone_bare("file:///nowhere/at/all", &store.join("x/y/git"))
                .unwrap_err()
                .to_string()
                .starts_with("git clone: ")
        );
        let _ = fs::remove_dir_all(&store);
    }

    #[test]
    fn renames_report_original_path() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write(
            "old.txt",
            "some content that is long enough to be detected\n",
        );
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        fs::rename(repo.root.join("old.txt"), repo.root.join("new.txt")).unwrap();
        repo.stage_all().unwrap();
        let status = repo.status().unwrap();
        assert_eq!(status.len(), 1);
        assert_eq!(status[0].index, 'R');
        assert_eq!(status[0].path, "new.txt");
        assert_eq!(status[0].orig_path.as_deref(), Some("old.txt"));
    }
}
