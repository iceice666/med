//! A thin, synchronous wrapper around the `git` CLI. Every call blocks, so
//! the UI runs these on a background executor.

use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

mod blame;
mod changes;
mod conflicts;
mod graph;
mod hunks;
mod patch;

pub use blame::BlameLine;
pub use changes::{ChangeHunk, Changes, Place, Staged};
pub use conflicts::{Conflict, conflict_lines, conflict_places, conflicts};
pub use graph::{GraphRow, graph};
pub use hunks::{Hunk, HunkKind, committed_text, line_hunks, word_changes};
pub use patch::{Chosen, partial as partial_patch};

const SEP: char = '\x1f';
/// What a log prints of each commit, its fields as [`commits`] reads them.
const LOG_FORMAT: &str = "--format=%H%x1f%h%x1f%an%x1f%ar%x1f%D%x1f%P%x1f%s";
/// The tree of nothing: what a commit with no parent is compared with.
const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

/// The commits of a log printed with [`LOG_FORMAT`].
fn commits(out: &str) -> Vec<Commit> {
    out.lines()
        .filter_map(|line| {
            let mut f = line.split(SEP);
            Some(Commit {
                hash: f.next()?.to_string(),
                short: f.next()?.to_string(),
                author: f.next()?.to_string(),
                date: f.next()?.to_string(),
                refs: f.next()?.to_string(),
                parents: f.next()?.split_whitespace().map(str::to_string).collect(),
                subject: f.next().unwrap_or_default().to_string(),
            })
        })
        .collect()
}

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

    /// Git's two letters for the file, e.g. `M ` or `??`.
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
    /// What git stopped in the middle of, if anything.
    pub progress: Option<Progress>,
}

/// Something git does in steps, and may stop in the middle of for
/// conflicts to be seen to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Rebase,
    Merge,
    CherryPick,
    Revert,
}

impl Operation {
    /// As git's own command for it.
    pub fn name(self) -> &'static str {
        match self {
            Operation::Rebase => "rebase",
            Operation::Merge => "merge",
            Operation::CherryPick => "cherry-pick",
            Operation::Revert => "revert",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Progress {
    pub operation: Operation,
    /// Of a rebase: the step it stopped at, and how many there are.
    pub step: Option<(usize, usize)>,
}

/// What `git reset` leaves as it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reset {
    /// The index and the files: what was committed since is staged.
    Soft,
    /// The files: what was committed since is not staged.
    Mixed,
    /// Nothing: what was committed since is gone, with every change.
    Hard,
}

/// What a part of a diff is applied to, and which way.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Apply {
    /// A part of an unstaged diff, to the index.
    Stage,
    /// A part of a staged diff, taken back out of the index.
    Unstage,
    /// A part of an unstaged diff, taken back out of the file.
    Discard,
}

/// All that a screen of the repository shows, read in one go.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Overview {
    pub head: Head,
    pub files: Vec<FileStatus>,
    pub branches: Vec<Branch>,
    pub remotes: Vec<RemoteBranch>,
    pub tags: Vec<Tag>,
    pub commits: Vec<Commit>,
    pub stashes: Vec<Stash>,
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

/// A branch as a remote had it, the last time it was fetched from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteBranch {
    /// As git names it here: `origin/main`.
    pub name: String,
    pub remote: String,
    /// As the remote names it: `main`.
    pub branch: String,
    pub date: String,
    pub subject: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    /// Whether it has a message of its own, and is not just a name.
    pub annotated: bool,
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
    /// The hashes of its parents, the first first.
    pub parents: Vec<String>,
}

/// Which commits a log lists: those of `branch` (every branch, remote
/// branch and tag, and HEAD, if none), and of those only the ones by
/// `author`, whose message has `text` in it, or that change `path`;
/// `skip` of them left out first, then `limit`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LogQuery {
    pub branch: Option<String>,
    pub author: Option<String>,
    pub text: Option<String>,
    pub path: Option<String>,
    pub skip: usize,
    pub limit: usize,
}

/// A file a commit changed: git's letter for how, and what it was called
/// before, if the commit renamed or copied it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangedFile {
    pub status: String,
    pub path: String,
    pub orig_path: Option<String>,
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
                // A diff is read back by `git apply`, whatever the user
                // has their own diffs look like.
                "-c",
                "diff.noprefix=false",
                "-c",
                "diff.mnemonicPrefix=false",
            ])
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_OPTIONAL_LOCKS", "0")
            // No one is there to write a message in an editor: git takes
            // the one it has (`:` is its name for no editor at all).
            .env("GIT_EDITOR", ":")
            .stdin(Stdio::null());
        cmd
    }

    /// Run git with `input` to read, for what it does in silence.
    fn git_reading(&self, args: &[&str], input: &str) -> Result<()> {
        use std::io::Write as _;
        let mut child = self
            .command()
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .context("failed to run git")?;
        // Git may give up before it has read it all: what it says is the
        // error then, not the pipe it closed.
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        let out = child.wait_with_output().context("failed to run git")?;
        if !out.status.success() {
            bail!(
                "git {}: {}",
                args.first().unwrap_or(&""),
                String::from_utf8_lossy(&out.stderr).trim()
            );
        }
        Ok(())
    }

    /// The repository's own directory: `.git`, or where a worktree's is.
    fn git_dir(&self) -> Result<PathBuf> {
        let out = self.git(&["rev-parse", "--absolute-git-dir"])?;
        Ok(PathBuf::from(out.trim_end_matches(['\n', '\r'])))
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
        // By name, as a tree of them is listed.
        files.sort_by(|a, b| a.path.cmp(&b.path));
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
        head.progress = self.progress();
        Ok(head)
    }

    /// What git stopped in the middle of, by what it left in its
    /// directory.
    pub fn progress(&self) -> Option<Progress> {
        let dir = self.git_dir().ok()?;
        let number = |file: PathBuf| -> Option<usize> {
            std::fs::read_to_string(file).ok()?.trim().parse().ok()
        };
        // A rebase first: each of its steps is a cherry-pick of its own.
        for (rebase, step, steps) in [
            ("rebase-merge", "msgnum", "end"),
            ("rebase-apply", "next", "last"),
        ] {
            let rebase = dir.join(rebase);
            if rebase.is_dir() {
                return Some(Progress {
                    operation: Operation::Rebase,
                    step: number(rebase.join(step)).zip(number(rebase.join(steps))),
                });
            }
        }
        let operation = [
            ("CHERRY_PICK_HEAD", Operation::CherryPick),
            ("REVERT_HEAD", Operation::Revert),
            ("MERGE_HEAD", Operation::Merge),
        ]
        .into_iter()
        .find(|(file, _)| dir.join(file).exists())?
        .1;
        Some(Progress {
            operation,
            step: None,
        })
    }

    /// Everything [`Overview`] has, with the last `limit` commits.
    pub fn overview(&self, limit: usize) -> Result<Overview> {
        Ok(Overview {
            head: self.head()?,
            files: self.status()?,
            branches: self.branches()?,
            remotes: self.remote_branches()?,
            tags: self.tags()?,
            commits: self.log(None, limit)?,
            stashes: self.stashes()?,
        })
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
        // The branch the repository is on first.
        branches.sort_by_key(|b| !b.current);
        Ok(branches)
    }

    /// The names of the remotes.
    fn remotes(&self) -> Result<Vec<String>> {
        let out = self.git(&["remote"])?;
        Ok(out
            .lines()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
            .collect())
    }

    /// The branches of the remotes, as the last fetch left them: the one
    /// last committed to first.
    pub fn remote_branches(&self) -> Result<Vec<RemoteBranch>> {
        let mut remotes = self.remotes()?;
        // A remote's name may be the start of another's.
        remotes.sort_by_key(|name| std::cmp::Reverse(name.len()));
        let format = "%(refname:lstrip=2)%1f%(symref)%1f%(committerdate:relative)%1f%(subject)";
        let out = self.git(&[
            "for-each-ref",
            "--sort=-committerdate",
            &format!("--format={format}"),
            "refs/remotes",
        ])?;
        Ok(out
            .lines()
            .filter_map(|line| {
                let mut f = line.split(SEP);
                let name = f.next()?;
                // `origin/HEAD` is a name for one of the others.
                if !f.next()?.is_empty() {
                    return None;
                }
                let (remote, branch) = remotes.iter().find_map(|remote| {
                    let branch = name.strip_prefix(remote.as_str())?.strip_prefix('/')?;
                    Some((remote, branch))
                })?;
                Some(RemoteBranch {
                    name: name.to_string(),
                    remote: remote.clone(),
                    branch: branch.to_string(),
                    date: f.next().unwrap_or_default().to_string(),
                    subject: f.next().unwrap_or_default().to_string(),
                })
            })
            .collect())
    }

    /// The tags, the one last made first.
    pub fn tags(&self) -> Result<Vec<Tag>> {
        let format = "%(refname:lstrip=2)%1f%(objecttype)%1f%(creatordate:relative)%1f%(subject)";
        let out = self.git(&[
            "for-each-ref",
            "--sort=-creatordate",
            &format!("--format={format}"),
            "refs/tags",
        ])?;
        Ok(out
            .lines()
            .filter_map(|line| {
                let mut f = line.split(SEP);
                Some(Tag {
                    name: f.next().filter(|name| !name.is_empty())?.to_string(),
                    annotated: f.next()? == "tag",
                    date: f.next().unwrap_or_default().to_string(),
                    subject: f.next().unwrap_or_default().to_string(),
                })
            })
            .collect())
    }

    /// Who last changed each line of a file, as it is at `rev`: as it is
    /// on disk, if `None`.
    pub fn blame(&self, path: &str, rev: Option<&str>) -> Result<Vec<BlameLine>> {
        let mut args = vec!["blame", "--porcelain"];
        args.extend(rev);
        args.extend(["--", path]);
        Ok(blame::parse(&self.git(&args)?))
    }

    /// Up to `limit` commits reachable from `rev` (HEAD if `None`).
    pub fn log(&self, rev: Option<&str>, limit: usize) -> Result<Vec<Commit>> {
        if !self.has_head() {
            return Ok(Vec::new());
        }
        let n = limit.to_string();
        let mut args = vec!["log", "-n", &n, LOG_FORMAT];
        if let Some(rev) = rev {
            args.push(rev);
        }
        args.push("--");
        Ok(commits(&self.git(&args)?))
    }

    /// The commits `query` asks for, children before their parents (git's
    /// `--topo-order`), as [`graph`] takes them. Under a path the parents
    /// are the nearest commits listed (git's `--parents`); under an author
    /// or a text they are as they are, mostly not listed.
    pub fn log_query(&self, query: &LogQuery) -> Result<Vec<Commit>> {
        if !self.has_head() {
            return Ok(Vec::new());
        }
        let (skip, limit) = (query.skip.to_string(), query.limit.to_string());
        let mut args = vec![
            "log".to_string(),
            "--topo-order".to_string(),
            "--parents".to_string(),
            "--skip".to_string(),
            skip,
            "-n".to_string(),
            limit,
            LOG_FORMAT.to_string(),
        ];
        if let Some(author) = &query.author {
            args.push(format!("--author={author}"));
        }
        if let Some(text) = &query.text {
            args.extend([
                format!("--grep={text}"),
                "--fixed-strings".into(),
                "--regexp-ignore-case".into(),
            ]);
        }
        match &query.branch {
            Some(branch) => args.push(branch.clone()),
            None => args.extend(["--branches", "--remotes", "--tags", "HEAD"].map(String::from)),
        }
        args.push("--".into());
        args.extend(query.path.clone());
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        Ok(commits(&self.git(&args)?))
    }

    /// A commit's whole message, and the files it changed from its first
    /// parent (from nothing, if it has none).
    pub fn commit_files(&self, rev: &str) -> Result<(String, Vec<ChangedFile>)> {
        let message = self.message(rev)?;
        let base = self.first_parent(rev)?;
        let out = self.git(&[
            "diff",
            "--no-ext-diff",
            "-M",
            "-z",
            "--name-status",
            &base,
            rev,
            "--",
        ])?;
        let mut parts = out.split('\0').filter(|part| !part.is_empty());
        let mut files = Vec::new();
        while let Some(status) = parts.next() {
            let letter = status.chars().next().unwrap_or('M');
            let Some(first) = parts.next() else { break };
            let file = if matches!(letter, 'R' | 'C') {
                let Some(path) = parts.next() else { break };
                ChangedFile {
                    status: letter.to_string(),
                    path: path.to_string(),
                    orig_path: Some(first.to_string()),
                }
            } else {
                ChangedFile {
                    status: letter.to_string(),
                    path: first.to_string(),
                    orig_path: None,
                }
            };
            files.push(file);
        }
        Ok((message, files))
    }

    /// What a commit changed in a file, from its first parent: a diff.
    pub fn commit_file_diff(&self, rev: &str, path: &str, orig: Option<&str>) -> Result<String> {
        let base = self.first_parent(rev)?;
        let mut args = vec!["diff", "--no-ext-diff", "-M", &base, rev, "--", path];
        args.extend(orig);
        self.git(&args)
    }

    /// The commit before `rev` on its own branch, or the tree of nothing.
    fn first_parent(&self, rev: &str) -> Result<String> {
        let parent = format!("{rev}^1");
        Ok(self
            .run(&["rev-parse", "--verify", "--quiet", &parent], &[0, 1])?
            .lines()
            .next()
            .map(str::to_string)
            .unwrap_or_else(|| EMPTY_TREE.to_string()))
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
        let mut args = vec!["diff", "--no-ext-diff"];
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

    /// A file's changes from HEAD to disk as one diff, with the diffs of
    /// what is staged and of what is not, all read at once: see
    /// [`Changes`].
    pub fn changes(&self, file: &FileStatus) -> Result<Changes> {
        let unstaged = self.diff_file(file, false)?;
        if file.is_untracked() {
            return Ok(Changes::new(unstaged.clone(), String::new(), unstaged));
        }
        let staged = self.diff_file(file, true)?;
        // With no commit yet, from the tree of nothing.
        let base = if self.has_head() { "HEAD" } else { EMPTY_TREE };
        let mut args = vec!["diff", "--no-ext-diff", base, "--", &file.path];
        if let Some(orig) = &file.orig_path {
            args.push(orig);
        }
        let whole = self.git(&args)?;
        Ok(Changes::new(whole, staged, unstaged))
    }

    /// A commit's whole message.
    pub fn message(&self, rev: &str) -> Result<String> {
        let out = self.git(&["log", "-1", "--format=%B", rev, "--"])?;
        Ok(out.trim_end().to_string())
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

    /// Make only the changes of `diff` on `lines` (see [`partial_patch`]):
    /// in the index, to stage them, or the other way round to unstage them
    /// or to throw them away from the file. `diff` is as [`Repo::diff_file`]
    /// gave it: of what is staged to unstage, and of what is not otherwise.
    pub fn apply_lines(&self, diff: &str, lines: impl Chosen, how: Apply) -> Result<()> {
        let reverse = how != Apply::Stage;
        let Some(patch) = partial_patch(diff, lines, reverse) else {
            bail!("there is no change on those lines");
        };
        let mut args = vec!["apply", "--whitespace=nowarn"];
        if how != Apply::Discard {
            args.push("--cached");
        }
        if reverse {
            args.push("--reverse");
        }
        args.push("-");
        self.git_reading(&args, &patch)
    }

    /// Settle a file both sides changed as one side has it: ours, or
    /// theirs.
    pub fn take(&self, path: &str, theirs: bool) -> Result<()> {
        let side = if theirs { "--theirs" } else { "--ours" };
        self.git(&["checkout", side, "--", path])?;
        self.stage(path)
    }

    pub fn commit(&self, message: &str, amend: bool) -> Result<String> {
        let mut args = vec!["commit", "-m", message];
        if amend {
            args.push("--amend");
        }
        self.git_verbose(&args)
    }

    /// Put what is staged into the last commit, its message as it is.
    pub fn extend(&self) -> Result<String> {
        self.git_verbose(&["commit", "--amend", "--no-edit"])
    }

    pub fn checkout(&self, branch: &str) -> Result<String> {
        self.git_verbose(&["checkout", branch, "--"])
    }

    pub fn create_branch(&self, name: &str) -> Result<String> {
        self.create_branch_at(name, None)
    }

    /// Make a branch at `start` (where the repository is, if none) and
    /// go to it.
    pub fn create_branch_at(&self, name: &str, start: Option<&str>) -> Result<String> {
        let mut args = vec!["checkout", "-b", name];
        args.extend(start);
        self.git_verbose(&args)
    }

    /// Go to the local branch that follows a remote's (`origin/main`),
    /// made first if there is none of its name.
    pub fn track(&self, name: &str) -> Result<String> {
        let found = self.remote_branch(name)?;
        let local = format!("refs/heads/{}", found.branch);
        if self.git(&["rev-parse", "--verify", "-q", &local]).is_ok() {
            return self.checkout(&found.branch);
        }
        self.git_verbose(&["checkout", "--track", &found.name, "--"])
    }

    fn remote_branch(&self, name: &str) -> Result<RemoteBranch> {
        let mut branches = self.remote_branches()?.into_iter();
        branches
            .find(|branch| branch.name == name)
            .with_context(|| format!("{name} is no branch of a remote"))
    }

    /// Delete a remote's branch (`origin/main`) on the remote itself.
    pub fn delete_remote_branch(&self, name: &str) -> Result<String> {
        let found = self.remote_branch(name)?;
        let branch = format!("refs/heads/{}", found.branch);
        self.git_verbose(&["push", &found.remote, "--delete", &branch])
    }

    /// Name the commit `start` (where the repository is, if none): with a
    /// message, a tag that has one of its own.
    pub fn create_tag(
        &self,
        name: &str,
        start: Option<&str>,
        message: Option<&str>,
    ) -> Result<String> {
        if name.starts_with('-') {
            bail!("git tag: {name} is no name for a tag");
        }
        let mut args = vec!["tag"];
        if let Some(message) = message {
            args.extend(["-a", "-m", message]);
        }
        args.push(name);
        args.extend(start);
        self.git_verbose(&args)
    }

    pub fn delete_tag(&self, name: &str) -> Result<String> {
        self.git_verbose(&["tag", "-d", name])
    }

    /// Send a tag to the remote the branch follows.
    pub fn push_tag(&self, name: &str) -> Result<String> {
        let tag = format!("refs/tags/{name}");
        self.git_verbose(&["push", &self.default_remote()?, &tag])
    }

    /// The remote the branch the repository is on follows; or `origin`,
    /// or the only one there is.
    fn default_remote(&self) -> Result<String> {
        let head = self.head()?;
        let followed = self.git(&["config", &format!("branch.{}.remote", head.name)]);
        if let Some(remote) = followed.ok().map(|remote| remote.trim().to_string())
            && !head.detached
            && !remote.is_empty()
            && remote != "."
        {
            return Ok(remote);
        }
        let mut remotes = self.remotes()?;
        if remotes.iter().any(|remote| remote == "origin") {
            return Ok("origin".into());
        }
        if remotes.len() > 1 {
            bail!("git push: there is no origin, and more than one remote to choose from");
        }
        remotes.pop().context("git push: there is no remote")
    }

    // ---- changing what was committed ----------------------------------

    /// Make the changes of a commit here, as a commit of its own.
    pub fn cherry_pick(&self, rev: &str) -> Result<String> {
        self.git_verbose(&["cherry-pick", rev])
    }

    /// Undo a commit with a commit that does the opposite.
    pub fn revert(&self, rev: &str) -> Result<String> {
        self.git_verbose(&["revert", "--no-edit", rev])
    }

    /// Have the branch end at `rev`.
    pub fn reset(&self, rev: &str, keep: Reset) -> Result<String> {
        let keep = match keep {
            Reset::Soft => "--soft",
            Reset::Mixed => "--mixed",
            Reset::Hard => "--hard",
        };
        self.git_verbose(&["reset", keep, rev, "--"])
    }

    /// Merge a branch, or a commit, into where the repository is.
    pub fn merge(&self, rev: &str) -> Result<String> {
        self.git_verbose(&["merge", "--no-edit", rev])
    }

    /// Put the branch's own commits on top of `onto`.
    pub fn rebase(&self, onto: &str) -> Result<String> {
        self.git_verbose(&["rebase", onto])
    }

    /// Do the commits from `from` on again as `todo` says: the list
    /// `git rebase -i` would open in an editor, already written.
    pub fn rebase_interactive(&self, from: &str, todo: &str) -> Result<String> {
        let file = self.git_dir()?.join("med-rebase-todo");
        std::fs::write(&file, todo).with_context(|| format!("cannot write {}", file.display()))?;
        // The commit before `from`, unless it is the first there is.
        let before = format!("{from}^");
        let base = match self.resolve(Some(&before)) {
            Ok(_) => before.as_str(),
            Err(_) => "--root",
        };
        // Git's editor for the list is a copy of ours over it.
        let editor = format!("cp {}", shell_quoted(&file.to_string_lossy()));
        let out = self
            .command()
            .env("GIT_SEQUENCE_EDITOR", editor)
            .args(["rebase", "-i", base])
            .output()
            .context("failed to run git");
        let _ = std::fs::remove_file(&file);
        let out = out?;
        let mut text = String::from_utf8_lossy(&out.stdout).into_owned();
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        let text = text.trim().to_string();
        if !out.status.success() {
            bail!("git rebase: {text}");
        }
        Ok(text)
    }

    /// Go on with what git stopped in the middle of, the conflicts seen
    /// to.
    pub fn proceed(&self) -> Result<String> {
        self.in_progress("--continue")
    }

    /// Give up what git stopped in the middle of: all is as before it.
    pub fn abort(&self) -> Result<String> {
        self.in_progress("--abort")
    }

    /// Leave out the commit git stopped at, and go on with the rest.
    pub fn skip(&self) -> Result<String> {
        if self.progress().map(|progress| progress.operation) == Some(Operation::Merge) {
            bail!("a merge has nothing to skip");
        }
        self.in_progress("--skip")
    }

    fn in_progress(&self, how: &str) -> Result<String> {
        let Some(progress) = self.progress() else {
            bail!("nothing is in progress");
        };
        self.git_verbose(&[progress.operation.name(), how])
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
    /// A file with conflicts as a side of the merge has it: `1` the
    /// common ancestor, `2` ours, `3` theirs; `None` where that side has
    /// no such file (deleted it, or both added it and there is no
    /// ancestor).
    pub fn stage_text(&self, stage: u8, path: &str) -> Option<String> {
        self.unattended(&["show", &format!(":{stage}:{path}")]).ok()
    }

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

/// `text` as one word for the shell, whatever is in it.
fn shell_quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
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
    fn lists_the_commits_of_every_branch_with_their_parents() {
        let t = TempRepo::new();
        let repo = &t.repo;
        let commit = |name: &str, text: &str, message: &str| {
            t.write(name, text);
            repo.stage_all().unwrap();
            repo.commit(message, false).unwrap();
        };
        commit("a.txt", "one\n", "first");
        repo.create_branch("feature").unwrap();
        commit("說明.md", "中文\n", "feature work");
        repo.checkout("main").unwrap();
        commit("c.txt", "c\n", "main work");
        repo.merge("feature").unwrap();
        repo.create_branch("side").unwrap();
        commit("a.txt", "two\n", "side work");
        repo.checkout("main").unwrap();
        // A stash is not a commit of the log.
        t.write("a.txt", "wip\n");
        repo.stash_push(Some("wip")).unwrap();

        let all = |query: LogQuery| {
            let limit = if query.limit == 0 { 100 } else { query.limit };
            let query = LogQuery { limit, ..query };
            repo.log_query(&query)
                .unwrap()
                .into_iter()
                .map(|commit| commit.subject)
                .collect::<Vec<_>>()
        };
        let subjects = all(LogQuery::default());
        assert_eq!(subjects.len(), 5, "{subjects:?}");
        assert_eq!(subjects[0], "side work");
        assert_eq!(subjects[4], "first");
        let commits = repo
            .log_query(&LogQuery {
                limit: 100,
                ..Default::default()
            })
            .unwrap();
        let merge = &commits[1];
        assert!(merge.subject.starts_with("Merge"));
        assert_eq!(merge.parents.len(), 2);
        assert_eq!(commits[4].parents, Vec::<String>::new());
        let rows = graph(
            commits
                .iter()
                .map(|commit| (commit.hash.as_str(), commit.parents.as_slice())),
        );
        assert_eq!(rows.len(), 5);

        // A page of them, and the filters.
        let page = all(LogQuery {
            skip: 1,
            limit: 2,
            ..Default::default()
        });
        assert_eq!(page.len(), 2);
        assert_eq!(page[0], subjects[1]);
        assert_eq!(
            all(LogQuery {
                text: Some("WORK".into()),
                ..Default::default()
            })
            .len(),
            3
        );
        assert_eq!(
            all(LogQuery {
                author: Some("nobody".into()),
                ..Default::default()
            })
            .len(),
            0
        );
        assert_eq!(
            all(LogQuery {
                branch: Some("feature".into()),
                ..Default::default()
            }),
            ["feature work", "first"]
        );
        // Under a path, the parents are the nearest commits that are listed.
        let path = LogQuery {
            path: Some("a.txt".into()),
            limit: 100,
            ..Default::default()
        };
        let commits = repo.log_query(&path).unwrap();
        assert_eq!(
            commits
                .iter()
                .map(|c| c.subject.as_str())
                .collect::<Vec<_>>(),
            ["side work", "first"]
        );
        assert_eq!(commits[0].parents, [commits[1].hash.clone()]);

        // What each changed: a merge from its first parent, the first
        // from nothing.
        let (message, files) = repo.commit_files(&merge.hash).unwrap();
        assert!(message.starts_with("Merge"));
        assert_eq!(
            files,
            [ChangedFile {
                status: "A".into(),
                path: "說明.md".into(),
                orig_path: None
            }]
        );
        let (_, files) = repo.commit_files(&commits[1].hash).unwrap();
        assert_eq!(
            files,
            [ChangedFile {
                status: "A".into(),
                path: "a.txt".into(),
                orig_path: None
            }]
        );
        assert!(
            repo.commit_file_diff(&merge.hash, "說明.md", None)
                .unwrap()
                .contains("+中文")
        );

        // A rename tells what the file was.
        let moved = Command::new("git")
            .arg("-C")
            .arg(&t.dir)
            .args(["mv", "c.txt", "d.txt"])
            .status()
            .unwrap();
        assert!(moved.success());
        repo.commit("moved", false).unwrap();
        let (_, files) = repo.commit_files("HEAD").unwrap();
        assert_eq!(
            files,
            [ChangedFile {
                status: "R".into(),
                path: "d.txt".into(),
                orig_path: Some("c.txt".into())
            }]
        );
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
    fn stages_unstages_and_discards_lines() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write("a.txt", "one\ntwo\nthree\nfour\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        t.write("a.txt", "one\nTWO\ntwo and a half\nthree\nfour\nfive\n");
        let staged_text = || repo.git(&["show", ":a.txt"]).unwrap();
        let file = || repo.status().unwrap().remove(0);
        // The line of a diff that is `text`, sign and all.
        let line = |diff: &str, text: &str| {
            let at = diff.split('\n').position(|line| line == text);
            at.unwrap_or_else(|| panic!("no {text:?} in {diff}"))
        };

        // One added line of the three, staged alone.
        let diff = repo.diff_file(&file(), false).unwrap();
        let at = line(&diff, "+two and a half");
        repo.apply_lines(&diff, at..at + 1, Apply::Stage).unwrap();
        assert_eq!(staged_text(), "one\ntwo\ntwo and a half\nthree\nfour\n");
        assert_eq!(file().code(), "MM");

        // Then the rest of the hunk, by all of the diff that is left.
        let diff = repo.diff_file(&file(), false).unwrap();
        let (from, to) = (line(&diff, "-two"), line(&diff, "+TWO"));
        repo.apply_lines(&diff, from..to + 1, Apply::Stage).unwrap();
        assert_eq!(staged_text(), "one\nTWO\ntwo and a half\nthree\nfour\n");

        // Unstaged again, one line of what is staged.
        let diff = repo.diff_file(&file(), true).unwrap();
        let at = line(&diff, "+two and a half");
        repo.apply_lines(&diff, at..at + 1, Apply::Unstage).unwrap();
        assert_eq!(staged_text(), "one\nTWO\nthree\nfour\n");

        // A line thrown away is gone from the file, and only it.
        let diff = repo.diff_file(&file(), false).unwrap();
        let at = line(&diff, "+five");
        repo.apply_lines(&diff, at..at + 1, Apply::Discard).unwrap();
        assert_eq!(
            fs::read_to_string(repo.root.join("a.txt")).unwrap(),
            "one\nTWO\ntwo and a half\nthree\nfour\n"
        );
        assert_eq!(staged_text(), "one\nTWO\nthree\nfour\n");

        // Lines with no change on them are an error, and nothing is done.
        let diff = repo.diff_file(&file(), false).unwrap();
        let problem = repo.apply_lines(&diff, 0..2, Apply::Stage).unwrap_err();
        assert_eq!(problem.to_string(), "there is no change on those lines");

        // A file git does not know yet: some of its lines.
        t.write("new.txt", "a\nb\nc\n");
        let new = repo
            .status()
            .unwrap()
            .into_iter()
            .find(|file| file.path == "new.txt")
            .unwrap();
        let diff = repo.diff_file(&new, false).unwrap();
        let at = line(&diff, "+b");
        repo.apply_lines(&diff, at..at + 1, Apply::Stage).unwrap();
        assert_eq!(repo.git(&["show", ":new.txt"]).unwrap(), "b\n");
    }

    #[test]
    fn picks_reverts_and_resets_commits() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write("a.txt", "one\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        let first = repo.resolve(None).unwrap();
        assert_eq!(repo.message(&first).unwrap(), "first");

        repo.create_branch("feature").unwrap();
        t.write("b.txt", "b\n");
        repo.stage_all().unwrap();
        repo.commit("add b\n\nwith a body", false).unwrap();
        let on_feature = repo.resolve(None).unwrap();
        assert_eq!(repo.message(&on_feature).unwrap(), "add b\n\nwith a body");

        // The commit of another branch, made here too.
        repo.checkout("main").unwrap();
        repo.cherry_pick(&on_feature).unwrap();
        assert!(repo.root.join("b.txt").exists());
        assert_eq!(repo.log(None, 10).unwrap()[0].subject, "add b");
        // And undone by a commit of its own.
        let picked = repo.resolve(None).unwrap();
        repo.revert(&picked).unwrap();
        assert!(!repo.root.join("b.txt").exists());
        assert_eq!(repo.log(None, 10).unwrap().len(), 3);

        // Back to the pick: what the revert did is staged, or not, or gone.
        repo.reset(&picked, Reset::Soft).unwrap();
        assert_eq!(repo.status().unwrap()[0].code(), "D ");
        repo.reset(&picked, Reset::Mixed).unwrap();
        assert_eq!(repo.status().unwrap()[0].code(), " D");
        repo.reset(&first, Reset::Hard).unwrap();
        assert!(repo.status().unwrap().is_empty());
        assert_eq!(repo.resolve(None).unwrap(), first);

        // What is staged goes into the last commit, its message kept.
        t.write("c.txt", "c\n");
        repo.stage_all().unwrap();
        repo.extend().unwrap();
        let log = repo.log(None, 10).unwrap();
        assert_eq!((log.len(), log[0].subject.as_str()), (1, "first"));
        assert!(repo.status().unwrap().is_empty());

        // A branch made at a commit named, not where the repository is.
        repo.create_branch_at("old", Some(&first)).unwrap();
        assert_eq!(repo.head().unwrap().name, "old");
        assert_eq!(repo.resolve(None).unwrap(), first);
    }

    #[test]
    fn a_merge_stops_for_its_conflicts() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write("a.txt", "one\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        repo.create_branch("feature").unwrap();
        t.write("a.txt", "theirs\n");
        repo.stage_all().unwrap();
        repo.commit("theirs", false).unwrap();
        repo.checkout("main").unwrap();
        t.write("a.txt", "ours\n");
        repo.stage_all().unwrap();
        repo.commit("ours", false).unwrap();
        assert_eq!(repo.head().unwrap().progress, None);
        assert_eq!(
            repo.proceed().unwrap_err().to_string(),
            "nothing is in progress"
        );

        // Both changed the line: git stops, and says what it is doing.
        assert!(repo.merge("feature").is_err());
        let merging = Some(Progress {
            operation: Operation::Merge,
            step: None,
        });
        assert_eq!(repo.head().unwrap().progress, merging);
        let status = repo.status().unwrap();
        assert!(status[0].is_conflicted() && !status[0].has_staged());
        // Each side's file, and the ancestor's; where the blocks are.
        assert_eq!(repo.stage_text(1, "a.txt").as_deref(), Some("one\n"));
        assert_eq!(repo.stage_text(2, "a.txt").as_deref(), Some("ours\n"));
        assert_eq!(repo.stage_text(3, "a.txt").as_deref(), Some("theirs\n"));
        assert_eq!(repo.stage_text(2, "b.txt"), None);
        let text = fs::read_to_string(repo.root.join("a.txt")).unwrap();
        let found = conflict_places(&text, "ours\n", "theirs\n");
        assert_eq!(
            (found[0].ours.clone(), found[0].theirs.clone()),
            (Some(0..1), Some(0..1))
        );
        assert_eq!(
            (found[0].ours_label.as_str(), found[0].theirs_label.as_str()),
            ("HEAD", "feature")
        );
        assert!(repo.skip().is_err());
        // Given up, all is as it was.
        repo.abort().unwrap();
        assert_eq!(repo.progress(), None);
        assert_eq!(
            fs::read_to_string(repo.root.join("a.txt")).unwrap(),
            "ours\n"
        );

        // Again, settled as they have it, and gone on with.
        assert!(repo.merge("feature").is_err());
        repo.take("a.txt", true).unwrap();
        assert!(!repo.status().unwrap()[0].is_conflicted());
        repo.proceed().unwrap();
        assert_eq!(repo.progress(), None);
        assert_eq!(
            fs::read_to_string(repo.root.join("a.txt")).unwrap(),
            "theirs\n"
        );
        assert!(repo.status().unwrap().is_empty());
        assert!(repo.log(None, 10).unwrap()[0].subject.starts_with("Merge"));
    }

    #[test]
    fn rebases_by_a_list_already_written() {
        let t = TempRepo::new();
        let repo = &t.repo;
        for name in ["a", "b", "c", "d"] {
            t.write(&format!("{name}.txt"), name);
            repo.stage_all().unwrap();
            repo.commit(name, false).unwrap();
        }
        let short = |subject: &str| {
            let log = repo.log(None, 10).unwrap();
            let commit = log.iter().find(|commit| commit.subject == subject);
            commit.unwrap().short.clone()
        };
        let subjects = || -> Vec<String> {
            let log = repo.log(None, 10).unwrap();
            log.into_iter().map(|commit| commit.subject).collect()
        };
        let overview = repo.overview(2).unwrap();
        assert_eq!(overview.commits.len(), 2);
        assert_eq!(overview.head.name, "main");

        // d before c, and b left out, from b on.
        let todo = format!("pick {}\npick {}\n", short("d"), short("c"));
        repo.rebase_interactive(&short("b"), &todo).unwrap();
        assert_eq!(subjects(), ["c", "d", "a"]);
        assert!(!repo.root.join("b.txt").exists());
        assert_eq!(repo.progress(), None);

        // From the first commit there is: d put into c.
        let todo = format!(
            "pick {}\npick {}\nfixup {}\n",
            short("a"),
            short("d"),
            short("c")
        );
        repo.rebase_interactive(&short("a"), &todo).unwrap();
        assert_eq!(subjects(), ["d", "a"]);
        assert!(repo.root.join("c.txt").exists());

        // Stopped at a commit to change it, it says how far it is.
        let todo = format!("edit {}\npick {}\n", short("a"), short("d"));
        repo.rebase_interactive(&short("a"), &todo).unwrap();
        let progress = repo.progress().unwrap();
        assert_eq!(progress.operation, Operation::Rebase);
        assert_eq!(progress.step, Some((1, 2)));
        repo.proceed().unwrap();
        assert_eq!(repo.progress(), None);
        assert_eq!(subjects(), ["d", "a"]);

        // The branch's commits on top of another's.
        repo.create_branch_at("side", Some(&short("a"))).unwrap();
        t.write("e.txt", "e");
        repo.stage_all().unwrap();
        repo.commit("e", false).unwrap();
        repo.rebase("main").unwrap();
        assert_eq!(subjects(), ["e", "d", "a"]);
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

    #[test]
    fn follows_and_deletes_the_branches_of_a_remote() {
        let t = TempRepo::new();
        let repo = &t.repo;
        let remote = t.dir.with_extension("remote");
        let made = Command::new("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&remote)
            .status()
            .unwrap();
        assert!(made.success());
        t.write("a.txt", "one\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        assert!(repo.remote_branches().unwrap().is_empty());

        repo.git(&["remote", "add", "origin", remote.to_str().unwrap()])
            .unwrap();
        repo.push().unwrap();
        repo.create_branch("feature").unwrap();
        t.write("b.txt", "b\n");
        repo.stage_all().unwrap();
        repo.commit("add b", false).unwrap();
        repo.push().unwrap();
        // The remote says which of its branches it is on: not a branch.
        repo.git(&["remote", "set-head", "origin", "main"]).unwrap();
        let mut names: Vec<_> = repo.remote_branches().unwrap();
        names.sort_by(|a, b| a.name.cmp(&b.name));
        let feature = &names[0];
        assert_eq!(names.len(), 2);
        assert_eq!(
            (feature.name.as_str(), feature.remote.as_str()),
            ("origin/feature", "origin")
        );
        assert_eq!(
            (feature.branch.as_str(), feature.subject.as_str()),
            ("feature", "add b")
        );
        assert_eq!(names[1].name, "origin/main");
        assert_eq!(repo.overview(10).unwrap().remotes.len(), 2);

        // With no branch of the name here, one is made that follows it.
        repo.checkout("main").unwrap();
        repo.delete_branch("feature", true).unwrap();
        repo.track("origin/feature").unwrap();
        let head = repo.head().unwrap();
        assert_eq!(head.name, "feature");
        assert_eq!(head.upstream.as_deref(), Some("origin/feature"));
        // With one, that is the one gone to.
        repo.checkout("main").unwrap();
        repo.track("origin/feature").unwrap();
        assert_eq!(repo.head().unwrap().name, "feature");
        assert!(repo.track("origin/nothing").is_err());

        // Deleted on the remote, it is gone here too.
        repo.delete_remote_branch("origin/feature").unwrap();
        let left = repo.remote_branches().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "origin/main");
        let there = Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(["branch", "--list", "feature"])
            .output()
            .unwrap();
        assert!(there.stdout.is_empty());
        let _ = fs::remove_dir_all(&remote);
    }

    #[test]
    fn names_commits_with_tags() {
        let t = TempRepo::new();
        let repo = &t.repo;
        let remote = t.dir.with_extension("remote");
        let made = Command::new("git")
            .args(["init", "-q", "--bare", "-b", "main"])
            .arg(&remote)
            .status()
            .unwrap();
        assert!(made.success());
        repo.git(&["remote", "add", "origin", remote.to_str().unwrap()])
            .unwrap();
        t.write("a.txt", "one\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        let first = repo.resolve(None).unwrap();
        t.write("a.txt", "two\n");
        repo.stage_all().unwrap();
        repo.commit("second", false).unwrap();
        assert!(repo.tags().unwrap().is_empty());

        // A name alone, for a commit named; and one with a message, here.
        repo.create_tag("v1", Some(&first), None).unwrap();
        repo.create_tag("v2", None, Some("the second release"))
            .unwrap();
        assert!(repo.create_tag("-d", None, None).is_err());
        let mut tags = repo.tags().unwrap();
        tags.sort_by(|a, b| a.name.cmp(&b.name));
        assert_eq!(tags.len(), 2);
        assert_eq!(
            (
                tags[0].name.as_str(),
                tags[0].annotated,
                tags[0].subject.as_str()
            ),
            ("v1", false, "first")
        );
        assert_eq!(
            (
                tags[1].name.as_str(),
                tags[1].annotated,
                tags[1].subject.as_str()
            ),
            ("v2", true, "the second release")
        );
        assert_eq!(repo.resolve(Some("refs/tags/v1")).unwrap(), first);
        assert_eq!(repo.overview(10).unwrap().tags.len(), 2);

        // Sent to the remote, with no branch following anything yet.
        repo.push_tag("v2").unwrap();
        let there = Command::new("git")
            .arg("-C")
            .arg(&remote)
            .args(["tag", "--list"])
            .output()
            .unwrap();
        assert_eq!(String::from_utf8_lossy(&there.stdout).trim(), "v2");

        repo.delete_tag("v1").unwrap();
        let left = repo.tags().unwrap();
        assert_eq!(left.len(), 1);
        assert_eq!(left[0].name, "v2");
        let _ = fs::remove_dir_all(&remote);
    }

    #[test]
    fn blames_the_lines_of_a_file() {
        let t = TempRepo::new();
        let repo = &t.repo;
        t.write("old.txt", "one\ntwo\nthree\n");
        repo.stage_all().unwrap();
        repo.commit("first", false).unwrap();
        let first = repo.resolve(None).unwrap();
        fs::rename(repo.root.join("old.txt"), repo.root.join("a.txt")).unwrap();
        t.write("a.txt", "one\nTWO\nthree\n");
        repo.stage_all().unwrap();
        repo.commit("shout", false).unwrap();
        let second = repo.resolve(None).unwrap();
        // And a line no commit has yet.
        t.write("a.txt", "one\nTWO\nthree\nfour\n");

        let lines = repo.blame("a.txt", None).unwrap();
        let texts: Vec<&str> = lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["one", "TWO", "three", "four"]);
        assert_eq!(lines[0].hash, first);
        assert_eq!(
            (lines[0].author.as_str(), lines[0].summary.as_str()),
            ("Test", "first")
        );
        assert_eq!(lines[0].path, "old.txt");
        assert_eq!(lines[0].previous, None);
        assert_eq!(lines[0].date.len(), 10);
        assert_eq!(lines[1].hash, second);
        assert_eq!(lines[1].summary, "shout");
        // Where to look for what the line was before.
        assert_eq!(
            lines[1].previous,
            Some((first.clone(), "old.txt".to_string()))
        );
        assert!(lines[2].is_committed());
        assert!(!lines[3].is_committed());

        // As it was at a commit, by the name it had then.
        let before = repo.blame("old.txt", Some(&first)).unwrap();
        assert_eq!(before.len(), 3);
        assert_eq!(before[1].text, "two");
        assert!(before.iter().all(|line| line.hash == first));
        // The whole path is as good as the one from the root.
        let whole = repo.root.join("a.txt");
        assert_eq!(repo.blame(whole.to_str().unwrap(), None).unwrap(), lines);
        assert!(repo.blame("nothing.txt", None).is_err());
    }
}
